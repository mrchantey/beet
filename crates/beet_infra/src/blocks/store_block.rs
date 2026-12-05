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
/// is where a process reads it, a [`StoreUri`], and whether each deploy
/// publishes under its own id; [`ErasedStoreBlock`] projects exactly that, so
/// the consumers that want "the store" rather than "the bucket" (the package
/// store a compute boots from, the destination a sync publishes to, the
/// ledger) never name a provider.
pub trait StoreBlock: Block {
	/// The uri of this store's ROOT resolved against `stack`: a bucket's
	/// composed name and region, a filesystem store's path. No per-deploy
	/// prefix, which [`ErasedStoreBlock::store_uri`] applies. An error when
	/// the stack declares no address the uri needs (a bucket's region), so a
	/// declaration never lands a store the deploy would not have created.
	fn store_uri(&self, stack: &ResolvedStack) -> Result<StoreUri>;

	/// The kind of store this declares, bytes by default.
	fn kind(&self) -> StoreKind { StoreKind::Blob }

	/// Whether every deploy publishes under its own id below the root, so a
	/// process reads the document version it shipped with: the window between
	/// publishing a new document and swapping the binary that serves it is then
	/// not a window where the old binary parses the new document.
	fn deploy_versioned(&self) -> bool { false }

	/// The class a push into this store uploads objects as, `None` for the
	/// store's default. Read off the declaration rather than declared on the
	/// sync, so a sync cannot land objects in a class its bucket did not
	/// declare.
	fn storage_class(&self) -> Option<S3StorageClass> { None }
}

/// The erased half of any [`StoreBlock`], beside its [`ErasedBlock`]: the root
/// uri resolved against the declaration's stack, the local stand-in for the
/// same declaration, the versioning flag and the storage class, inserted by
/// [`on_insert`](Self::on_insert) and removed with the block.
///
/// The ROOT rather than a per-deploy uri, because the deploy id is a property
/// of the launch and may change within it (`<AdoptCurrentDeploy/>` points a
/// content sync at the live version): a consumer applies the id it holds
/// through [`store_uri`](Self::store_uri). Both uris are total, so the store
/// a process attaches is nothing but [`runtime_uri`](Self::runtime_uri) built.
///
/// Both are resolved against the stack as the declaration LANDED, ie at the
/// launch's stage; a render at another stage ([`RenderStage`]) reads the
/// projection [`at`](Self::at) the stack it renders instead.
#[derive(Debug, Clone, Get, Component)]
#[component(immutable)]
pub struct ErasedStoreBlock {
	/// The store's root, see [`StoreBlock::store_uri`].
	root: StoreUri,
	/// The local stand-in for the same declaration
	/// ([`ServiceAccess::local_store_uri`]), keyed by the composed resource
	/// name so it is exactly as distinct per app and stage as the root.
	local: StoreUri,
	/// See [`StoreBlock::kind`].
	kind: StoreKind,
	/// See [`StoreBlock::deploy_versioned`].
	deploy_versioned: bool,
	/// See [`StoreBlock::storage_class`].
	storage_class: Option<S3StorageClass>,
	/// The declaration this projects, for [`at`](Self::at).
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
			&& self.deploy_versioned == other.deploy_versioned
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
			deploy_versioned: block.deploy_versioned(),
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
	pub fn at(&self, stack: &ResolvedStack) -> Result<Self> {
		(self.declared.0)(stack)
	}

	/// The uri a deploy hands a process: the root, nested under the version's
	/// document dir (`<id>/package`, [`ArtifactLedger::version_package_dir`]) when
	/// the store is versioned, so the binary and ledger beside the document
	/// are never inside the root a process reads or a sync mirrors. The ONE
	/// place that uri is shaped, so the argv a lambda bakes, the env a release
	/// pointer publishes and the prefix a sync writes to cannot describe the
	/// same store differently.
	pub fn store_uri(&self, deploy_id: Option<&Uuid>) -> StoreUri {
		match (self.deploy_versioned, deploy_id) {
			(true, Some(deploy_id)) => self
				.root
				.with_subdir(ArtifactLedger::version_package_dir(deploy_id)),
			_ => self.root.clone(),
		}
	}

	/// The store a process running under `access` attaches for this
	/// declaration: [`Remote`](ServiceAccess::Remote) reads
	/// [`store_uri`](Self::store_uri), exactly the uri a deploy bakes;
	/// [`Local`](ServiceAccess::Local) reads the host's stand-in, a table's a
	/// [`JsonTableStore`] over it. The ONE place the two-way choice is made, so
	/// a declaration runs both ways without any consumer knowing there are two;
	/// an exact store (`<S3Store/>`, `--package=s3://..`) never chooses, and a
	/// [`StoreSync`] end is the remote root whatever the launch's access.
	pub fn runtime_uri(
		&self,
		access: ServiceAccess,
		deploy_id: Option<&Uuid>,
	) -> StoreUri {
		match access {
			ServiceAccess::Remote => self.store_uri(deploy_id),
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
			if !world.contains_resource::<PackageConfig>() {
				bevybail!(
					"resolving the store declared as `{}` needs the \
					 `PackageConfig` resource, which `BootstrapPlugin` inserts",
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
			let deploy_id = entity
				.with_state::<StackQuery, _>(|_, stacks| stacks.deploy_id());
			let uri = store.runtime_uri(
				BootstrapConfig::get().service_access,
				Some(&deploy_id),
			);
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
		world.init_resource::<PackageConfig>();
		world
	}

	fn spawn_store(world: &mut World, block: impl Bundle) -> Entity {
		let stack = world
			.spawn((Stack::new("app").with_stage("prod"), children![block]))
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
		world.init_resource::<PackageConfig>();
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
		world.init_resource::<PackageConfig>();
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
	/// root (versioned when the store is), local is the stand-in.
	#[beet_core::test]
	fn runtime_uri_picks_by_service_access() {
		let mut world = world();
		let entity = spawn_store(
			&mut world,
			StoreUriBlock::new(
				"package",
				StoreUri::parse("s3://bucket").unwrap(),
			)
			.with_deploy_versioned(true),
		);
		let erased = world.get::<ErasedStoreBlock>(entity).unwrap();
		let deploy_id = uuid_ext::now_v7();
		erased
			.runtime_uri(ServiceAccess::Remote, Some(&deploy_id))
			.to_string()
			.xpect_eq(format!("s3://bucket/{deploy_id}/package"));
		erased
			.runtime_uri(ServiceAccess::Local, Some(&deploy_id))
			.xpect_eq(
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
				&erased.runtime_uri(ServiceAccess::Remote, None),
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

	/// The erased half is the store's ROOT; the per-deploy prefix is applied by
	/// the consumer holding the id, since the id is the launch's and may change
	/// within it.
	#[beet_core::test]
	fn projects_the_root_and_nests_a_version() {
		let mut world = world();
		let entity = spawn_store(
			&mut world,
			StoreUriBlock::new(
				"package",
				StoreUri::parse("s3://bucket").unwrap(),
			)
			.with_deploy_versioned(true),
		);
		let erased = world.get::<ErasedStoreBlock>(entity).unwrap();
		erased.root().to_string().xpect_eq("s3://bucket");
		let deploy_id = uuid_ext::now_v7();
		erased
			.store_uri(Some(&deploy_id))
			.to_string()
			.xpect_eq(format!("s3://bucket/{deploy_id}/package"));
		erased.store_uri(None).to_string().xpect_eq("s3://bucket");
	}

	/// An unversioned store publishes at its root whatever id the consumer
	/// holds, and both halves leave with the block.
	#[beet_core::test]
	fn unversioned_stays_at_the_root_and_removal_takes_both_halves() {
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
			.store_uri(Some(&uuid_ext::now_v7()))
			.to_string()
			.xpect_eq("fs:/srv/data");
		world.entity_mut(entity).remove::<StoreUriBlock>();
		world.flush();
		world.get::<ErasedStoreBlock>(entity).xpect_none();
		world.get::<ErasedBlock>(entity).xpect_none();
	}
}
