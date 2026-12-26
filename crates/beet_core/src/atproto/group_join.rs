//! Getting into an atmosphere group and out of it
//! ([atmospheregroups.org](https://atmospheregroups.org/spec/)): what a group
//! says of itself in its [meta space](SpaceRef::meta), the
//! [`InviteRecord`] it writes into a person's [inbox](SpaceRef::inbox), the
//! [`JoinRequest`] a person makes of its host, and the
//! [`ConfirmationRecord`] they write once in.
//!
//! The lexicons are the specification's, never published by beet.
use crate::prelude::*;

/// `org.atgrp.about`, what a group is called and what it is for, at
/// [`Rkey::SELF`] of its own repo in its meta space.
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupAboutRecord {
	/// The name a person reads.
	#[set_with(skip)]
	pub display_name: SmolStr,
	/// What the group is for.
	#[set_with(unwrap_option, into)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<SmolStr>,
	/// Its picture.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub avatar: Option<BlobRef>,
	/// Its website, an http or https url.
	#[set_with(unwrap_option, into)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub website: Option<SmolStr>,
}

impl AtprotoRecord for GroupAboutRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.about");
}

impl GroupAboutRecord {
	/// A group called `display_name`.
	pub fn new(display_name: impl Into<SmolStr>) -> Self {
		Self {
			display_name: display_name.into(),
			description: None,
			avatar: None,
			website: None,
		}
	}
}

/// Who a group lets in where it has not invited them.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JoinPolicy {
	/// Anyone who asks.
	Open,
	/// Whoever a member who may admit people approves of.
	Approval,
	/// Nobody.
	Invite,
	/// A policy beet has no word for, which the group's host answers for.
	#[serde(other)]
	Other,
}

/// `org.atgrp.config`, how a group is joined, at [`Rkey::SELF`] of its own
/// repo in its meta space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupConfigRecord {
	/// Who is let in. An invitation lets its recipient in under any.
	pub join_policy: JoinPolicy,
}

impl AtprotoRecord for GroupConfigRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.config");
}

/// `org.atgrp.declaration`, a group saying in its public repo that it is one,
/// at [`Rkey::SELF`], so it may be found. A group need not, and it decides
/// nothing: an account is a group by its members space.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarationRecord {}

impl AtprotoRecord for DeclarationRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.declaration");
}

/// `org.atgrp.confirmation`, a member's own word that they are in a group, at
/// [`Rkey::SELF`] of their repo in its members space. It puts them in the
/// roster shown to others and never decides what they may do: a membership
/// holds from the group's side alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationRecord {
	/// When they confirmed.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl AtprotoRecord for ConfirmationRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.confirmation");
}

/// `org.atgrp.invite`, an invitation a group wrote into a person's inbox,
/// taken back by deleting it.
///
/// ```
/// # use beet_core::prelude::*;
/// let invite = InviteRecord::new()
/// 	.with_expires_at(Timestamp::now() - Duration::from_secs(1));
/// invite.is_expired(Timestamp::now()).xpect_true();
/// InviteRecord::new().is_expired(Timestamp::now()).xpect_false();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteRecord {
	/// When it was written.
	#[set_with(skip)]
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
	/// When it stops letting its recipient in, `None` for never.
	#[set_with(unwrap_option)]
	#[serde(
		default,
		with = "timestamp_iso8601::option",
		skip_serializing_if = "Option::is_none"
	)]
	pub expires_at: Option<Timestamp>,
	/// What the group says with it.
	#[set_with(unwrap_option, into)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub message: Option<SmolStr>,
}

impl AtprotoRecord for InviteRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.invite");
}

impl InviteRecord {
	/// An invitation written now that never expires.
	pub fn new() -> Self {
		Self {
			created_at: Timestamp::now(),
			expires_at: None,
			message: None,
		}
	}

	/// Whether it lets nobody in at `now`.
	pub fn is_expired(&self, now: Timestamp) -> bool {
		self.expires_at.is_some_and(|expiry| expiry <= now)
	}
}

impl Default for InviteRecord {
	fn default() -> Self { Self::new() }
}

/// `org.atgrp.defs#joinRequest`, a person waiting to be let in, kept by the
/// group's host and no record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequest {
	/// Who asks.
	pub member: Did,
	/// When they asked.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
	/// What they say to the group.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub message: Option<SmolStr>,
}

/// What a group's host answers a person asking to join
/// ([`REQUEST_JOIN`](GroupMethod::REQUEST_JOIN)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum JoinAnswer {
	/// They wait for a member who may admit people.
	Pending {
		/// What waits.
		request: JoinRequest,
	},
	/// They are in.
	Admitted {
		/// Their [`MembershipRecord`].
		membership: StrongRef,
	},
}

/// The specification's methods a group's host serves, each named by its
/// lexicon. [`PERSONAL`](Self::PERSONAL) are a person's own, called as their
/// account through its PDS, and the rest the group's, called by a session
/// signed in as it.
pub struct GroupMethod;

impl GroupMethod {
	/// The fragment of its host's did a group's methods are called at.
	pub const SERVICE: &'static str = "atgrp";

	/// The service of the host `did` its groups are called at.
	pub fn service(did: &Did) -> SmolStr {
		format!("{did}#{}", Self::SERVICE).into()
	}

	/// Ask to join, or take up an invitation, answered with a
	/// [`JoinAnswer`].
	pub const REQUEST_JOIN: Nsid = nsid!("org.atgrp.requestJoin");
	/// Stop asking.
	pub const CANCEL_JOIN_REQUEST: Nsid = nsid!("org.atgrp.cancelJoinRequest");
	/// Leave.
	pub const LEAVE_GROUP: Nsid = nsid!("org.atgrp.leaveGroup");
	/// List who waits, each a [`JoinRequest`].
	pub const LIST_JOIN_REQUESTS: Nsid = nsid!("org.atgrp.listJoinRequests");
	/// Turn one of them down.
	pub const DENY_JOIN_REQUEST: Nsid = nsid!("org.atgrp.denyJoinRequest");
	/// Report something, a [`ModReport`] beside the group.
	pub const SUBMIT_REPORT: Nsid = nsid!("org.atgrp.mod.submitReport");
	/// Ask for a label or an ejection to be looked at again.
	pub const SUBMIT_APPEAL: Nsid = nsid!("org.atgrp.mod.submitAppeal");
	/// List what the group did about oneself, each a [`ModEventView`].
	pub const QUERY_SELF_HISTORY: Nsid =
		nsid!("org.atgrp.mod.querySelfHistory");
	/// List the queue, each a [`SubjectView`].
	pub const QUERY_SUBJECTS: Nsid = nsid!("org.atgrp.mod.querySubjects");
	/// List what happened to one subject, each a [`ModEventView`].
	pub const QUERY_SUBJECT_HISTORY: Nsid =
		nsid!("org.atgrp.mod.querySubjectHistory");
	/// Change one subject, a [`SubjectUpdate`].
	pub const UPDATE_SUBJECT: Nsid = nsid!("org.atgrp.mod.updateSubject");

	/// The methods a person calls as themselves.
	pub const PERSONAL: [Nsid; 6] = [
		Self::REQUEST_JOIN,
		Self::CANCEL_JOIN_REQUEST,
		Self::LEAVE_GROUP,
		Self::SUBMIT_REPORT,
		Self::SUBMIT_APPEAL,
		Self::QUERY_SELF_HISTORY,
	];
	/// The methods a session signed in as the group calls.
	pub const OF_GROUP: [Nsid; 5] = [
		Self::LIST_JOIN_REQUESTS,
		Self::DENY_JOIN_REQUEST,
		Self::QUERY_SUBJECTS,
		Self::QUERY_SUBJECT_HISTORY,
		Self::UPDATE_SUBJECT,
	];
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Each answer reads as the host writes it.
	#[crate::test]
	fn reads_an_answer() {
		Value::parse_json(
			r#"{"status":"pending","request":{"member":"did:web:ada.example",
			"createdAt":"2026-12-24T00:00:00.000Z","message":"hi"}}"#,
		)
		.unwrap()
		.into_serde::<JoinAnswer>()
		.unwrap()
		.xmap(|answer| match answer {
			JoinAnswer::Pending { request } => request.message.unwrap(),
			answer => panic!("{answer:?}"),
		})
		.as_str()
		.xpect_eq("hi");
	}

	/// A policy named after this was written still reads.
	#[crate::test]
	fn reads_a_policy_it_has_no_word_for() {
		value!({ "joinPolicy": "lottery" })
			.into_serde::<GroupConfigRecord>()
			.unwrap()
			.join_policy
			.xpect_eq(JoinPolicy::Other);
	}
}
