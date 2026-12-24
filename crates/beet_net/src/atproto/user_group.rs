//! [`UserGroup`]: an atmosphere group as the runtime's user stands in it, and
//! the events a page asks and changes that with.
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

/// Read a group as the runtime's user stands in it. Refused in a runtime
/// signed in as nobody.
#[derive(Debug, Clone, EntityEvent)]
pub struct ReadGroup {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// The group.
	pub group: Did,
	/// Where the outcome goes.
	pub reply: EventReply<Result<UserGroup>>,
}

impl ReadGroup {
	/// A read of `group` asked from `entity`, and the receiver awaiting it.
	pub fn new(
		entity: Entity,
		group: Did,
	) -> (Self, OnceValueRx<Result<UserGroup>>) {
		let (reply, receiver) = EventReply::new();
		(
			Self {
				entity,
				group,
				reply,
			},
			receiver,
		)
	}
}

/// Read the invitations waiting for the runtime's user, making the inbox
/// they are written in the first time. Refused as [`ReadGroup`] is.
#[derive(Debug, Clone, EntityEvent)]
pub struct ReadInvitations {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// Where the outcome goes.
	pub reply: EventReply<Result<Vec<UserInvitation>>>,
}

impl ReadInvitations {
	/// A read asked from `entity`, and the receiver awaiting it.
	pub fn new(
		entity: Entity,
	) -> (Self, OnceValueRx<Result<Vec<UserInvitation>>>) {
		let (reply, receiver) = EventReply::new();
		(Self { entity, reply }, receiver)
	}
}

/// Join, leave or turn down a group as the runtime's user, answered with how
/// they stand in it from then on and followed by a [`UserGroupChanged`].
/// Refused as [`ReadGroup`] is, and where the group's host refuses.
#[derive(Debug, Clone, EntityEvent)]
pub struct ChangeGroup {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// The group.
	pub group: Did,
	/// What the user does.
	pub op: GroupOp,
	/// Where the outcome goes.
	pub reply: EventReply<Result<GroupStanding>>,
}

impl ChangeGroup {
	/// `op` on `group` asked from `entity`, and the receiver awaiting it.
	pub fn new(
		entity: Entity,
		group: Did,
		op: GroupOp,
	) -> (Self, OnceValueRx<Result<GroupStanding>>) {
		let (reply, receiver) = EventReply::new();
		(
			Self {
				entity,
				group,
				op,
				reply,
			},
			receiver,
		)
	}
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
