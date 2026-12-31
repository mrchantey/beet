//! What a page asks of who is in a group on behalf of whoever may change it,
//! each a [`GroupAsk`].
use crate::prelude::*;
use beet_core::prelude::*;

/// How far the runtime's user reaches into who is in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterAccess {
	/// Not in it, so shown nobody.
	Outside,
	/// In it, by roles that change nobody else.
	Member,
	/// In it, by a role that lets people in and puts them out, which the page
	/// does once they let it act as the group ([`ManageGroup`]).
	Manager,
	/// The page acts as the group, so changes who is in it.
	Acting,
}

/// Who is in a group and who waits to be, as the runtime's user may see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRoster {
	/// The group.
	pub group: Did,
	/// What it is called, as [`UserGroup::name`].
	pub name: SmolStr,
	/// What the user may do about it.
	pub access: RosterAccess,
	/// Everyone let in, by name. One who has not said so themselves is shown
	/// only to who may change it.
	pub people: Vec<RosterPerson>,
	/// Who asks to be let in, oldest first, shown while the page
	/// [acts](RosterAccess::Acting).
	pub waiting: Vec<RosterRequest>,
	/// Whether it is no group but a package's own list ([`PackageMember`]),
	/// where a change is felt at once and the page acts as its user.
	pub is_listed: bool,
}

/// Someone let in to a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterPerson {
	/// Who they are.
	pub did: Did,
	/// Their handle, else their did.
	pub name: SmolStr,
	/// The roles they hold.
	pub roles: Vec<RoleId>,
	/// Whether they said themselves that they are in it.
	pub is_confirmed: bool,
	/// Whether they are the runtime's user.
	pub is_user: bool,
	/// Whether the page may take them out, never the user themselves, whose
	/// own way out is another control's.
	pub is_removable: bool,
}

/// Find the account a person names, by the handle or did they type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindAccount {
	/// What they typed, ie `bea.pds.example`.
	pub account: SmolStr,
}

impl GroupAsk for FindAccount {
	type Answer = FoundAccount;
}

/// The account a [`FindAccount`] names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundAccount {
	/// Who it is.
	pub did: Did,
	/// Its handle, else its did.
	pub name: SmolStr,
}

/// Someone asking to be let in to a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterRequest {
	/// Who they are.
	pub did: Did,
	/// Their handle, else their did.
	pub name: SmolStr,
	/// What they say to the group.
	pub message: Option<SmolStr>,
}

/// Read who is in a group, and what its user may do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRoster {
	/// The group.
	pub group: Did,
}

impl GroupAsk for ReadRoster {
	type Answer = UserRoster;
}

/// Have the page act as `group` for who is in it and nothing else: its user
/// is asked at the group's host, and stays signed in as themselves. A page
/// leaves for there, so is answered only where it could not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManageGroup {
	/// The group.
	pub group: Did,
}

impl GroupAsk for ManageGroup {
	type Answer = ();
}

/// Have the page act as `group` no longer ([`ManageGroup`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopManagingGroup {
	/// The group.
	pub group: Did,
}

impl GroupAsk for StopManagingGroup {
	type Answer = ();
}

/// What changes who is in a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RosterOp {
	/// Ask someone in, by the handle or did a person types. One no invitation
	/// reaches, who never looked for any, is let in at once.
	Invite {
		/// Who, ie `bea.pds.example`.
		account: SmolStr,
	},
	/// Let someone who asks in.
	Admit {
		/// Who.
		did: Did,
	},
	/// Turn down someone who asks.
	Deny {
		/// Who.
		did: Did,
	},
	/// Take someone out.
	Remove {
		/// Who.
		did: Did,
	},
}

/// What became of a [`RosterOp`], naming who.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RosterChange {
	/// An invitation waits for them, and they are in once they take it up.
	Invited(SmolStr),
	/// They are in.
	Admitted(SmolStr),
	/// Their asking was turned down.
	Denied(SmolStr),
	/// They are out, everywhere within
	/// [`REMOVED_WITHIN`](Self::REMOVED_WITHIN).
	Removed(SmolStr),
}

impl RosterChange {
	/// The longest somebody taken out of a group still reads and changes what
	/// a runtime serves its members, which keeps what the group's host last
	/// said of them this long (`SpaceMembers`).
	pub const REMOVED_WITHIN: Duration = Duration::from_secs(5 * 60);
}

/// Change who is in a group, as it, answered with what became of it and
/// followed by a [`RosterChanged`]. Refused until the page
/// [acts](RosterAccess::Acting) as the group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRoster {
	/// The group.
	pub group: Did,
	/// What is changed.
	pub op: RosterOp,
}

impl GroupAsk for ChangeRoster {
	type Answer = RosterChange;
}

/// Who is in `group`, or whether the page changes it, is no longer what was
/// read, so whatever shows it reads it again.
#[derive(Debug, Clone, PartialEq, Eq, Event)]
pub struct RosterChanged {
	/// The group.
	pub group: Did,
	/// What became of the change, `None` where the page let go of the group.
	pub change: Option<RosterChange>,
}
