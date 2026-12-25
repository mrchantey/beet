//! One rule for what counts as a child of a behavior, shared by every
//! control-flow node that walks children.
use crate::prelude::*;
use alloc::format;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// The children of a control-flow node, as *steps* rather than as entities.
///
/// Two questions every node used to answer for itself, answered once here.
///
/// The first is what is a child of the behavior at all. A comment or a doctype
/// is a child of the *document*: punctuation an author wrote to annotate the
/// tree, never a step. So it is filtered before the [`BypassErrors`] policy is
/// consulted, rather than reaching around that policy — nothing is being
/// bypassed, because there was never a step there to bypass.
///
/// The second is which of those steps can serve a call, which *is* the policy's
/// question: a step with no action or with the wrong signature is skipped or
/// reported according to what the parent declared.
#[derive(SystemParam)]
pub struct BehaviorChildren<'w, 's> {
	children: Query<'w, 's, &'static Children>,
	punctuation: Query<'w, 's, (), Punctuation>,
	metas: Query<'w, 's, &'static ActionMeta>,
	policies: Query<'w, 's, &'static BypassErrors>,
}

impl BehaviorChildren<'_, '_> {
	/// Every child of `parent` that is a candidate step.
	///
	/// A parent of nothing but punctuation has no steps, so it takes the same
	/// path a childless one does rather than reporting on zero of them.
	pub fn steps(&self, parent: Entity) -> Vec<Entity> {
		self.steps_of(
			self.children
				.get(parent)
				.map(Children::iter)
				.into_iter()
				.flatten(),
		)
	}

	/// The steps among `entities`, whichever relationship they arrived through.
	///
	/// The children of a behavior are the usual list, but a `Group`'s members
	/// are another, and the same rule holds for both: punctuation is a child of
	/// the document, never a step.
	pub fn steps_of(
		&self,
		entities: impl IntoIterator<Item = Entity>,
	) -> Vec<Entity> {
		entities
			.into_iter()
			.filter(|entity| !self.punctuation.contains(*entity))
			.collect()
	}

	/// The steps of `parent` that can serve `Action<Input, Out>`, honoring the
	/// [`BypassErrors`] it declared.
	///
	/// `node` names the caller for the error, ie `"sequence"`.
	///
	/// # Errors
	/// Errors on the first step the policy does not bypass, and on a parent
	/// that had steps but kept none of them, unless
	/// [`NONE_VALID`](ChildError::NONE_VALID) is bypassed: a parent that skipped
	/// every child would run nothing, which on a route reads as a clean exit for
	/// work that never happened.
	pub fn valid<Input, Out>(
		&self,
		node: &str,
		parent: Entity,
	) -> Result<Vec<Entity>>
	where
		Input: 'static,
		Out: 'static,
	{
		self.valid_of::<Input, Out>(node, parent, self.steps(parent))
	}

	/// [`valid`](Self::valid) over a step list the caller assembled, for a node
	/// whose steps are not its children (a `Group`'s members).
	///
	/// # Errors
	/// The same as [`valid`](Self::valid).
	pub fn valid_of<Input, Out>(
		&self,
		node: &str,
		parent: Entity,
		steps: Vec<Entity>,
	) -> Result<Vec<Entity>>
	where
		Input: 'static,
		Out: 'static,
	{
		self.valid_with::<Input, Out>(
			node,
			parent,
			steps,
			self.policy(parent).unwrap_or_default(),
		)
	}

	/// The [`BypassErrors`] `parent` declared, if it declared one.
	pub fn policy(&self, parent: Entity) -> Option<BypassErrors> {
		self.policies.get(parent).copied().ok()
	}

	/// [`valid_of`](Self::valid_of) under a policy the caller resolved, for a
	/// node that runs steps belonging to another entity: a group declares its
	/// own policy, and the run supplies the default for one that did not.
	///
	/// # Errors
	/// The same as [`valid`](Self::valid).
	pub fn valid_with<Input, Out>(
		&self,
		node: &str,
		parent: Entity,
		steps: Vec<Entity>,
		policy: BypassErrors,
	) -> Result<Vec<Entity>>
	where
		Input: 'static,
		Out: 'static,
	{
		if steps.is_empty() {
			return Ok(Vec::new());
		}
		let mut valid = Vec::with_capacity(steps.len());
		for step in steps.iter().copied() {
			if policy.serves::<Input, Out>(
				node,
				step,
				self.metas.get(step).ok(),
			)? {
				valid.push(step);
			}
		}
		if valid.is_empty() && !policy.contains(ChildError::NONE_VALID) {
			bevybail!(
				"{node} {parent} skipped all {} of its steps, none serve Action<{}, {}>:{}",
				steps.len(),
				TypeName::of::<Input>(),
				TypeName::of::<Out>(),
				self.describe(steps.iter().copied())
			);
		}
		Ok(valid)
	}

	/// The first step of `parent` that can serve `Action<Input, Out>`, the
	/// downward dispatch hop: a parent hands its call to the first child that
	/// can take it, ignoring config-only and differently-shaped children.
	///
	/// A step with no action of its own may be the scope of one that has, ie
	/// the store around a router, so where no step matches, what is beneath
	/// those is looked through, the nearest first.
	///
	/// # Errors
	/// Errors when nothing matches the signature, listing each step's
	/// signatures.
	pub fn first_matching<Input, Out>(&self, parent: Entity) -> Result<Entity>
	where
		Input: 'static,
		Out: 'static,
	{
		let mut steps = self.steps(parent);
		while !steps.is_empty() {
			let found = steps.iter().copied().find(|step| {
				self.metas
					.get(*step)
					.is_ok_and(|meta| meta.matches::<Input, Out>())
			});
			if let Some(found) = found {
				return found.xok();
			}
			steps = steps
				.into_iter()
				.filter(|step| !self.metas.contains(*step))
				.flat_map(|step| self.steps(step))
				.collect();
		}
		bevybail!(
			"no child of {parent} matches Action<{}, {}>:{}",
			TypeName::of::<Input>(),
			TypeName::of::<Out>(),
			self.describe(self.steps(parent).into_iter())
		)
	}

	/// The single step of `parent`, for a node that drives one child.
	///
	/// [`None`] when it has none, which those nodes treat as nothing to do
	/// rather than as a failure.
	pub fn only(&self, parent: Entity) -> Option<Entity> {
		self.steps(parent).first().copied()
	}

	/// The steps of `parent` that can serve `Action<Input, Out>`, as an action
	/// reaches them.
	///
	/// A `SystemParam` cannot be held across an await, so every async caller
	/// goes through the cached system rather than building its own query.
	///
	/// # Errors
	/// Propagates [`valid`](Self::valid)'s.
	pub async fn valid_for<Input, Out>(
		world: &AsyncWorld,
		parent: Entity,
		node: &'static str,
	) -> Result<Vec<Entity>>
	where
		Input: 'static + Send + Sync,
		Out: 'static + Send + Sync,
	{
		world
			.run_system_cached_with(
				valid_children_system::<Input, Out>,
				(parent, node),
			)
			.await?
	}

	/// The steps of `parent`, as an action reaches them.
	pub async fn steps_for(world: &AsyncWorld, parent: Entity) -> Vec<Entity> {
		world
			.run_system_cached_with(behavior_children, parent)
			.await
			.unwrap_or_default()
	}

	/// The single step of `parent`, as an action reaches them.
	pub async fn only_for(
		world: &AsyncWorld,
		parent: Entity,
	) -> Option<Entity> {
		world
			.run_system_cached_with(only_behavior_child, parent)
			.await
			.ok()
			.flatten()
	}

	/// Starts a call of each of `steps` with a clone of `input`, every one in
	/// the same world access, answering each call's output as it lands. Siblings
	/// so begin at one instant on their clock, however busy the machine is.
	pub async fn start_all<Input, Out>(
		world: &AsyncWorld,
		steps: Vec<Entity>,
		input: &Input,
	) -> impl Iterator<Item = impl Future<Output = Result<Out>> + use<Input, Out>>
	+ use<Input, Out>
	where
		Input: 'static + Send + Sync + Clone,
		Out: 'static + Send + Sync,
	{
		let input = input.clone();
		world
			.with(move |world: &mut World| {
				steps
					.into_iter()
					.map(|step| {
						// a sibling's start may have despawned it
						world
							.get_entity_mut(step)?
							.start_call::<Input, Out>(input.clone())
					})
					.collect::<Vec<_>>()
			})
			.await
			.into_iter()
			.map(|call| async move { call?.wait().await })
	}

	/// Why each of `steps` could not serve a call, one indented line each: its
	/// action's signatures, else that it carries no action at all.
	fn describe(&self, steps: impl Iterator<Item = Entity>) -> String {
		steps
			.map(|step| match self.metas.get(step) {
				Ok(meta) => format!("\n  {step}: {}", meta.signatures()),
				Err(_) => format!("\n  {step}: no action"),
			})
			.collect::<String>()
	}
}

/// The children of `parent` that can serve `Action<Input, Out>`, as a cached
/// system.
fn valid_children_system<Input, Out>(
	In((parent, node)): In<(Entity, &'static str)>,
	children: BehaviorChildren,
) -> Result<Vec<Entity>>
where
	Input: 'static,
	Out: 'static,
{
	children.valid::<Input, Out>(node, parent)
}

/// The steps of `parent`, as a cached system.
fn behavior_children(
	In(parent): In<Entity>,
	children: BehaviorChildren,
) -> Vec<Entity> {
	children.steps(parent)
}

/// The single step of `parent`, as a cached system.
fn only_behavior_child(
	In(parent): In<Entity>,
	children: BehaviorChildren,
) -> Option<Entity> {
	children.only(parent)
}

/// [`BehaviorChildren::first_matching`] as a cached system: the first child whose
/// [`ActionMeta`] [`matches`](ActionMeta::matches) `(Input, Out)`.
///
/// # Errors
/// Errors when no child matches the signature, listing each child's signatures.
pub fn first_matching_child<Input, Out>(
	In(parent): In<Entity>,
	children: BehaviorChildren,
) -> Result<Entity>
where
	Input: 'static,
	Out: 'static,
{
	children.first_matching::<Input, Out>(parent)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A comment is a child of the document, not of the behavior, so it is
	/// never a step and no node has to be told to skip it.
	#[beet_core::test]
	fn punctuation_is_not_a_step() {
		let mut world = World::new();
		let parent = world
			.spawn(children![
				Comment::new("a note"),
				Doctype::new("html"),
				Name::new("real"),
			])
			.id();
		world
			.run_system_once_with(super::behavior_children, parent)
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A parent of nothing but punctuation reads as childless rather than as a
	/// parent that skipped everything.
	#[beet_core::test]
	fn punctuation_only_reads_as_childless() {
		let mut world = World::new();
		let parent = world.spawn(children![Comment::new("a note")]).id();
		let steps: Result<Vec<Entity>> = world
			.run_system_once_with(
				super::valid_children_system::<(), Outcome>,
				(parent, "sequence"),
			)
			.unwrap();
		steps.unwrap().xpect_empty();
	}

	/// A call is handed through a scope with no action of its own, ie the store
	/// around a router, a direct child still first.
	#[beet_core::test]
	fn looks_through_a_scope() {
		let mut world = World::new();
		let pass = || {
			Action::<(), Outcome>::new_pure(|_: ActionContext| {
				Outcome::PASS.xok()
			})
		};
		let other = Action::<u32, u32>::new_pure(|cx: ActionContext<u32>| {
			cx.input.xok()
		});
		let find = |world: &mut World, parent| -> Result<Entity> {
			world
				.run_system_once_with(
					super::first_matching_child::<(), Outcome>,
					parent,
				)
				.unwrap()
		};
		let parent = world.spawn_empty().id();
		// nor through a step of another shape, whose children are its own
		world.spawn((ChildOf(parent), other, children![pass()]));
		find(&mut world, parent).xpect_err();
		let scope = world.spawn(ChildOf(parent)).id();
		let scoped = world.spawn((ChildOf(scope), pass())).id();
		find(&mut world, parent).unwrap().xpect_eq(scoped);
		let direct = world.spawn((ChildOf(parent), pass())).id();
		find(&mut world, parent).unwrap().xpect_eq(direct);
	}

	/// Every step has started by the time the calls are answered, before any
	/// is awaited, and one despawned by a sibling's start errors alone.
	#[beet_core::test]
	async fn starts_steps_together() {
		let mut world = AsyncPlugin::world();
		let started = Store::<u32>::default();
		let step = |world: &mut World| {
			let started = started.clone();
			world
				.spawn(Action::<(), Outcome>::new_pure(
					move |_: ActionContext| {
						started.set(started.get() + 1);
						Outcome::PASS.xok()
					},
				))
				.id()
		};
		let gone = world.spawn_empty().id();
		world.despawn(gone);
		let steps = vec![step(&mut world), gone, step(&mut world)];
		let counted = started.clone();
		world
			.run_async_local_then(move |world: AsyncWorld| async move {
				let calls = BehaviorChildren::start_all::<(), Outcome>(
					&world,
					steps,
					&(),
				)
				.await
				.collect::<Vec<_>>();
				counted.get().xpect_eq(2);
				async_ext::join_all(calls).await
			})
			.await
			.into_iter()
			.map(|call| call.is_ok())
			.collect::<Vec<_>>()
			.xpect_eq(vec![true, false, true]);
	}
}
