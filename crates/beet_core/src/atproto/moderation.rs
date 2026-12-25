//! How an atmosphere group moderates what is in it
//! ([atmospheregroups.org](https://atmospheregroups.org/spec/#moderation)):
//! its rules, the reports and appeals its host takes, and the queue they
//! wait in, which is the host's to keep and no record.
//!
//! What comes of them is a label, its [`LabelRecord`], or the end of a
//! [`MembershipRecord`].
//!
//! The lexicons are the specification's, never published by beet.
use crate::prelude::*;

/// `org.atgrp.rule`, one rule of a group, keyed by a tid in its own repo of
/// its members space.
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
pub struct RuleRecord {
	/// What it is called.
	#[set_with(skip)]
	pub title: SmolStr,
	/// What it asks.
	#[set_with(skip)]
	pub text: SmolStr,
	/// Where it stands among the others, the least first.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub order: Option<u64>,
}

impl AtprotoRecord for RuleRecord {
	const COLLECTION: Nsid = nsid!("org.atgrp.rule");
}

impl RuleRecord {
	/// The rule `title`, asking `text`.
	pub fn new(title: impl Into<SmolStr>, text: impl Into<SmolStr>) -> Self {
		Self {
			title: title.into(),
			text: text.into(),
			order: None,
		}
	}
}

/// `org.atgrp.mod.defs#reasonType`, why something is reported.
///
/// ```
/// # use beet_core::prelude::*;
/// SmolStr::from(ReportReason::Spam)
/// 	.xpect_eq("org.atgrp.mod.defs#reasonSpam");
/// ReportReason::from(SmolStr::new("com.example.defs#reasonDull"))
/// 	.title()
/// 	.xpect_eq("com.example.defs#reasonDull");
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[serde(from = "SmolStr", into = "SmolStr")]
#[reflect(Serialize, Deserialize)]
pub enum ReportReason {
	/// Spam or unwanted promotion.
	Spam,
	/// It breaks a rule of the group, which the report cites.
	Violation,
	/// It misleads, impersonates or defrauds.
	Misleading,
	/// Sexual or graphic, and unwanted or unlabeled.
	Nsfw,
	/// Rude, harassing or hateful.
	Rude,
	/// Anything else.
	Other,
	/// A reason a group has a word for and beet none.
	Custom(SmolStr),
}

impl ReportReason {
	/// Each the specification names, in its order.
	pub const ALL: [Self; 6] = [
		Self::Spam,
		Self::Violation,
		Self::Misleading,
		Self::Nsfw,
		Self::Rude,
		Self::Other,
	];

	/// Its token.
	pub fn as_str(&self) -> &str {
		match self {
			Self::Spam => "org.atgrp.mod.defs#reasonSpam",
			Self::Violation => "org.atgrp.mod.defs#reasonViolation",
			Self::Misleading => "org.atgrp.mod.defs#reasonMisleading",
			Self::Nsfw => "org.atgrp.mod.defs#reasonNsfw",
			Self::Rude => "org.atgrp.mod.defs#reasonRude",
			Self::Other => "org.atgrp.mod.defs#reasonOther",
			Self::Custom(token) => token,
		}
	}

	/// What a person picks it by.
	pub fn title(&self) -> &str {
		match self {
			Self::Spam => "Spam",
			Self::Violation => "Breaks a rule",
			Self::Misleading => "Misleading",
			Self::Nsfw => "Sexual or graphic",
			Self::Rude => "Rude or hateful",
			Self::Other => "Something else",
			Self::Custom(token) => token,
		}
	}
}

impl From<SmolStr> for ReportReason {
	fn from(token: SmolStr) -> Self {
		Self::ALL
			.into_iter()
			.find(|reason| reason.as_str() == token)
			.unwrap_or(Self::Custom(token))
	}
}

impl From<ReportReason> for SmolStr {
	fn from(reason: ReportReason) -> Self { reason.as_str().into() }
}

/// A report of something in a group, the body of
/// [`SUBMIT_REPORT`](GroupMethod::SUBMIT_REPORT) beside the group.
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModReport {
	/// What is reported.
	#[set_with(skip)]
	pub subject: LabelSubject,
	/// The version of it reported.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cid: Option<Cid>,
	/// Why.
	#[set_with(skip)]
	pub reason_type: ReportReason,
	/// Why, in the reporter's words.
	#[set_with(unwrap_option, into)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<SmolStr>,
	/// The [`RuleRecord`] it breaks.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub rule: Option<AtUri>,
}

impl ModReport {
	/// A report of `subject` for `reason`.
	pub fn new(subject: LabelSubject, reason: ReportReason) -> Self {
		Self {
			subject,
			cid: None,
			reason_type: reason,
			reason: None,
			rule: None,
		}
	}
}

/// Whether a subject waits for a moderator.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
#[reflect(Serialize, Deserialize)]
pub enum SubjectStatus {
	/// Someone reported or appealed it, and nobody has settled it since.
	Open,
	/// A moderator settled it.
	Resolved,
}

impl SubjectStatus {
	/// As the queue spells it.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Open => "open",
			Self::Resolved => "resolved",
		}
	}
}

/// `org.atgrp.mod.defs#subjectView`, one thing in a group's queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubjectView {
	/// What it is.
	pub subject: LabelSubject,
	/// Whether it waits.
	pub status: SubjectStatus,
	/// When it was first reported.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
	/// When something last happened to it.
	#[serde(with = "timestamp_iso8601")]
	pub updated_at: Timestamp,
	/// How often it was reported.
	#[serde(default)]
	pub report_count: u64,
	/// What moderators tagged it, to find it by.
	#[serde(default)]
	pub tags: Vec<LabelValue>,
}

/// `org.atgrp.mod.defs#eventView`, something that happened to a subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEventView {
	/// The host's name for it.
	pub event_id: SmolStr,
	/// When it happened.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
	/// What it happened to.
	pub subject: LabelSubject,
	/// The version of it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cid: Option<Cid>,
	/// Who did it, told to moderators alone.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub created_by: Option<Did>,
	/// What it was.
	pub event: ModEvent,
}

/// What happened to a subject of a group's queue, a member of
/// `org.atgrp.mod.defs#eventView`'s union.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "$type")]
pub enum ModEvent {
	/// Someone reported it.
	#[serde(
		rename = "org.atgrp.mod.defs#reportEvent",
		rename_all = "camelCase"
	)]
	Report {
		/// Why.
		reason_type: ReportReason,
		/// Why, in their words.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		reason: Option<SmolStr>,
		/// The [`RuleRecord`] it breaks.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		rule: Option<AtUri>,
	},
	/// Whose it is asked for what was done about it to be looked at again.
	#[serde(rename = "org.atgrp.mod.defs#appealEvent")]
	Appeal {
		/// What they say.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		note: Option<SmolStr>,
	},
	/// A moderator settled it, reopened it or left a note.
	#[serde(rename = "org.atgrp.mod.defs#statusEvent")]
	Status {
		/// How it stood after.
		status: SubjectStatus,
		/// What they say, to moderators alone.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		note: Option<SmolStr>,
	},
	/// A moderator tagged it.
	#[serde(rename = "org.atgrp.mod.defs#tagEvent")]
	Tag {
		/// The tags put on it.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		add: Vec<LabelValue>,
		/// The tags taken off it.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		remove: Vec<LabelValue>,
	},
	/// The group labeled it, or took a label back.
	#[serde(rename = "org.atgrp.mod.defs#labelEvent")]
	Label {
		/// The [`LabelRecord`].
		uri: AtUri,
		/// What it says.
		val: LabelValue,
		/// Whether it was taken back.
		#[serde(default)]
		deleted: bool,
	},
	/// The group put the account out.
	#[serde(rename = "org.atgrp.mod.defs#ejectEvent")]
	Eject {},
	/// Something beet has no word for.
	#[serde(other)]
	Other,
}

impl ModEvent {
	/// Whether whose subject it is may be told of it: what the group did,
	/// never who reported them nor what moderators say among themselves.
	pub fn is_told(&self) -> bool {
		!matches!(self, Self::Report { .. } | Self::Tag { .. })
	}

	/// This as whose subject it is may be told it, less a moderator's note.
	pub fn told(self) -> Self {
		match self {
			Self::Appeal { .. } => Self::Appeal { note: None },
			Self::Status { status, .. } => Self::Status { status, note: None },
			told => told,
		}
	}
}

/// What a moderator changes about a subject, the body of
/// [`UPDATE_SUBJECT`](GroupMethod::UPDATE_SUBJECT): what is left out stays.
#[derive(Debug, Clone, PartialEq, Eq, SetWith, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubjectUpdate {
	/// The subject.
	#[set_with(skip)]
	pub subject: LabelSubject,
	/// The version of it this is about.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cid: Option<Cid>,
	/// Whether it waits from now on.
	#[set_with(unwrap_option)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub status: Option<SubjectStatus>,
	/// What is said of it, to moderators alone.
	#[set_with(unwrap_option, into)]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub note: Option<SmolStr>,
	/// Tags put on it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub add_tags: Vec<LabelValue>,
	/// Tags taken off it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub remove_tags: Vec<LabelValue>,
}

impl SubjectUpdate {
	/// A change to `subject` that changes nothing yet.
	pub fn new(subject: LabelSubject) -> Self {
		Self {
			subject,
			cid: None,
			status: None,
			note: None,
			add_tags: Vec::new(),
			remove_tags: Vec::new(),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Each event is spelled as the specification has it, and one beet has
	/// no word for still reads.
	#[crate::test]
	fn spells_an_event() {
		let label = ModEvent::Label {
			uri: AtUri::parse(
				"at://did:web:garden.example/com.atproto.label.record/3mw72aaeuj22n",
			)
			.unwrap(),
			val: LabelValue::TAKEDOWN,
			deleted: false,
		};
		let spelled = Value::from_serde(&label).unwrap();
		spelled["$type"]
			.as_str()
			.unwrap()
			.xpect_eq("org.atgrp.mod.defs#labelEvent");
		spelled.into_serde::<ModEvent>().unwrap().xpect_eq(label);
		value!({ "$type": "org.atgrp.mod.defs#duelEvent", "at": "dawn" })
			.into_serde::<ModEvent>()
			.unwrap()
			.xpect_eq(ModEvent::Other);
	}

	/// Whose subject it is learns what was done, never who asked or why.
	#[crate::test]
	fn tells_its_subject_what_was_done() {
		ModEvent::Report {
			reason_type: ReportReason::Rude,
			reason: Some("Bob said".into()),
			rule: None,
		}
		.is_told()
		.xpect_false();
		ModEvent::Status {
			status: SubjectStatus::Resolved,
			note: Some("again".into()),
		}
		.told()
		.xpect_eq(ModEvent::Status {
			status: SubjectStatus::Resolved,
			note: None,
		});
		ModEvent::Eject {}.is_told().xpect_true();
	}
}
