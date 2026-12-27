//! Which elements a person types into.
use crate::prelude::*;

/// The `type`s of an `<input>` that is worked rather than typed in.
const WORKED_INPUTS: &[&str] = &[
	"button", "checkbox", "file", "image", "radio", "range", "reset", "submit",
];

/// Whether `view` is a text control: an `<input>` that is typed in, a
/// `<textarea>`, or a table cell a person may type in. A key that types or
/// moves the caret is its own while it is focused, as in a browser.
pub(crate) fn is_text_control(view: &ElementView) -> bool {
	match view.tag() {
		"input" => {
			!WORKED_INPUTS.contains(&view.attribute_string("type").as_str())
		}
		"textarea" => true,
		tag => {
			TableGrid::is_cell_tag(tag) && view.content_editable() == Some(true)
		}
	}
}
