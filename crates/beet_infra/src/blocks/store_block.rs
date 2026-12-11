//! A block whose resource is a store, of blobs or of rows, and the erased half
//! every consumer of "the store, whichever provider" reads.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;

/// Which kind of store a [`StoreBlock`] declares, so a uri naming either (a
/// database file) attaches the one that was declared.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum StoreKind {
	/// Bytes, a [`BlobStore`].
	#[default]
	Blob,
	/// Rows, a [`TableStore`].
	Table,
}

/// A [`Block`] whose resource is a store: a bucket or a table the deploy
/// creates, or a [`StoreUriBlock`] naming one it does not. What every store block shares
/// is where a process reads it, a [`StoreUri`]; [`ErasedStoreBlock`] projects
/// exactly that, so the consumers that want "the store" rather than "the
/// bucket" (the package store a compute boots from, the destination a sync
/// publishes to) never name a provider.
pub trait StoreBlock: Block {
	/// The uri of this store resolved against `stack`: a bucket's composed
	/// name and region, a filesystem store's path. An error when
	/// the stack declares no address the uri needs (a bucket's region), so a
	/// declaration never lands a store the deploy would not have created.
	fn store_uri(&self, stack: &ResolvedStack) -> Result<StoreUri>;

	/// The kind of store this declares, bytes by default.
	fn kind(&self) -> StoreKind { StoreKind::Blob }

	/// Whether an object overwritten or deleted in this store can be
	/// recovered, so a deploy may write over it in place ([`StoreSync`]).
	/// Refused by default: a store keeps no history unless it says so.
	fn recoverable(&self) -> bool { false }

	/// The class a push into this store uploads objects as, `None` for the
	/// store's default. Read off the declaration rather than declared on the
	/// sync, so a sync cannot land objects in a class its bucket did not
	/// declare.
	fn storage_class(&self) -> Option<S3StorageClass> { None }
}

/// The erased half of any [`StoreBlock`], beside its [`ErasedBlock`]: the
/// uri resolved against the declaration's stack, the local stand-in for the
/// same declaration and the storage class, inserted by
/// [`on_insert`](Self::on_insert) and removed with the block. Both uris are
/// total, so the store a process attaches is nothing but
/// [`runtime_uri`](Self::runtime_uri) built.
///
/// Both are resolved against the stack as the declaration LANDED, ie at the
/// launch's stage; a render at another stage ([`RenderStage`]) reads the
/// projection [`reproject`](Self::reproject) makes against the stack it renders instead.
#[derive(Debug, Clone, Get, Component)]
#[component(immutable)]
pub struct ErasedStoreBlock {
	/// The store's root, see [`StoreBlock::store_uri`].
	root: StoreUri,
	/// The local stand-in for the same declaration
	/// ([`ServiceAccess::local_store_uri`]), keyed by the composed resource
	/// name so it is exactly as distinct per name and stage as the root.
	local: StoreUri,
	/// See [`StoreBlock::kind`].
	kind: StoreKind,
	/// See [`StoreBlock::recoverable`].
	recoverable: bool,
	/// See [`StoreBlock::storage_class`].
	storage_class: Option<S3StorageClass>,
	/// The declaration this projects, for [`reproject`](Self::reproject).
	#[get(skip)]
	declared: Reproject,
}

/// Two projections are equal when they describe the same store, whichever
/// declaration they came from.
impl PartialEq for ErasedStoreBlock {
	fn eq(&self, other: &Self) -> bool {
		self.root == other.root
			&& self.local == other.local
			&& self.kind == other.kind
			&& self.recoverable == other.recoverable
			&& self.storage_class == other.storage_class
	}
}

impl ErasedStoreBlock {
	/// The projection of `block` declared under `stack`.
	pub fn new<T: StoreBlock>(
		block: &T,
		stack: &ResolvedStack,
	) -> Result<Self> {
		let declared = block.clone();
		Self {
			root: block.store_uri(stack)?,
			local: ServiceAccess::local_store_uri(
				&stack.resource_name(block.label().clone()),
			)?,
			kind: block.kind(),
			recoverable: block.recoverable(),
			storage_class: block.storage_class(),
			declared: Reproject(Arc::new(move |stack| {
				Self::new(&declared, stack)
			})),
		}
		.xok()
	}

	/// The same declaration projected against `stack` rather than the stack it
	/// landed under: how a render at another stage ([`RenderStage`]) names that
	/// stage's store. A credential converged from a `dev` launch lowers what
	/// `prod` declares, and a root read as it landed named the dev bucket in
	/// prod's boundary.
	pub fn reproject(&self, stack: &ResolvedStack) -> Result<Self> {
		(self.declared.0)(stack)
	}

	/// The store a process running under `access` attaches for this
	/// declaration: [`Remote`](ServiceAccess::Remote) reads the
	/// [`root`](Self::root), exactly the uri a deploy writes;
	/// [`Local`](ServiceAccess::Local) reads the host's stand-in, a table's a
	/// [`JsonTableStore`] over it. The ONE place the two-way choice is made, so
	/// a declaration runs both ways without any consumer knowing there are two;
	/// an exact store (`<S3Store/>`, `--package=s3://..`) never chooses, and a
	/// [`StoreSync`] end is the remote root whatever the launch's access.
	pub fn runtime_uri(&self, access: ServiceAccess) -> StoreUri {
		match access {
			ServiceAccess::Remote => self.root.clone(),
			ServiceAccess::Local => self.local.clone(),
		}
	}

	/// Component hook deriving both erased halves from the store block on the
	/// same entity: `#[component(immutable, on_insert =
	/// ErasedStoreBlock::on_insert::<Self>, on_remove =
	/// ErasedStoreBlock::on_remove)]`. Runs [`ErasedBlock::on_insert`] first.
	///
	/// Deferred through the command queue because the stack the root resolves
	/// against is an ancestor, and ancestry lands after insertion.
	pub fn on_insert<T: StoreBlock>(mut world: DeferredWorld, cx: HookContext) {
		ErasedBlock::on_insert::<T>(world.reborrow(), cx);
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| -> Result {
			// tolerate a despawn landing between the insert and this command
			let Ok(entity_ref) = world.get_entity(entity) else {
				return Ok(());
			};
			let block = entity_ref.get_or_else::<T>()?.clone();
			if !world.contains_resource::<RuntimeConfig>() {
				bevybail!(
					"resolving the store declared as `{}` needs the \
					 `RuntimeConfig` resource, which `BootstrapPlugin` inserts",
					block.label()
				);
			}
			let stack = world
				.with_state::<StackQuery, _>(|stacks| stacks.resolve(entity));
			world.entity_mut(entity).insert(Self::new(&block, &stack)?);
			Ok(())
		});
	}

	/// Component hook removing both erased halves with their block.
	pub fn on_remove(mut world: DeferredWorld, cx: HookContext) {
		ErasedBlock::on_remove(world.reborrow(), cx);
		world
			.commands()
			.entity(cx.entity)
			.try_remove::<ErasedStoreBlock>();
	}
}

/// Observer: attach the runtime meaning of a declared store, the concrete
/// provider the declaration's [`ErasedStoreBlock::runtime_uri`] names under
/// this launch's [`ServiceAccess`], as the [`StoreKind`] it declares and that
/// one alone, so a table over a blob uri lands no [`BlobStore`]. Built through
/// [`BlobStoreProvider::from_uri`] or [`TableStoreProvider::from_uri`] on every
/// target: a store kind this build has no backend for errors with guidance
/// here rather than silently carrying no store.
///
/// Registered by [`InfraPlugin`] rather than hooked on the component, and on
/// the erased half rather than a block type, so a store block defined anywhere
/// (a bucket, a table, a bare uri) attaches without being named here.
/// Deferred through the command queue because the erased half itself lands
/// through it.
pub(crate) fn attach_store(
	ev: On<Insert<ErasedStoreBlock>>,
	mut commands: Commands,
) {
	commands
		.entity(ev.entity)
		.queue(|mut entity: EntityWorldMut| -> Result {
			let store = entity.get_or_else::<ErasedStoreBlock>()?.clone();
			let uri = store.runtime_uri(BootstrapConfig::get().service_access);
			match store.kind {
				StoreKind::Blob => {
					BlobStoreProvider::from_uri(&uri)?.insert(&mut entity)
				}
				StoreKind::Table => {
					TableStoreProvider::from_uri(&uri)?.insert(&mut entity)
				}
			}
			Ok(())
		});
}

/// The erased declaration behind an [`ErasedStoreBlock`], projecting it again
/// against another stack.
#[derive(Clone)]
struct Reproject(
	Arc<
		dyn 'static
			+ Send
			+ Sync
			+ Fn(&ResolvedStack) -> Result<ErasedStoreBlock>,
	>,
);

impl std::fmt::Debug for Reproject {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Reproject")
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A world a store block resolves in: the process identity its stack
	/// composes from, and nothing else.
	fn world() -> World {
		let mut world = CorePlugin::world();
		world.init_resource::<RuntimeConfig>();
		world
	}

	fn spawn_store(world: &mut World, block: impl Bundle) -> Entity {
		let stack = world
			.spawn((
				Stack::new(stack_name!("app")).with_stage(StageName::PROD),
				children![block],
			))
			.id();
		world.flush();
		world.entity(stack).get::<Children>().unwrap()[0]
	}

	/// The runtime half attaches on every target: under the default
	/// [`ServiceAccess::Local`] the declaration lands the host's local
	/// stand-in as a concrete provider, whatever kind the deploy names, keyed
	/// by the composed resource name, and the provider's hook derives the
	/// erased store beside it.
	#[beet_core::test]
	fn attaches_a_local_store() {
		let mut world = InfraPlugin.into_world();
		world.init_resource::<RuntimeConfig>();
		let entity = spawn_store(
			&mut world,
			StoreUriBlock::new("docs", StoreUri::parse("memory://m").unwrap()),
		);
		world.flush();
		world.get::<FsStore>(entity).unwrap().path().xpect_eq(
			ServiceAccess::local_store_dir("app--prod--docs")
				.unwrap()
				.into_abs(),
		);
		world.get::<BlobStore>(entity).xpect_some();
		world.get::<TableStore>(entity).xpect_none();
	}

	/// A declaration lands the kind it declares and no other, whatever the uri
	/// could also be: a table's local form is json files, its blob store never
	/// on the entity.
	#[beet_core::test]
	fn attaches_the_declared_kind() {
		let mut world = InfraPlugin.into_world();
		world.init_resource::<RuntimeConfig>();
		let uri = || StoreUri::parse("memory://declared-kind").unwrap();
		let table = spawn_store(
			&mut world,
			StoreUriBlock::new("rows", uri()).with_kind(StoreKind::Table),
		);
		world.flush();
		world
			.get::<TableStore>(table)
			.unwrap()
			.describe()
			.xpect_contains("json:")
			.xpect_contains("app--prod--rows");
		world.get::<BlobStore>(table).xpect_none();
		world.get::<FsStore>(table).xpect_none();
	}

	/// The two-way choice lives on the erased half: remote is the declared
	/// root, local is the stand-in.
	#[beet_core::test]
	fn runtime_uri_picks_by_service_access() {
		let mut world = world();
		let entity = spawn_store(
			&mut world,
			StoreUriBlock::new(
				"package",
				StoreUri::parse("s3://bucket").unwrap(),
			),
		);
		let erased = world.get::<ErasedStoreBlock>(entity).unwrap();
		erased
			.runtime_uri(ServiceAccess::Remote)
			.to_string()
			.xpect_eq("s3://bucket");
		erased.runtime_uri(ServiceAccess::Local).xpect_eq(
			ServiceAccess::local_store_uri("app--prod--package").unwrap(),
		);
	}

	/// A declaration naming a memory store names ONE store: every remote read
	/// of it lands on the same backing, so a fixture seeded by name is what
	/// the document reads.
	#[beet_core::test]
	async fn a_memory_declaration_is_one_store() {
		let mut world = world();
		let entity = spawn_store(
			&mut world,
			StoreUriBlock::new(
				"fixtures",
				StoreUri::parse("memory://declared-fixtures").unwrap(),
			),
		);
		let erased = world.get::<ErasedStoreBlock>(entity).unwrap();
		let read = || {
			BlobStoreProvider::from_uri(
				&erased.runtime_uri(ServiceAccess::Remote),
			)
			.unwrap()
			.into_blob_store()
		};
		let seeded = read();
		seeded.insert(&fwd_path!("a.txt"), "hi").await.unwrap();
		read()
			.get(&fwd_path!("a.txt"))
			.await
			.unwrap()
			.xpect_eq(bytes::Bytes::from_static(b"hi"));
	}

	/// The erased half is the store's root, and both halves leave with the
	/// block.
	#[beet_core::test]
	fn projects_the_root_and_removal_takes_both_halves() {
		let mut world = world();
		let entity = spawn_store(
			&mut world,
			StoreUriBlock::new(
				"data",
				StoreUri::parse("fs:/srv/data").unwrap(),
			),
		);
		world
			.get::<ErasedStoreBlock>(entity)
			.unwrap()
			.root()
			.to_string()
			.xpect_eq("fs:/srv/data");
		world.entity_mut(entity).remove::<StoreUriBlock>();
		world.flush();
		world.get::<ErasedStoreBlock>(entity).xpect_none();
		world.get::<ErasedBlock>(entity).xpect_none();
	}
}
