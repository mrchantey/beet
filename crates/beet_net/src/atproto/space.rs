//! What a space adds to a repo: its policy, and the batch a repo writes in
//! one step.
use crate::prelude::*;
use beet_core::prelude::*;

/// A space's policy: who reads it and who writes it, an object naming its
/// lexicon in `$type`. Every PDS implements the three baseline policies;
/// a package's space is [`personal`](Self::personal), its authority the one
/// reader and writer, until collaborators migrate it to a memberspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpacePolicy(AtprotoValue);

impl SpacePolicy {
	/// Only the authority and the apps it grants read or write.
	pub const PERSONAL: Nsid = nsid!("com.atproto.personalspace.policy");

	/// The personalspace policy, which holds no state.
	pub fn personal() -> Self {
		Self(
			value!({ "$type": (Self::PERSONAL.as_str()) })
				.try_into()
				.unwrap_or_else(|_| unreachable!("a string map seals")),
		)
	}

	/// The authority, its members and the apps it allows read and write,
	/// the members listed on its host.
	pub const MEMBER: Nsid = nsid!("com.atproto.memberspace.policy");

	/// The memberspace policy, read by anyone when `public_read`, which
	/// issues a credential to any requester.
	pub fn member(public_read: bool) -> Self {
		Self(
			value!({ "$type": (Self::MEMBER.as_str()), "publicRead": public_read })
				.try_into()
				.unwrap_or_else(|_| unreachable!("a string map seals")),
		)
	}

	/// Whether the policy lets anyone read, a memberspace's `publicRead`.
	pub fn public_read(&self) -> bool {
		self.0["publicRead"].as_bool().unwrap_or(false)
	}

	/// Whether the policy lets anyone write, a memberspace's `publicWrite`.
	pub fn public_write(&self) -> bool {
		self.0["publicWrite"].as_bool().unwrap_or(false)
	}

	/// The policy `value` declares, refused when it names no `$type`.
	pub fn new(value: AtprotoValue) -> Result<Self> {
		let policy = Self(value);
		policy.r#type()?;
		policy.xok()
	}

	/// The policy's lexicon, its `$type`.
	pub fn r#type(&self) -> Result<Nsid> {
		let value = self.0.clone().decode();
		let Ok(r#type) = value["$type"].as_str() else {
			bevybail!("a space policy names its lexicon in `$type`");
		};
		Nsid::parse(r#type)
	}

	/// The policy as the protocol carries it.
	pub fn value(&self) -> &AtprotoValue { &self.0 }
}

/// One member of a memberspace as its host lists it: whether they read the
/// space and whether they write their own repo within it
/// ([`Pds::put_members`]). A member is never more than this: the authority
/// alone lists members, and a package's branches by member are their repos
/// within its space.
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct SpaceMember {
	/// The member.
	pub did: Did,
	/// Whether they read every repo in the space.
	pub read: bool,
	/// Whether they write their own repo in the space.
	pub write: bool,
}

impl SpaceMember {
	/// `did`, reading and writing: a collaborator on a package.
	pub fn writer(did: Did) -> Self {
		Self {
			did,
			read: true,
			write: true,
		}
	}
}

/// One write of a batch a repo applies in one step, all or none
/// ([`Pds::apply_writes`]).
#[derive(Debug, Clone, PartialEq)]
pub enum RecordWrite {
	/// Write a record where none is, refused over one.
	Create {
		/// The record's collection.
		collection: Nsid,
		/// The body and its rkey.
		record: Rkeyed<AtprotoValue>,
	},
	/// Replace a record, refused where none is.
	Update {
		/// The record's collection.
		collection: Nsid,
		/// The body and its rkey.
		record: Rkeyed<AtprotoValue>,
	},
	/// Delete a record.
	Delete {
		/// The record's collection.
		collection: Nsid,
		/// Its key.
		rkey: Rkey,
	},
}

impl RecordWrite {
	/// The collection written.
	pub fn collection(&self) -> &Nsid {
		match self {
			Self::Create { collection, .. }
			| Self::Update { collection, .. }
			| Self::Delete { collection, .. } => collection,
		}
	}

	/// The rkey written.
	pub fn rkey(&self) -> &Rkey {
		match self {
			Self::Create { record, .. } | Self::Update { record, .. } => {
				record.rkey()
			}
			Self::Delete { rkey, .. } => rkey,
		}
	}

	/// The condition the record at the rkey must meet, `found` the cid
	/// there: absent for a create, present for an update.
	pub(crate) fn check(&self, uri: &AtUri, found: Option<&Cid>) -> Result {
		match (self, found) {
			(Self::Create { .. }, Some(_)) => {
				RecordConflict::check(&Precondition::Absent, uri, found)
			}
			(Self::Update { .. }, None) => {
				bevybail!("cannot update {uri}: there is no record there")
			}
			_ => OK,
		}
	}
}
