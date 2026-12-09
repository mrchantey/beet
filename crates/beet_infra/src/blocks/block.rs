//! The data vocabulary of a deploy block, and the erased half every consumer
//! of "a block, whichever kind" reads.

use crate::prelude::*;
use beet_core::prelude::*;

/// Data vocabulary of a deploy block: no world access, no context bag, never
/// `dyn`. What a block *is* (its label, what it grants, what it declares) lives
/// here; what a block *does* at render time lives in its [`DeployRender`]
/// system, generic for a simple block ([`EmitBlock`]) and bespoke for one with
/// cross-entity inputs (a relation, the served release, the grant pool).
pub trait Block: Component + Clone {
	/// The label its resource names compose from, ie the `analytics` behind
	/// `beet-site--prod--analytics`.
	fn label(&self) -> &SmolStr;

	/// What a running process needs on this resource, stated without naming any
	/// provider's permission model. Declared by the resource, lowered by the
	/// computes. Empty for a block nothing reads at runtime.
	fn grants(&self, _stack: &ResolvedStack) -> Vec<AccessGrant> { Vec::new() }

	/// Tofu variables declared by this block, resolved at deploy time and
	/// passed via `tofu apply -var`.
	///
	/// Owned rather than borrowed, so a variable a block DERIVES from its label
	/// (a database's master password) need not be stored as a field. A stored
	/// derivation is a field a markup declaration cannot correct: reflect
	/// patches the label over the default and the derived field keeps the
	/// default's.
	///
	/// Takes the stack for the same reason [`grants`](Self::grants) does: a
	/// variable that reads parameter store names a parameter, and a parameter
	/// name is stack-composed.
	fn variables(&self, _stack: &ResolvedStack) -> Vec<Variable> { Vec::new() }

	/// If this block runs the release its stack serves ([`ServedRelease`]),
	/// its label: the key the build of its runtime is prepared under, ie a
	/// function's zip.
	fn runtime_label(&self) -> Option<&SmolStr> { None }
}

/// A simple block's emission: pure data in, resources out. Blocks with
/// cross-entity inputs (relations, the served release, the grant pool) skip this trait
/// and write their own render system instead, which is what stops this
/// signature growing an argument every time one block needs something the
/// others do not.
pub trait EmitBlock: Block {
	/// Emit this block's resources into the config.
	fn emit(
		&self,
		stack: &ResolvedStack,
		deployment: &Deployment,
		config: &mut terra::Config,
	) -> Result;
}

/// The erased half of any [`Block`], inserted by the generic
/// [`on_insert`](Self::on_insert) hook and removed with its block by
/// [`on_remove`](Self::on_remove).
///
/// No `dyn` and no behavior: just the common data a consumer of "a block,
/// whichever kind" needs, ie [`TofuApply`] preparing the runtime of each
/// block running one under the label it declared. Blocks are immutable components, so
/// reinsertion is the only way a block changes and the `on_insert` edge is
/// exactly every path by which this projection could go stale.
#[derive(Debug, Clone, Component)]
#[component(immutable)]
pub struct ErasedBlock {
	/// The concrete block's type, so a second block type on the entity is
	/// caught even when it shares a short name.
	pub type_name: TypeName,
	/// The block's [`label`](Block::label).
	pub label: SmolStr,
	/// The block's [`runtime_label`](Block::runtime_label).
	pub runtime_label: Option<SmolStr>,
}

impl ErasedBlock {
	/// Component hook deriving the erased half from the block on the same
	/// entity: `#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	/// on_remove = ErasedBlock::on_remove)]`.
	///
	/// A declaration entity holds at most one block (both its meanings hang off
	/// the one entity), so a second block TYPE raises a clobber error rather
	/// than silently retagging the erased half; reinserting the same type is a
	/// refresh.
	pub fn on_insert<T: Block>(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| -> Result {
			// tolerate a despawn landing between the insert and this command
			let Ok(entity_ref) = world.get_entity(entity) else {
				return Ok(());
			};
			let existing = entity_ref
				.get::<ErasedBlock>()
				.map(|erased| erased.type_name.clone());
			let block = entity_ref.get_or_else::<T>()?.clone();
			let type_name = TypeName::of::<T>();
			if let Some(existing) = existing
				&& existing != type_name
			{
				bevybail!(
					"an entity holds at most one block, but {entity} already \
					 declares a {}. Remove it before inserting a {}.",
					existing.short(),
					type_name.short()
				);
			}
			let erased = Self {
				type_name,
				label: block.label().clone(),
				runtime_label: block.runtime_label().cloned(),
			};
			world.entity_mut(entity).insert(erased);
			Ok(())
		});
	}

	/// Component hook removing the erased half with its block. A replace
	/// (reinsert) fires `on_discard` then `on_insert`, never this, so a
	/// refresh keeps the projection; only a true removal (or despawn, which
	/// the `try_` tolerates) clears it.
	pub fn on_remove(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		world.commands().entity(entity).try_remove::<ErasedBlock>();
	}
}

#[cfg(all(
	test,
	feature = "bindings_aws_common",
	feature = "bindings_aws_dynamo"
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A world a block resolves in: the process identity its store half
	/// composes a name from.
	fn world() -> World {
		let mut world = CorePlugin::world();
		world.init_resource::<RuntimeConfig>();
		world
	}

	/// Blocks are immutable components, so reinsertion is the only mutation
	/// path, and the `on_insert` edge refreshes the projection on exactly that
	/// path: the erased half cannot go stale.
	#[beet_core::test]
	fn reinsertion_refreshes_the_erased_half() {
		let mut world = world();
		let entity = world
			.spawn((S3BucketBlock::new("app"), AwsRegion::new("us-west-2")))
			.id();
		world.flush();
		world
			.get::<ErasedBlock>(entity)
			.unwrap()
			.label
			.as_str()
			.xpect_eq("app");
		world.entity_mut(entity).insert(S3BucketBlock::new("ops"));
		world.flush();
		world
			.get::<ErasedBlock>(entity)
			.unwrap()
			.label
			.as_str()
			.xpect_eq("ops");
	}

	/// The projection leaves with its block; a lingering `ErasedBlock` would
	/// keep preparing a runtime for a declaration that no longer exists.
	#[beet_core::test]
	fn removal_takes_the_erased_half() {
		let mut world = world();
		let entity = world
			.spawn((S3BucketBlock::new("app"), AwsRegion::new("us-west-2")))
			.id();
		world.flush();
		world.get::<ErasedBlock>(entity).xpect_some();
		world.entity_mut(entity).remove::<S3BucketBlock>();
		world.flush();
		world.get::<ErasedBlock>(entity).xpect_none();
	}

	/// A declaration entity holds at most one block: a second TYPE raises
	/// rather than silently retagging the erased half.
	#[beet_core::test]
	#[should_panic = "holds at most one block"]
	fn a_second_block_type_raises() {
		let mut world = world();
		world.spawn((
			S3BucketBlock::new("app"),
			DynamoTableBlock::new("analytics"),
		));
		world.flush();
	}

	/// Block identity is the full type path, so two block types sharing a
	/// short name are still two types, not a refresh.
	#[beet_core::test]
	#[should_panic = "holds at most one block"]
	fn a_second_block_sharing_a_short_name_raises() {
		macro_rules! label_block {
			($module:ident) => {
				mod $module {
					use super::*;
					#[derive(Clone, Component)]
					#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>)]
					pub struct LabelBlock(pub SmolStr);
					impl Block for LabelBlock {
						fn label(&self) -> &SmolStr { &self.0 }
					}
				}
			};
		}
		label_block!(left);
		label_block!(right);
		let mut world = world();
		world.spawn((
			left::LabelBlock("a".into()),
			right::LabelBlock("b".into()),
		));
		world.flush();
	}
}

/// `bootstrap` with the servers a deployed compute boots where it names
/// none: http, and the ssh terminal where the block serves one. A launch
/// naming no `--server` starts every server its entry declares, a local
/// terminal among them, which a box or a function has no use for.
#[cfg(any(
	feature = "lambda_block",
	feature = "fargate_block",
	feature = "lightsail_block"
))]
pub(crate) fn deployed_servers(
	bootstrap: &BootstrapConfig,
	ssh: bool,
) -> BootstrapConfig {
	BootstrapConfig {
		server: bootstrap.server.clone().or_else(|| {
			Some(ServerFilter::new(match ssh {
				true => "http,ssh",
				false => "http",
			}))
		}),
		..bootstrap.clone()
	}
}
