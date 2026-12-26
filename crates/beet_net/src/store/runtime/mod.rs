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
//! - [`FeedLines`]: which feed a place is of, one brought back from a copy
//!   going on apart from what it was copied from
//! - [`RuntimeRecords`]: the runtime's half, a device's changes made once
//! - [`RuntimeSync`]: the device's half, over the copy it reads and writes
//! - [`AccountRuntime`]: which runtime has them, and their move to another, a
//!   [`RuntimePart`] at a time
//! - [`RuntimeCopy`]: the copy its devices make at the account's own PDS
//! - [`AccountHost`]: which accounts asked it to keep any, and how much is done
//!   for each
//! - [`RuntimeNudge`]: how a write asks to be sent
//! - [`BackgroundAccount`]: what an account let the runtime do while its
//!   devices are off, let in by its PDS as a client of its own
//!   ([`BackgroundClient`])
//! - [`CallbackGate`]: what a vendor posts, and whose it is
//! - [`PartitionSecretStore`]: what the runtime acts for an account by, sealed
//! - [`SpaceRuntimeTables`]: the partition read and written with no copy, by
//!   somebody connected to the runtime itself
mod account_host;
mod account_runtime;
#[cfg(feature = "background")]
mod background_account;
#[cfg(feature = "background")]
mod background_host;
#[cfg(feature = "background")]
mod callback_gate;
mod feed_lines;
#[cfg(feature = "host_secret")]
mod partition_secret_store;
mod record_feed;
#[cfg(feature = "atproto")]
mod runtime_copy;
mod runtime_nudge;
mod runtime_part;
mod runtime_records;
mod runtime_sync;
mod runtime_table_store;
mod runtime_term;
mod space_runtime_tables;
mod surface_runtime;
pub use account_host::*;
pub use account_runtime::*;
#[cfg(feature = "background")]
pub use background_account::*;
#[cfg(feature = "background")]
pub use background_host::*;
#[cfg(feature = "background")]
pub use callback_gate::*;
pub use feed_lines::*;
#[cfg(feature = "host_secret")]
pub use partition_secret_store::*;
pub use record_feed::*;
#[cfg(feature = "atproto")]
pub use runtime_copy::*;
pub use runtime_nudge::*;
pub use runtime_part::*;
pub use runtime_records::*;
pub use runtime_sync::*;
pub use runtime_table_store::*;
pub use runtime_term::*;
pub(crate) use space_runtime_tables::*;
pub use surface_runtime::*;
