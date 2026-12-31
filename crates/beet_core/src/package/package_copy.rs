//! [`PackageCopy`]: somebody's own copy of a package a runtime offers.
use crate::prelude::*;

/// Somebody's own copy of a starter, a package a runtime offers for anybody to
/// have as theirs, a record of the collection of this name:
///
/// ```html
/// <Collection name="org.beet.core.packageCopy" owner="package" key="tid"
/// 	read="signed-in" create="signed-in" delete="author"/>
/// ```
///
/// - Whoever creates the record owns the copy: it is run as a package of
///   their account, so they are its admin and what it keeps is apart from
///   every other's.
/// - Who may have one is what the collection's `create` grants, ie `members`
///   for those let in alone.
/// - Its runtime serves it (`CopyServer`) and writes where. A copy whose
///   record is removed stops, and what was kept in it stays where it was.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PackageCopy {
	/// The starter it is a copy of, by its folder, ie `shared-list`.
	pub starter: SmolStr,
	/// Where it is served, once its runtime says.
	pub address: Option<SmolStr>,
}

impl PackageCopy {
	/// The collection holding them, this type's def id.
	pub const COLLECTION: Nsid = nsid!("org.beet.core.packageCopy");
}
