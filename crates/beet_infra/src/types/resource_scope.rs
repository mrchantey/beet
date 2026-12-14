//! The on-demand schedule a deploy renders its tofu config through: each block
//! type contributes systems, ordering is expressed as system sets, and every
//! system reaches up to the [`RenderScope`] on its stack root and writes to it
//! directly.

use crate::prelude::*;
use beet_core::prelude::*;

/// The deploy render schedule, run on demand by [`RenderScope::render`].
///
/// Registered by [`InfraPlugin`] with [`DeployRenderSet::Declare`] before
/// [`DeployRenderSet::Render`], each block type adding its systems beside its
/// `register_type` under the same feature gates. Most blocks ride the generic
/// [`declare`] / [`render`] systems; a block with cross-entity inputs (a
/// relation, an artifact, the grant pool) registers its own render system in
/// the same shape.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, ScheduleLabel)]
pub struct DeployRender;

/// The two-stage ordering the render's one constraint lives in: a compute block
/// lowers the grants the resources it reaches declared, so every declaration
/// must land before any render reads the pool. Order within the pool is no constraint at
/// all: [`AccessGrants`] is a sorted set by construction.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub enum DeployRenderSet {
	/// Blocks state what a running process needs ([`AccessGrant`]) and the
	/// tofu [`Variable`]s they declare.
	Declare,
	/// Blocks emit their resources into the config; computes lower the
	/// grants they reach ([`ReachesQuery::access`]).
	Render,
}

/// One render run, as a component on the stack ROOT being rendered: the
/// resolved identity, the pools the run accumulates, and the config it emits
/// into. Inserted by [`RenderScope::render`], reached up to by every block
/// system ([`AncestorQuery::get_mut`]), and taken back out by the seam, which
/// is the whole reset: the scope is the run's only transient state.
///
/// Sitting on the root rather than in a resource is what scopes it: a block
/// contributes to the nearest scope above it and to no other, so co-resident
/// stacks cannot leak into each other's config, and several scopes may render
/// in one schedule run ([`RenderScope::render_all`]).
#[derive(Component)]
pub struct RenderScope {
	stack: ResolvedStack,
	deployment: Deployment,
	/// Each grant by the entity whose declaration states it, so a compute
	/// lowers only those of the resources it reaches.
	grants: Vec<(Entity, AccessGrant)>,
	variables: Vec<Variable>,
	config: terra::Config,
	/// Errors collected across the whole run rather than short-circuited, so
	/// one slow manual deploy reports every misconfiguration in one attempt.
	errors: Vec<BevyError>,
}

impl RenderScope {
	/// Render the stack `entity` belongs to: seed a scope on its root, run
	/// [`DeployRender`], and take the scope back out.
	///
	/// The returned scope still carries any collected errors;
	/// [`finish`](Self::finish) is where they fail the call.
	pub fn render(world: &mut World, entity: Entity) -> Result<Self> {
		let root = world.with_state::<StackQuery, _>(|stacks| {
			stacks.root(entity).map(|(root, _)| root)
		})?;
		Self::render_roots(world, vec![root])?
			.pop()
			.ok_or_else(|| bevyhow!("RenderScope was removed mid-render"))
	}

	/// Render every declared stack in one schedule run, in the order their
	/// roots spawn. Under several scopes a block contributes to the NEAREST
	/// one above it, so a stack nested inside another renders its own blocks;
	/// [`render`](Self::render) of the outer stack (one scope in the world)
	/// keeps the whole-subtree semantics.
	pub fn render_all(world: &mut World) -> Result<Vec<Self>> {
		let roots =
			world.with_state::<Query<Entity, With<Stack>>, _>(|stacks| {
				stacks.iter().collect::<Vec<_>>()
			});
		Self::render_roots(world, roots)
	}

	/// [`render_all`](Self::render_all) with every stack that declares no stage
	/// resolved at `stage` rather than the launch's ([`RenderStage`]), the
	/// override removed again whatever the render answers.
	pub fn render_all_at(
		world: &mut World,
		stage: &StageName,
	) -> Result<Vec<Self>> {
		RenderStage::scoped(world, stage, Self::render_all)
	}

	/// Seed a scope on each of `roots`, run the schedule once, take each scope
	/// back out. That take IS the reset: nothing else persists a run.
	fn render_roots(
		world: &mut World,
		roots: Vec<Entity>,
	) -> Result<Vec<Self>> {
		// a declaration's erased half lands through the command queue, and a
		// render reads it (the package store a compute names)
		world.flush();
		for root in roots.iter() {
			let scope = world.with_state::<StackQuery, _>(|stacks| {
				Self::new(stacks.resolve(*root), stacks.deployment())
			})?;
			world.entity_mut(*root).insert(scope);
		}
		world.try_run_schedule(DeployRender).map_err(|_| {
			bevyhow!(
				"the DeployRender schedule is not registered; add InfraPlugin"
			)
		})?;
		roots
			.iter()
			.map(|root| {
				world.entity_mut(*root).take::<Self>().ok_or_else(|| {
					bevyhow!("RenderScope was removed mid-render")
				})
			})
			.collect()
	}

	/// A seeded scope: the backend this launch deploys with, the encryption
	/// the stack declares (else the launch's), and the provider region the
	/// stack declares, failing here rather than in every block when it
	/// declares none.
	fn new(stack: ResolvedStack, deployment: Deployment) -> Result<Self> {
		let deployment = match stack.state_encryption() {
			StateEncryption::None => deployment,
			declared => deployment.with_state_encryption(declared.clone()),
		};
		let mut config = deployment.create_config(&stack);
		config.add_provider_config(
			&terra::Provider::AWS,
			&value!({ "region": (stack.aws_region()?) }),
		)?;
		Ok(Self {
			stack,
			deployment,
			grants: Vec::new(),
			variables: Vec::new(),
			config,
			errors: Vec::new(),
		})
	}

	/// The rendered parts, or every collected error collapsed into one failure,
	/// decided BEFORE any tofu invocation: an action that planned a partial
	/// config is the silent under-provision this model exists to prevent.
	pub fn finish(self) -> Result<(ResolvedStack, Deployment, terra::Config)> {
		if self.errors.is_empty() {
			Ok((self.stack, self.deployment, self.config))
		} else {
			bevybail!(
				"deploy render failed with {} error(s):\n{}",
				self.errors.len(),
				self.errors
					.iter()
					.map(|err| format!("- {err}"))
					.collect::<Vec<_>>()
					.join("\n")
			)
		}
	}

	/// [`finish`](Self::finish) wrapped in the tofu driver that applies it,
	/// hence native-only.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn project(self, backend: ResolvedBackend) -> Result<terra::Project> {
		let variables = self.variables.clone();
		let (stack, deployment, config) = self.finish()?;
		terra::Project::new_with_variables(
			stack, deployment, config, backend, variables,
		)
		.xok()
	}

	/// [`project`](Self::project) for a caller already async and holding the
	/// whole scope: resolve the backend this launch declares, then build with
	/// it.
	///
	/// [`project`](Self::project) takes a [`ResolvedBackend`] and stays sync
	/// because `Project::resolve_in` builds inside a sync world pass, which
	/// cannot await the discovery; a caller with no world pass left to
	/// interleave takes this rather than restating the two steps.
	#[cfg(not(target_arch = "wasm32"))]
	pub async fn resolve_project(self) -> Result<terra::Project> {
		let backend = self.deployment.backend().resolve().await?;
		self.project(backend)
	}

	/// The resolved identity every rendered name composes from.
	pub fn stack(&self) -> &ResolvedStack { &self.stack }

	/// This launch's deploy mechanics (its id, its state backend).
	pub fn deployment(&self) -> &Deployment { &self.deployment }

	/// Split borrows for a block body: the launch and the config it emits
	/// into. The stack a block renders against is its own
	/// ([`StackQuery::resolve`] of the block's entity, so a block carrying an
	/// address spread renders with it), not the root's held here.
	pub fn cx(&mut self) -> (&Deployment, &mut terra::Config) {
		(&self.deployment, &mut self.config)
	}

	/// Contribute the declarations of the block on `entity` to the pools.
	pub fn declare(
		&mut self,
		entity: Entity,
		grants: Vec<AccessGrant>,
		variables: Vec<Variable>,
	) {
		self.grants
			.extend(grants.into_iter().map(|grant| (entity, grant)));
		self.variables.extend(variables);
	}

	/// Every grant the stack's blocks declared, as the sorted set it is:
	/// contribution order can never matter, so a reordering of declarations
	/// never diffs a rendered policy. A compute lowers only those it reaches
	/// ([`ReachesQuery::access`]).
	pub fn access(&self) -> AccessGrants {
		AccessGrants::new(
			self.grants.iter().map(|(_, grant)| grant.clone()).collect(),
		)
	}

	/// The grants the blocks on `entities` declared, as a sorted set.
	pub fn access_of(
		&self,
		entities: impl IntoIterator<Item = Entity>,
	) -> AccessGrants {
		let entities = entities.into_iter().collect::<HashSet<_>>();
		AccessGrants::new(
			self.grants
				.iter()
				.filter(|(entity, _)| entities.contains(entity))
				.map(|(_, grant)| grant.clone())
				.collect(),
		)
	}

	/// Whether the block on `entity` declared any grant into this run.
	pub fn declares(&self, entity: Entity) -> bool {
		self.grants.iter().any(|(declared, _)| *declared == entity)
	}

	/// Every tofu [`Variable`] the stack's blocks declared.
	pub fn variables(&self) -> Vec<Variable> { self.variables.clone() }

	/// Collect an error against this run, failing [`finish`](Self::finish).
	pub fn error(&mut self, err: impl Into<BevyError>) {
		self.errors.push(err.into());
	}
}

/// The generic Declare-set system: contribute each declared `T`'s grants and
/// variables to the scope above it, against the stack the block's own entity
/// resolves (its root's identity, the addresses nearest it). A block outside
/// every rendering scope is simply not being rendered.
///
/// Public because a block crate outside `beet_infra` registers it for its own
/// type, exactly as [`InfraPlugin`] does for the blocks defined here.
pub fn declare<T: Block>(
	mut scopes: AncestorQuery<&mut RenderScope>,
	stacks: StackQuery,
	blocks: Query<(Entity, &T)>,
) {
	for (entity, block) in blocks.iter() {
		let Ok(mut scope) = scopes.get_mut(entity) else {
			continue;
		};
		let stack = stacks.resolve(entity);
		let grants = block.grants(&stack);
		let variables = block.variables(&stack);
		scope.declare(entity, grants, variables);
	}
}

/// The generic Render-set system for a simple block: emit each declared `T`
/// into the scope above it, against the stack its own entity resolves,
/// collecting per-entity errors attributed to the block rather than
/// short-circuiting the rest.
///
/// Public for the same reason as [`declare`]: an out-of-tree block rides these
/// two systems rather than restating them.
pub fn render<T: EmitBlock>(
	mut scopes: AncestorQuery<&mut RenderScope>,
	stacks: StackQuery,
	blocks: Query<(Entity, &T)>,
) {
	for (entity, block) in blocks.iter() {
		let Ok(mut scope) = scopes.get_mut(entity) else {
			continue;
		};
		let stack = stacks.resolve(entity);
		let (deployment, config) = scope.cx();
		if let Err(err) = block.emit(&stack, deployment, config) {
			let err = bevyhow!(
				"{} '{}': {err}",
				TypeName::of::<T>().short(),
				block.label()
			);
			scope.error(err);
		}
	}
}

/// Resolve a consumer's relation `target` to the block component it names, for
/// a bespoke render system emitting cross-block references: a missing relation,
/// a target outside the consumer's scope, or a target carrying no `T` is an
/// error naming `relation` and the consumer's `label` (collect it with
/// [`RenderScope::error`]), never a panic.
// unused in a build whose feature set compiles no block with a relation, ie a
// downstream crate taking `cloudflare_dns` alone for its own block
#[allow(unused)]
pub(crate) fn related<'a, T: Component>(
	scopes: &AncestorQuery<&mut RenderScope>,
	consumer: Entity,
	blocks: &'a Query<&T>,
	target: Option<Entity>,
	relation: &str,
	label: &str,
) -> Result<&'a T> {
	let target = related_entity(scopes, consumer, target, relation, label)?;
	blocks.get(target).map_err(|_| {
		bevyhow!(
			"the `{relation}` of '{label}' targets {target}, which carries \
			 no `{}`",
			TypeName::of::<T>().short()
		)
	})
}

/// The entity a consumer's relation `target` names, refused as [`related`]
/// refuses a missing relation or a target outside the consumer's scope, for a
/// relation whose target may carry one of several blocks.
#[allow(unused)]
pub(crate) fn related_entity(
	scopes: &AncestorQuery<&mut RenderScope>,
	consumer: Entity,
	target: Option<Entity>,
	relation: &str,
	label: &str,
) -> Result<Entity> {
	let Some(target) = target else {
		bevybail!(
			"'{label}' declares no `{relation}`: relate it to the declaration \
			 entity, ie `{{{relation}($entity:name)}}`"
		);
	};
	// in the consumer's scope = both resolve the same scope root
	let in_scope = scopes
		.get_entity(consumer)
		.ok()
		.zip(scopes.get_entity(target).ok())
		.is_some_and(|(consumer_root, target_root)| {
			consumer_root == target_root
		});
	if !in_scope {
		bevybail!(
			"the `{relation}` of '{label}' targets {target}, which is not \
			 declared under this stack"
		);
	}
	target.xok()
}

/// The one way a test renders blocks: through the same schedule and grant
/// pool the deploy runs.
#[cfg(test)]
impl RenderScope {
	/// Render the blocks `func` spawns under a fresh local root carrying
	/// `stack` (a `Stack` and whatever addresses the blocks need). Returns
	/// the scope with any collected errors still inside, so an error test
	/// asserts on them and a happy test calls [`finish`](Self::finish).
	pub(crate) fn test_render_stack(
		stack: impl Bundle,
		func: impl FnOnce(&mut ChildSpawner),
	) -> (Self, TempDir) {
		let (deployment, dir) = Deployment::default_local();
		let mut world = InfraPlugin.into_world();
		world.insert_resource(deployment);
		world.init_resource::<RuntimeConfig>();
		let root = world.spawn(stack).with_children(func).id();
		let scope = Self::render(&mut world, root).unwrap();
		(scope, dir)
	}

	/// [`test_render_stack`](Self::test_render_stack) under the default test
	/// stack, mirroring [`ResolvedStack::default_local`].
	pub(crate) fn test_render(
		func: impl FnOnce(&mut ChildSpawner),
	) -> (Self, TempDir) {
		Self::test_render_stack(Stack::test_local(), func)
	}

	/// [`test_render`](Self::test_render) with a Cloudflare zone for `domain`
	/// declared on the stack, for a block publishing records into it.
	pub(crate) fn test_render_zoned(
		domain: &str,
		func: impl FnOnce(&mut ChildSpawner),
	) -> (Self, TempDir) {
		Self::test_render_stack(Stack::test_zoned(domain), func)
	}

	/// The terraform json the blocks `func` spawns render to under a stack
	/// zoned for `domain`, failing the test on any collected error.
	pub(crate) fn test_json_zoned(
		domain: &str,
		func: impl FnOnce(&mut ChildSpawner),
	) -> String {
		let (scope, _dir) = Self::test_render_zoned(domain, func);
		scope.finish().unwrap().2.to_json_string()
	}

	/// [`test_json_zoned`](Self::test_json_zoned) for a stack of `stage`.
	pub(crate) fn test_json_staged(
		domain: &str,
		stage: &str,
		func: impl FnOnce(&mut ChildSpawner),
	) -> String {
		let (stack, region, zone) = Stack::test_zoned(domain);
		let stack = stack.with_stage(StageName::parse(stage).unwrap());
		let (scope, _dir) =
			Self::test_render_stack((stack, region, zone), func);
		scope.finish().unwrap().2.to_json_string()
	}

	/// The terraform json the blocks `func` spawns render to, failing the test
	/// on any collected error.
	pub(crate) fn test_json(func: impl FnOnce(&mut ChildSpawner)) -> String {
		let (scope, _dir) = Self::test_render(func);
		scope.finish().unwrap().2.to_json_string()
	}
}
