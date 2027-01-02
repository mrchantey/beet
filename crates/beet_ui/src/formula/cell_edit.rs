//! Typing into a table's cell: what it holds while the focus is in it, and
//! what it becomes when the focus leaves.
use super::editable_cells::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Lets a person type into the cells an [`EditableCells`] declares.
///
/// Focusing a cell shows its source, `=` and all, and leaving it commits what
/// was typed: text led by `=` is the cell's formula, any other its text,
/// written through to the record it is bound to. `Enter` commits and moves
/// down a row, and `Escape` puts back what was there. The same on every
/// surface, a terminal's keys or a browser's own editing only writing the
/// [draft](CellEdit::text).
#[derive(Default)]
pub struct CellEditPlugin;

impl Plugin for CellEditPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<EditableCells>()
			.add_observer(begin_edit)
			.add_observer(end_edit)
			.add_systems(
				RecordSync,
				(
					mark_editable_cells
						.after(RecordSyncSet::Seed)
						.before(RecordSyncSet::Write),
					show_what_is_wrong
						.after(FormulaSet)
						.before(RecordSyncSet::Write),
				),
			);
		#[cfg(all(feature = "style", feature = "serde"))]
		{
			app.install_types::<(IntentTokensPlugin, CellIntents)>()
				.add_observer(commit_by_intent)
				.add_observer(reset_by_intent);
			app.world_mut()
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules([cell_bindings()]);
		}
	}
}

/// How a key ends the line typed in a cell.
#[cfg(all(feature = "style", feature = "serde"))]
#[derive(Debug, Clone, Copy)]
pub enum CellKey {
	/// Commits it and moves down a row.
	Commit,
	/// Puts back what was there.
	Reset,
}

#[cfg(all(feature = "style", feature = "serde"))]
crate::intent_table! {
	/// The intents of a cell being typed in, its keys on every surface.
	pub CellIntents: CellKey {
		/// Commits the cell being typed in and moves down a row.
		CommitCell, "commit-cell", CellKey::Commit, "Enter";
		/// Puts back what the cell being typed in held.
		ResetCell, "reset-cell", CellKey::Reset, "Escape";
	}
}

/// The keys of [`CellIntents`] in a focused [`EditableCell`].
#[cfg(all(feature = "style", feature = "serde"))]
fn cell_bindings() -> Rule {
	CellIntents::bind(
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::state(ElementState::Focused),
				Selector::attribute(
					EditableCell::ATTRIBUTE,
					Some(Value::str(EditableCell::PLAIN_TEXT)),
				),
			]))
			.with_origin(RuleOrigin::UserAgent),
	)
}

/// A cell being typed in, on an [`EditableCell`] while it holds the
/// [`Focus`].
///
/// What is typed is a draft: formulas read the cell as it was until it is
/// committed, and a formula worked out meanwhile leaves the draft alone.
#[derive(Debug, Component, Get)]
pub struct CellEdit {
	/// The cell's text node, whose [`Value`] is the draft.
	text: Entity,
	/// What the draft began as: the cell's formula, else its text.
	source: SmolStr,
	/// What the cell held as its text.
	committed: Value,
}

/// The one text node of a cell, and whether a field is bound to it.
type CellText = (&'static mut Value, Option<&'static FieldRef>);
/// What tells a text node from an element's value and an attribute.
type IsText = (Without<Element>, Without<Attribute>);

/// What a cell's draft becomes.
enum Commit {
	/// What it was.
	Unchanged,
	/// The cell's formula.
	Formula(SmolStr),
	/// The cell's text.
	Text(Value),
}

/// Observer: a cell taking the focus shows its source to be typed over.
fn begin_edit(
	ev: On<Insert<Focus>>,
	cells: Query<Option<&Formula>, (With<EditableCell>, Without<CellEdit>)>,
	tree: RenderTreeQuery,
	mut texts: Query<CellText, IsText>,
	mut commands: Commands,
) {
	let cell = ev.entity;
	let Ok(formula) = cells.get(cell) else {
		return;
	};
	let text = tree
		.iter_descendants_inclusive_depth_first(cell)
		.find(|entity| texts.contains(*entity));
	let (text, committed) = match text {
		Some(text) => (text, texts.get(text).unwrap().0.clone()),
		// an empty cell has no text node to type in
		None => (
			commands.spawn((Value::str(""), ChildOf(cell))).id(),
			Value::str(""),
		),
	};
	let source = match (formula, &committed) {
		(Some(formula), _) => html_ext::typed_formula(formula.source()),
		(None, Value::Null) => SmolStr::default(),
		(None, committed) => committed.to_string().into(),
	};
	if let Ok((mut draft, field)) = texts.get_mut(text) {
		draft.set_if_neq(Value::Str(source.clone()));
		if field.is_some() {
			commands.entity(text).insert(WriteHeld);
		}
	}
	commands.entity(cell).insert(CellEdit {
		text,
		source,
		committed,
	});
}

/// Observer: a cell losing the focus commits its draft at once, so whatever
/// took the focus reads what was typed.
fn end_edit(
	ev: On<Remove<Focus>>,
	edits: Query<(&CellEdit, Has<Formula>)>,
	mut texts: Query<CellText, IsText>,
	synced: Query<&SyncedValue>,
	mut formulas: Query<&mut Formulas>,
	mut elements: ElementQueryMut,
	mut records: RecordQuery,
	mut commands: Commands,
) -> Result {
	let cell = ev.entity;
	let Ok((edit, is_formula)) = edits.get(cell) else {
		return OK;
	};
	commands.entity(cell).try_remove::<CellEdit>();
	let Ok((mut text, field)) = texts.get_mut(edit.text) else {
		return OK;
	};
	let draft = SmolStr::from(text.to_string());
	let mut document = formulas
		.iter_mut()
		.find(|formulas| formulas.value(cell).is_some());
	let is_computed = document
		.as_ref()
		.is_some_and(|formulas| formulas.is_column_computed(cell));
	let commit = if draft == edit.source {
		Commit::Unchanged
	} else if html_ext::is_formula(&draft) {
		Commit::Formula(draft)
	} else if is_computed && !draft.trim().is_empty() {
		// its column computes every cell with no formula of its own
		Commit::Formula(FormulaValue::read(&draft).map_or_else(
			|_| FormulaValue::Text(draft.clone()).to_source(),
			|value| value.to_source(),
		))
	} else {
		match field {
			None => Commit::Text(Value::Str(draft)),
			// what the field cannot hold is no edit of it
			Some(field) => records
				.field_value(edit.text, field)?
				.xmap(|current| retype(current, &draft))
				.map_or(Commit::Unchanged, Commit::Text),
		}
	};
	match commit {
		// the answer is written again, whatever it is by now
		Commit::Unchanged if is_formula => {
			if let Some(document) = &mut document {
				document.rewrite(cell);
			}
		}
		Commit::Unchanged => {
			text.set_if_neq(edit.committed.clone());
			commands.entity(edit.text).try_remove::<WriteHeld>();
		}
		// its answer takes the draft's place, and releases a held write
		Commit::Formula(source) => {
			if let Ok(mut element) = elements.get_mut(cell) {
				element.set_attribute(html_ext::FORMULA_ATTRIBUTE, source);
			}
		}
		Commit::Text(value) => {
			if let Ok(mut element) = elements.get_mut(cell) {
				element.remove_attribute(html_ext::FORMULA_ATTRIBUTE);
			}
			// changed even where the draft already reads so, for what reads
			// the cell to read it again
			*text = value;
			if is_computed && let Some(document) = &mut document {
				document.rewrite(cell);
			} else {
				commands.entity(edit.text).try_remove::<WriteHeld>();
				if let Some(field) = field {
					records.write_back(
						edit.text,
						field,
						&text,
						synced.get(edit.text).ok(),
					)?;
				}
			}
		}
	}
	OK
}

/// `draft` as the kind of value `current` is, `None` where it reads as none.
fn retype(mut current: Value, draft: &str) -> Option<Value> {
	match current {
		Value::Bool(_) => match FormulaValue::read(draft) {
			Ok(FormulaValue::Bool(value)) => Some(Value::Bool(value)),
			_ => None,
		},
		_ => {
			current.edit_text(|text| *text = draft.trim().into()).ok()?;
			Some(current)
		}
	}
}

/// Finds where the focus goes from a cell being typed in.
#[cfg(any(all(feature = "style", feature = "serde"), test))]
#[derive(SystemParam)]
pub(crate) struct CellFocusQuery<'w, 's> {
	grid: TableGrid<'w, 's>,
	editable: Query<'w, 's, (), With<EditableCell>>,
}

#[cfg(any(all(feature = "style", feature = "serde"), test))]
impl CellFocusQuery<'_, '_> {
	/// The next cell down `cell`'s column a person may type in.
	pub fn below(&self, cell: Entity) -> Option<Entity> {
		let (table, place) = self.grid.locate(cell)?;
		let below = place.start.y + place.span.y;
		self.grid
			.cells(table)
			.into_iter()
			.filter(|next| next.start.y >= below)
			.filter(|next| {
				next.contains(UVec2::new(place.start.x, next.start.y))
			})
			.map(|next| next.entity)
			.find(|next| self.editable.contains(*next))
	}
}

/// Writes the draft of a cell being typed in.
#[cfg(any(
	all(feature = "style", feature = "serde"),
	target_arch = "wasm32",
	test
))]
#[derive(SystemParam)]
pub(crate) struct CellDraftQuery<'w, 's> {
	edits: Query<'w, 's, &'static CellEdit>,
	texts: Query<'w, 's, CellText, IsText>,
}

#[cfg(any(
	all(feature = "style", feature = "serde"),
	target_arch = "wasm32",
	test
))]
impl CellDraftQuery<'_, '_> {
	/// Makes `draft` what is typed in `cell`.
	pub fn type_draft(&mut self, cell: Entity, draft: &str) {
		if let Ok(edit) = self.edits.get(cell)
			&& let Ok((mut text, _)) = self.texts.get_mut(edit.text)
		{
			text.set_if_neq(Value::str(draft));
		}
	}

	/// Puts back what `cell`'s draft began as, still being typed in.
	pub fn reset(&mut self, cell: Entity) {
		if let Ok(edit) = self.edits.get(cell) {
			let source = edit.source.clone();
			self.type_draft(cell, &source);
		}
	}
}

/// Observer: [`CommitCell`] ends the line typed in the cell claiming it, its
/// focus moving to the cell below, or leaving the last row's. What activates an
/// element, ie a board's front button, does the same.
#[cfg(all(feature = "style", feature = "serde"))]
fn commit_by_intent(
	ev: On<IntentEdge>,
	edits: Query<(), With<CellEdit>>,
	cells: CellFocusQuery,
	mut commands: Commands,
) {
	let commits = ev.is::<Activate>()
		|| matches!(CellIntents::asked(&ev), Some(CellKey::Commit));
	if !ev.pressed || !commits || !edits.contains(ev.entity) {
		return;
	}
	match cells.below(ev.entity) {
		Some(below) => commands.trigger(RequestFocus { entity: below }),
		None => {
			commands.entity(ev.entity).remove::<Focus>();
		}
	}
}

/// Observer: [`ResetCell`] puts back what the cell claiming it held.
#[cfg(all(feature = "style", feature = "serde"))]
fn reset_by_intent(ev: On<IntentEdge>, mut drafts: CellDraftQuery) {
	if ev.pressed && matches!(CellIntents::asked(&ev), Some(CellKey::Reset)) {
		drafts.reset(ev.entity);
	}
}

/// What is wrong with the cell being typed in, said under its table, since a
/// `title` shows only to a mouse.
#[derive(Debug, Component)]
#[relationship(relationship_target = CellReason)]
struct CellReasonOf(Entity);

#[derive(Debug, Component)]
#[relationship_target(relationship = CellReasonOf, linked_spawn)]
struct CellReason(Vec<Entity>);

/// System: a focused cell whose formula is in error says why, for as long as
/// both are so.
fn show_what_is_wrong(
	edits: Query<(Entity, Option<&CellReason>), With<CellEdit>>,
	stale: Query<(&CellReason, Entity), Without<CellEdit>>,
	formulas: Query<&Formulas>,
	grid: TableGrid,
	parents: Query<(&ChildOf, &Children)>,
	holders: Query<&Children>,
	texts: Query<&Value, IsText>,
	mut commands: Commands,
) {
	for (reason, _) in stale.iter() {
		for entity in reason.iter() {
			commands.entity(entity).try_despawn();
		}
	}
	for (cell, shown) in edits.iter() {
		let error = formulas
			.iter()
			.find_map(|formulas| formulas.answer_of(cell))
			.and_then(|answer| answer.as_ref().err())
			.map(ToString::to_string);
		let shown = shown.and_then(|reason| reason.iter().next());
		match (error, shown) {
			(None, None) => {}
			(None, Some(shown)) => commands.entity(shown).try_despawn(),
			(Some(error), Some(shown)) => {
				for text in holders.get(shown).into_iter().flatten() {
					if texts
						.get(*text)
						.is_ok_and(|text| text.to_string() != error)
					{
						commands.entity(*text).insert(Value::str(&error));
					}
				}
			}
			(Some(error), None) => {
				let Some((table, _)) = grid.locate(cell) else {
					continue;
				};
				let Ok((parent, _)) = parents.get(table) else {
					continue;
				};
				let parent = parent.parent();
				let index = holders
					.get(parent)
					.ok()
					.and_then(|children| {
						children.iter().position(|child| child == table)
					})
					.map_or(0, |index| index + 1);
				let reason = commands
					.spawn((
						Element::new("output"),
						Derived,
						CellReasonOf(cell),
						children![Value::str(error)],
					))
					.id();
				commands.entity(parent).insert_children(index, &[reason]);
			}
		}
	}
}

#[cfg(all(test, feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	const EXPENSES: &str = "| Item | Price | Qty | Cost |\n|---|---|---|---|\n\
		| Beets | 2.50 | 4 | =Price * Qty |\n\
		| **Vinegar** | 3 | 1 | |\n";

	/// The world of the document `source`, every table's cells a person's to
	/// type in.
	fn editable(media_type: MediaType, source: &str) -> World {
		let mut world =
			(TemplatePlugin, RecordPlugin, ParsePlugin).into_world();
		let root = world.spawn_empty().id();
		ParseContext::new(
			&mut world.entity_mut(root),
			&MediaBytes::new_str(media_type, source),
		)
		.parse()
		.unwrap();
		world.entity_mut(root).insert(EditableCells);
		RecordSync::settle(&mut world);
		world
	}

	/// The cell at `slot` of the first table.
	fn cell(world: &mut World, slot: &str) -> Entity {
		let slot = A1Reference::parse(slot).unwrap().0;
		world.with_state::<(TableGrid, ElementQuery), _>(|(grid, elements)| {
			let table = elements
				.iter()
				.find(|element| element.tag() == "table")
				.unwrap()
				.entity;
			grid.cell(table, slot).unwrap().entity
		})
	}

	fn text(world: &mut World, slot: &str) -> String {
		let cell = cell(world, slot);
		world.with_state::<DocumentText, _>(|text| text.own_text(cell))
	}

	fn attribute(world: &mut World, slot: &str, key: &str) -> Option<String> {
		let cell = cell(world, slot);
		world.with_state::<ElementQuery, _>(|elements| {
			let view = elements.get(cell).unwrap();
			view.attribute(key)
				.map(|attribute| attribute.value.to_string())
		})
	}

	fn focus(world: &mut World, slot: &str) {
		let cell = cell(world, slot);
		world.entity_mut(cell).insert(Focus);
		RecordSync::settle(world);
	}

	fn draft(world: &mut World, slot: &str, draft: &str) {
		let cell = cell(world, slot);
		world.with_state::<CellDraftQuery, _>(|mut drafts| {
			drafts.type_draft(cell, draft);
		});
		RecordSync::settle(world);
	}

	fn leave(world: &mut World, slot: &str) {
		let cell = cell(world, slot);
		world.entity_mut(cell).remove::<Focus>();
		RecordSync::settle(world);
	}

	/// Types `text` over the cell at `slot`, from the focus to the blur.
	fn type_in(world: &mut World, slot: &str, text: &str) {
		focus(world, slot);
		draft(world, slot, text);
		leave(world, slot);
	}

	/// A cell of plain text is a host of its own, one of anything more is
	/// not, nor one its author locked.
	#[beet_core::test]
	fn plain_unlocked_cells_are_typed_in() {
		let mut world = editable(MediaType::Markdown, EXPENSES);
		for (slot, expected) in [
			("A2", Some("plaintext-only")),
			("D2", Some("plaintext-only")),
			("D3", Some("plaintext-only")),
			("A3", None),
		] {
			attribute(&mut world, slot, "contenteditable")
				.as_deref()
				.xpect_eq(expected);
		}
		let mut world = editable(
			MediaType::Html,
			r#"<table>
				<tr contenteditable="false"><td>a</td>
				<td contenteditable="true">b</td></tr>
				<tr><td contenteditable="false">c</td><td>d</td></tr>
			</table>"#,
		);
		for (slot, expected) in
			[("A1", false), ("B1", true), ("A2", false), ("B2", true)]
		{
			let cell = cell(&mut world, slot);
			world
				.entity(cell)
				.contains::<EditableCell>()
				.xpect_eq(expected);
		}
	}

	/// Focus shows the formula, a blur its answer, and nothing typed changes
	/// nothing.
	#[beet_core::test]
	fn the_focus_shows_the_source() {
		let mut world = editable(MediaType::Markdown, EXPENSES);
		let world = &mut world;
		text(world, "D2").xpect_eq("10");
		focus(world, "D2");
		text(world, "D2").xpect_eq("=Price * Qty");
		leave(world, "D2");
		text(world, "D2").xpect_eq("10");
		focus(world, "B2");
		text(world, "B2").xpect_eq("2.50");
		leave(world, "B2");
		text(world, "B2").xpect_eq("2.50");
	}

	/// A draft is nobody's until it is committed, then text led by `=` is
	/// the cell's formula and any other its text.
	#[beet_core::test]
	fn a_blur_commits_the_draft() {
		let mut world = editable(MediaType::Markdown, EXPENSES);
		let world = &mut world;
		focus(world, "B2");
		draft(world, "B2", "5");
		text(world, "D2").xpect_eq("10");
		leave(world, "B2");
		text(world, "D2").xpect_eq("20");

		type_in(world, "D3", "=Price * Qty");
		text(world, "D3").xpect_eq("3");
		attribute(world, "D3", "data-formula")
			.xpect_eq(Some("=Price * Qty".to_string()));

		type_in(world, "D2", "free");
		text(world, "D2").xpect_eq("free");
		attribute(world, "D2", "data-formula").xpect_none();
	}

	/// A recalculation while a formula is typed over leaves the draft alone,
	/// and the blur shows the answer as it is by then.
	#[beet_core::test]
	fn a_recalculation_leaves_the_draft() {
		let mut world = editable(MediaType::Markdown, EXPENSES);
		let world = &mut world;
		focus(world, "D2");
		draft(world, "D2", "=Price *");
		let price = cell(world, "B2");
		let price = world.get::<Children>(price).unwrap()[0];
		world.entity_mut(price).insert(Value::str("3"));
		RecordSync::settle(world);
		text(world, "D2").xpect_eq("=Price *");
		draft(world, "D2", "=Price * Qty");
		leave(world, "D2");
		text(world, "D2").xpect_eq("12");
	}

	/// Resetting puts back the source, still being typed in.
	#[beet_core::test]
	fn a_reset_puts_back_the_source() {
		let mut world = editable(MediaType::Markdown, EXPENSES);
		let world = &mut world;
		focus(world, "D2");
		draft(world, "D2", "oops");
		let cost = cell(world, "D2");
		world.with_state::<CellDraftQuery, _>(|mut drafts| drafts.reset(cost));
		text(world, "D2").xpect_eq("=Price * Qty");
		leave(world, "D2");
		text(world, "D2").xpect_eq("10");
	}

	/// The caret of a cell typed in is on the letter it goes before, and its
	/// column is no wider or narrower for it.
	#[cfg(feature = "keyboard")]
	#[beet_core::test]
	fn paints_its_caret() {
		use crate::style::DecorationLine;
		use bevy::math::UVec2;
		let mut world = (CharcellPlugin, |app: &mut App| {
			app.install_types::<(TemplatePlugin, RecordPlugin, ParsePlugin)>();
		})
			.into_world();
		let surface = world
			.spawn(Buffer::new(UVec2::new(50, 10)).into_double_buffer())
			.id();
		let root = world.spawn(ChildOf(surface)).id();
		ParseContext::new(
			&mut world.entity_mut(root),
			&MediaBytes::new_str(MediaType::Markdown, EXPENSES),
		)
		.parse()
		.unwrap();
		world.entity_mut(root).insert(EditableCells);
		RecordSync::settle(&mut world);
		focus(&mut world, "A2");
		// the painted page, and the letter underlined in it
		let paint = |world: &mut World| {
			world.run_schedule(PostParseTree);
			let buffer = world.get::<DoubleBuffer>(surface).unwrap();
			let buffer = buffer.current_buffer();
			let underlined = (0..50)
				.flat_map(|x| (0..10).map(move |y| UVec2::new(x, y)))
				.filter_map(|pos| buffer.get(pos))
				.find(|cell| {
					cell.style.decoration_line == DecorationLine::underline()
				})
				.and_then(|cell| cell.symbol.clone())
				.map(|symbol| symbol.to_string());
			(buffer.render_plain(), underlined)
		};
		let cell = cell(&mut world, "A2");
		let size = |world: &World| world.get::<IntrinsicSize>(cell).unwrap().0;
		let (at_end, _) = paint(&mut world);
		at_end.as_str().xpect_contains("Beets▏");
		let at_end_size = size(&world);
		world.entity_mut(cell).insert(TextCaret::new("Beets", 2));
		let (within, letter) = paint(&mut world);
		letter.xpect_eq(Some("e".into()));
		within.xpect_eq(at_end.replace('▏', ""));
		size(&world).xpect_eq(at_end_size);
	}

	/// The line a key ends goes on in the next row's cell a person may type
	/// in.
	#[beet_core::test]
	fn below_skips_what_is_not_typed_in() {
		let mut world = editable(
			MediaType::Html,
			"<table><tr><td>a</td></tr><tr><td><b>b</b></td></tr>\
			 <tr><td>c</td></tr></table>",
		);
		let world = &mut world;
		let (first, last) = (cell(world, "A1"), cell(world, "A3"));
		world
			.with_state::<CellFocusQuery, _>(|cells| {
				(cells.below(first), cells.below(last))
			})
			.xpect_eq((Some(last), None));
	}

	/// A column's formula is typed over in one cell, by a value or a formula
	/// of its own, and an empty one computes the column's again.
	#[beet_core::test]
	fn a_cell_overrides_its_column() {
		let mut world = editable(
			MediaType::Html,
			r#"<table><col><col data-formula="=Price * 2">
			<thead><tr><th>Price</th><th>Double</th></tr></thead>
			<tbody><tr><td>4</td><td></td></tr></tbody></table>"#,
		);
		let world = &mut world;
		text(world, "B2").xpect_eq("8");
		for (typed, shown) in
			[("9", "9"), ("half \"off\"", "half \"off\""), ("", "8")]
		{
			type_in(world, "B2", typed);
			text(world, "B2").xpect_eq(shown);
		}
	}

	/// A cell bound to a field writes it when the blur commits, as the kind
	/// of value the field holds, which refuses what it cannot be.
	#[beet_core::test]
	fn a_bound_cell_writes_its_field() {
		let mut world =
			(TemplatePlugin, RecordPlugin, ParsePlugin).into_world();
		let root = world
			.spawn((
				Record::inline(value!({ "price": 4i64 })),
				EditableCells,
				rsx! {
					<table><tr>
						<td>{(Value::default(), FieldRef::new("price"))}</td>
						<td data-formula="A1 * 2"/>
					</tr></table>
				},
			))
			.id();
		RecordSync::settle(&mut world);
		let world = &mut world;
		let price = |world: &World| {
			world.get::<Record>(root).unwrap().value["price"].clone()
		};
		text(world, "B1").xpect_eq("8");
		focus(world, "A1");
		draft(world, "A1", "5");
		price(world).xpect_eq(Value::Int(4));
		leave(world, "A1");
		price(world).xpect_eq(Value::Int(5));
		text(world, "B1").xpect_eq("10");
		type_in(world, "A1", "five");
		price(world).xpect_eq(Value::Int(5));
		text(world, "A1").xpect_eq("5");
	}

	/// A focused cell's error says why under its table, until it is mended
	/// or left.
	#[beet_core::test]
	fn a_focused_error_says_why() {
		let mut world = editable(MediaType::Markdown, EXPENSES);
		let world = &mut world;
		let said = |world: &mut World| {
			world.with_state::<(ElementQuery, DocumentText), _>(
				|(elements, text)| {
					elements
						.iter()
						.find(|element| element.tag() == "output")
						.map(|element| text.own_text(element.entity))
				},
			)
		};
		type_in(world, "D2", "=Pric * Qty");
		text(world, "D2").xpect_eq("#NAME?");
		said(world).xpect_none();
		focus(world, "D2");
		said(world).unwrap().xpect_contains("Pric");
		leave(world, "D2");
		said(world).xpect_none();
	}
}
