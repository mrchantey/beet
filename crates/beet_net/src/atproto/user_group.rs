//! [`UserGroup`]: an atmosphere group as the runtime's user stands in it, and
//! [`AskGroups`], the event a page asks and changes that with.
use beet_core::prelude::*;

/// How the runtime's user stands in a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupStanding {
	/// In it, holding `roles`, and shown to its other members.
	Member {
		/// The roles they hold.
		roles: Vec<RoleId>,
	},
	/// Let in, and not yet having said so themselves, so no one else is
	/// shown them there: joining says it.
	Admitted,
	/// Invited, so joining lets them in.
	Invited,
	/// Asked to join, and waiting for a member who may let them in. No host
	/// says so to who asks later, so it is known only from the asking.
	Waiting,
	/// None of these.
	Outside,
}

/// A group as the runtime's user may see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserGroup {
	/// The group.
	pub group: Did,
	/// What it is called: the name it gives itself where the user may read
	/// it, else its handle, else its did.
	pub name: SmolStr,
	/// How the user stands in it.
	pub standing: GroupStanding,
	/// Who is in it and has said so, empty for who is not in it themselves.
	pub members: Vec<UserGroupMember>,
}

/// A member of a group, as its other members see them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserGroupMember {
	/// The member.
	pub did: Did,
	/// Their handle, else their did.
	pub name: SmolStr,
	/// The roles they hold.
	pub roles: Vec<RoleId>,
}

/// An invitation the runtime's user has, not yet lapsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInvitation {
	/// The group inviting them.
	pub group: Did,
	/// What it is called, as [`UserGroup::name`].
	pub name: SmolStr,
	/// What it says to them.
	pub message: Option<SmolStr>,
}

/// What the runtime's user does about a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupOp {
	/// Join it, taking up its invitation where one waits, `message` said to
	/// whoever decides.
	Join {
		/// What is said, ie who they are.
		message: Option<SmolStr>,
	},
	/// Stop waiting to be let in.
	Cancel,
	/// Turn its invitation down, the group told nothing.
	Decline,
	/// Leave it, and what its members read with it.
	Leave,
}

/// Something a page asks of its user's groups by an [`AskGroups`], its
/// answer's type its own.
pub trait GroupAsk: 'static + Send + Sync + core::fmt::Debug + Clone {
	/// What it is answered with.
	type Answer: 'static + Send + Sync;
}

/// Ask `ask` of the groups of the runtime's user, as them. Refused in a
/// runtime signed in as nobody, and where the group's host refuses.
///
/// - [`ReadGroup`], [`ReadInvitations`] and [`ChangeGroup`], how they stand
///   in one
/// - [`ReadRoster`], [`ManageGroup`], [`ChangeRoster`] and
///   [`StopManagingGroup`], who is in one, for a user whose role changes that
/// - [`FindAccount`], who somebody is by the name a person types
/// - [`ReadGroupTerms`], [`ReportToGroup`], [`AppealToGroup`],
///   [`ReadGroupNotices`] and [`ReadGroupLabels`], how one moderates what
///   they read and write
/// - [`ReadGroupReviews`] and [`ReviewInGroup`], its moderators' part, for a
///   user signed in as the group
#[derive(Debug, Clone, EntityEvent)]
pub struct AskGroups<Ask: GroupAsk> {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// What is asked.
	pub ask: Ask,
	/// Where the outcome goes.
	pub reply: EventReply<Result<Ask::Answer>>,
}

impl<Ask: GroupAsk> AskGroups<Ask> {
	/// `ask` asked from `entity`, and the receiver awaiting its answer.
	pub fn new(
		entity: Entity,
		ask: Ask,
	) -> (Self, OnceValueRx<Result<Ask::Answer>>) {
		let (reply, receiver) = EventReply::new();
		(Self { entity, ask, reply }, receiver)
	}

	/// Ask `ask` from `entity` and await its answer.
	///
	/// ## Errors
	/// Errors as it is refused, and where nothing in the runtime answers it.
	pub async fn ask(entity: &AsyncEntity, ask: Ask) -> Result<Ask::Answer> {
		let (event, answer) = Self::new(entity.id(), ask);
		entity
			.with(move |mut entity: EntityWorldMut| {
				let reply = event.reply.clone();
				entity.trigger(|_| event);
				reply.refuse_unclaimed(
					"this runtime reads no groups: its build has no `atproto`",
				);
			})
			.await?;
		answer.wait().await
	}
}

/// Read a group as the runtime's user stands in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadGroup {
	/// The group.
	pub group: Did,
}

impl GroupAsk for ReadGroup {
	type Answer = UserGroup;
}

/// Read the invitations waiting for the runtime's user, making the inbox
/// they are written in the first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadInvitations;

impl GroupAsk for ReadInvitations {
	type Answer = Vec<UserInvitation>;
}

/// Join, leave or turn down a group as the runtime's user, answered with how
/// they stand in it from then on and followed by a [`UserGroupChanged`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeGroup {
	/// The group.
	pub group: Did,
	/// What the user does.
	pub op: GroupOp,
}

impl GroupAsk for ChangeGroup {
	type Answer = GroupStanding;
}

/// The runtime's user stands in `group` as `standing` from now on, so
/// whatever shows it reads it again.
#[derive(Debug, Clone, PartialEq, Eq, Event)]
pub struct UserGroupChanged {
	/// The group.
	pub group: Did,
	/// How they stand in it.
	pub standing: GroupStanding,
}
