//! The rows of a hosted account's partition: its host's bookkeeping, no
//! collection of any package, so each table's name is a plain one.
use crate::prelude::*;
use beet_core::prelude::*;

/// An account's standing at its host, `com.atproto.sync`'s statuses.
#[derive(
	Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Reflect,
)]
#[serde(rename_all = "camelCase")]
pub enum AccountStatus {
	/// Read and written.
	#[default]
	Active,
	/// Arriving from another host or leaving for one: its owner alone reads
	/// and writes it.
	Deactivated,
	/// Taken down by the host, by its owner's leave or not.
	Takendown,
	/// Held by the host for a while.
	Suspended,
	/// Gone, its data with it.
	Deleted,
}

impl AccountStatus {
	/// Whether the network reads it.
	pub fn is_active(&self) -> bool { *self == Self::Active }

	/// Whether its owner writes it.
	pub fn takes_writes(&self) -> bool {
		matches!(self, Self::Active | Self::Deactivated)
	}

	/// Why it is not active, as the protocol spells it.
	pub fn reason(&self) -> Option<&'static str> {
		match self {
			Self::Active => None,
			Self::Deactivated => Some("deactivated"),
			Self::Takendown => Some("takendown"),
			Self::Suspended => Some("suspended"),
			Self::Deleted => Some("deleted"),
		}
	}
}

/// The account, the one row every write of its partition replaces, so two
/// writes read apart never land together whatever repo each is to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct HostedAccount {
	/// The account.
	pub did: Did,
	/// Its standing here.
	pub status: AccountStatus,
	/// How many writes it has taken.
	pub writes: u64,
}

impl HostedAccount {
	/// The key of the one row.
	pub const KEY: &'static str = "self";
}

impl TableStoreRow for HostedAccount {
	fn table_name() -> SmolStr { "pds_account".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// A repo of the account, or one another member keeps in a space the account
/// hosts, at its latest revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct HostedRepo {
	/// The repo's [`path`](Self::path_of).
	pub repo: SmolStr,
	/// Its latest revision.
	pub rev: Tid,
	/// What it commits to.
	pub head: RepoHead,
}

/// What a repo commits to at a revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepoHead {
	/// The public repo's signed commit and the root of its tree.
	Tree {
		/// The commit's cid.
		commit: Cid,
		/// The tree's root.
		data: Cid,
	},
	/// A space repo's [`LtHash`] state.
	Hash {
		/// Its bytes.
		state: Value,
	},
}

impl HostedRepo {
	/// The path of the public repo.
	pub const PUBLIC: &'static str = "public";

	/// The path every row of the repo at `scope` is keyed beneath.
	pub fn path_of(scope: &RepoScope) -> SmolStr {
		match scope {
			RepoScope::Public => Self::PUBLIC.into(),
			RepoScope::Space { space, author } => {
				format!("{}/{author}", HostedSpace::path_of(space)).into()
			}
		}
	}

	/// A space repo's revision and hash.
	pub fn hash(&self) -> Result<(Tid, LtHash)> {
		match &self.head {
			RepoHead::Hash { state } => {
				(self.rev, LtHash::from_bytes(state.as_bytes()?)?).xok()
			}
			RepoHead::Tree { .. } => {
				bevybail!("the public repo commits to a tree, not a set hash")
			}
		}
	}
}

impl TableStoreRow for HostedRepo {
	fn table_name() -> SmolStr { "pds_repo".into() }
	fn key(&self) -> TableKey { self.repo.clone().into() }
}

/// One record of a repo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedRecord {
	/// `<repo>/<collection>/<rkey>`.
	pub path: SmolStr,
	/// Its body.
	pub value: AtprotoValue,
}

impl TableStoreRow for HostedRecord {
	fn table_name() -> SmolStr { "pds_record".into() }
	fn key(&self) -> TableKey { self.path.clone().into() }
}

/// One block of the public repo that is no record: its commit, or a node of
/// its tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedBlock {
	/// The block's cid.
	pub cid: Cid,
	/// Its bytes.
	pub bytes: Value,
}

impl TableStoreRow for HostedBlock {
	fn table_name() -> SmolStr { "pds_block".into() }
	fn key(&self) -> TableKey { self.cid.as_str().into() }
}

/// One revision's change to one record of a space repo, its log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedOp {
	/// `<repo>/<rev>/<index>`.
	pub path: SmolStr,
	/// The change, its value never kept.
	pub op: RepoOp,
}

impl TableStoreRow for HostedOp {
	fn table_name() -> SmolStr { "pds_op".into() }
	fn key(&self) -> TableKey { self.path.clone().into() }
}

/// A file the account uploaded, its bytes in the host's [`BlobStore`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct HostedBlob {
	/// The file's cid.
	pub cid: Cid,
	/// What it was uploaded as.
	pub mime_type: MediaType,
	/// Its length in bytes.
	pub size: u64,
	/// Where its bytes are, a name no other upload of it shares, so removing
	/// one never removes a newer one's bytes.
	pub path: SmolStr,
	/// When it was last uploaded.
	pub uploaded: Timestamp,
}

impl TableStoreRow for HostedBlob {
	fn table_name() -> SmolStr { "pds_blob".into() }
	fn key(&self) -> TableKey { self.cid.as_str().into() }
}

/// A record referencing a file, what a file is served and kept by: a file of
/// a space is never the public repo's to serve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedBlobUse {
	/// `<repo>/<cid>/<collection>/<rkey>`.
	pub path: SmolStr,
	/// The file.
	pub cid: Cid,
}

impl TableStoreRow for HostedBlobUse {
	fn table_name() -> SmolStr { "pds_blob_use".into() }
	fn key(&self) -> TableKey { self.path.clone().into() }
}

/// A space the account created.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedSpace {
	/// The space.
	pub space: SpaceRef,
	/// Who reads and writes it.
	pub policy: SpacePolicy,
}

impl HostedSpace {
	/// The path every row of `space` is keyed beneath.
	pub fn path_of(space: &SpaceRef) -> SmolStr {
		format!("{}/{}/{}", space.authority, space.r#type, space.key).into()
	}
}

impl TableStoreRow for HostedSpace {
	fn table_name() -> SmolStr { "pds_space".into() }
	fn key(&self) -> TableKey { Self::path_of(&self.space).into() }
}

/// A member of a space the account created.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedMember {
	/// The space.
	pub space: SpaceRef,
	/// The member.
	pub member: SpaceMember,
}

impl TableStoreRow for HostedMember {
	fn table_name() -> SmolStr { "pds_member".into() }
	fn key(&self) -> TableKey {
		format!("{}/{}", HostedSpace::path_of(&self.space), self.member.did)
			.into()
	}
}

/// An event owed to the network, kept from the write that caused it until
/// its host has numbered it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct OwedEvent {
	/// When it happened, the order events are owed in.
	pub id: Tid,
	/// The event.
	pub event: RepoEvent,
}

impl TableStoreRow for OwedEvent {
	fn table_name() -> SmolStr { "pds_owed_event".into() }
	fn key(&self) -> TableKey { self.id.to_string().into() }
}
