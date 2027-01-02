use super::is_typed_input;
use beet_core::prelude::*;

/// Marks a text field whose text a user typed, or is to edit as though they
/// had, so whatever builds its page again can tell it from the text the page
/// gave it (the `CarriedText` of `beet_router`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct TypedIn;

impl TypedIn {
	/// Whether `view` is a field that can be typed in: an `<input>` that is
	/// typed in or a `<textarea>`.
	pub fn is_taken_by(view: &ElementView) -> bool {
		match view.tag() {
			"input" => is_typed_input(&view.attribute_string("type")),
			tag => tag == "textarea",
		}
	}
}
