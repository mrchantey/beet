//! [`PackageMember`]: somebody a package keeps in a list of its own, needing
//! no group to be one of its members.
use crate::prelude::*;

/// Somebody let in to a package that keeps the list of who is in it itself,
/// a record of the collection of this name keyed by their did. A package
/// declaring it takes its members from there, and from neither the list its
/// account's host keeps nor a group:
///
/// ```html
/// <Collection name="org.beet.core.packageMember" owner="package"
/// 	read="members" create="role:admin" delete="role:admin"/>
/// ```
///
/// - Everyone listed is a `member`, let in to what the package's other
///   collections grant to `members`. The package's account is its `admin`,
///   listed or not, and nobody else is one.
/// - Who lets people in is what the collection grants, ie `create="members"`
///   for a list anybody in it adds to.
/// - The list is the package's own rows, so somebody taken out is out at the
///   next call, and nobody is let in by the collection's `seed`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PackageMember {
	/// What they are shown as, the handle they were let in by.
	pub name: SmolStr,
}

impl PackageMember {
	/// The collection holding them, this type's def id.
	pub const COLLECTION: Nsid = nsid!("org.beet.core.packageMember");

	/// The key `did` is listed under.
	///
	/// ## Errors
	/// Errors where the did is longer than a record's key may be.
	pub fn key_of(did: &Did) -> Result<Rkey> { Rkey::parse(did.as_str()) }
}
