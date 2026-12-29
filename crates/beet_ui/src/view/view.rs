//! [`View`], the element showing a subject, and the relation finding it.
use crate::prelude::*;
use beet_core::prelude::*;

/// An element showing the [`Subject`] its key names, required by the tag of
/// each kind of subject, see the [module docs](super).
///
/// Focusable, a replaced box while its subject is here and a box of its own
/// children while it is gone.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[component(immutable)]
#[require(
	Element = Element::new("div"),
	Focusable,
	NoTextEntry,
)]
#[cfg_attr(all(feature = "views", feature = "keyboard"), require(HeldInput))]
pub struct View {
	/// The [`Subject::key`] of what it shows, `None` where its author has
	/// yet to say, which shows as a subject that is gone.
	pub subject: Option<Rkey>,
}

/// What it shows is live, so a page of one is static without a runtime.
#[cfg(feature = "serde")]
impl NeedsRuntime for View {}

impl View {
	/// The attributes a kind's tag gives its element beside `class` and `id`,
	/// its [`ElementAttributes::ATTRIBUTES`]: what a view is called where its
	/// subject cannot be shown.
	pub const ATTRIBUTES: &'static [&'static str] =
		&["class", "id", "aria-label", "title"];
	/// The state every view carries, for a rule of what its document keeps
	/// from every subject.
	pub const ANY: ElementState =
		ElementState::Custom(SmolStr::new_static("view"));
	/// The state of a view with no subject to show: it is gone, or not here yet.
	pub const NO_SUBJECT: ElementState =
		ElementState::Custom(SmolStr::new_static("no-subject"));
	/// The state of the view holding its subject's lease.
	pub const HOLDS_LEASE: ElementState =
		ElementState::Custom(SmolStr::new_static("holds-lease"));
	/// The state of a view whose subject is another runtime's, its connection
	/// there cut: what it shows is how things stood, until it is told again.
	pub const CUT_OFF: ElementState =
		ElementState::Custom(SmolStr::new_static("cut-off"));
	/// Every state of a view alone.
	pub const STATES: [ElementState; 4] = [
		Self::ANY,
		Self::NO_SUBJECT,
		Self::HOLDS_LEASE,
		Self::CUT_OFF,
	];

	/// A view of the subject named `subject`.
	pub fn new(subject: Rkey) -> Self {
		Self {
			subject: Some(subject),
		}
	}
}

/// The [`Subject`] a view shows, found by its [`View::subject`] and there
/// only while the subject is.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = SubjectRefs)]
pub struct SubjectRef(#[entities] pub(super) Entity);

impl SubjectRef {
	/// The subject shown.
	pub fn subject(&self) -> Entity { self.0 }
}

/// How far a [`View`] may scroll from what it shows, on one that keeps its
/// own place in its subject, in rows.
///
/// The wheel over a view that does not take it for its subject is the view's
/// where there is room its way, told to it as a `ViewPointer`, and the page's
/// otherwise.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ViewScrollRoom {
	/// The rows before its first.
	pub above: u32,
	/// The rows after its last.
	pub below: u32,
}

impl ViewScrollRoom {
	/// Whether there is any the way a wheel turned by `delta` goes, up being
	/// positive.
	#[cfg(all(feature = "views", feature = "surface_input"))]
	pub(crate) fn has_room(&self, delta: f32) -> bool {
		(delta > 0. && self.above > 0) || (delta < 0. && self.below > 0)
	}
}

/// On a [`View`] whose last press became a drag its kind acted on, ie text
/// selected, so letting go is no click on it and takes no lease. Its kind
/// inserts it as the drag begins, and it goes once the button is up.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ViewDrag;

/// Every view showing a [`Subject`], on whatever surface. None is despawned
/// with it.
#[derive(Debug, Default, Clone, Deref, Component, Reflect)]
#[reflect(Component)]
#[relationship_target(relationship = SubjectRef)]
pub struct SubjectRefs(Vec<Entity>);
