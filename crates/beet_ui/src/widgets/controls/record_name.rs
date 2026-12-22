//! [`RecordName`]: the field naming what a list makes next.
use crate::prelude::*;
use beet_core::prelude::*;

/// A text field naming what the list it is bound to makes next
/// ([`RecordNameField`]): the key of the next record a create or save as
/// makes, the new key of the next rename and the name of the next commit as
/// a new file, emptied once the verb lands. Bound as an editor is, by a
/// [`RecordRef`] above it, so a page asks its user for a name with no browser
/// `prompt`, on every surface:
///
/// ```html
/// <div {RecordRef($entity:designs)}>
/// 	<label>Name <RecordName/></label>
/// 	<button bx:event:click="target.save_record_as()">Save as new</button>
/// </div>
/// ```
#[template]
pub fn RecordName() -> impl Bundle {
	rsx! {
		<input
			type="text"
			{Classes::new([classes::INPUT, classes::INPUT_OUTLINED])}
			{RecordNameField}
			{Value::str("")}
			spellcheck="false"
			autocomplete="off"
		/>
	}
}
