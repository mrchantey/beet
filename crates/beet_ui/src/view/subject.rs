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
	pub fn admits(&self, caller: &Caller) -> bool { caller.is_owner(&self.0) }
}

/// On a [`Subject`] its owner alone may watch, ie one showing whatever they
/// type: a view shows it only while its owner is at the view's surface, and
/// says it is gone at any other, as of a subject that never was.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PrivateSubject;

/// The size the box of the view sizing a [`Subject`]
/// ([`SizingViews`](crate::prelude::SizingViews)) has room for, in cells where
/// the subject gives a [`CellGrid`](crate::prelude::CellGrid) and in pixels
/// where it gives a [`PixelFrame`](crate::prelude::PixelFrame).
/// The last one offered stands while none does.
///
/// A box as tall as its content offers that content's own height back, so a
/// view whose layout is to size its subject is given a height.
///
/// A subject sized before it has anything to show, ie a window told its size
/// before it first draws, starts with content of no size, whose kind says
/// which unit it is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct OfferedSize(pub UVec2);

/// How many of the units an [`OfferedSize`] counts one css pixel is worth
/// there, ie `2.` in the pixels of a screen of scale 2. A subject drawing at
/// a scale of its own draws at this one to be as large as the page around it.
#[derive(Debug, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct OfferedScale(pub f32);

/// Asks a [`Subject`] to end, triggered on it for its owner by
/// [`LeaseQuery::end`](crate::prelude::LeaseQuery::end) or
/// [`end_subject`](crate::prelude::LeaseQuery::end_subject). Its runtime
/// observes this on the subject, which it despawns once it has ended.
#[derive(Debug, Clone, PartialEq, Eq, EntityEvent)]
pub struct EndSubject {
	/// The subject.
	#[event_target]
	pub subject: Entity,
}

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
