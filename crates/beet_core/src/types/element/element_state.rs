//! The interactive states of an element, ie hovered or focused.
use crate::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
/// An interactive state of an element, what a `:hover`-like selector matches.
pub enum ElementState {
	/// A pointer is over it.
	Hovered,
	/// It holds the focus.
	Focused,
	/// A pointer is pressing it.
	Pressed,
	/// It is being dragged.
	Dragged,
	/// It takes no input.
	Disabled,
	/// It is selected.
	Selected,
	/// It is a link whose target is the one in view, a scroll marker of a
	/// box declaring `scroll-target-group`, ie the table of contents entry of
	/// the section being read.
	InView,
	/// A state named by its user.
	Custom(SmolStr),
}

/// The active interactive states ([`ElementState`]) on an element, the set
/// `:hover`/`:focus`/`:disabled`/... selectors match against.
#[derive(Default, Component, Deref, DerefMut)]
pub struct ElementStateMap(HashSet<ElementState>);

impl ElementStateMap {
	/// An empty state map.
	pub fn new() -> Self { Self::default() }

	/// A state map carrying a single `state`.
	pub fn with(state: ElementState) -> Self {
		let mut map = Self::default();
		map.insert(state);
		map
	}
}
