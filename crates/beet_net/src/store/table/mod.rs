//! Tables: beet's one dialect for table-shaped data, see [`TableStore`]. A
//! table store holds rows and a blob store bytes, and neither implies the
//! other: each is declared.
// tables in AWS DynamoDB
#[cfg(feature = "aws")]
mod dynamo_store;
// tables in a SQLite database file, with an SQL escape hatch
#[cfg(feature = "sqlite")]
mod sqlite_store;
// the naive table, json files in any blob store
mod json_table_store;
// a file for each row in any blob store, which git merges
mod row_file_table_store;
// tables following the blob store they are kept in, shared by the two above
mod blob_tables;
// tables in process memory, for tests and scratch runtimes
mod in_memory_table_store;
// one partition's rows held whole, shared by the json files and memory
mod partition_rows;
mod row;
// the blobs a partition's rows name, and the sweep of those none does
mod row_blobs;
// the SQL every SQLite table backend runs, whatever engine runs it
mod sql_table;
// the cold-row archive: rows moved into a SQLite file in a bucket
#[cfg(feature = "sqlite")]
mod table_archive;
// a store's partitions backed up to a repo, only those that changed sent
#[cfg(feature = "sqlite")]
mod table_backup;
// where a partition's rows are cut into files, the same however they came
#[cfg(feature = "sqlite")]
mod row_runs;
// a backup opened, and restored into any store
#[cfg(feature = "sqlite")]
mod backed_up_tables;
// many partitions in one process, each a SQLite file, served over the wire
#[cfg(feature = "sqlite")]
mod partition_host;
// which collections a partition's writes changed, told by whatever holds it
mod partition_changes;
// one partition's rows over `Request`/`Response`
mod table_wire;
// what a partition action is handed, and the seam a host runs it through
mod partition_scope;
// a partition copied between any two table stores, compared row for row, or
// exported whole to one SQLite file
mod table_copy;
#[cfg(feature = "sqlite")]
mod table_export;
mod table_verify;
// partitions as Durable Objects, natively a partition host
mod durable_object_store;
// the Worker side: the object client, and the object over its own storage
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
mod durable_object_worker;
// tables failing the operations a test names
#[cfg(any(test, feature = "testing"))]
mod faulty_table_store;
mod table_index;
// something a partition's writes pass through on their way down
mod table_layer;
mod table_provider;
// every change shipped to a bucket, and a partition restored from one
#[cfg(feature = "std")]
mod rollup_folder;
mod rollup_to;
#[cfg(feature = "std")]
mod table_rollup;
mod table_store;
mod table_writes;
// a partition action run at a time
mod wake;
// the one retry policy of a read-modify-write, and the typed key-value view
// built on it, both sleeping between attempts
mod conflict_retry;
#[cfg(feature = "std")]
#[cfg(any(test, feature = "testing"))]
pub mod table_test;
#[cfg(feature = "sqlite")]
pub use backed_up_tables::*;
pub(crate) use blob_tables::*;
pub use conflict_retry::*;
pub use durable_object_store::*;
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
pub use durable_object_worker::*;
#[cfg(feature = "aws")]
pub use dynamo_store::*;
#[cfg(any(test, feature = "testing"))]
pub use faulty_table_store::*;
pub use in_memory_table_store::*;
pub use json_table_store::*;
pub use partition_changes::*;
#[cfg(feature = "std")]
#[cfg(feature = "sqlite")]
pub use partition_host::*;
pub(crate) use partition_rows::*;
pub use partition_scope::*;
#[cfg(feature = "std")]
pub use rollup_folder::RollupLost;
#[cfg(feature = "std")]
pub(crate) use rollup_folder::*;
pub use rollup_to::*;
pub use row::*;
pub use row_blobs::*;
pub use row_file_table_store::*;
#[cfg(feature = "sqlite")]
pub(crate) use row_runs::*;
pub use sql_table::*;
#[cfg(feature = "sqlite")]
pub use sqlite_store::*;
#[cfg(feature = "sqlite")]
pub use table_archive::*;
#[cfg(feature = "sqlite")]
pub use table_backup::*;
pub use table_copy::*;
#[cfg(feature = "sqlite")]
pub use table_export::*;
pub use table_index::*;
pub(crate) use table_layer::*;
pub use table_provider::*;
#[cfg(feature = "std")]
pub use table_rollup::*;
pub use table_store::*;
pub use table_verify::*;
pub use table_wire::*;
pub use table_writes::*;
pub use wake::*;
