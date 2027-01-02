//! An account's PDS as a provider: the [`Pds`] family and the converge that
//! makes a scope's records match what a document declares.
//!
//! The erased-provider pattern: a [`PdsProvider`] trait, the [`Pds`] handle
//! every consumer clones, the `<AtprotoAccount/>` declaration whose attach
//! lands one on its entity, and [`PdsQuery`] to resolve it. A handle is scoped
//! to one repo of its account ([`RepoScope`]), the public one or an author's
//! within a space, a package's being [`Pds::package_space`], and every caller
//! (the converge, the compiler) works on a scope without knowing which. A
//! space has a lifecycle the public repo lacks ([`Pds::create_space`], which
//! the authority's own space needs before its first write, its
//! [`SpacePolicy`], [`Pds::packages`] the account's package list) and every
//! repo takes a batch ([`RecordWrite`]). A space repo commits to a set hash
//! ([`SpaceCommit`]) and logs its ops, and a repo of another member is read
//! through a space credential, every commit and record MAC verified: the
//! `sync` module's, whose [`SpaceSyncer`] keeps a verified copy of a space.
//! Three providers, one conformance suite ([`pds_test`]) run over each:
//!
//! - [`EmulatorPds`], a repo laid out in any [`BlobStore`] that performs a
//!   PDS's duties on write, for tests and for a PDS that never leaves the
//!   machine, its records stored in canonical DAG-CBOR by default. Compiled
//!   under `dag_cbor` alone: the data model needs no network. Several
//!   processes use one directory through its [`PdsLock`].
//! - `XrpcPds`, a real PDS over xrpc, the public repo through
//!   `com.atproto.repo.*` and the account's own repo in a space through
//!   `com.atproto.space.*`, writing through atproto OAuth (`AtprotoOAuth`,
//!   the `oauth` module here), and another member's repo read through a
//!   space credential (`SpaceAccess`), with did and handle resolution,
//!   behind the `atproto` feature, which adds `json` for the wire.
//! - [`DryRunPds`], laid over either, keeping every write in memory: a dry
//!   run is the real run against one ([`Pds::dry`]), so its later steps read
//!   what its earlier ones would have written.
//!
//! A package's files are a tree of folder records, read, edited and retired
//! through a [`FolderStore`].
//!
//! A record body crosses as an `AtprotoValue`, sealed in the data model, which
//! is how a float reaches a repo that has none, and a record type is its body
//! alone: the rkey it lives at travels beside it, in the uri a read answers
//! and the `Rkeyed` a write takes. Every encoding goes through
//! `MediaType::serialize`, so `MediaType::DagCbor` writes exactly the block a
//! PDS stores and `AtprotoValue::cid` hashes. The `app.bsky.*` lexicons beet
//! reads and writes (`FeedPost`, `RichText`, the AppView's views) are the
//! `bsky` module's, plain data like the rest; reading them from a Bluesky
//! AppView (`AppView`) is behind `atproto`.
//!
//! A runtime that is one person's, a browser's or a terminal serving nobody
//! else, signs its user in (`UserSignIn`), the [`UserAccount`] on the global
//! entity saying who they are and its [`Pds`] beside it reaching everything
//! that declares no account of its own.
//!
//! Another account's repos are read through a [`PdsDirectory`], offline over
//! the accounts it is given or over the network behind `atproto`. Behind
//! `atproto` too, the names that resolve through DNS (`DohResolver`, the
//! `did=` TXT record): a handle (`HandleResolver`) and a lexicon
//! (`LexiconResolver`, through its authority's `_lexicon` record to the
//! account publishing it).
//!
//! The protocol's primitives (`Did`, `Rkey`, `Tid`, `Cid`, `StrongRef`,
//! `BlobRef`) and their words are `beet_core::atproto`'s.
//!
//! # Words
//!
//! - **Natural key.** The field that identifies a record without any stored
//!   id: a publication's `url`, a standard site document's `path`, an
//!   announcement's `embed.external.uri`, a repost's `subject.uri`. It keys
//!   the index remembering which rkey each record was written at, and it is
//!   what a listing matches a record by when that index has to be rebuilt.
//! - **Converge.** For each declared record: read it at the rkey the index
//!   remembers, compare, then write or report, so the repo comes to match the
//!   declaration ([`Pds::converge`]). A collection is listed only to find
//!   orphans or rebuild a lost index. The atproto twin of a tofu apply, and
//!   why running a publish twice writes nothing the second time.
//!
//! # Live tests
//!
//! A test that writes to a real PDS writes to the test org,
//! `beetmania.beet.org`, the account the `beetmania` example publishes from
//! (its README's "Test accounts" lists it beside the test user). A live test
//! either deletes what it writes, under its own collection or publication
//! url, so the org's own publication is never touched, or converges, a second
//! run writing nothing: `beet-cli`'s package path keeps the example's package
//! in the org's `beetmania` space and its release published as the org's
//! home, beside a `widgets` package whose release it rewrites and puts back.
//! Its
//! atproto OAuth session is the example's own, `BEETMANIA_BEET_ORG_OAUTH`,
//! kept in this machine's per-user store (`UserSecretStore`, outside every
//! checkout) by signing in once from the example, whose entry declares the
//! account with `session_store="User"`:
//!
//! ```sh
//! just beetmania atproto/login beetmania.beet.org
//! ```
//!
//! A refresh token is single use, so there is one copy per machine: every
//! run that refreshes it, the example's or a live test's, in any worktree,
//! redeems it under the store's lock and writes the rotated session back
//! there.
//!
//! A live write test reads it through `XrpcPds::test_org`, which answers
//! `None` with a note naming the secret when it is absent, so a machine
//! never signed in passes without it.
mod atproto_account;
mod atproto_plugin;
mod backup_spaces;
mod blob_cache;
// a board keeps its blobs in memory, where none need go
#[cfg(feature = "std")]
mod blob_reads;
mod bsky;
mod converge;
mod dry_run_pds;
mod emulator_pds;
mod folder_store;
// its gate's channels are `std`'s alone
#[cfg(feature = "std")]
mod gated_pds;
mod linked_repo;
mod package_readers;
mod pds;
mod pds_blob;
mod pds_directory;
mod pds_lock;
mod pds_query;
mod pds_refusal;
mod pds_store;
#[cfg(feature = "json")]
mod pds_table_store;
#[cfg(any(test, feature = "testing"))]
pub mod pds_test;
mod repo_duties;
mod scene_record_store;
mod space;
mod sync;
mod takedown;
mod user_account;
mod user_group;
mod user_moderation;
mod user_roster;
pub use atproto_account::*;
pub use atproto_plugin::*;
pub use backup_spaces::*;
pub use blob_cache::*;
pub use bsky::*;
pub use converge::*;
pub use dry_run_pds::*;
pub use emulator_pds::*;
pub use folder_store::*;
#[cfg(feature = "std")]
pub use gated_pds::*;
pub use linked_repo::*;
pub use package_readers::*;
pub use pds::*;
pub use pds_blob::*;
pub use pds_directory::*;
pub use pds_lock::*;
pub use pds_query::*;
pub use pds_refusal::*;
pub use pds_store::*;
#[cfg(feature = "json")]
pub use pds_table_store::*;
pub(crate) use repo_duties::*;
pub use scene_record_store::*;
pub use space::*;
pub use sync::*;
pub use user_account::*;
pub use user_group::*;
pub use user_moderation::*;
pub use user_roster::*;
#[cfg(feature = "atproto")]
mod account_key;
#[cfg(feature = "atproto")]
mod did_services;
#[cfg(all(
	test,
	feature = "atproto",
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod group_host_test;
#[cfg(feature = "atproto")]
mod group_moderation;
#[cfg(feature = "atproto")]
mod group_move;
#[cfg(feature = "atproto")]
mod groups;
#[cfg(feature = "pds_host")]
pub(crate) mod hosted;
#[cfg(feature = "atproto")]
mod identity;
#[cfg(feature = "atproto")]
mod kept_identity;
#[cfg(feature = "atproto")]
mod lexicon_resolver;
#[cfg(all(
	test,
	feature = "atproto",
	any(feature = "ureq", feature = "reqwest"),
	not(target_arch = "wasm32")
))]
mod live_test;
#[cfg(feature = "atproto")]
mod manage_roster;
#[cfg(feature = "atproto")]
mod oauth;
#[cfg(feature = "atproto")]
mod outbound;
#[cfg(feature = "atproto")]
mod pds_session;
#[cfg(feature = "atproto")]
mod service_auth;
#[cfg(feature = "atproto")]
mod user_groups;
#[cfg(feature = "atproto")]
mod xrpc_pds;
#[cfg(feature = "atproto")]
pub use account_key::*;
#[cfg(feature = "atproto")]
pub use did_services::*;
#[cfg(feature = "atproto")]
pub use group_moderation::*;
#[cfg(feature = "atproto")]
pub use group_move::*;
#[cfg(feature = "atproto")]
pub use groups::*;
#[cfg(feature = "pds_host")]
pub use hosted::*;
#[cfg(feature = "atproto")]
pub use identity::*;
#[cfg(feature = "atproto")]
pub(crate) use kept_identity::*;
#[cfg(feature = "atproto")]
pub use lexicon_resolver::*;
#[cfg(feature = "atproto")]
pub use oauth::*;
#[cfg(feature = "atproto")]
pub(crate) use outbound::*;
#[cfg(feature = "atproto")]
pub use pds_session::*;
#[cfg(feature = "atproto")]
pub use service_auth::*;
#[cfg(feature = "atproto")]
pub use user_groups::*;
#[cfg(feature = "atproto")]
pub use xrpc_pds::*;
