//! The AT Protocol's data model: the primitives a record is named, keyed and
//! referenced by, the trait every record type implements, and the provenance a
//! beet record and a derived file carry.
//!
//! Plain data with no network, so a compiler, a test and a runtime with no
//! connection all speak it. The PDS these records live on is `beet_net`'s
//! `Pds`, whose module docs carry the converge's words.
//!
//! - [`Did`], an account, and [`AtprotoIdentity`], the one an actor's document
//!   names as theirs; [`Nsid`], a lexicon or a collection, a type where
//!   it is a record of its own (`org.beet.ui.theme`); [`DefId`], one def of
//!   a lexicon, a type where it is part of a record (`org.beet.ui#theme`),
//!   the only identity anything stored carries; [`DefIds`], every stored
//!   type's def id and back, refusing two types on one
//! - [`Rkey`] and [`Tid`], a record's key; [`RepoScope`], which of an
//!   account's repos (its public one or a member's in a [`SpaceRef`]);
//!   [`AtUri`], a record's address, and [`Uri::at_uri`], the view of a
//!   lexicon `uri` field (a [`Uri`], held verbatim) that names one;
//!   [`SceneAddress`], a pointer below a record, its component a [`DefId`]
//! - [`Cid`], content addressing for bytes and records; [`StrongRef`] and
//!   [`BlobRef`], the two references a record holds
//! - [`LexiconDef`], the def id a type is keyed by in a record, and [`ReflectLexiconDef`], a
//!   registry's lookup both ways
//! - the `lexicon` module, beet's lexicons generated from its types:
//!   [`LexiconDoc`] and [`LexiconSet`]
//! - [`AtprotoRecord`], one shape for every record type beet reads or writes,
//!   the body alone, and [`Rkeyed`], a body paired with the rkey it lives at
//! - [`EntityBodyRecord`], an entity body in the data model keyed by def id,
//!   and [`EntityCollection`], every beet record, which is one
//! - [`AtprotoValue`], a value sealed in the data model, which is how a float
//!   reaches a data model that has none; in canonical DAG-CBOR through
//!   [`MediaType::DagCbor`] under the `dag_cbor` feature, which is also what
//!   its [`cid`](AtprotoValue::cid) hashes
//! - [`OpenUnion`], an object naming its own lexicon in `$type`, and
//!   [`SelfLabels`], the protocol's own content warnings
//! - the `group` module, an atmosphere group's records: [`MembershipRecord`],
//!   [`RoleRecord`] and [`GroupPolicy`], and [`MemberAccess`], what they make
//!   one account in one space
//! - the `label` module, a [`LabelRecord`] of a [`LabelSubject`] and what the
//!   [`Takedowns`] among them hide, and the `moderation` module, a group's
//!   [`RuleRecord`]s and its queue of reports
//! - [`Provenance`], what a beet record or a derived file was computed from
//!
//! # Words
//!
//! The protocol's own, used throughout beet. Beet's vocabulary (account, PDS,
//! space, package, publication, derived file) is its glossary's.
//!
//! - **Rkey.** The record key a record is addressed by, the last segment of
//!   `at://<did>/<collection>/<rkey>`: 1 to 512 characters of
//!   `A-Za-z0-9._:~-`. A collection's lexicon says which kind it uses, `tid`
//!   for a record whose order matters, `nsid` for a lexicon schema,
//!   `literal:self` for a one-per-repo record like a profile. Beet mints every
//!   rkey client side on first write, so a record never exists without one and
//!   nothing waits on the PDS to mint.
//! - **TID.** The timestamp identifier most collections key by: a 64 bit
//!   integer, one zero bit then 53 bits of microseconds since the Unix epoch
//!   and 10 bits of clock id, written as 13 base32-sortable characters
//!   (`3mw72aaeuj22n`). Sortable by creation time and collision free without
//!   coordination, since a process picks its clock id once at random and its
//!   minter never repeats a value, using the last mint plus one when the clock
//!   has not moved.
//! - **Strong ref.** A `{uri, cid}` pair pinning one exact version of a
//!   record, where the uri alone names whatever sits at that address now. A
//!   cid is the content hash of the record as the protocol encodes it, so a
//!   strong ref goes stale the moment the record is written again.
//! - **Blob.** Here a blob is content addressed rather than path keyed:
//!   `uploadBlob` answers with a `$type: "blob"` object carrying a cid, a mime
//!   type and a size, and a record embeds that object. The PDS keeps a blob
//!   only while some current record references it, so the reference is the
//!   retention and a bare cid is not one. Beet's own blob, bytes under a path,
//!   is the glossary's.
mod at_uri;
mod atproto_identity;
#[cfg(feature = "serde")]
mod atproto_record;
mod atproto_value;
mod blob_hasher;
mod blob_ref;
mod cid;
#[cfg(feature = "dag_cbor")]
mod dag_cbor;
mod def_id;
mod def_ids;
mod did;
mod entity_body_record;
#[cfg(feature = "serde")]
mod group;
#[cfg(feature = "serde")]
mod group_join;
#[cfg(feature = "serde")]
mod label;
#[cfg(feature = "serde")]
mod lexicon;
mod lexicon_def;
#[cfg(feature = "serde")]
mod moderation;
mod nsid;
mod open_union;
mod permission_set;
mod precondition;
mod provenance;
mod repo_scope;
mod rkey;
mod rkeyed;
mod self_labels;
mod strong_ref;
mod tid;
pub use at_uri::*;
pub use atproto_identity::*;
#[cfg(feature = "serde")]
pub use atproto_record::*;
pub use atproto_value::*;
pub use blob_hasher::*;
pub use blob_ref::*;
pub use cid::*;
pub use def_id::*;
pub use def_ids::*;
pub use did::*;
pub use entity_body_record::*;
#[cfg(feature = "serde")]
pub use group::*;
#[cfg(feature = "serde")]
pub use group_join::*;
#[cfg(feature = "serde")]
pub use label::*;
#[cfg(feature = "serde")]
pub use lexicon::*;
pub use lexicon_def::*;
#[cfg(feature = "serde")]
pub use moderation::*;
pub use nsid::*;
pub use open_union::*;
pub use permission_set::*;
pub use precondition::*;
pub use provenance::*;
pub use repo_scope::*;
pub use rkey::*;
pub use rkeyed::*;
pub use self_labels::*;
pub use strong_ref::*;
pub use tid::*;
