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
	TargetCurrent,
	/// A state named by its user.
	Custom(SmolStr),
}

impl ElementState {
	/// The attribute an element in this state carries in a document, ie
	/// `data-state-open`, `None` for one a document has its own way of saying.
	pub fn data_attribute(&self) -> Option<SmolStr> {
		match self {
			Self::Custom(name) => Some(format!("data-state-{name}").into()),
			_ => None,
		}
	}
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

	/// Sets whether `entity` carries `state`, touching its map only where
	/// that changes, so its style resolves again only then.
	pub fn set(
		entity: &mut EntityWorldMut,
		state: ElementState,
		carried: bool,
	) {
		let current = entity
			.get::<Self>()
			.is_some_and(|states| states.contains(&state));
		if current == carried {
			return;
		}
		if !entity.contains::<Self>() {
			entity.insert(Self::new());
		}
		if let Some(mut states) = entity.get_mut::<Self>() {
			match carried {
				true => states.insert(state),
				false => states.remove(&state),
			};
		}
	}

	/// Queues [`Self::set`], which does nothing where the entity is
	/// despawned by then.
	pub fn queue_set(
		entity: &mut EntityCommands,
		state: ElementState,
		carried: bool,
	) {
		entity.queue_silenced(move |mut entity: EntityWorldMut| {
			Self::set(&mut entity, state, carried);
		});
	}
}
