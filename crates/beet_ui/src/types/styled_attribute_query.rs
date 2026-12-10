use crate::prelude::*;
use beet_core::prelude::*;

/// The attributes a style rule selects by, ie `aria-hidden` or `open`, each
/// write re-resolving its element's subtree the same frame: an attribute's
/// value lives on its own entity, which the cascade does not watch.
#[derive(SystemParam)]
pub(crate) struct StyledAttributeQuery<'w, 's> {
	attributes: AttributeQueryMut<'w, 's>,
	states: Query<'w, 's, &'static mut ElementStateMap>,
	commands: Commands<'w, 's>,
}

impl StyledAttributeQuery<'_, '_> {
	/// Set `element`'s attribute `key`, adding it where absent.
	pub fn set(
		&mut self,
		element: Entity,
		key: &'static str,
		value: impl Into<Value>,
	) {
		self.attributes.set(element, key, value);
		self.restyle(element);
	}

	/// Remove `element`'s attribute `key` where present, else add it, as html
	/// reads a boolean attribute, ie `open`.
	#[cfg(feature = "tui")]
	pub fn toggle(&mut self, element: Entity, key: &'static str) {
		if !self.attributes.remove(element, key) {
			self.attributes.set(element, key, true);
		}
		self.restyle(element);
	}

	/// Whether `element` has the attribute `key`.
	#[cfg(feature = "tui")]
	pub fn contains(&self, element: Entity, key: &str) -> bool {
		self.attributes.find(element, key).is_some()
	}

	/// The string value of `element`'s attribute `key`.
	#[cfg(feature = "tui")]
	pub fn text(&self, element: Entity, key: &str) -> Option<&str> {
		self.attributes
			.find(element, key)
			.and_then(|(_, value)| value.as_str().ok())
	}

	/// The entity under `root` (inclusive) whose `id` is `id`, in depth-first
	/// order, following [`Portal`] references into transcluded content so a
	/// control can reference a target across a transclusion boundary.
	#[cfg(feature = "tui")]
	pub fn find_by_id(
		&self,
		tree: &RenderTreeQuery,
		root: Entity,
		id: &str,
	) -> Option<Entity> {
		tree.iter_descendants_inclusive_depth_first(root)
			.find(|entity| self.text(*entity, "id") == Some(id))
	}

	/// Mark `element` for the cascade.
	fn restyle(&mut self, element: Entity) {
		match self.states.get_mut(element) {
			Ok(mut states) => states.set_changed(),
			Err(_) => {
				self.commands
					.entity(element)
					.try_insert(ElementStateMap::default());
			}
		}
	}
}
