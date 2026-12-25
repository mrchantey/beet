//! The rows of a host's own partition: which accounts it holds, their
//! handles, and what it told the network of them.
use crate::prelude::*;
use beet_core::prelude::*;

/// One account of the host, as the network last heard of it: what the host
/// lists and finds it by without opening its partition, whose
/// [`HostedAccount`] is the truth of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct HostedListing {
	/// The account.
	pub did: Did,
	/// Its handle, `None` for an account that arrived with another host's.
	pub handle: Option<SmolStr>,
	/// Its standing.
	pub status: AccountStatus,
	/// When the host took it in.
	pub created: Timestamp,
	/// The latest commit the network was told of, and its revision.
	pub head: Option<(Cid, Tid)>,
	/// The last of the account's events numbered, so one owed twice is told
	/// once.
	pub numbered: Option<Tid>,
}

impl TableStoreRow for HostedListing {
	fn table_name() -> SmolStr { "pds_listing".into() }
	fn key(&self) -> TableKey { self.did.as_str().into() }
}

/// A handle under one of the host's domains and the account it names, a row
/// of its own so two accounts never take one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedHandle {
	/// The handle, lowercase.
	pub handle: SmolStr,
	/// The account.
	pub did: Did,
}

impl TableStoreRow for HostedHandle {
	fn table_name() -> SmolStr { "pds_handle".into() }
	fn key(&self) -> TableKey { self.handle.clone().into() }
}

/// The last number the host gave an event, the one row every numbering
/// replaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedSequence {
	/// The number.
	pub seq: u64,
}

impl HostedSequence {
	/// The key of the one row.
	pub const KEY: &'static str = "self";
}

impl TableStoreRow for HostedSequence {
	fn table_name() -> SmolStr { "pds_sequence".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// An event told to the network, numbered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedEvent {
	/// Its number, one more than the event before it.
	pub seq: u64,
	/// When it was numbered.
	pub time: Timestamp,
	/// The event.
	pub event: RepoEvent,
}

impl HostedEvent {
	/// The key of the event numbered `seq`, ordered as numbers are.
	pub fn key_of(seq: u64) -> TableKey { format!("{seq:020}").into() }

	/// The websocket message a reader is sent.
	pub fn frame(&self) -> Result<Vec<u8>> {
		self.event.frame(self.seq, self.time)
	}
}

impl TableStoreRow for HostedEvent {
	fn table_name() -> SmolStr { "pds_event".into() }
	fn key(&self) -> TableKey { Self::key_of(self.seq) }
}

/// An account that may owe others something, noted before what it owes can
/// land, so a host stopped at any step finds it again
/// ([`PdsHost::tend`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedDue {
	/// The account.
	pub did: Did,
	/// When it was last noted, before a write of that moment.
	pub noted: Timestamp,
	/// When it is next looked at.
	pub due: Timestamp,
}

impl HostedDue {
	/// The index the ones due are found by.
	pub const DUE: &'static str = "due";
}

impl TableStoreRow for HostedDue {
	fn table_name() -> SmolStr { "pds_due".into() }
	fn key(&self) -> TableKey { self.did.as_str().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::DUE, ["due"])]
	}
}

/// Something the host did to an account, kept for whoever asks why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedAct {
	/// When, and the row's key.
	pub id: Tid,
	/// The account.
	pub did: Did,
	/// What was done, ie `takedown`.
	pub act: SmolStr,
	/// Why, in the operator's words.
	pub reason: Option<SmolStr>,
}

impl TableStoreRow for HostedAct {
	fn table_name() -> SmolStr { "pds_act".into() }
	fn key(&self) -> TableKey { self.id.to_string().into() }
}

/// An account claimed here and not yet made whole: landed with its claim,
/// so a host stopped partway makes it when it next runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedArrival {
	/// The account.
	pub did: Did,
	/// Its keys, sealed.
	pub keys: HostedKeys,
	/// The first operation of a did this host issues, `None` for an account
	/// arriving with one.
	pub genesis: Option<PlcOperation>,
	/// The group it is to be, `None` for a person's.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub group: Option<NewGroup>,
	/// Whether it takes the place of what is here of the account, an earlier
	/// copy that never opened or one from before it left.
	#[serde(default)]
	pub replaces: bool,
	/// How it is signed in to from the first, so one finished later is no
	/// account that nobody can enter.
	#[serde(default)]
	pub login: Option<HostedLogin>,
	/// Where it is written to, sealed.
	#[serde(default)]
	pub email: Option<HostedEmail>,
}

impl TableStoreRow for HostedArrival {
	fn table_name() -> SmolStr { "pds_arrival".into() }
	fn key(&self) -> TableKey { self.did.as_str().into() }
}

/// Leave for so many people to begin an account here, kept as its MAC under
/// the host's secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedInvite {
	/// Its MAC.
	pub mac: SmolStr,
	/// How many more accounts it lets begin.
	pub uses: u32,
	/// When it was made.
	pub created: Timestamp,
}

impl TableStoreRow for HostedInvite {
	fn table_name() -> SmolStr { "pds_invite".into() }
	fn key(&self) -> TableKey { self.mac.clone().into() }
}

/// That someone let a [`HostedSignIn`] in to an account other than their own,
/// ie an app acting as a group, so they are shown it where they look after
/// their own. The sign in is the truth of it: one of these it has outlived is
/// forgotten when next read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedApproval {
	/// The sign in's id.
	pub sign_in: SmolStr,
	/// The account it is to.
	pub account: Did,
	/// Who let it in.
	pub approver: Did,
}

impl HostedApproval {
	/// The index someone's own are found by.
	pub const APPROVER: &'static str = "approver";
}

impl TableStoreRow for HostedApproval {
	fn table_name() -> SmolStr { "pds_approval".into() }
	fn key(&self) -> TableKey { self.sign_in.clone().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::APPROVER, ["approver"])]
	}
}
