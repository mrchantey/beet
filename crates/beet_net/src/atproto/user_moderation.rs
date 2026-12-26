//! What a page asks of how its user's groups moderate, each a [`GroupAsk`]: a
//! member's side of it, and the moderators'.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a group moderates by, as the runtime's user may read it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GroupTerms {
	/// What the group is called, as [`UserGroup::name`].
	pub name: SmolStr,
	/// Its words and the reports it takes, every one where it never said or
	/// does not tell this user.
	pub labeler: LabelerRecord,
	/// Its rules, none where it has none or does not tell this user.
	pub rules: Vec<GroupRule>,
}

/// A rule of a group and where it is, which a report cites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRule {
	/// Its address.
	pub uri: AtUri,
	/// What it says.
	pub rule: RuleRecord,
}

/// Read what a group moderates by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadGroupTerms {
	/// The group.
	pub group: Did,
}

impl GroupAsk for ReadGroupTerms {
	type Answer = GroupTerms;
}

/// Report something to a group's moderators, who alone learn who did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportToGroup {
	/// The group.
	pub group: Did,
	/// The report.
	pub report: ModReport,
}

impl GroupAsk for ReportToGroup {
	type Answer = ();
}

/// Ask a group to look again at what it did about its user or something of
/// theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppealToGroup {
	/// The group.
	pub group: Did,
	/// The user, or a record of theirs.
	pub subject: LabelSubject,
	/// What they say.
	pub note: Option<SmolStr>,
}

impl GroupAsk for AppealToGroup {
	type Answer = ();
}

/// Read what a group did about its user and what is theirs, in it still or
/// not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadGroupNotices {
	/// The group.
	pub group: Did,
}

/// What a group did about its user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupNotices {
	/// What the group is called, as [`UserGroup::name`].
	pub name: SmolStr,
	/// Each thing it did, newest first, never by whom.
	pub events: Vec<ModEventView>,
}

impl GroupAsk for ReadGroupNotices {
	type Answer = GroupNotices;
}

/// Read what a group labels an account or a record in a space of its, none
/// where the user may not read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadGroupLabels {
	/// The group.
	pub group: Did,
	/// What is labeled.
	pub subject: LabelSubject,
}

impl GroupAsk for ReadGroupLabels {
	type Answer = Vec<LabelValue>;
}

/// Read what waits for a group's moderators, for a user signed in as it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadGroupReviews {
	/// The group.
	pub group: Did,
}

/// What waits for a group's moderators.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupReviews {
	/// What the group is called, as [`UserGroup::name`].
	pub name: SmolStr,
	/// What waits, the longest first and at most [`MAX`](Self::MAX) of it,
	/// `None` for a user who is not signed in as the group.
	pub reviews: Option<Vec<GroupReview>>,
	/// How many wait beyond those.
	pub more: usize,
	/// The group's rules, which a report cites.
	pub rules: Vec<GroupRule>,
}

impl GroupReviews {
	/// The most read at once, each asking the group's host for its own.
	pub const MAX: usize = 25;
}

/// One thing waiting for a group's moderators.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupReview {
	/// It, as the queue has it.
	pub subject: SubjectView,
	/// The handle of the account it is or who wrote it, else their did.
	pub author: SmolStr,
	/// What happened to it, newest first.
	pub events: Vec<GroupReviewEvent>,
	/// What it is labeled.
	pub labels: Vec<LabelValue>,
	/// The record, taken down or not, `None` for an account and for one the
	/// group's session does not read, ie a row a package keeps itself.
	pub record: Option<Value>,
}

/// Something that happened to a [`GroupReview`], and by whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupReviewEvent {
	/// Their handle, else their did.
	pub actor: SmolStr,
	/// What they did.
	pub event: ModEvent,
}

impl GroupAsk for ReadGroupReviews {
	type Answer = GroupReviews;
}

/// Do `op` about something waiting for a group's moderators, as it, which
/// settles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewInGroup {
	/// The group.
	pub group: Did,
	/// What waits.
	pub subject: LabelSubject,
	/// What is done.
	pub op: ReviewOp,
}

impl GroupAsk for ReviewInGroup {
	type Answer = ();
}

/// What a moderator does about something reported or appealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewOp {
	/// Take it down, [`LabelValue::TAKEDOWN`].
	TakeDown,
	/// Take that label off.
	Restore,
	/// Put the account out of the group.
	Eject,
	/// Say it is dealt with, doing nothing more.
	Resolve,
}

/// `subject` is labeled otherwise from now on by something this runtime did,
/// so whatever shows its labels reads them again.
#[derive(Debug, Clone, PartialEq, Eq, Event)]
pub struct LabelsChanged {
	/// What is labeled.
	pub subject: LabelSubject,
}
