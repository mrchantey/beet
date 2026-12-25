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

	/// The status an event or a listing spells, the inverse of
	/// [`is_active`](Self::is_active) and [`reason`](Self::reason).
	pub fn of(active: bool, reason: Option<&str>) -> Result<Self> {
		match (active, reason) {
			(true, _) => Self::Active,
			(false, Some("deactivated")) => Self::Deactivated,
			(false, Some("takendown")) => Self::Takendown,
			(false, Some("suspended")) => Self::Suspended,
			(false, Some("deleted")) => Self::Deleted,
			(false, other) => {
				bevybail!("an unknown account status `{other:?}`")
			}
		}
		.xok()
	}

	/// The error a read of it is refused with, `None` where the network
	/// reads it.
	pub fn refusal(&self) -> Option<&'static str> {
		match self {
			Self::Active => None,
			Self::Deactivated => Some("RepoDeactivated"),
			Self::Takendown => Some("RepoTakendown"),
			Self::Suspended => Some("RepoSuspended"),
			Self::Deleted => Some("RepoNotFound"),
		}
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

impl core::fmt::Display for AccountStatus {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.reason().unwrap_or("active"))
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
	/// The last event owed the network for it, so each is later than the one
	/// before whichever machine owes it.
	#[serde(default)]
	pub owed: Option<Tid>,
	/// What it may use of its host, `None` for what the host lets anyone.
	#[serde(default)]
	pub limits: Option<PdsLimits>,
	/// What it has used.
	#[serde(default)]
	pub spent: PdsSpending,
}

impl HostedAccount {
	/// The key of the one row.
	pub const KEY: &'static str = "self";

	/// An account at `status` with nothing done.
	pub fn new(did: Did, status: AccountStatus) -> Self {
		Self {
			did,
			status,
			writes: 0,
			owed: None,
			limits: None,
			spent: default(),
		}
	}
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

impl HostedBlobUse {
	/// The index a file's uses are found by, whichever repo's.
	pub const CID: &'static str = "cid";
}

impl TableStoreRow for HostedBlobUse {
	fn table_name() -> SmolStr { "pds_blob_use".into() }
	fn key(&self) -> TableKey { self.path.clone().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::CID, ["cid"])]
	}
}

/// What an account keeps for the apps it uses, ie its feeds and muted words
/// (`app.bsky.actor.putPreferences`): theirs to give meaning and no record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedPreferences {
	/// The list as it was put.
	pub preferences: AtprotoValue,
}

impl HostedPreferences {
	/// The key of the one row.
	pub const KEY: &'static str = "self";
}

impl TableStoreRow for HostedPreferences {
	fn table_name() -> SmolStr { "pds_preferences".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// A space the account created.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedSpace {
	/// The space.
	pub space: SpaceRef,
	/// Who reads and writes it.
	pub policy: SpacePolicy,
	/// Its latest revision, one for each change to its writer set, `None`
	/// before the first.
	#[serde(default)]
	pub rev: Option<Tid>,
	/// Whether it was deleted: kept saying so, for the syncer that missed
	/// the notice of it and asks again.
	#[serde(default)]
	pub deleted: bool,
}

impl HostedSpace {
	/// `space` under `policy`, with nothing written.
	pub fn new(space: SpaceRef, policy: SpacePolicy) -> Self {
		Self {
			space,
			policy,
			rev: None,
			deleted: false,
		}
	}

	/// The record its policy leaves in its authority's repo of it for the
	/// space's readers, `None` for one not published.
	pub fn published_policy(&self) -> Result<Option<AtprotoValue>> {
		if !self.policy.is_published() {
			return Ok(None);
		}
		AtprotoValue::from_serde(&SpacePolicyRecord {
			policy: self.policy.clone(),
		})?
		.into_record(&SpacePolicyRecord::COLLECTION)
		.map(Some)
	}

	/// The path every row of `space` is keyed beneath.
	pub fn path_of(space: &SpaceRef) -> SmolStr {
		format!("{}/{}/{}", space.authority, space.r#type, space.key).into()
	}

	/// The space a row is keyed beneath, and what follows it, the inverse of
	/// [`path_of`](Self::path_of).
	pub fn split_path(path: &str) -> Result<(SpaceRef, &str)> {
		let mut parts = path.splitn(4, '/');
		let (Some(authority), Some(kind), Some(key)) =
			(parts.next(), parts.next(), parts.next())
		else {
			bevybail!("`{path}` is beneath no space");
		};
		(
			SpaceRef::keyed(Did::parse(authority)?, Nsid::parse(kind)?, key)?,
			parts.next().unwrap_or_default(),
		)
			.xok()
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
