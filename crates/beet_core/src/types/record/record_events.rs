//! A record's lifecycle as events, [`CreateRecord`], [`DeleteRecord`],
//! [`ResetRecord`] and [`ExportRecord`], a draft's, [`SaveDraft`] and
//! [`DiscardDraft`], a params-bound record's, [`ShareUrl`], and the user's space's,
//! [`ResetSpace`] and [`SyncSpace`]:
//! triggered by whatever asks (a script's `target.create_record(..)`, a
//! test, a widget) and answered by the runtime that keeps the package's
//! records, which reads each changed record again.

use crate::prelude::*;

/// Create a record of `collection`, its key minted on the device as the
/// collection's key kind says, `value` laid over its fields' defaults.
/// `entity` is the subject asking, any entity under the package that declares
/// the collection, so the records it reaches are that package's. A create
/// omitting a `required` field is refused naming it.
#[derive(Debug, Clone, EntityEvent)]
pub struct CreateRecord {
	/// The entity asking, which finds the package and its records.
	pub entity: Entity,
	/// The collection the record joins, which the package's entry declares.
	pub collection: Nsid,
	/// What the record holds over its fields' defaults.
	pub value: Value,
}

/// Delete the named record `entity` is bound to: its own [`Record`] or its
/// nearest ancestor's, so a button inside a listed row deletes the row's.
#[derive(Debug, Clone, EntityEvent)]
pub struct DeleteRecord {
	/// The record's entity, or one under it.
	pub entity: Entity,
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

/// Answer the share link of the record `entity` is bound to under a url
/// state, the nearest as [`DeleteRecord`] finds it: its changes from the
/// defaults every recipient holds, the selection dropped, refused where it is
/// longer than a `RecordParams` writes, so a link too long to share is never
/// offered as current.
#[derive(Debug, Clone, EntityEvent)]
pub struct ShareUrl {
	/// The record's entity, or one under it.
	pub entity: Entity,
	/// Where the answer goes, the link as text.
	pub reply: EventReply<Result<Value>>,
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

/// Sync my space on this device for the package `entity` is under with the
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
