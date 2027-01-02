//! A record's lifecycle as events, [`CreateRecord`], [`DeleteRecord`],
//! [`ResetRecord`] and [`ExportRecord`] with the observations
//! [`RecordCreated`], [`RecordFollowed`], [`RecordUnlisted`] and [`RecordDeleted`], its undo, [`RestoreRecord`] with the observations
//! [`RecordRestored`] and [`RecordNotRestored`], a listed row's, [`OpenRecord`],
//! [`RenameRecord`], [`SaveRecordAs`], [`RevertRecord`],
//! [`CommitRecord`], [`ApplyRecord`] and [`CaptureRecord`], a draft's,
//! [`SaveDraft`] and [`DiscardDraft`], a params-bound record's, [`ShareUrl`],
//! the user's space's, [`ResetSpace`] and [`SyncSpace`], the user's own
//! fields of a component, [`AccessUserField`], and the user's account's,
//! [`SignIn`], [`OfferAccount`], [`CreateAccount`], [`AnswerSignIn`] and
//! [`SignOut`]:
//! triggered by whatever asks (a script's `target.create_record(..)`, a
//! test, a widget) and answered by the runtime that keeps the package's
//! records, which reads each changed record again.

use crate::prelude::*;

/// Create a record of `collection`, `value` laid over its fields' defaults,
/// under `key` where given, else one minted on the device as the
/// collection's key kind says, the text of the [`RecordNameField`] of a list
/// the subject acts on where it holds one. `entity` is the subject asking, any entity
/// under the package that declares the collection, so the records it reaches
/// are that package's, and where it lists the collection (a row's or a
/// list's editor) the record is opened there. A create omitting a `required`
/// field is refused naming it, and one under a key already held is refused,
/// never an overwrite. A create is a save, written to the record's owner's
/// layer beneath any draft.
#[derive(Debug, Clone, EntityEvent)]
pub struct CreateRecord {
	/// The entity asking, which finds the package and its records.
	pub entity: Entity,
	/// The collection the record joins, which the package's entry declares.
	pub collection: Nsid,
	/// What the record holds over its fields' defaults.
	pub value: Value,
	/// Its key, minted where `None`.
	pub key: Option<Rkey>,
}

/// Delete the named record `entity` is bound to: its own [`Record`] or the
/// one a binding beneath it reaches, so a button inside a listed row deletes
/// the row's and one in its editor the open row's. A delete is a save,
/// removing the record from its owner's layer beneath any draft, its unsaved
/// edit dropped with it, and is undone by a [`RestoreRecord`].
#[derive(Debug, Clone, EntityEvent)]
pub struct DeleteRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
}

/// A named record was created by `entity`'s asking ([`CreateRecord`]), before
/// its lists show it.
#[derive(Debug, Clone, Event)]
pub struct RecordCreated {
	/// The entity that asked, which may be gone since.
	pub entity: Entity,
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
}

/// The record shown on `entity` is another's words now: it was read again as
/// it was changed elsewhere, ie by somebody else or where the same page shows it
/// twice, never by an edit made on `entity`.
#[derive(Debug, Clone, EntityEvent)]
pub struct RecordFollowed {
	/// The record's entity, showing it as it now is.
	pub entity: Entity,
	/// What it held before.
	pub before: Value,
}

/// The row `entity` is about to go, as its record is listed no longer for the
/// same user: removed here ([`RecordDeleted`]) or by somebody else.
#[derive(Debug, Clone, EntityEvent)]
pub struct RecordUnlisted {
	/// The row, showing what it last did.
	pub entity: Entity,
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
}

/// A named record was deleted by `entity`'s asking ([`DeleteRecord`]),
/// carrying what a [`RestoreRecord`] needs to undo it, which a page offers its
/// user for a moment.
#[derive(Debug, Clone, Event)]
pub struct RecordDeleted {
	/// The entity that asked, on the surface the delete was made from, or
	/// the list it asked within, which outlives the row it deleted.
	pub entity: Entity,
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// The record's value as it was stored.
	pub value: Value,
}

/// Undo the delete a [`RecordDeleted`] told of: the record put back under its
/// key exactly as it was stored, whatever its collection's fields have become
/// since it was written, and never over one held there since. Answered with a
/// [`RecordRestored`] or a [`RecordNotRestored`].
#[derive(Debug, Clone, EntityEvent)]
pub struct RestoreRecord {
	/// The entity asking, [`RecordDeleted::entity`].
	pub entity: Entity,
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// The record's value as it was stored.
	pub value: Value,
}

/// A deleted record is back, as a [`RestoreRecord`] asked.
#[derive(Debug, Clone, Event)]
pub struct RecordRestored {
	/// What was asked.
	pub restore: RestoreRecord,
}

/// A deleted record could not be put back as a [`RestoreRecord`] asked, so
/// what it held is here alone.
#[derive(Debug, Clone, Event)]
pub struct RecordNotRestored {
	/// What was asked, which may be asked again.
	pub restore: RestoreRecord,
	/// Why.
	pub error: CloneError,
}

/// Open the listed row `entity` is, or is in: every editor bound to its list
/// binds the row's record from then on, and the url of the page showing it
/// selects the row where the list names a selection param.
#[derive(Debug, Clone, EntityEvent)]
pub struct OpenRecord {
	/// The row, or an entity in it.
	pub entity: Entity,
}

/// Rename the named record `entity` is bound to, as [`DeleteRecord`] finds
/// it: a record's name is its key, so a rename puts its value under `key`
/// and removes the old in one apply of its layer, refused where `key` is
/// held already or is no legal key of its collection. With no `key` the
/// new one is its list's [`RecordNameField`]'s text, refused where that is
/// empty.
#[derive(Debug, Clone, EntityEvent)]
pub struct RenameRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
	/// The record's new key, its list's name field's where `None`.
	pub key: Option<Rkey>,
}

/// Save the value of the listed record `entity` is bound to, as
/// [`DeleteRecord`] finds it, as a new record of its list's collection,
/// under `key` where given: a create, never an overwrite, after which the
/// source's unsaved edit is dropped and the new record opened. A file or a
/// record of the user's alike, so an upstream file's edit becomes theirs.
#[derive(Debug, Clone, EntityEvent)]
pub struct SaveRecordAs {
	/// The record's entity, or one under it.
	pub entity: Entity,
	/// The new record's key, where `None` its list's [`RecordNameField`]'s
	/// text, else minted.
	pub key: Option<Rkey>,
}

/// Put the listed row `entity` is bound to, as [`DeleteRecord`] finds it,
/// back as upstream holds it, every edit its user made of it gone, saved and
/// unsaved: a file its package holds or a record its collection's seed gives.
/// Refused for a record its user created, which is deleted rather than
/// reverted.
#[derive(Debug, Clone, EntityEvent)]
pub struct RevertRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
}

/// Commit the listed row `entity` is bound to, as [`DeleteRecord`] finds
/// it, as its author's: the open file's value written into the package's
/// file ([`SeedFile::commit`](https://docs.rs/beet_net)), the user's patch
/// over it and any unsaved edit removed. With a `name` the open row's value,
/// a file's or a record's, is written as a new file of the list's folder
/// instead, `<folder>/<name>.json`, a preset beside the rest, refused where
/// one is held. Refused for a record of a collection without a `name`, the
/// user's own, and where the package is not run from its source, its
/// author's launch, here or by the launch serving the page, which writes
/// the file for its author on its machine, so a visitor's save is a patch of
/// theirs. No release, publish or git commit is made.
#[derive(Debug, Clone, EntityEvent)]
pub struct CommitRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
	/// The new file's name, its stem, where the value is written as a new
	/// file rather than into the open one, its list's [`RecordNameField`]'s
	/// text where `None` and it holds one.
	pub name: Option<Rkey>,
}

/// Apply the listed row `entity` is bound to, as [`DeleteRecord`] finds it,
/// to the component its list's collection stores, the nearest of that type
/// at or above `entity`: the row's value set at once as the user's fields of
/// the component where it stands, its patch for this site, with no draft and
/// no lifecycle of its own, ie a named palette applied to the page's
/// `Theme`. Refused where the collection stores no component type, or no
/// such component is in reach.
#[derive(Debug, Clone, EntityEvent)]
pub struct ApplyRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
}

/// Save the component the list `entity` is bound to stores, the nearest of
/// its collection's type at or above `entity`, as a new record of that
/// collection under `key`: the component as it stands, every layer laid,
/// ie the page's `Theme` kept as a named palette.
#[derive(Debug, Clone, EntityEvent)]
pub struct CaptureRecord {
	/// The list's entity, or one bound to it.
	pub entity: Entity,
	/// The new record's key, its list's [`RecordNameField`]'s text where
	/// `None` and it holds one, else minted.
	pub key: Option<Rkey>,
}

/// Reset the record `entity` is bound to, named or inline, the nearest as
/// [`DeleteRecord`] finds it: what is stored is removed by its owner's
/// choice, so it reads its default again, the recovery from a
/// [`RecordFailure`] whose bytes are not worth keeping. Beneath a draft it
/// removes nothing: the working value is set to its default in the draft,
/// saved by a [`SaveDraft`] like any edit.
#[derive(Debug, Clone, EntityEvent)]
pub struct ResetRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
}

/// Answer the stored row of the record `entity` is bound to, the nearest as
/// [`DeleteRecord`] finds it, as written: `{ "row": .., "failure": .. }`,
/// the row `null` where nothing is stored and the failure `null` where the
/// record is not failed, for its owner to keep or repair by hand.
#[derive(Debug, Clone, EntityEvent)]
pub struct ExportRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
	/// Where the answer goes.
	pub reply: EventReply<Result<Value>>,
}

/// Save the draft `entity` is beneath, the nearest: every record it holds
/// written to its owner's layer, one apply per layer, and the draft emptied,
/// so the subtree reads what was saved as everything else does.
#[derive(Debug, Clone, EntityEvent)]
pub struct SaveDraft {
	/// The draft's entity, or one beneath it.
	pub entity: Entity,
}

/// Discard the draft `entity` is beneath, the nearest: every record it holds
/// dropped with nothing written, so the subtree reads the saved value again.
#[derive(Debug, Clone, EntityEvent)]
pub struct DiscardDraft {
	/// The draft's entity, or one beneath it.
	pub entity: Entity,
}

/// Answer the share link of the record `entity` is bound to by a
/// `RecordParams`, as [`DeleteRecord`] finds it: its changes from what every
/// recipient holds, the fields' defaults or the file its list opens, the
/// selection dropped, refused where it is longer than a `RecordParams`
/// writes, so a link too long to share is never offered as current.
#[derive(Debug, Clone, EntityEvent)]
pub struct ShareUrl {
	/// The record's entity, or one under it.
	pub entity: Entity,
	/// Where the answer goes, the link as text.
	pub reply: EventReply<Result<Value>>,
}

/// Read or write what the user set of the nearest `component` above `entity`,
/// where the user's own fields of it are kept: this site's, or a session's
/// where its surface wears the component from there. The author's value and one
/// set everywhere are never answered, only what a write here would replace.
/// Its refusal is answered to whatever asked, never raised.
#[derive(Debug, Clone, EntityEvent)]
pub struct AccessUserField {
	/// The entity asking, which finds the component.
	pub entity: Entity,
	/// The component's def id.
	pub component: DefId,
	/// The field of the component.
	pub path: FieldPath,
	/// What is done to it.
	pub op: UserFieldOp,
	/// Where the answer goes, the field as the user set it for a read and
	/// `None` where they set none or it is written.
	pub reply: EventReply<Result<Option<Value>>>,
}

/// What an [`AccessUserField`] does.
#[derive(Debug, Clone, PartialEq)]
pub enum UserFieldOp {
	/// Read the field.
	Get,
	/// Set it, whatever shows beneath.
	Set(Value),
	/// Unset it, so what is beneath shows.
	Unset,
}

impl UserFieldOp {
	/// Do this to `path` of `fields`, a map of what a user set of a component:
	/// a set makes the maps missing on its way, an unset takes each it empties
	/// but `fields` itself, and a read changes nothing.
	///
	/// ## Errors
	/// Errors at a path `fields` cannot hold, ie an item of a list unset.
	pub fn apply(self, fields: &mut Value, path: &FieldPath) -> Result {
		match self {
			Self::Get => {}
			Self::Set(value) => {
				*fields.init_field(path, &Value::Null)? = value;
			}
			Self::Unset => {
				fields.unset_field(path, None)?;
				if fields.is_null() {
					*fields = Value::Map(default());
				}
			}
		}
		OK
	}
}

/// Discard everything the user's space on this device holds for the package
/// `entity` is under, so it reads as a visit that never wrote, or as the
/// tables it syncs with until the next [`SyncSpace`]. Its refusal is answered
/// to whatever asked, never raised.
#[derive(Debug, Clone, EntityEvent)]
pub struct ResetSpace {
	/// Any entity under the package.
	pub entity: Entity,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl ResetSpace {
	/// A reset of `entity`'s package, and the receiver awaiting its outcome.
	pub fn new(entity: Entity) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		(Self { entity, reply }, receiver)
	}
}

/// Sync the user's space on this device for the package `entity` is under with the
/// tables the package designates for it, so what another device wrote
/// reaches this one and this one's reaches the rest. Its refusal is answered
/// to whatever asked, never raised.
#[derive(Debug, Clone, EntityEvent)]
pub struct SyncSpace {
	/// Any entity under the package.
	pub entity: Entity,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl SyncSpace {
	/// A sync of `entity`'s package, and the receiver awaiting its outcome.
	pub fn new(entity: Entity) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		(Self { entity, reply }, receiver)
	}
}

/// Move the records the user keeps with the runtime of the package `entity`
/// is under (`<Collection kept="runtime">`) to the one at `host`, for every
/// device of theirs. Its refusal is answered to whatever asked, never raised:
/// where the one keeping them does not answer it is `beet_net`'s
/// `RuntimeUnreached`, and the user may choose to move them from the copy.
#[derive(Debug, Clone, EntityEvent)]
pub struct MoveUserRecords {
	/// Any entity under the package.
	pub entity: Entity,
	/// Where the other serves the package, ie `todos.example`.
	pub host: SmolStr,
	/// Whether the user gave up on the one keeping them, so where that still
	/// does not answer the other begins from the last copy at their own
	/// account.
	pub is_from_copy: bool,
	/// The terms the next keeps them on, as the user read and agreed to them,
	/// `None` where it asks for none or they have yet to.
	pub agreed: Option<SmolStr>,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl MoveUserRecords {
	/// A move of `entity`'s package's records to `host`, and the receiver
	/// awaiting its outcome.
	pub fn new(
		entity: Entity,
		host: impl Into<SmolStr>,
		is_from_copy: bool,
	) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		let host = host.into();
		(
			Self {
				entity,
				host,
				is_from_copy,
				agreed: None,
				reply,
			},
			receiver,
		)
	}
}

/// Have the runtime of the package `entity` is under keep its user's records on
/// the terms they were shown (`beet_net`'s `HostTerms`), or
/// keep none any more, theirs having moved elsewhere or been erased.
#[derive(Debug, Clone, EntityEvent)]
pub struct KeepUserRecords {
	/// Any entity under the package.
	pub entity: Entity,
	/// The terms as they read them, agreed to by asking, `None` to end it.
	pub agreed: Option<SmolStr>,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl KeepUserRecords {
	/// The records of `entity`'s package's user kept as they `agreed`, and the
	/// receiver awaiting the outcome.
	pub fn new(
		entity: Entity,
		agreed: Option<SmolStr>,
	) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		(
			Self {
				entity,
				agreed,
				reply,
			},
			receiver,
		)
	}
}

/// Let the package `entity` is under work for its user while every device of
/// theirs is off, for the reason it gives
/// ([`Background`](crate::prelude::Background)), or take that back, whatever
/// waited to be done forgotten.
///
/// They agree at their own server, which the page is left for and returns
/// from, so an outcome is mostly a refusal. A runtime that is no page answers
/// the address they agree at.
#[derive(Debug, Clone, EntityEvent)]
pub struct LetBackground {
	/// Any entity under the package.
	pub entity: Entity,
	/// Whether they let it.
	pub is_let: bool,
	/// Where the outcome goes.
	pub reply: EventReply<Result<Option<SmolStr>>>,
}

impl LetBackground {
	/// `entity`'s package let work, where `is_let`, and the receiver awaiting
	/// the outcome.
	pub fn new(
		entity: Entity,
		is_let: bool,
	) -> (Self, OnceValueRx<Result<Option<SmolStr>>>) {
		let (reply, receiver) = EventReply::new();
		(
			Self {
				entity,
				is_let,
				reply,
			},
			receiver,
		)
	}
}

/// Have the records the runtime of the package `entity` is under keeps for its
/// user copied to their own account, or no more and the copy there removed.
/// The copy is what another runtime goes on from where the one keeping them
/// vanishes, and whoever runs the account's server can read it.
#[derive(Debug, Clone, EntityEvent)]
pub struct CopyUserRecords {
	/// Any entity under the package.
	pub entity: Entity,
	/// Whether they are to be copied.
	pub is_copied: bool,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl CopyUserRecords {
	/// A choice of whether `entity`'s package's records are copied, and the
	/// receiver awaiting its outcome.
	pub fn new(entity: Entity, is_copied: bool) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		(
			Self {
				entity,
				is_copied,
				reply,
			},
			receiver,
		)
	}
}

/// Erase every record the runtime of the package `entity` is under keeps for
/// its user, there, in the copy at their own account and on this device, each
/// other device of theirs as it next syncs. Their account is untouched, and
/// nothing brings the records back.
#[derive(Debug, Clone, EntityEvent)]
pub struct EraseUserRecords {
	/// Any entity under the package.
	pub entity: Entity,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl EraseUserRecords {
	/// An erasing of `entity`'s package's records, and the receiver awaiting
	/// its outcome.
	pub fn new(entity: Entity) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		(Self { entity, reply }, receiver)
	}
}

/// Sign the runtime's user in to their own account, an atproto handle or did,
/// for what the package `entity` is under asks of it. Where the user consents
/// at their server the page is left for it, and returns signed in to the
/// page it was left from, so an outcome is mostly a refusal: a handle that
/// resolves to nothing, or a runtime which is no one person's and keeps no
/// account, ie a server's.
#[derive(Debug, Clone, EntityEvent)]
pub struct SignIn {
	/// Any entity under the package.
	pub entity: Entity,
	/// The account, ie `beetlover.beet.org`.
	pub account: SmolStr,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl SignIn {
	/// A sign in to `account` for `entity`'s package, and the receiver
	/// awaiting its outcome.
	pub fn new(
		entity: Entity,
		account: impl Into<SmolStr>,
	) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		let account = account.into();
		(
			Self {
				entity,
				account,
				reply,
			},
			receiver,
		)
	}

	/// Refuse `reply`, of this or any other event asked of a user's account,
	/// where nothing in the runtime answered it.
	pub fn refuse_unanswered<T>(reply: &EventReply<Result<T>>) {
		reply.refuse_unclaimed(
			"this runtime keeps no account: its build has no `atproto`",
		);
	}
}

/// What a provider says of the accounts it gives, for a person to read
/// before they leave for its page to begin one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AccountOffer {
	/// The provider's host, ie `pds.example`, which keeps the account.
	pub provider: SmolStr,
	/// Whether it asks for an invitation.
	pub invited: bool,
	/// Whether it asks for a phone number.
	pub phone: bool,
	/// What a handle it gives ends in, ie `.pds.example`.
	pub domains: Vec<SmolStr>,
	/// Where its terms are.
	pub terms: Option<SmolStr>,
	/// Where it says what it does with what it is told.
	pub privacy: Option<SmolStr>,
}

/// Ask what `provider` says of the accounts it gives, refused where it gives
/// none to somebody sent there by a page.
#[derive(Debug, Clone, EntityEvent)]
pub struct OfferAccount {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// The provider's address, ie `pds.example`.
	pub provider: SmolStr,
	/// Where its answer goes.
	pub reply: EventReply<Result<AccountOffer>>,
}

impl OfferAccount {
	/// The question asked of `provider` from `entity`, and the receiver
	/// awaiting its answer.
	pub fn new(
		entity: Entity,
		provider: impl Into<SmolStr>,
	) -> (Self, OnceValueRx<Result<AccountOffer>>) {
		let (reply, receiver) = EventReply::new();
		let provider = provider.into();
		(
			Self {
				entity,
				provider,
				reply,
			},
			receiver,
		)
	}
}

/// Send the runtime's user to `provider` to begin an account there, signed in
/// to it for the package `entity` is under as they return, what
/// [`SignIn`] does for one they have. Who will keep it and what that takes is
/// theirs to know before they leave ([`OfferAccount`]).
#[derive(Debug, Clone, EntityEvent)]
pub struct CreateAccount {
	/// Any entity under the package.
	pub entity: Entity,
	/// The provider's address, ie `pds.example`.
	pub provider: SmolStr,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl CreateAccount {
	/// An account begun at `provider` for `entity`'s package, and the
	/// receiver awaiting its outcome.
	pub fn new(
		entity: Entity,
		provider: impl Into<SmolStr>,
	) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		let provider = provider.into();
		(
			Self {
				entity,
				provider,
				reply,
			},
			receiver,
		)
	}
}

/// Finish the sign in of someone connected to a server, ie over ssh, by the
/// line their browser showed once they approved it, pasted back where the
/// [`SignIn`] or [`CreateAccount`] was asked: an answer to one begun on another
/// connection signs nobody in.
#[derive(Debug, Clone, EntityEvent)]
pub struct AnswerSignIn {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// What they pasted: the line, or the whole address the browser landed on.
	pub answer: SmolStr,
	/// Whether the server keeps the sign in for the key they connected with,
	/// else it lasts the connection.
	pub keep: bool,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl AnswerSignIn {
	/// `answer` to the sign in `entity`'s user began, kept for their key where
	/// `keep`, and the receiver awaiting its outcome.
	pub fn new(
		entity: Entity,
		answer: impl Into<SmolStr>,
		keep: bool,
	) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		let answer = answer.into();
		(
			Self {
				entity,
				answer,
				keep,
				reply,
			},
			receiver,
		)
	}
}

/// Sign the runtime's user out of their account, on this device in every
/// page of its origin.
#[derive(Debug, Clone, EntityEvent)]
pub struct SignOut {
	/// Any entity of the page asking.
	pub entity: Entity,
	/// Where the outcome goes.
	pub reply: EventReply<Result>,
}

impl SignOut {
	/// A sign out asked from `entity`, and the receiver awaiting its outcome.
	pub fn new(entity: Entity) -> (Self, OnceValueRx<Result>) {
		let (reply, receiver) = EventReply::new();
		(Self { entity, reply }, receiver)
	}
}
