//! [`Subject`], what a view shows, and what every kind of one carries.
use beet_core::prelude::*;
use bevy::math::UVec2;

/// Something a [`View`](crate::prelude::View) shows, living outside every
/// page, found by its key.
///
/// The key is a [record key](Rkey), so a record may be kept under it. A
/// runtime never gives a key to a second subject, so a view still naming one
/// that is gone never lands on another: a subject with no key of its own takes
/// a [`Tid`]'s.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
#[component(immutable)]
#[require(SubjectOwner)]
pub struct Subject {
	/// What a view names it by.
	pub key: Rkey,
}

impl Subject {
	/// The subject named `key`.
	pub fn new(key: Rkey) -> Self { Self { key } }
}

/// Who a [`Subject`] belongs to, the one caller who may hold its lease or end
/// it. An anonymous caller owns nothing, so nobody holds the lease of a
/// subject naming no owner.
///
/// Not reflected, so no document or script writes one.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct SubjectOwner(pub Caller);

impl SubjectOwner {
	/// Whether `caller` is the owner.
	pub fn admits(&self, caller: &Caller) -> bool {
		self.0 != Caller::Anonymous && self.0 == *caller
	}
}

/// The size the box of the view holding a [`Subject`]'s lease has room for,
/// in cells where the subject gives a [`CellGrid`](crate::prelude::CellGrid)
/// and in pixels where it gives a [`PixelFrame`](crate::prelude::PixelFrame).
/// The last one offered stands while nobody holds the lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct OfferedSize(pub UVec2);

#[cfg(test)]
mod test {
	use super::*;

	/// An owner is one caller, and a subject naming none belongs to nobody.
	#[beet_core::test]
	fn belongs_to_its_owner_alone() {
		let owner = SubjectOwner(Caller::Package);
		owner.admits(&Caller::Package).xpect_true();
		owner.admits(&Caller::Anonymous).xpect_false();
		SubjectOwner::default()
			.admits(&Caller::Anonymous)
			.xpect_false();
	}
}
