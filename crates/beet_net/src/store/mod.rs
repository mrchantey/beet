//! Storage abstraction for S3, filesystem, in-memory, and browser backends.
//!
//! This module provides a unified API for storing and retrieving binary data
//! across different storage backends:
//!
//! - [`InMemoryBlobStore`]: blobs in process memory, for a test or a runtime
//!   whose bytes need not outlive it
//! - [`FsStore`]: Local filesystem storage, cross-platform via `fs_ext` (the deno
//!   runner's fs globals back it on wasm)
//! - [`LocalStorageStore`] and [`IndexedDbStore`]: a browser's own storage,
//!   declared on every target and a store in a browser alone
//! - `FlashStore`: a microcontroller's own flash, in `beet_esp`
//! - [`S3Store`]: AWS S3 storage, and any S3-compatible service ie R2
//!   (requires `aws`)
//! - [`DynamoStore`]: tables in AWS DynamoDB (requires `aws`)
//! - [`SqliteStore`]: tables in a SQLite database file, with an SQL escape
//!   hatch (requires `sqlite`)
//! - [`SqliteBlobStore`]: blobs in a SQLite database file (requires `sqlite`)
//! - [`JsonTableStore`]: tables as json files in any blob store, for trying
//!   things in a small binary and for a browser tab (requires `json`)
//! - [`RowFileTableStore`]: tables as a json file for each row in any blob
//!   store, which git merges (requires `json`)
//! - [`InMemoryTableStore`]: tables in process memory, for a test or a
//!   runtime whose rows need not outlive it (requires `json`)
//! - [`DurableObjectStore`]: tables whose every partition is a Cloudflare
//!   Durable Object, natively a [`PartitionHost`] of SQLite files (requires
//!   `json`)
//! - [`HttpStore`]: a store served over http (a `{ServeBlobs}` mount), the
//!   client half of beet's store protocol
//!   (requires `json`; reads need a transport, wasm's fetch or `ureq`/`reqwest`)
//! - [`StoreReplica`]: a device's editable replica of a store it reads but
//!   does not own, its edits kept local until pushed or reset
//! - [`PackageProjection`]: a compiled package read as text, by path,
//!   read-only (requires `json` and `postcard`)
//!
//! ## The package store
//!
//! One store in a runtime is special: the [`PackageStore`], the canonical store
//! an entry loads through, holding the entry document, its templates, routes and
//! assets. A world carries exactly one (the marker errors on a second), and a
//! consumer reaches it either by ancestry (`AncestorQuery<&BlobStore>`, which
//! honors any intervening scope) or directly through [`PackageStore::get`]. Every
//! other store is a plain one: declared for a purpose and named by a
//! [`StoreRef`], or scoped out of an ancestor by a [`FolderPath`].
//!
//! The rows a package writes as it runs live apart from it, in the table
//! store its declaration designates `PackageTableStore`, and its users'
//! records in the one it designates `UserTableStore`, each resolved relative
//! to the entity asking (`DesignatedTablesQuery`), only ever within the
//! runtime's own package. A session (`SessionTableStore`), the user's home
//! (`HomeTableStore`) and their public repo (`PublicTableStore`) are found
//! by ancestry, and `Records` reads a record through all of them, a
//! collection of the user's home or public repo as the authorization their
//! home holds for the package allows (`Authorizations`), syncing the user's
//! space with the tables its package designates `SyncTableStore`
//! (`LayerSync`).
//!
//! A package's documents are one tree of paths over any of these, a
//! `DocStore` (`document`).
//!
//! Use [`StorePlugin`] to register store types for world serialization.
//! Concrete store types (like [`FsStore`], [`S3Store`]) are Components whose
//! insert hooks derive the type-erased currency of what they hold: a
//! [`BlobStore`] for bytes or a `TableStore` for rows, never one from the
//! other, so a consumer resolves the kind it reads without naming a backend
//! and never reaches the wrong store. Every store is selected by a `StoreUri`
//! and built through `store_provider`, the one place a uri becomes a backend,
//! as the kind that is asked for.
//!
//! # Example
//!
//! ```
//! # use beet_net::prelude::*;
//! # use beet_core::prelude::*;
//! # async fn run() -> Result<()> {
//! let store = BlobStore::temp();
//! store.insert(&fwd_path!("hello.txt"), "world").await?;
//! let data = store.get(&fwd_path!("hello.txt")).await?;
//! # Ok(())
//! # }
//! ```
// blobs: the `BlobStore` handle, its provider trait, the in-memory store and
// every blob backend.
mod blob;
pub use blob::*;
// what a blob store and a table store share.
mod store_backend;
pub use store_backend::*;
// the package a runtime runs from, the singleton it enforces, and the files
// every `DocPath` under a package resolves in.
mod held_files;
mod own_package_query;
mod package_files;
mod package_store;
mod source_directory;
pub use held_files::*;
pub use own_package_query::*;
pub use package_files::*;
pub use package_store::*;
pub use source_directory::*;

// a compiled package read as text, by path, for an agent and a review: its
// records json, its scene bodies postcard.
#[cfg(all(feature = "json", feature = "postcard"))]
mod package_projection;
#[cfg(all(feature = "json", feature = "postcard"))]
pub use package_projection::*;

// the tables a package keeps its runtime rows and its users' records in,
// each designated on its declaration and resolved relative to the entity that
// asks.
#[cfg(feature = "json")]
mod package_table_store;
#[cfg(feature = "json")]
pub use package_table_store::*;
#[cfg(feature = "json")]
mod table_designation;
#[cfg(feature = "json")]
pub use table_designation::*;
#[cfg(feature = "json")]
mod user_table_store;
#[cfg(feature = "json")]
pub use user_table_store::*;
#[cfg(feature = "json")]
mod tables_written;
#[cfg(feature = "json")]
pub use tables_written::*;
#[cfg(feature = "json")]
mod sync_table_store;
#[cfg(feature = "json")]
pub use sync_table_store::*;
#[cfg(feature = "json")]
mod device_spaces;
#[cfg(feature = "json")]
pub use device_spaces::*;
#[cfg(feature = "json")]
mod page_caller;
#[cfg(feature = "json")]
pub use page_caller::*;
#[cfg(feature = "json")]
mod layer_table_store;
#[cfg(feature = "json")]
pub use layer_table_store::*;
#[cfg(feature = "json")]
mod authorizations;
#[cfg(feature = "json")]
pub use authorizations::*;
#[cfg(feature = "json")]
mod space_move;
#[cfg(feature = "json")]
pub use space_move::*;
#[cfg(feature = "json")]
mod records;
#[cfg(feature = "json")]
pub use records::*;
#[cfg(feature = "json")]
mod record_read;
#[cfg(feature = "json")]
mod record_writer;
#[cfg(feature = "json")]
pub use record_read::*;
#[cfg(feature = "json")]
pub use record_writer::*;
#[cfg(feature = "json")]
mod entries_left;
#[cfg(feature = "json")]
pub use entries_left::*;
// an account's own records as its package's runtime keeps them
#[cfg(feature = "json")]
mod runtime;
#[cfg(feature = "json")]
pub use runtime::*;
#[cfg(feature = "json")]
mod records_client;
#[cfg(feature = "json")]
pub use records_client::*;
mod records_channel;
pub use records_channel::*;
#[cfg(feature = "json")]
mod paint_replica;
#[cfg(feature = "json")]
pub use paint_replica::*;
#[cfg(feature = "json")]
mod begun_record;
#[cfg(feature = "json")]
mod layer_races;
#[cfg(feature = "json")]
mod layer_sync;
#[cfg(feature = "json")]
pub use layer_sync::*;
#[cfg(feature = "json")]
mod published_lexicons;
#[cfg(feature = "json")]
pub use published_lexicons::*;

// the analytics types + emission need only serde (which `std` pulls); the store
// persistence inside needs `json` (the TableStore surface) and gates itself.
#[cfg(feature = "std")]
mod analytics;
#[cfg(feature = "json")]
mod removed_records;
#[cfg(feature = "json")]
mod row_takedowns;
#[cfg(feature = "json")]
mod seed_file;
#[cfg(feature = "json")]
mod seed_store;
#[cfg(feature = "json")]
mod space_members;
// a file computed from declared sources, regenerated when stale: the store
// side of `Provenance`, its producer an action.
#[cfg(feature = "std")]
mod derivation;
// a store named by reference rather than found by ancestry.
mod store_ref;
// the git checkout a source directory is in, natively: the commit a compile
// records.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub mod git_ext;
// the uri -> concrete component seam every store construction goes through.
#[cfg(feature = "std")]
mod store_provider;
// tables, beet's one dialect for table-shaped data: rows as canonical json, keyed and
// hashed through DAG-CBOR, so `json` (which brings `dag_cbor`).
#[cfg(feature = "json")]
mod table;
#[cfg(feature = "std")]
pub use analytics::*;
#[cfg(feature = "std")]
pub use derivation::*;
#[cfg(feature = "json")]
pub use seed_file::*;
#[cfg(feature = "json")]
pub(crate) use seed_store::*;
#[cfg(feature = "json")]
pub use space_members::*;
#[cfg(feature = "std")]
pub use store_provider::*;
pub use store_ref::*;
#[cfg(feature = "json")]
pub use table::*;
// a package's documents, one tree of paths whatever backs each folder: rows
// as above, what is too large for one a postcard blob.
#[cfg(all(feature = "json", feature = "postcard"))]
mod document;
#[cfg(all(feature = "json", feature = "postcard"))]
pub use document::*;
// the Worker runtime's ambient env and request conversions, shared by the R2
// blob store and the Durable Object table store, and its secret bindings
#[cfg(all(target_arch = "wasm32", feature = "std", feature = "json"))]
mod browser_secret_store;
#[cfg(all(target_arch = "wasm32", feature = "std", feature = "json"))]
pub use browser_secret_store::*;
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
mod worker_env;
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
mod worker_secret_store;
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
pub use worker_env::*;
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
pub use worker_secret_store::*;

use beet_core::prelude::*;

/// Plugin that registers store types for world serialization, and the
/// observers resolving a scoped store or blob from its nearest ancestor store.
/// no_std-capable: the std backends and the event bus register only with `std`.
#[derive(Default)]
pub struct StorePlugin;

impl Plugin for StorePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<CorePlugin>()
			.register_type::<InMemoryBlobStore>()
			// store-path components: resolve a scoped store / blob from the nearest
			// ancestor store, kept correct as stores churn above them.
			.register_type::<FolderPath>()
			.register_type::<BlobPath>()
			// the package store marker: one canonical store per world, the one an
			// entry loads through, enforced by its own insert hook.
			.register_type::<PackageStore>()
			.add_observer(on_insert_folder_path)
			.add_observer(on_insert_blob_path)
			.add_observer(on_insert_child_of)
			.add_observer(on_insert_scope_of)
			.add_observer(on_insert_store)
			.add_observer(on_remove_store)
			// the two propagation observers marking matching BlobStore / Blob
			// components Changed.
			.add_observer(propagate_blob_store_changes)
			.add_observer(propagate_blob_changes);

		// the wakes of the partitions this process hosts, run while it serves
		#[cfg(all(feature = "action", feature = "json"))]
		app.add_observer(PartitionClock::start_as_listening)
			.add_observer(PartitionClock::start_as_landed);

		// the collections of the package's own partition that changed, where
		// this process hosts it
		#[cfg(feature = "json")]
		app.add_observer(PartitionChanges::tell);

		// the consumer -> declared-store relationship, so markup binds a
		// consumer to a declaration (`{StoreRef($entity:index)}`), the fs store,
		// and the reactive substrate's global event bus and its drain.
		#[cfg(feature = "std")]
		app.register_type::<FsStore>()
			.register_type::<StoreRef>()
			// a derived file declared beside the action producing it
			.register_type::<Derivation>()
			.register_type::<StoreRefs>()
			.init_resource::<BlobEventBus>()
			.add_systems(PreUpdate, drain_blob_events)
			.add_systems(Last, wake_for_blob_events)
			.add_observer(add_memory_store_watcher)
			.add_observer(remove_memory_store_watcher);

		// fs watcher lifecycle, one notify debouncer per minimal root of the live
		// `WatchDir` set. Native-only: deno directory watching is unimplemented, so a
		// wasm `FsStore` serves reads through `fs_ext` with no live reload (the
		// `WatchDir` component is inert there). A future wasm watcher wires the same
		// `add_watch_dir`/`remove_watch_dir` seam.
		#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
		app.init_resource::<FsBlobWatchers>()
			.add_observer(add_watch_dir)
			.add_observer(remove_watch_dir);

		#[cfg(all(
			feature = "json",
			feature = "fs",
			not(target_arch = "wasm32")
		))]
		app.add_observer(TableWatchOf::tables_landed);

		// the seeds a package holds, read out of the store onto their own
		// entities
		#[cfg(feature = "json")]
		app.init_resource::<SchemaRegistry>()
			.register_type::<SeedFile>()
			.add_systems(PreUpdate, read_seed_files);

		// the browser's stores, on every target so a declaration loads and is
		// checked anywhere, its store in a browser alone
		#[cfg(feature = "std")]
		app.register_type::<LocalStorageStore>()
			.register_type::<IndexedDbStore>();

		// wasm localStorage watcher lifecycle (NonSend, owns the JS closure)
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		app.init_non_send::<LocalStorageBlobWatcher>()
			.add_observer(add_local_storage_store_watcher)
			.add_observer(remove_local_storage_store_watcher);

		// the Worker binding an R2 bucket's declaration names, on every target
		// so the declaration loads anywhere, its store in a Worker alone
		app.register_type::<R2Binding>();

		// the Cloudflare R2 binding store, registered so a deployed Worker can
		// resolve `<.. R2WorkersStore>` from markup and serialize it, and a
		// native check read its declaration.
		#[cfg(any(
			all(target_arch = "wasm32", feature = "cloudflare"),
			all(not(target_arch = "wasm32"), feature = "std")
		))]
		app.register_type::<R2WorkersStore>();

		#[cfg(feature = "aws")]
		app.register_type::<S3Store>()
			.register_type::<DynamoStore>();

		// the database-file store, so a scene declares a local index.
		#[cfg(feature = "sqlite")]
		app.register_type::<SqliteStore>()
			.register_type::<SqliteBlobStore>();

		// tables in process memory, so a scratch runtime or a test's entry
		// declares `<InMemoryTableStore/>`
		#[cfg(feature = "json")]
		app.register_type::<InMemoryTableStore>();

		// partitions as Durable Objects (natively a partition host), so a
		// scene declares `<DurableObjectStore binding="TABLES"/>`
		#[cfg(feature = "json")]
		app.register_type::<DurableObjectStore>()
			.register_type::<RollupTo>()
			.register_type::<TableMount>()
			// the package's own tables, its users' and the ones they sync
			// with, each designated on its declaration, and a session's and
			// the user's home's, found by ancestry
			.register_type::<PackageTableStore>()
			.register_type::<UserTableStore>()
			.register_type::<SyncTableStore>()
			.register_type::<RuntimeTableStore>()
			.register_type::<HostTerms>()
			.register_type::<RecordsRoute>()
			.register_type::<SessionTableStore>()
			.register_type::<HomeTableStore>()
			.register_type::<PublicTableStore>()
			// tables over the nearest blob store, following it as it churns
			.register_type::<JsonTableStore>()
			.register_type::<RowFileTableStore>()
			.add_plugins((
				BlobTablesPlugin::<JsonTableStore>::default(),
				BlobTablesPlugin::<RowFileTableStore>::default(),
			));

		// a folder of the package's documents and the store backing it
		#[cfg(all(feature = "std", feature = "json", feature = "postcard"))]
		app.register_type::<DocFolder>()
			.register_type::<DocMeta>()
			.register_type_data::<DocMeta, ReflectDocIndexes>()
			.add_observer(on_insert_doc_folder);
		#[cfg(all(
			feature = "std",
			feature = "sqlite",
			feature = "json",
			feature = "postcard"
		))]
		app.install_types::<BackupVerbs>();

		// a user's tables tell the origin's other runtimes what lands, and
		// the next page what to paint
		#[cfg(all(target_arch = "wasm32", feature = "std", feature = "json"))]
		app.init_resource::<PaintClaims>()
			.add_observer(paint_user_tables::<TableStore>)
			.add_observer(paint_user_tables::<UserTableStore>)
			.add_observer(paint_user_tables::<HomeTableStore>);

		// a visitor's package layer, one store over the records route of the
		// origin the launch opened its package from; a launch from no origin
		// has none, a visitor's package layer refused by name
		#[cfg(feature = "json")]
		match OriginRecords::origin() {
			Ok(origin) => {
				app.insert_resource(origin);
			}
			// a launch from no http origin is the ordinary local case, so this
			// is trace, not debug: it should not color a consumer's test output
			Err(err) => trace!("no origin records: {err}"),
		}
		#[cfg(all(feature = "json", feature = "atproto"))]
		app.add_observer(OriginRecords::account_gone);

		// the http-served store, so a scene declares a remote package store it reads.
		#[cfg(all(feature = "std", feature = "json"))]
		app.register_type::<HttpStore>();
	}
}
