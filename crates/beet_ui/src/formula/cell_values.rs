//! [`CellValues`], what a table's cells hold.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Reads what the cells of a table hold as a person would take them, ie
/// `1,200` as a number and a blank as nothing, for a formula and for
/// anything else reading a table's figures.
#[derive(SystemParam)]
pub struct CellValues<'w, 's> {
	text: DocumentText<'w, 's>,
	elements: ElementQuery<'w, 's>,
	tree: RenderTreeQuery<'w, 's>,
	values:
		Query<'w, 's, &'static Value, (Without<Element>, Without<Attribute>)>,
	edits: Query<'w, 's, &'static CellEdit>,
}

impl CellValues<'_, '_> {
	/// What a person reading `cell` takes it to hold: its one text or typed
	/// value, a checkbox or a control alone in it, else its words.
	pub fn value(&self, cell: Entity) -> FormulaResult {
		// a draft is not yet what the cell holds
		if let Ok(edit) = self.edits.get(cell) {
			return FormulaValue::from_value(edit.committed());
		}
		let mut texts = Vec::new();
		let mut controls = Vec::new();
		for entity in self.tree.iter_descendants_inclusive_depth_first(cell) {
			if let Ok(value) = self.values.get(entity) {
				if !matches!(value, Value::Str(text) if text.trim().is_empty())
				{
					texts.push(value);
				}
			} else if let Ok(element) = self.elements.get(entity)
				&& Element::VALUE_ELEMENTS.contains(&element.tag())
			{
				controls.push(element);
			}
		}
		match (texts.as_slice(), controls.as_slice()) {
			([value], []) => FormulaValue::from_value(value),
			([], [control]) => match (control.checkbox(), control.value) {
				(Some(checked), _) => FormulaValue::Bool(checked).xok(),
				(None, Some(value)) => FormulaValue::from_value(value),
				(None, None) => {
					FormulaValue::read(&control.attribute_string("value"))
				}
			},
			_ => FormulaValue::read(&self.text.own_text(cell)),
		}
	}

	/// The words of `cell` on one line, each run of whitespace a space, what
	/// a header calls its column.
	pub fn words(&self, cell: Entity) -> SmolStr {
		self.text
			.own_text(cell)
			.split_whitespace()
			.collect::<Vec<_>>()
			.join(" ")
			.into()
	}
}
