//! An account's own records as its package's runtime keeps them
//! ([`RecordsKept::Runtime`](beet_core::prelude::RecordsKept)): the partition
//! each has, and how its devices keep a copy.
//!
//! ```mermaid
//! flowchart TD
//! 	page[A page changes a record] --> device[(The device's copy)]
//! 	device -->|RuntimeSync, what changed since the base, numbered| runtime[RuntimeRecords]
//! 	action[A package's action] --> feed
//! 	runtime --> feed[RecordFeed, each change's place in order]
//! 	feed --> partition[(The account's partition for the package)]
//! 	feed -->|everything after what it last saw| device
//! ```
//!
//! - [`RuntimeTableStore`]: the tables holding a partition for each account
//! - [`RecordFeed`]: which records changed, in order, whoever changed them
//! - [`RuntimeRecords`]: the runtime's half, a device's changes made once
//! - [`RuntimeSync`]: the device's half, over the copy it reads and writes
//! - [`RuntimeNudge`]: how a write asks to be sent
//! - [`SpaceRuntimeTables`]: the partition read and written with no copy, by
//!   somebody connected to the runtime itself
mod record_feed;
mod runtime_nudge;
mod runtime_records;
mod runtime_sync;
mod runtime_table_store;
mod space_runtime_tables;
pub use record_feed::*;
pub use runtime_nudge::*;
pub use runtime_records::*;
pub use runtime_sync::*;
pub use runtime_table_store::*;
pub(crate) use space_runtime_tables::*;
