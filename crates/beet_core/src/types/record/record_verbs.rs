//! A collection's lifecycle verbs as events, [`CreateRecord`] and
//! [`DeleteRecord`]: triggered by whatever asks (a script's
//! `target.create_record(..)`, a test, a widget) and answered by the runtime
//! that keeps the package's collections, which lists each changed collection
//! again.

use crate::prelude::*;

/// Create a record of `collection`, its key minted on the device as the
/// collection's key kind says, `value` laid over its fields' defaults.
/// `entity` is the subject asking, any entity under the package that declares
/// the collection, so the records it reaches are that package's.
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
