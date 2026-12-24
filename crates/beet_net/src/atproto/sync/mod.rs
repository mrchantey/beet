//! A syncer's half of spaces: reading a repo in a space that is not the
//! reader's own, and keeping a verified copy of a space (proposal 0016, the
//! spaces report `.agents/reports/spaces.md`, items 8, 9 and 14 to 21).
//!
//! An account reaches its own repo in a space through its session alone
//! (`XrpcPds`'s own scope); everything here is for another member's repo,
//! which a [`Pds`] scoped to it answers the same way, so a caller holds a
//! handle and never a credential.
//!
//! # The repo, data only (`dag_cbor`)
//!
//! - [`LtHash`]: the set hash a space repo commits to, one element per
//!   record (`{collection}/{rkey}/{cid}`), over BLAKE3's XOF and SHA-256.
//! - [`SpaceCommit`]: `ver`, `repo`, `space`, `rev`, `data`, unsigned: a
//!   host MACs it to each reader. [`RepoOp`] and [`RepoOps`]: the operation
//!   log, `prev` and `cid` per path.
//! - [`Star`], [`StarReader`]: DASL's archive framing, [`MediaType::Star`];
//!   [`RepoArchive`] (`atproto-space-repo`, what `getRepo` answers, verified
//!   against its commit) and [`SpaceMetaArchive`] (`atproto-space-meta`, a
//!   space migrating hosts).
//! - [`SpaceNotice`], [`SyncRegistration`], [`WriterState`]: what a space's
//!   host tells a syncer, where, and of whom.
//!
//! `EmulatorPds` keeps each space repo's commit and log beside its records,
//! so `Pds::latest_commit`, `Pds::list_repo_ops`, `Pds::get_repo`,
//! `Pds::list_refs` and `Pds::list_writers` answer over every provider.
//!
//! # The wire (`atproto`)
//!
//! - [`SpaceAccess`]: a reader's credential for one space, from a
//!   delegation token (`getDelegationToken`, the reader's session) and
//!   `authorizeSpaceSync` at the authority's PDS, bound to a key made for it
//!   alone ([`SpaceToken`], [`DidKey`]), presented with an RFC 9421
//!   signature ([`CredentialSignature`], a profile over
//!   [`HttpSignature`](crate::prelude::HttpSignature)).
//! - [`SpaceRepoReader`]: one author's repo through that credential, each
//!   commit and record MAC verified ([`SpaceKem`]'s per request secret,
//!   [`SpaceMac`]); refused MACs are [`InvalidSpaceMac`].
//! - [`SpaceSyncer`]: copies of every writer's repo, caught up by the log,
//!   healed by listing, else rebuilt from the archive, trusted only when the
//!   set hash digests to the MAC'd commit; registered, it follows the
//!   space's notices through `<SpaceSyncRoutes/>` ([`SpaceSyncRoutes`]).
//!
//! No primitive is written here: P-256 (`p256`), HKDF (`hkdf`), HMAC
//! (`hmac`), SHA-256 (`sha2`) and BLAKE3 (`blake3`) are composed as the
//! proposal and its appendix spell them, and every vector the reference
//! implementation, the alpha SDK and STAR's interop suite carry is a fixture
//! here (`fixtures.rs`).
mod commit;
#[cfg(test)]
mod fixtures;
mod lthash;
mod notice;
mod star;
pub use commit::*;
pub use lthash::*;
pub use notice::*;
pub use star::*;
#[cfg(feature = "atproto")]
mod credential_signature;
#[cfg(feature = "atproto")]
mod did_key;
#[cfg(feature = "atproto")]
mod space_access;
#[cfg(feature = "atproto")]
mod space_mac;
#[cfg(feature = "atproto")]
mod space_reader;
#[cfg(feature = "atproto")]
mod space_sync_routes;
#[cfg(feature = "atproto")]
mod space_syncer;
#[cfg(feature = "atproto")]
mod space_token;
#[cfg(feature = "atproto")]
mod space_watch;
#[cfg(feature = "atproto")]
pub use credential_signature::*;
#[cfg(feature = "atproto")]
pub use did_key::*;
#[cfg(feature = "atproto")]
pub use space_access::*;
#[cfg(feature = "atproto")]
pub use space_mac::*;
#[cfg(feature = "atproto")]
pub use space_reader::*;
#[cfg(feature = "atproto")]
pub use space_sync_routes::*;
#[cfg(feature = "atproto")]
pub use space_syncer::*;
#[cfg(feature = "atproto")]
pub use space_token::*;
#[cfg(feature = "atproto")]
pub use space_watch::*;
