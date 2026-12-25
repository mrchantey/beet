//! What a space adds to a repo: its policy, and the batch a repo writes in
//! one step.
use crate::prelude::*;
use beet_core::prelude::*;

/// A space's policy: who reads it and who writes it, an object naming its
/// lexicon in `$type`. Every PDS implements the three baseline policies;
/// a package's space is [`personal`](Self::personal), its authority the one
/// reader and writer, until collaborators migrate it to a memberspace, and a
/// group's grants each role its reads and writes
/// ([`of_group`](Self::of_group)). What each makes of one account is
/// [`Pds::member_access`].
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

	/// The policy of the space a person's invitations arrive in
	/// ([`SpaceRef::inbox`]): any account writes its own repo there, and
	/// only the person reads.
	pub fn inbox() -> Self {
		Self(
			value!({
				"$type": (Self::MEMBER.as_str()),
				"publicRead": false,
				"publicWrite": true,
			})
			.try_into()
			.unwrap_or_else(|_| unreachable!("a string map seals")),
		)
	}

	/// The policy of a group's space, which its host publishes to the
	/// space's readers.
	pub fn of_group(policy: &GroupPolicy) -> Self {
		let mut value = Value::from_serde(policy)
			.unwrap_or_else(|_| unreachable!("a group's policy serializes"));
		value.insert("$type", GroupPolicy::NSID.as_str()).ok();
		Self(
			value
				.try_into()
				.unwrap_or_else(|_| unreachable!("a policy's fields seal")),
		)
	}

	/// The policy as a group's, `None` where it is another.
	///
	/// ## Errors
	/// Errors where a group's policy does not read.
	pub fn group(&self) -> Result<Option<GroupPolicy>> {
		match self.r#type()? == GroupPolicy::NSID {
			true => self.0.clone().decode().into_serde().map(Some),
			false => Ok(None),
		}
	}

	/// Whether the space's host publishes the policy to its readers, as a
	/// [`SpacePolicyRecord`]: a group's always, another where it says so.
	pub fn is_published(&self) -> bool {
		self.r#type()
			.is_ok_and(|r#type| r#type == GroupPolicy::NSID)
			|| self.0["publishPolicy"].as_bool().unwrap_or(false)
	}

	/// Whether the policy lets anyone read, a memberspace's or a group's
	/// `publicRead`.
	pub fn public_read(&self) -> bool {
		self.0["publicRead"].as_bool().unwrap_or(false)
	}

	/// Whether the policy lets any account write its own repo, a
	/// memberspace's `publicWrite`.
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

/// `com.atproto.space.policy`, a space's policy as its host publishes it to
/// the space's readers, at [`Rkey::SELF`] of the authority's repo there. The
/// host alone writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpacePolicyRecord {
	/// The policy.
	pub policy: SpacePolicy,
}

impl AtprotoRecord for SpacePolicyRecord {
	const COLLECTION: Nsid = nsid!("com.atproto.space.policy");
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
	/// The record a member is in a space's archive, by their did.
	pub const RECORD: Nsid = nsid!("com.atproto.memberspace.member");

	/// The member as their memberspace's archive holds them
	/// ([`SpaceMetaArchive::policy_state`]).
	pub fn to_state(&self) -> Result<(SmolStr, AtprotoValue)> {
		let state = value!({
			"$type": (Self::RECORD.as_str()),
			"read": (self.read),
			"write": (self.write),
		});
		(
			format!("{}/{}", Self::RECORD, self.did).into(),
			state.try_into()?,
		)
			.xok()
	}

	/// The member the archive's `key` and `state` are, `None` for a key that
	/// is of something else.
	pub fn of_state(key: &str, state: &AtprotoValue) -> Result<Option<Self>> {
		let Some(did) = key
			.strip_prefix(Self::RECORD.as_str())
			.and_then(|did| did.strip_prefix('/'))
		else {
			return Ok(None);
		};
		Self {
			did: Did::parse(did)?,
			read: state["read"].as_bool()?,
			write: state["write"].as_bool()?,
		}
		.xsome()
		.xok()
	}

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

	/// The record written, `None` for a delete.
	pub fn into_record(self) -> Option<Rkeyed<AtprotoValue>> {
		match self {
			Self::Create { record, .. } | Self::Update { record, .. } => {
				Some(record)
			}
			Self::Delete { .. } => None,
		}
	}

	/// The bytes this write takes in a request, as json.
	pub(crate) fn body_size(&self) -> usize {
		match self {
			Self::Create { record, .. } | Self::Update { record, .. } => {
				Pds::body_size(record)
			}
			Self::Delete { .. } => Pds::WRITE_ENVELOPE,
		}
	}

	/// `writes` in as few batches as a repo takes them in, in order: each
	/// within [`Pds::MAX_WRITES`] and [`Pds::MAX_BODY_SIZE`].
	pub fn batches(writes: impl IntoIterator<Item = Self>) -> Vec<Vec<Self>> {
		Self::batches_by(writes, |write| write)
	}

	/// [`batches`](Self::batches) of anything holding a `write`.
	pub fn batches_by<T>(
		items: impl IntoIterator<Item = T>,
		write: impl Fn(&T) -> &Self,
	) -> Vec<Vec<T>> {
		let mut batches = Vec::<Vec<T>>::new();
		let mut size = 0;
		for item in items {
			let added = write(&item).body_size();
			size += added;
			match batches.last_mut() {
				Some(batch)
					if batch.len() < Pds::MAX_WRITES
						&& size <= Pds::MAX_BODY_SIZE =>
				{
					batch.push(item)
				}
				_ => {
					size = added;
					batches.push(vec![item]);
				}
			}
		}
		batches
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
