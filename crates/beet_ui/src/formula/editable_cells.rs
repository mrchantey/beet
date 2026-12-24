//! Which cells of a table a person may type in.
use crate::prelude::*;
use beet_core::prelude::*;

/// Lets a person type into the cells of a table: on the table, or anything
/// around it for every table inside, ie `<table {EditableCells}>`.
///
/// Each cell holding only plain text is an [`EditableCell`], but one its
/// author locked with `contenteditable="false"`, on it or above it. Never a
/// `contenteditable` of the table's own, which a browser gives one focus and
/// one caret for all of its cells.
///
/// Write the table's `<tbody>`: a browser parses one in where it is missing,
/// and rows it moved are painted anew as the page boots, what was typed before
/// that lost with them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Default)]
pub struct EditableCells;

/// A table cell a person may type in, which takes the focus and in a browser
/// is a `contenteditable` of its own. Focusing it is a [`CellEdit`].
///
/// Derived from the [`EditableCells`] above it, so never saved.
#[derive(Debug, Default, Clone, Copy, Component)]
#[require(Focusable)]
pub struct EditableCell;

impl EditableCell {
	/// The attribute making a cell a browser's to type in.
	pub(crate) const ATTRIBUTE: &'static str = "contenteditable";
	/// Its value where beet writes it: text alone, no bold and no paste of a
	/// page's markup.
	pub(crate) const PLAIN_TEXT: &'static str = "plaintext-only";
}

/// What may make a cell editable, or no longer.
#[derive(SystemParam)]
pub(super) struct EditableChanges<'w, 's> {
	declared: Query<'w, 's, (), Added<EditableCells>>,
	undeclared: RemovedComponents<'w, 's, EditableCells>,
	children: Query<'w, 's, (), Or<(Changed<Children>, Changed<Portal>)>>,
	childless: RemovedComponents<'w, 's, Children>,
	attributes: Query<
		'w,
		's,
		(&'static Attribute, Has<Derived>),
		(Changed<Value>, With<AttributeOf>),
	>,
	unattributed: RemovedComponents<'w, 's, AttributeOf>,
}

impl EditableChanges<'_, '_> {
	fn any(&mut self) -> bool {
		let is_removed = self.undeclared.read().count()
			+ self.childless.read().count()
			+ self.unattributed.read().count()
			> 0;
		is_removed
			|| !self.declared.is_empty()
			|| !self.children.is_empty()
			|| self.attributes.iter().any(|(name, is_derived)| {
				!is_derived && name.as_str() == EditableCell::ATTRIBUTE
			})
	}
}

/// Makes each unlocked cell of plain text under an [`EditableCells`] an
/// [`EditableCell`], and those that no longer are ordinary again.
pub(super) fn mark_editable_cells(
	mut changes: EditableChanges,
	declared: Query<Entity, With<EditableCells>>,
	marked: Query<Entity, With<EditableCell>>,
	grid: TableGrid,
	tree: RenderTreeQuery,
	nodes: Query<(Has<Element>, Has<Value>)>,
	attributes: Query<&Attributes>,
	names: Query<(&Attribute, Has<Derived>)>,
	mut commands: Commands,
) {
	if !changes.any() || (declared.is_empty() && marked.is_empty()) {
		return;
	}
	// the cell's `contenteditable`, and whether it is derived
	let attribute_of = |cell: Entity| {
		attributes.get(cell).ok()?.iter().find_map(|attribute| {
			let (name, is_derived) = names.get(attribute).ok()?;
			(name.as_str() == EditableCell::ATTRIBUTE)
				.then_some((attribute, is_derived))
		})
	};
	// one run of text at most, so what is typed has one place to go
	let is_plain_text = |cell: Entity| {
		let mut texts = 0;
		tree.iter_descendants_inclusive_depth_first(cell)
			.skip(1)
			.filter_map(|entity| nodes.get(entity).ok())
			.all(|(is_element, is_text)| {
				texts += is_text as usize;
				!is_element && texts <= 1
			})
	};
	let mut editable = HashSet::<Entity>::default();
	for root in declared.iter() {
		for table in tree
			.iter_descendants_inclusive_depth_first(root)
			.filter(|entity| grid.is_table(*entity))
		{
			for cell in grid.cells(table) {
				// its own mark says nothing of what its author locked
				let locked = match attribute_of(cell.entity) {
					Some((_, true)) => tree
						.visual_parent(cell.entity)
						.is_some_and(|parent| grid.is_locked(parent)),
					_ => grid.is_locked(cell.entity),
				};
				if !locked && is_plain_text(cell.entity) {
					editable.insert(cell.entity);
				}
			}
		}
	}
	for cell in marked.iter().filter(|cell| !editable.contains(cell)) {
		commands
			.entity(cell)
			.try_remove::<(EditableCell, Focusable, Focus)>();
		if let Some((attribute, true)) = attribute_of(cell) {
			commands.entity(attribute).try_despawn();
		}
	}
	for cell in editable {
		if marked.contains(cell) {
			continue;
		}
		commands.entity(cell).try_insert(EditableCell);
		if attribute_of(cell).is_none() {
			commands.spawn((
				AttributeOf::new(cell),
				Attribute::new(EditableCell::ATTRIBUTE),
				Value::str(EditableCell::PLAIN_TEXT),
				Derived,
			));
		}
	}
}
