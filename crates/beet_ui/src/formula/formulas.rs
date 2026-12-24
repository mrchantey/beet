//! The formulas of a document: found, ordered by what each reads, and worked
//! out again as what they read changes.
use super::formula_table::FormulaCell;
use super::formula_table::FormulaTable;
use super::linked_formula::LinkedFormula;
use super::linked_formula::SharedAnswers;
use super::workbook_formula::WorkbookFormula;
use super::*;
use crate::prelude::*;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;

/// Works out the formulas of every document's tables, each pass of the
/// [`RecordSync`] schedule: after the records it reads are in the tree, and
/// before a cell bound to a field is written to its record. A [`RecordPlugin`]
/// runs that schedule.
#[derive(Default)]
pub struct FormulaPlugin;

impl Plugin for FormulaPlugin {
	fn build(&self, app: &mut App) {
		app.add_systems(
			RecordSync,
			(calculate_formulas, write_answers)
				.chain()
				.in_set(FormulaSet)
				.after(RecordSyncSet::Seed)
				.before(RecordSyncSet::Write),
		);
	}
}

/// The systems of [`RecordSync`] that work formulas out and write what they
/// answer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub(super) struct FormulaSet;

/// A table cell that computes: its own `data-formula`, else its column's.
///
/// Derived, so never saved: the attribute is the formula, and the cell's text
/// its answer.
#[derive(Debug, Clone, PartialEq, Eq, Component, Get)]
pub struct Formula {
	/// The formula as written.
	source: SmolStr,
	/// The element whose attribute holds it, the cell or its column's `col`.
	author: Entity,
}

/// The formulas of a document, on its root: every table they can read, with
/// its cells' values, and the order they are worked out in.
#[derive(Debug, Default, Component)]
pub struct Formulas {
	tables: Vec<FormulaTable>,
	/// Every cell's table and place in it.
	cells: HashMap<Entity, (usize, usize)>,
	formulas: Vec<FormulaNode>,
	/// The formulas by the column they are in, each column's by row.
	columns: HashMap<(usize, u32), Vec<(u32, usize)>>,
	/// The formulas in the order they compute, those on a circle left out.
	order: Vec<usize>,
	/// The cells whose text is yet to say what they answer.
	unwritten: Vec<usize>,
	/// Whether a cell naming a row or a column has a new answer, so what the
	/// names find may have changed.
	is_stale: bool,
}

/// One formula of a document.
#[derive(Debug)]
struct FormulaNode {
	linked: Arc<LinkedFormula>,
	formula: Formula,
	table: usize,
	/// Its cell's place in its table.
	cell: usize,
	/// The slot its cell starts at.
	slot: UVec2,
}

/// The slots of a document whose values changed, by table and column.
#[derive(Debug, Default)]
struct ChangedSlots(HashMap<(usize, u32), BTreeSet<u32>>);

impl ChangedSlots {
	fn insert(&mut self, table: usize, slot: UVec2) {
		self.0.entry((table, slot.x)).or_default().insert(slot.y);
	}

	fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Whether any slot of `slots` changed.
	fn intersects(&self, table: usize, slots: URect) -> bool {
		(slots.min.x..=slots.max.x).any(|column| {
			self.0.get(&(table, column)).is_some_and(|rows| {
				rows.range(slots.min.y..=slots.max.y).next().is_some()
			})
		})
	}
}

impl Formulas {
	/// Whether no table holds a formula.
	pub fn is_empty(&self) -> bool { self.formulas.is_empty() }

	/// What the formula of `cell` answers, `None` for a cell of none.
	pub fn answer_of(&self, cell: Entity) -> Option<&FormulaResult> {
		let (table, cell) = *self.cells.get(&cell)?;
		let cell = &self.tables[table].cells[cell];
		cell.formula.map(|_| &cell.value)
	}

	/// What `cell` holds, or for a formula its answer, `None` for no cell of
	/// this document's tables.
	pub fn value(&self, cell: Entity) -> Option<&FormulaResult> {
		let (table, cell) = *self.cells.get(&cell)?;
		Some(&self.tables[table].cells[cell].value)
	}

	/// Whether `cell` computes its column's formula where it has none of its
	/// own.
	pub(super) fn is_column_computed(&self, cell: Entity) -> bool {
		self.cells.get(&cell).is_some_and(|(table, cell)| {
			let table = &self.tables[*table];
			let slot = table.cells[*cell].place.start;
			table.column_formula(slot).is_some()
		})
	}

	/// Has `cell` say its formula's answer again, its text written over since.
	pub(super) fn rewrite(&mut self, cell: Entity) {
		if let Some((table, cell)) = self.cells.get(&cell)
			&& let Some(formula) = self.tables[*table].cells[*cell].formula
		{
			self.unwritten.push(formula);
		}
	}

	/// The formula of `cell` as a workbook writes it, without the `=`: its own
	/// text where that says the same there, else its names as slots, and
	/// `None` where a workbook has no formula saying the same. `sheets` is the
	/// name of the sheet each table writes as.
	pub fn workbook_formula(
		&self,
		cell: Entity,
		sheets: &HashMap<Entity, SmolStr>,
	) -> Option<String> {
		let (table, cell) = *self.cells.get(&cell)?;
		let node = &self.formulas[self.tables[table].cells[cell].formula?];
		let sheets = self
			.tables
			.iter()
			.map(|table| sheets.get(&table.entity).cloned())
			.collect::<Vec<_>>();
		let writer = WorkbookFormula {
			tables: &self.tables,
			sheets: &sheets,
			own: table,
			row: node.slot.y,
		};
		match writer.is_verbatim(&node.linked) {
			true => {
				let source = node.formula.source.trim();
				Some(source.strip_prefix('=').unwrap_or(source).to_string())
			}
			false => writer.write(&node.linked.expr),
		}
	}

	/// Links the formulas of `tables`, none worked out yet.
	fn link(mut tables: Vec<FormulaTable>) -> Self {
		// a total ends its table's body, so which rows are the body's is
		// known only once every formula says what it folds
		let mut linked = FormulaLinks::default();
		for index in 0..tables.len() {
			if tables[index].has_tfoot {
				continue;
			}
			let footer_row = tables[index]
				.cells
				.iter()
				.filter(|cell| cell.place.start.y >= tables[index].header_rows)
				.filter(|cell| {
					cell.source.as_ref().is_some_and(|source| {
						linked
							.link(&tables, index, source)
							.is_total(cell.place.start.x)
					})
				})
				.map(|cell| cell.place.start.y)
				.min();
			tables[index].footer_row =
				footer_row.unwrap_or(tables[index].size.y);
		}
		let mut linked = FormulaLinks::default();
		let mut formulas = Vec::new();
		let mut columns = HashMap::<_, Vec<_>>::default();
		for table_index in 0..tables.len() {
			for cell_index in 0..tables[table_index].cells.len() {
				let table = &tables[table_index];
				let cell = &table.cells[cell_index];
				let slot = cell.place.start;
				// a column's own formula fills its body, but for a cell with
				// one of its own
				let formula = match &cell.source {
					Some(source) => Some((cell.place.entity, source.clone())),
					None => table.column_formula(slot).cloned(),
				};
				let Some((author, source)) = formula else {
					continue;
				};
				let linked = linked.link(&tables, table_index, &source);
				let index = formulas.len();
				columns
					.entry((table_index, slot.x))
					.or_default()
					.push((slot.y, index));
				tables[table_index].cells[cell_index].formula = Some(index);
				formulas.push(FormulaNode {
					linked,
					formula: Formula { source, author },
					table: table_index,
					cell: cell_index,
					slot,
				});
			}
		}
		let mut this = Self {
			cells: tables
				.iter()
				.enumerate()
				.flat_map(|(table, read)| {
					read.cells.iter().enumerate().map(move |(cell, read)| {
						(read.place.entity, (table, cell))
					})
				})
				.collect(),
			tables,
			formulas,
			columns,
			..default()
		};
		this.find_order();
		this
	}

	/// Orders the formulas so each computes after what it reads, by Tarjan's
	/// strongly connected components, its stack held here so a chain of any
	/// length is walked. A component of several formulas, or one that reads
	/// itself, is a circle, whose cells say so and never compute.
	///
	/// A run of slots many formulas read, ie a column each row takes its share
	/// of, is a node of its own between them and the formulas in it.
	fn find_order(&mut self) {
		const UNSEEN: usize = usize::MAX;
		let count = self.formulas.len();
		let mut regions = FormulaRegions::default();
		let mut seen = vec![UNSEEN; count];
		let mut lowest = vec![0; count];
		let mut is_open = vec![false; count];
		let mut open = Vec::new();
		let mut next = 0;
		let mut order = Vec::with_capacity(count);
		let mut circles = Vec::new();
		for root in 0..count {
			if seen[root] != UNSEEN {
				continue;
			}
			let mut walk = vec![(root, regions.read_by(self, root), false)];
			while let Some((formula, reads, reads_itself)) = walk.last_mut() {
				let formula = *formula;
				if seen[formula] == UNSEEN {
					seen[formula] = next;
					lowest[formula] = next;
					next += 1;
					open.push(formula);
					is_open[formula] = true;
				}
				if let Some(read) = reads.pop() {
					// a run of slots met for the first time
					if read >= seen.len() {
						seen.resize(read + 1, UNSEEN);
						lowest.resize(read + 1, 0);
						is_open.resize(read + 1, false);
					}
					if read == formula {
						*reads_itself = true;
					} else if seen[read] == UNSEEN {
						walk.push((read, regions.read_by(self, read), false));
					} else if is_open[read] {
						lowest[formula] = lowest[formula].min(seen[read]);
					}
					continue;
				}
				// everything it reads is ordered
				let reads_itself = *reads_itself;
				walk.pop();
				if let Some((reader, ..)) = walk.last() {
					lowest[*reader] = lowest[*reader].min(lowest[formula]);
				}
				if lowest[formula] == seen[formula] {
					let start = open
						.iter()
						.rposition(|open| *open == formula)
						.unwrap_or(0);
					let mut component = open.split_off(start);
					for formula in &component {
						is_open[*formula] = false;
					}
					let is_circle = component.len() > 1 || reads_itself;
					component.retain(|node| *node < count);
					match is_circle {
						true => circles.push(component),
						false => order.extend(component),
					}
				}
			}
		}
		for circle in circles {
			self.close_circle(circle);
		}
		self.order = order;
	}

	/// Answers each formula of `circle` with the way it reads itself.
	fn close_circle(&mut self, circle: Vec<usize>) {
		/// The largest circle whose cells are each told their own way round.
		const EACH: usize = 32;
		/// The most cells of a way round that are named.
		const NAMED: usize = 8;
		let members = circle.iter().copied().collect::<HashSet<_>>();
		let error = |this: &Self, start: usize| {
			let mut names = this
				.way_round(start, &members)
				.into_iter()
				.map(|formula| {
					let node = &this.formulas[formula];
					this.tables[node.table].describe(node.slot)
				})
				.collect::<Vec<_>>();
			if names.len() > NAMED {
				names.splice(NAMED - 1..names.len() - 1, ["..".to_string()]);
			}
			FormulaError::new(
				FormulaErrorCode::Circle,
				format!("it reads itself, {}", names.join(" → ")),
			)
		};
		let shared = (circle.len() > EACH).then(|| error(self, circle[0]));
		let errors = circle
			.iter()
			.map(|formula| {
				shared.clone().unwrap_or_else(|| error(self, *formula))
			})
			.collect::<Vec<_>>();
		for (formula, error) in circle.into_iter().zip(errors) {
			self.store(formula, Err(error));
		}
	}

	/// The shortest way from `start` back to itself through `members`, both
	/// ends included.
	fn way_round(&self, start: usize, members: &HashSet<usize>) -> Vec<usize> {
		let mut came_from = HashMap::<usize, usize>::default();
		let mut pending = alloc::collections::VecDeque::from([start]);
		// a run of slots is walked for the first formula reading it alone
		let mut walked = HashSet::<(usize, UVec2, UVec2)>::default();
		while let Some(formula) = pending.pop_front() {
			let reads = self
				.reads(formula)
				.filter(|(table, slots)| {
					walked.insert((*table, slots.min, slots.max))
				})
				.flat_map(|(table, slots)| self.formulas_in(table, slots))
				.collect::<Vec<_>>();
			for read in reads {
				if read == start {
					let mut way = vec![start, formula];
					while let Some(before) = came_from.get(way.last().unwrap())
					{
						way.push(*before);
					}
					// a formula reading itself is both ends
					if formula != start {
						way.reverse();
					}
					return match way.last() == Some(&start) {
						true => way,
						false => [way, vec![start]].concat(),
					};
				}
				if members.contains(&read) && !came_from.contains_key(&read) {
					came_from.insert(read, formula);
					pending.push_back(read);
				}
			}
		}
		vec![start]
	}

	/// The slots `formula` reads, by table.
	fn reads(
		&self,
		formula: usize,
	) -> impl Iterator<Item = (usize, URect)> + '_ {
		let node = &self.formulas[formula];
		node.linked.reads(&self.tables, node.slot.y)
	}

	/// The formulas in `slots` of a table.
	fn formulas_in(&self, table: usize, slots: URect) -> Vec<usize> {
		(slots.min.x..=slots.max.x)
			.filter_map(|column| self.columns.get(&(table, column)))
			.flat_map(|rows| {
				let first = rows.partition_point(|(row, _)| *row < slots.min.y);
				rows[first..]
					.iter()
					.take_while(|(row, _)| *row <= slots.max.y)
					.map(|(_, formula)| *formula)
			})
			.collect()
	}

	/// Works out every formula.
	fn calculate_all(&mut self) {
		let shared = SharedAnswers::default();
		for index in 0..self.order.len() {
			let formula = self.order[index];
			self.store(formula, self.answer(formula, &shared));
		}
		self.unwritten = (0..self.formulas.len()).collect();
	}

	/// Works out the formulas reading a slot of `changed`, each marking its
	/// own changed where its answer is new.
	fn calculate(&mut self, mut changed: ChangedSlots) {
		if changed.is_empty() {
			return;
		}
		let shared = SharedAnswers::default();
		for index in 0..self.order.len() {
			let formula = self.order[index];
			let node = &self.formulas[formula];
			let reads_changed = node
				.linked
				.reads(&self.tables, node.slot.y)
				.any(|(table, slots)| changed.intersects(table, slots));
			if !reads_changed {
				continue;
			}
			if self.store(formula, self.answer(formula, &shared)) {
				let node = &self.formulas[formula];
				changed.insert(node.table, node.slot);
				self.unwritten.push(formula);
			}
		}
	}

	/// Keeps the answer of `formula`, answering whether it is a new one.
	fn store(&mut self, formula: usize, answer: FormulaResult) -> bool {
		let node = &self.formulas[formula];
		let table = &mut self.tables[node.table];
		let is_name = table.is_name(node.slot);
		let value = &mut table.cells[node.cell].value;
		if *value == answer {
			return false;
		}
		// names are found once the answers that are names are known
		self.is_stale |= is_name
			&& FormulaTable::name_of(value) != FormulaTable::name_of(&answer);
		*value = answer;
		true
	}

	/// The cell of `node`.
	fn entity(&self, node: &FormulaNode) -> Entity {
		self.tables[node.table].cells[node.cell].place.entity
	}

	fn answer(&self, formula: usize, shared: &SharedAnswers) -> FormulaResult {
		let node = &self.formulas[formula];
		// a blank answer and one of no text are one to whoever reads it
		match node
			.linked
			.answer(&self.tables, shared, node.table, node.slot.y)
		{
			Ok(FormulaValue::Text(text)) if text.is_empty() => {
				Ok(FormulaValue::Blank)
			}
			answer => answer,
		}
	}
}

/// The runs of slots formulas read, each numbered past the last formula.
#[derive(Default)]
struct FormulaRegions {
	regions: Vec<(usize, URect)>,
	indices: HashMap<(usize, UVec2, UVec2), usize>,
}

impl FormulaRegions {
	/// What `node` reads: of a formula the formulas in the lone slots it reads
	/// and the runs of slots, and of a run the formulas in it.
	fn read_by(&mut self, formulas: &Formulas, node: usize) -> Vec<usize> {
		let count = formulas.formulas.len();
		if let Some(region) = node.checked_sub(count) {
			let (table, slots) = self.regions[region];
			return formulas.formulas_in(table, slots);
		}
		let mut read = Vec::new();
		for (table, slots) in formulas.reads(node) {
			if slots.min == slots.max {
				read.extend(formulas.formulas_in(table, slots));
				continue;
			}
			let regions = &mut self.regions;
			let region = *self
				.indices
				.entry((table, slots.min, slots.max))
				.or_insert_with(|| {
					regions.push((table, slots));
					regions.len() - 1
				});
			read.push(count + region);
		}
		read
	}
}

/// The formulas linked so far, one for each text in each table.
#[derive(Default)]
struct FormulaLinks(HashMap<(usize, SmolStr), Arc<LinkedFormula>>);

impl FormulaLinks {
	fn link(
		&mut self,
		tables: &[FormulaTable],
		table: usize,
		source: &SmolStr,
	) -> Arc<LinkedFormula> {
		self.0
			.entry((table, source.clone()))
			.or_insert_with(|| {
				Arc::new(LinkedFormula::link(tables, table, source))
			})
			.clone()
	}
}

/// Reads a document's tables as formulas see them.
#[derive(SystemParam)]
struct FormulaReader<'w, 's> {
	grid: TableGrid<'w, 's>,
	text: DocumentText<'w, 's>,
	elements: ElementQuery<'w, 's>,
	tree: RenderTreeQuery<'w, 's>,
	values:
		Query<'w, 's, &'static Value, (Without<Element>, Without<Attribute>)>,
	edits: Query<'w, 's, &'static CellEdit>,
}

/// Where an entity is in its document.
struct FormulaPlace {
	/// The document's root.
	root: Entity,
	/// The table cell it is in or is, the innermost.
	cell: Option<Entity>,
	/// Whether it is part of a table and in none of its cells.
	is_structure: bool,
}

impl FormulaReader<'_, '_> {
	/// The formula `element`'s own attribute holds.
	fn source(&self, element: Entity) -> Option<SmolStr> {
		self.elements
			.get(element)
			.ok()?
			.attribute(html_ext::FORMULA_ATTRIBUTE)
			.map(|attribute| attribute.value.to_string())
			.filter(|source| !source.trim().is_empty())
			.map(Into::into)
	}

	fn is_tag(&self, entity: Entity, tag: &str) -> bool {
		self.elements
			.get(entity)
			.is_ok_and(|element| element.tag() == tag)
	}

	fn place(&self, entity: Entity) -> FormulaPlace {
		let mut place = FormulaPlace {
			root: entity,
			cell: None,
			is_structure: false,
		};
		for ancestor in self.tree.iter_ancestors_inclusive(entity) {
			place.root = ancestor;
			if place.cell.is_some() || place.is_structure {
				continue;
			}
			if let Ok(element) = self.elements.get(ancestor) {
				match element.tag() {
					"table" => place.is_structure = true,
					tag if TableGrid::is_cell_tag(tag) => {
						place.cell = Some(ancestor)
					}
					_ => {}
				}
			}
		}
		place
	}

	/// The tables of the document at `root`, in order.
	fn table_entities(&self, root: Entity) -> Vec<Entity> {
		self.tree
			.iter_descendants_inclusive_depth_first(root)
			.filter(|entity| self.is_tag(*entity, "table"))
			.collect()
	}

	/// The tables of the document at `root` as its formulas read them, or
	/// none where it holds no formula.
	fn tables(&self, root: Entity) -> Vec<FormulaTable> {
		let entities = self.table_entities(root);
		let has_formula = entities.iter().any(|table| {
			self.grid
				.cells(*table)
				.iter()
				.map(|cell| cell.entity)
				.chain(self.grid.columns(*table))
				.any(|entity| self.source(entity).is_some())
		});
		match has_formula {
			true => entities
				.into_iter()
				.map(|table| self.table(root, table))
				.collect(),
			false => Vec::new(),
		}
	}

	fn table(&self, root: Entity, entity: Entity) -> FormulaTable {
		let cells = self
			.grid
			.cells(entity)
			.into_iter()
			.map(|place| FormulaCell {
				value: self.value(place.entity),
				source: self.source(place.entity),
				place,
				formula: None,
			})
			.collect::<Vec<_>>();
		let mut table = FormulaTable::new(
			entity,
			self.grid.size(entity),
			self.grid.sections(entity),
			cells,
		);
		(table.name, table.is_worksheet) = self.name(root, entity);
		table.column_formulas = self
			.grid
			.columns(entity)
			.into_iter()
			.map(|column| self.source(column).map(|source| (column, source)))
			.collect();
		let mut headers = vec![SmolStr::default(); table.size.x as usize];
		if let Some(row) = table.header_rows.checked_sub(1) {
			for (column, header) in headers.iter_mut().enumerate() {
				if let Some(cell) =
					table.cell_at(UVec2::new(column as u32, row))
				{
					let cell = table.cells[cell].place.entity;
					*header = self
						.text
						.own_text(cell)
						.split_whitespace()
						.collect::<Vec<_>>()
						.join(" ")
						.into();
				}
			}
		}
		table.read_names(headers);
		table
	}

	/// What a formula calls `table`: its worksheet's name, else its
	/// caption's, else its `id`, and whether it is a worksheet.
	fn name(&self, root: Entity, table: Entity) -> (Option<SmolStr>, bool) {
		let attribute = |entity: Entity, key: &str| {
			self.elements
				.get(entity)
				.ok()?
				.attribute(key)
				.map(|attribute| SmolStr::from(attribute.value.to_string()))
				.filter(|name| !name.trim().is_empty())
		};
		let worksheet = self
			.tree
			.iter_ancestors_inclusive(table)
			.take_while(|ancestor| *ancestor != root)
			.chain([root])
			.find_map(|ancestor| attribute(ancestor, "data-worksheet"));
		let is_worksheet = worksheet.is_some();
		let name = worksheet
			.or_else(|| {
				self.tree
					.children(table)
					.find(|child| self.is_tag(*child, "caption"))
					.map(|caption| self.text.text(caption).trim().into())
					.filter(|caption: &SmolStr| !caption.is_empty())
			})
			.or_else(|| attribute(table, "id"));
		(name, is_worksheet)
	}

	/// What a person reading `cell` takes it to hold: its one text or typed
	/// value, a checkbox or a control alone in it, else its words.
	fn value(&self, cell: Entity) -> FormulaResult {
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
}

/// What changed in the world since formulas last ran.
#[derive(SystemParam)]
struct FormulaChanges<'w, 's> {
	attributes: Query<
		'w,
		's,
		(&'static Attribute, &'static AttributeOf),
		Changed<Value>,
	>,
	/// Elements given an attribute or losing one of several.
	attributed: Query<'w, 's, Entity, (Changed<Attributes>, With<Element>)>,
	/// Elements losing their only attribute.
	unattributed: RemovedComponents<'w, 's, Attributes>,
	values: Query<'w, 's, Entity, (Changed<Value>, Without<Attribute>)>,
	children: Query<'w, 's, Entity, Or<(Changed<Children>, Changed<Portal>)>>,
	childless: RemovedComponents<'w, 's, Children>,
}

/// Finds the formulas of each document that changed, and works out those
/// reading what did.
fn calculate_formulas(
	mut commands: Commands,
	reader: FormulaReader,
	mut changes: FormulaChanges,
	mut roots: Query<(Entity, &mut Formulas)>,
	known: Query<(Entity, &Formula)>,
) {
	// the documents to read again
	let mut relinked = HashSet::<Entity>::default();
	// one no longer the root of its own is another's
	for (entity, formulas) in roots.iter() {
		if reader.tree.visual_parent(entity).is_some() {
			commands.entity(entity).try_remove::<Formulas>();
			relinked.insert(reader.place(entity).root);
		} else if formulas.is_stale {
			relinked.insert(entity);
		}
	}
	for (attribute, element) in changes.attributes.iter() {
		match attribute.as_str() {
			html_ext::FORMULA_ATTRIBUTE => {
				relinked.insert(reader.place(**element).root);
			}
			// what names a table or shapes its grid
			"data-worksheet" | "id" | "colspan" | "rowspan" | "span"
				if !roots.is_empty() =>
			{
				let root = reader.place(**element).root;
				if roots.contains(root) {
					relinked.insert(root);
				}
			}
			_ => {}
		}
	}
	let attributed = changes
		.attributed
		.iter()
		.chain(changes.unattributed.read())
		.collect::<HashSet<_>>();
	if !attributed.is_empty() {
		for (cell, formula) in known.iter() {
			if attributed.contains(&formula.author)
				&& reader.source(formula.author).as_ref()
					!= Some(&formula.source)
			{
				relinked.insert(reader.place(cell).root);
			}
		}
	}
	// the cells of each document whose content changed
	let mut edited = HashMap::<Entity, HashSet<Entity>>::default();
	if !roots.is_empty() {
		let structural = changes
			.children
			.iter()
			.chain(changes.childless.read())
			.map(|entity| (entity, true));
		// a control's default is an attribute until a person changes it
		let defaults = changes
			.attributes
			.iter()
			.filter(|(name, _)| matches!(name.as_str(), "value" | "checked"))
			.map(|(_, element)| **element);
		let content = changes
			.values
			.iter()
			.chain(defaults)
			.map(|entity| (entity, false));
		let mut reshaped = HashSet::<Entity>::default();
		for (entity, is_structural) in structural.chain(content) {
			let place = reader.place(entity);
			let Ok((_, formulas)) = roots.get(place.root) else {
				continue;
			};
			match place.cell {
				Some(cell) if formulas.cells.contains_key(&cell) => {
					edited.entry(place.root).or_default().insert(cell);
				}
				// a cell yet to be read
				Some(_) => {
					relinked.insert(place.root);
				}
				// a row, or a caption's words
				None if place.is_structure => {
					relinked.insert(place.root);
				}
				None => {}
			}
			// a table may have come or gone wherever children did
			if is_structural {
				reshaped.insert(place.root);
			}
		}
		for root in reshaped {
			if !relinked.contains(&root)
				&& let Ok((_, formulas)) = roots.get(root)
				&& !reader
					.table_entities(root)
					.iter()
					.copied()
					.eq(formulas.tables.iter().map(|table| table.entity))
			{
				relinked.insert(root);
			}
		}
	}
	// a cell edited computes what reads it, unless it is a name
	for (root, cells) in edited {
		if relinked.contains(&root) {
			continue;
		}
		let Ok((_, mut formulas)) = roots.get_mut(root) else {
			continue;
		};
		let mut changed = ChangedSlots::default();
		let mut is_renamed = false;
		for cell in cells {
			let (table, index) = formulas.cells[&cell];
			let read = &mut formulas.tables[table].cells[index];
			// a formula's cell says its answer, whatever was written there
			if let Some(formula) = read.formula {
				formulas.unwritten.push(formula);
				continue;
			}
			let value = reader.value(cell);
			if read.value != value {
				read.value = value;
				let slot = read.place.start;
				changed.insert(table, slot);
				is_renamed |= formulas.tables[table].is_name(slot);
			}
		}
		match is_renamed {
			true => {
				relinked.insert(root);
			}
			false => {
				formulas.calculate(changed);
			}
		}
	}
	if relinked.is_empty() {
		return;
	}
	let mut linked = HashSet::<Entity>::default();
	let mut current = HashSet::<Entity>::default();
	let mut pending = relinked.into_iter().collect::<Vec<_>>();
	while let Some(root) = pending.pop() {
		if linked.insert(root) {
			let mut formulas = Formulas::link(reader.tables(root));
			formulas.calculate_all();
			for node in &formulas.formulas {
				let cell = formulas.entity(node);
				current.insert(cell);
				if known.get(cell).ok().map(|(_, formula)| formula)
					!= Some(&node.formula)
				{
					commands.entity(cell).try_insert(node.formula.clone());
				}
			}
			match formulas.is_empty() {
				true => commands.entity(root).try_remove::<Formulas>(),
				false => commands.entity(root).try_insert(formulas),
			};
		}
		// a cell that left these documents may have brought its formula to
		// another
		if pending.is_empty() {
			for (cell, _) in known.iter().filter(|(cell, _)| {
				!current.contains(cell)
					&& !roots.iter().any(|(root, formulas)| {
						!linked.contains(&root)
							&& formulas.cells.contains_key(cell)
					})
			}) {
				let root = reader.place(cell).root;
				match linked.contains(&root) {
					true => {
						commands.entity(cell).try_remove::<Formula>();
					}
					false => pending.push(root),
				}
			}
		}
	}
}

/// Writes each new answer into its cell's text, and what is wrong with it
/// into its `title`.
fn write_answers(
	mut roots: Query<&mut Formulas>,
	mut cells: FormulaCells,
	mut unformulated: RemovedComponents<Formula>,
) {
	for mut formulas in roots.iter_mut() {
		if formulas.unwritten.is_empty() {
			continue;
		}
		let mut unwritten = core::mem::take(&mut formulas.unwritten);
		unwritten.sort_unstable();
		unwritten.dedup();
		for formula in unwritten {
			let node = &formulas.formulas[formula];
			let cell = &formulas.tables[node.table].cells[node.cell];
			cells.write(cell.place.entity, &cell.value);
		}
	}
	for cell in unformulated.read() {
		cells.release(cell);
	}
}

/// Writes what formulas answer into their cells.
#[derive(SystemParam)]
struct FormulaCells<'w, 's> {
	commands: Commands<'w, 's>,
	tree: RenderTreeQuery<'w, 's>,
	texts: Query<
		'w,
		's,
		(&'static mut Value, Has<FieldRef>),
		(Without<Element>, Without<Attribute>),
	>,
	elements: ElementQueryMut<'w, 's>,
	attributes: Query<'w, 's, &'static Attributes>,
	/// The cells being typed in, whose text is no answer's to write.
	edits: Query<'w, 's, (), With<CellEdit>>,
	/// The attributes a formula wrote, and no author.
	derived: Query<'w, 's, &'static Attribute, With<Derived>>,
}

impl FormulaCells<'_, '_> {
	/// The attributes saying what is wrong with a cell.
	const ERROR_ATTRIBUTES: [&'static str; 2] = ["title", "aria-invalid"];

	fn write(&mut self, cell: Entity, answer: &FormulaResult) {
		if !self.edits.contains(cell) {
			self.write_text(cell, answer);
		}
		match answer {
			Ok(_) => self.clear_error(cell),
			Err(error) => {
				self.write_error(cell, "title", error.to_string());
				self.write_error(cell, "aria-invalid", "true".into());
			}
		}
	}

	fn write_text(&mut self, cell: Entity, answer: &FormulaResult) {
		let value = match answer {
			Ok(value) => value.clone().into_value(),
			Err(error) => Value::str(error.code().as_str()),
		};
		let texts = self
			.tree
			.iter_descendants_inclusive_depth_first(cell)
			.filter(|entity| self.texts.contains(*entity))
			.take(2)
			.collect::<Vec<_>>();
		match texts.as_slice() {
			// however deep, ie in a link, so what is around it stays
			[text] => {
				if let Ok((mut current, is_bound)) = self.texts.get_mut(*text) {
					current.set_if_neq(value);
					// an error is no value of the field the cell writes
					if is_bound {
						let mut text = self.commands.entity(*text);
						match answer {
							Ok(_) => text.try_remove::<WriteHeld>(),
							Err(_) => text.try_insert(WriteHeld),
						};
					}
				}
			}
			texts => {
				let is_empty = self.tree.children(cell).next().is_none();
				if !texts.is_empty() || !is_empty {
					self.commands.entity(cell).despawn_related::<Children>();
				}
				self.commands.entity(cell).with_child(value);
			}
		}
	}

	/// Sets `cell`'s attribute `key`, but where its author wrote it.
	fn write_error(&mut self, cell: Entity, key: &str, value: String) {
		let is_derived = self.derived_attribute(cell, key).is_some();
		if let Ok(mut element) = self.elements.get_mut(cell)
			&& (is_derived || !element.contains_attribute(key))
		{
			element.set_attribute_with(key, value, Derived);
		}
	}

	/// Leaves `cell`, whose formula is gone, to whoever writes it next.
	fn release(&mut self, cell: Entity) {
		self.clear_error(cell);
		for text in self.tree.iter_descendants_inclusive_depth_first(cell) {
			if let Ok((_, true)) = self.texts.get(text) {
				self.commands.entity(text).try_remove::<WriteHeld>();
			}
		}
	}

	/// Removes what was wrong with `cell`.
	fn clear_error(&mut self, cell: Entity) {
		for key in Self::ERROR_ATTRIBUTES {
			if let Some(attribute) = self.derived_attribute(cell, key) {
				self.commands.entity(attribute).try_despawn();
			}
		}
	}

	fn derived_attribute(&self, cell: Entity, key: &str) -> Option<Entity> {
		self.attributes.get(cell).ok()?.iter().find(|attribute| {
			self.derived
				.get(*attribute)
				.is_ok_and(|name| name.as_str() == key)
		})
	}
}

#[cfg(all(test, feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	/// The table the design is argued from.
	const EXPENSES: &str = r#"
| Item     | Price | Qty | Cost               |
|----------|------:|----:|-------------------:|
| Beets    |  2.50 |   4 | =Price * Qty       |
| Vinegar  |  3.00 |   1 | =Price * Qty       |
| Subtotal |       |     | =sum(Cost)         |
| Tax      |       |     | =Cost["Subtotal"] * 10% |
| Total    |       |     | =Cost["Subtotal"] + Cost["Tax"] |
"#;

	/// The world of the document `source`, its formulas worked out, and its
	/// root.
	fn document(media_type: MediaType, source: &str) -> (World, Entity) {
		let mut world =
			(TemplatePlugin, RecordPlugin, ParsePlugin).into_world();
		let root = world.spawn_empty().id();
		parse_into(&mut world, root, media_type, source);
		RecordSync::settle(&mut world);
		(world, root)
	}

	fn parse_into(
		world: &mut World,
		root: Entity,
		media_type: MediaType,
		source: &str,
	) {
		ParseContext::new(
			&mut world.entity_mut(root),
			&MediaBytes::new(media_type, source.as_bytes().to_vec()),
		)
		.parse()
		.unwrap();
	}

	fn markdown(source: &str) -> (World, Entity) {
		document(MediaType::Markdown, source)
	}

	fn html(source: &str) -> (World, Entity) {
		document(MediaType::Html, source)
	}

	/// The cell at `slot` of the world's table numbered `table`, ie `B3`.
	fn cell(world: &mut World, table: usize, slot: &str) -> Entity {
		let slot = A1Reference::parse(slot).unwrap().0;
		let root = world
			.query_filtered::<Entity, Without<ChildOf>>()
			.iter(world)
			.collect::<Vec<_>>();
		world.with_state::<(TableGrid, RenderTreeQuery, Query<&Element>), _>(
			|(grid, tree, elements)| {
				let tables = root
					.into_iter()
					.flat_map(|root| {
						tree.iter_descendants_inclusive_depth_first(root)
					})
					.filter(|entity| {
						elements
							.get(*entity)
							.is_ok_and(|element| element.tag() == "table")
					})
					.collect::<Vec<_>>();
				grid.cell(tables[table], slot).unwrap().entity
			},
		)
	}

	/// The text of a cell of the first table.
	fn text(world: &mut World, slot: &str) -> String { text_in(world, 0, slot) }

	fn text_in(world: &mut World, table: usize, slot: &str) -> String {
		let cell = cell(world, table, slot);
		world.with_state::<DocumentText, _>(|text| text.own_text(cell))
	}

	/// Why a cell of the first table has no answer.
	fn reason(world: &mut World, slot: &str) -> String {
		let cell = cell(world, 0, slot);
		world.with_state::<ElementQuery, _>(|elements| {
			elements.get(cell).unwrap().attribute_string("title")
		})
	}

	/// Types `words` into a cell of the first table, and settles.
	fn write(world: &mut World, slot: &str, words: &str) {
		let cell = cell(world, 0, slot);
		let text = world
			.with_state::<(RenderTreeQuery, Query<Entity, With<Value>>), _>(
				|(tree, texts)| {
					tree.iter_descendants_inclusive_depth_first(cell)
						.find(|entity| texts.contains(*entity))
				},
			);
		match text {
			Some(text) => {
				world.entity_mut(text).insert(Value::str(words));
			}
			None => {
				world.entity_mut(cell).with_child(Value::str(words));
			}
		}
		RecordSync::settle(world);
	}

	/// The answer of `formula` in a cell beside a table of data.
	fn answer(formula: &str) -> (String, String) {
		let (mut world, _) = markdown(&format!(
			r#"
| Item  | Region | Price | Qty | [x] | Note | Answer |
|-------|--------|------:|----:|-----|------|--------|
| Beets | North  |  2.50 |   4 | TRUE  | n/a  | {} |
| Kale  | South  |  1.25 |   2 | FALSE |      |        |
| Leek  | north  |    10 |     | TRUE  | 5    |        |
"#,
			formula.replace('|', "\\|")
		));
		let world = &mut world;
		(text(world, "G2"), reason(world, "G2"))
	}

	#[beet_core::test]
	fn computes_a_table_by_its_names() {
		let (mut world, _) = markdown(EXPENSES);
		let world = &mut world;
		text(world, "D2").xpect_eq("10");
		text(world, "D3").xpect_eq("3");
		text(world, "D4").xpect_eq("13");
		text(world, "D5").xpect_eq("1.3");
		text(world, "D6").xpect_eq("14.3");
		// a value is typed
		world
			.query::<&Value>()
			.iter(world)
			.any(|value| *value == Value::Float(14.3))
			.xpect_true();
	}

	#[beet_core::test]
	fn answers_expressions() {
		for (formula, expected) in [
			("=0.1 + 0.2 = 0.3", "true"),
			("=7 / 2", "3.5"),
			("=6 / 2", "3"),
			("=2^10 - 1", "1023"),
			("=2^0.5", "1.4142135623731"),
			("=-Price", "-2.5"),
			("=50% * Qty", "2"),
			("=Item & \": \" & Price", "Beets: 2.5"),
			// every row of a column, or this row of several
			("=sum(Price)", "13.75"),
			("=sum(Price * Qty)", "12.5"),
			("=sum(Price, Qty)", "6.5"),
			("=max(Price)", "10"),
			("=max(Price, 3)", "3"),
			("=count(Qty)", "2"),
			("=counta(Item)", "3"),
			("=average(Qty)", "3"),
			("=median(Price)", "2.5"),
			("=median(1, 2, 3, 10)", "2.5"),
			("=product(Price)", "31.25"),
			("=min(Price * 2)", "2.5"),
			("=sum(if(Region = \"North\", Price))", "12.5"),
			("=average(if(Region = \"North\", Price))", "6.25"),
			("=Price / sum(Price)", "0.181818181818182"),
			("=sum(Price / sum(Price))", "1"),
			("=and([[x]]])", "false"),
			("=or([[x]]])", "true"),
			("=concat(Item)", "BeetsKaleLeek"),
			// slots, their text passed over
			("=sum(C2:C4)", "13.75"),
			("=sum(A:D)", "19.75"),
			("=C3", "1.25"),
			("=sum($C$2, A1)", "2.5"),
			// a row by its name, in any case
			("=Price[\"kale\"]", "1.25"),
			("=Price[\"KA\" & \"LE\"]", "1.25"),
			// functions
			("=if(Qty > 3, \"many\", \"few\")", "many"),
			("=if(Qty > 5, \"many\")", "false"),
			("=iferror(1 / 0, \"none\")", "none"),
			("=isblank(Note)", "false"),
			("=not(Qty = 4)", "false"),
			("=abs(-3)", "3"),
			("=round(2.345, 2)", "2.35"),
			("=roundup(2.1, 0) & rounddown(2.9, 0)", "32"),
			("=int(-2.5)", "-3"),
			("=mod(-3, 2)", "1"),
			("=sqrt(16) + power(2, 3)", "12"),
			("=len(\"größe\")", "5"),
			("=upper(Item) & lower(Item)", "BEETSbeets"),
			("=trim(\"  a   b \")", "a b"),
			("=left(Item) & left(Item, 2) & right(Item, 2)", "BBets"),
			("=mid(Item, 2, 3)", "eet"),
			("=fixed(1234.5)", "1,234.50"),
			("=fixed(-1234567.891, 1, true)", "-1234567.9"),
			("=fixed(1234, -2)", "1,200"),
			// text that spells a number counts as one
			("=left(\"12px\", 2) * 2", "24"),
			("=fixed(1234.5) + 1", "1235.5"),
		] {
			(formula, answer(formula))
				.xpect_eq((formula, (expected.to_string(), String::new())));
		}
	}

	#[beet_core::test]
	fn says_what_is_wrong() {
		for (formula, code, why) in [
			("=1 / 0", "#DIV/0!", "it divides by zero"),
			(
				"=average(Note[\"Kale\"])",
				"#DIV/0!",
				"no numbers to average",
			),
			(
				"=Prices",
				"#NAME?",
				"the columns being `Item`, `Region`, `Price`",
			),
			("=frob(1)", "#NAME?", "no function is called `frob`"),
			("=Nope!Price", "#NAME?", "no table is called `Nope`"),
			("=Price *", "#ERROR!", "expected a value"),
			(
				"=Price * Note",
				"#VALUE!",
				"Note of \"Beets\" is the text \"n/a\", not a number",
			),
			(
				"=sum(Note)",
				"#VALUE!",
				"Note of \"Beets\" is the text \"n/a\", not a number",
			),
			("=sum(Note * 1)", "#VALUE!", "Note of \"Beets\" is the text"),
			("=Item > 3", "#VALUE!", "have no order"),
			("=Price[\"Chard\"]", "#N/A", "no row is called \"Chard\""),
			("=Q1", "#REF!", "outside the table, whose last is `G4`"),
			("=sqrt(-1)", "#NUM!", "no square root"),
			("=0^0", "#NUM!", "no answer"),
			("=10^400", "#NUM!", "too large"),
			("=mid(Item, 0, 1)", "#VALUE!", "count from 1"),
			("=if(Item, 1, 2)", "#VALUE!", "neither true nor false"),
		] {
			let (found, reason) = answer(formula);
			(formula, found.as_str()).xpect_eq((formula, code));
			reason.xpect_contains(why);
		}
	}

	/// A slot is always the slot, and what it hides is said where it misses.
	#[beet_core::test]
	fn a_slot_is_never_a_column() {
		let (mut world, _) =
			markdown("| Q1 | Q2 |\n|---|---|\n| 5 | =Q1 |\n| 6 | =[Q1] |\n");
		text(&mut world, "B2").xpect_eq("#REF!");
		reason(&mut world, "B2").xpect_contains("the column is written `[Q1]`");
		text(&mut world, "B3").xpect_eq("6");
	}

	/// An edit computes what reads it, in order, and nothing else, and what
	/// was wrong is mended.
	#[beet_core::test]
	fn an_edit_computes_what_reads_it() {
		let (mut world, _) = markdown(EXPENSES);
		let world = &mut world;
		let other = cell(world, 0, "D3");
		let before = world.change_tick();
		write(world, "C2", "2");
		text(world, "D2").xpect_eq("5");
		text(world, "D4").xpect_eq("8");
		text(world, "D5").xpect_eq("0.8");
		text(world, "D6").xpect_eq("8.8");
		let now = world.change_tick();
		let written = world.entity(other).get::<Children>().unwrap()[0];
		world
			.entity(written)
			.get_ref::<Value>()
			.unwrap()
			.last_changed()
			.is_newer_than(before, now)
			.xpect_false();

		write(world, "C2", "two");
		text(world, "D2").xpect_eq("#VALUE!");
		reason(world, "D2")
			.xpect_contains("Qty of \"Beets\" is the text \"two\"");
		// a cell reading an error says where it arose
		text(world, "D6").xpect_eq("#VALUE!");
		reason(world, "D6").xpect_starts_with("Cost of \"Beets\": Qty of");
		write(world, "C2", "4");
		text(world, "D6").xpect_eq("14.3");
		reason(world, "D6").xpect_eq("");
	}

	/// A column's or a row's new name is found by what names it.
	#[beet_core::test]
	fn a_name_is_followed() {
		let (mut world, _) = markdown(EXPENSES);
		let world = &mut world;
		write(world, "C1", "Count");
		text(world, "D6").xpect_eq("#NAME?");
		reason(world, "D2").xpect_contains("no column is called `Qty`");
		write(world, "C1", "qty");
		text(world, "D6").xpect_eq("14.3");
		write(world, "A5", "Levy");
		reason(world, "D6").xpect_contains("no row is called \"Tax\"");
		write(world, "A2", "Tax");
		text(world, "D6").xpect_eq("23");
		// two of a name is no name
		write(world, "A3", "tax");
		text(world, "D6").xpect_eq("#N/A");
		reason(world, "D6").xpect_contains("2 rows are called \"Tax\"");
	}

	/// A formula is found as its attribute comes, changes and goes.
	#[beet_core::test]
	fn a_formula_comes_and_goes() {
		let (mut world, _) = markdown("| A | B |\n|---|---|\n| 2 | 3 |\n");
		let world = &mut world;
		let cell = cell(world, 0, "B2");
		let set = |world: &mut World, formula: &str| {
			ElementWorldMut::new(world.entity_mut(cell))
				.set_attribute(html_ext::FORMULA_ATTRIBUTE, formula);
			RecordSync::settle(world);
		};
		set(world, "A * 2");
		text(world, "B2").xpect_eq("4");
		world
			.entity(cell)
			.get::<Formula>()
			.unwrap()
			.source()
			.xpect_eq("A * 2");
		set(world, "=A / 0");
		text(world, "B2").xpect_eq("#DIV/0!");
		ElementWorldMut::new(world.entity_mut(cell))
			.remove_attribute(html_ext::FORMULA_ATTRIBUTE);
		RecordSync::settle(world);
		world.entity(cell).contains::<Formula>().xpect_false();
		reason(world, "B2").xpect_eq("");
		world.query_once::<&Formulas>().len().xpect_eq(0);
	}

	/// Each cell of a circle names it, a cell reading one shows its error, and
	/// any other computes.
	#[beet_core::test]
	fn a_circle_is_named_in_its_cells() {
		let (mut world, _) = markdown(
			"| A | B | C | D | E |\n|---|---|---|---|---|\n\
			 | x | =C2 + 1 | =B2 | =C2 * 2 | =1 + 1 |\n\
			 | y | =B3 | | =iferror(B2, 0) | |\n",
		);
		let world = &mut world;
		for slot in ["B2", "C2", "D2", "B3"] {
			text(world, slot).xpect_eq("#CYCLE!");
		}
		reason(world, "B2")
			.xpect_eq("it reads itself, B of \"x\" → C of \"x\" → B of \"x\"");
		reason(world, "C2")
			.xpect_eq("it reads itself, C of \"x\" → B of \"x\" → C of \"x\"");
		reason(world, "D2").xpect_starts_with("C of \"x\": it reads itself");
		reason(world, "B3")
			.xpect_eq("it reads itself, B of \"y\" → B of \"y\"");
		text(world, "D3").xpect_eq("0");
		text(world, "E2").xpect_eq("2");
	}

	/// A chain as long as a table is walked and worked out with no stack, and
	/// one of circles too.
	#[beet_core::test]
	fn a_long_chain_computes() {
		let rows = 10_000;
		let table = |first: &str| {
			let mut source =
				format!("| Item | Balance |\n|---|---|\n| a | {first} |\n");
			for _ in 1..rows {
				source.push_str("| | =above(Balance) + 1 |\n");
			}
			source
		};
		let (mut world, _) = markdown(&table("1"));
		let last = format!("B{}", rows + 1);
		text(&mut world, &last).xpect_eq(rows.to_string());
		write(&mut world, "B2", "11");
		text(&mut world, &last).xpect_eq((rows + 10).to_string());
		let (mut world, _) = markdown(&table(&format!("={last}")));
		text(&mut world, &last).xpect_eq("#CYCLE!");
		reason(&mut world, &last).xpect_contains(" → .. → ");
	}

	/// The first row of a balance has nothing above it.
	#[beet_core::test]
	fn above_the_first_row_is_nothing() {
		let (mut world, _) = markdown(
			"| Amount | Balance |\n|---|---|\n\
			 | 5 | =above(Balance) + Amount |\n\
			 | 7 | =above(Balance) + Amount |\n",
		);
		text(&mut world, "B2").xpect_eq("5");
		text(&mut world, "B3").xpect_eq("12");
	}

	/// A column's formula fills its body, but for a cell with one of its own,
	/// and no footer is folded, by whoever asks.
	#[beet_core::test]
	fn a_column_computes_and_a_total_is_counted_once() {
		let (mut world, _) = html(
			r#"
<table id="Sales">
	<colgroup><col span="2"><col data-formula="A * B"></colgroup>
	<thead><tr><th>A</th><th>B</th><th>C</th></tr></thead>
	<tbody>
		<tr><td>1</td><td>2</td><td></td></tr>
		<tr><td>3</td><td>4</td><td data-formula="100"></td></tr>
	</tbody>
	<tfoot><tr><td></td><td></td><td data-formula="sum(C)"></td></tr></tfoot>
</table>
<table><tr><td data-formula="sum(Sales!C)"></td><td data-formula="Sales!C2"></td></tr></table>"#,
		);
		let world = &mut world;
		text(world, "C2").xpect_eq("2");
		text(world, "C3").xpect_eq("100");
		text(world, "C4").xpect_eq("102");
		text_in(world, 1, "A1").xpect_eq("102");
		text_in(world, 1, "B1").xpect_eq("2");
		// markdown has no footer to say so, and its total ends the body
		let (mut world, _) = markdown(&format!(
			"{EXPENSES}\n| Twice |\n|---|\n| =sum(D2:D3) |\n"
		));
		text(&mut world, "D4").xpect_eq("13");
	}

	/// A key works its row out as it computes, in another table too.
	#[beet_core::test]
	fn looks_up_another_table() {
		let (mut world, _) = html(
			r#"
<table>
	<caption>Rates</caption>
	<tr><th>Currency</th><th>Rate</th></tr>
	<tr><td>AUD</td><td>1</td></tr>
	<tr><td>EUR</td><td>1.5</td></tr>
</table>
<table>
	<tr><th>Item</th><th>Currency</th><th>Price</th><th>Local</th><th>Any</th></tr>
	<tr><td>Beets</td><td>eur</td><td>10</td>
		<td data-formula="Price * Rates!Rate[Currency]"></td>
		<td data-formula="sum(if(Rates!Currency = Currency, Rates!Rate))"></td></tr>
	<tr><td>Kale</td><td>USD</td><td>10</td>
		<td data-formula="Price * Rates!Rate[Currency]"></td>
		<td data-formula="Rates!Rate"></td></tr>
</table>"#,
		);
		let world = &mut world;
		text_in(world, 1, "D2").xpect_eq("15");
		text_in(world, 1, "E2").xpect_eq("1.5");
		text_in(world, 1, "D3").xpect_eq("#N/A");
		text_in(world, 1, "E3").xpect_eq("#VALUE!");
		write(world, "B3", "2");
		text_in(world, 1, "D2").xpect_eq("20");
	}

	/// A cell spanning rows is each of theirs and is folded once.
	#[beet_core::test]
	fn a_spanning_cell_is_each_rows() {
		let (mut world, _) = html(
			r#"
<table>
	<tr><th>Region</th><th>Fee</th><th>Cost</th></tr>
	<tr><td rowspan="2">North</td><td rowspan="2">5</td><td>1</td></tr>
	<tr><td>2</td></tr>
	<tr><td>South</td><td>7</td><td>4</td></tr>
	<tr><td colspan="2">All</td><td data-formula="sum(Cost)"></td></tr>
	<tr><td data-formula="sum(Fee)"></td><td></td>
		<td data-formula="sum(if(Region = &quot;North&quot;, Cost))"></td></tr>
</table>"#,
		);
		let world = &mut world;
		text(world, "C5").xpect_eq("7");
		text(world, "A6").xpect_eq("12");
		text(world, "C6").xpect_eq("3");
	}

	/// A first cell that is computed names its row by its answer.
	#[beet_core::test]
	fn a_computed_name_is_found() {
		let (mut world, _) = markdown(
			"| Name | Cost | Copy |\n|---|---|---|\n\
			 | =\"Q\" & 1 | 5 | =Cost[\"Q1\"] |\n",
		);
		text(&mut world, "C2").xpect_eq("5");
	}

	/// A name that reads as a number is found however it is written, one
	/// computed as text too, and settles.
	#[beet_core::test]
	fn a_number_names_its_row() {
		let (mut world, _) = markdown(
			"| Code | Cost | Copy |\n|---|---|---|\n\
			 | 007 | 5 | =Cost[\"007\"] |\n\
			 | =50 & \"%\" | 6 | =Cost[7] |\n\
			 | 1,200 | 7 | =Cost[\"50%\"] |\n\
			 | x | 8 | =Cost[\"1200\"] |\n",
		);
		let world = &mut world;
		for (slot, expected) in
			[("C2", "5"), ("C3", "#N/A"), ("C4", "6"), ("C5", "7")]
		{
			text(world, slot).xpect_eq(expected);
		}
		world
			.query_once::<&Formulas>()
			.iter()
			.any(|formulas| formulas.is_stale)
			.xpect_false();
	}

	/// A formula deciding the name it is found by reads itself, whether or not
	/// it is found, so it settles.
	#[beet_core::test]
	fn a_name_that_decides_itself_is_a_circle() {
		let (mut world, _) = markdown(
			"| Name | Cost |\n|---|---|\n| =iferror(Cost[\"k\"], \"k\") | 5 |\n",
		);
		text(&mut world, "A2").xpect_eq("#CYCLE!");
		let (mut world, _) = html(
			"<table><tr><th data-formula=\"iferror(sum(B), &quot;B&quot;)\"></th></tr><tr><td>1</td></tr></table>",
		);
		let world = &mut world;
		text(world, "A1").xpect_eq("#CYCLE!");
	}

	/// A table coming, going and moving computes where it is.
	#[beet_core::test]
	fn tables_come_and_go() {
		let (mut world, root) = html(
			"<div><table><tr><td data-formula=\"sum(Later!A:A)\"></td></tr></table></div>",
		);
		let world = &mut world;
		text(world, "A1").xpect_eq("#NAME?");
		let later = world.spawn_empty().id();
		parse_into(
			world,
			later,
			MediaType::Html,
			"<table id=\"Later\"><tr><td>3</td></tr><tr><td>4</td></tr></table>",
		);
		world.entity_mut(root).add_child(later);
		RecordSync::settle(world);
		text(world, "A1").xpect_eq("7");
		// under another root, as content is in its layout
		let layout = world.spawn_empty().id();
		world.entity_mut(layout).add_child(root);
		RecordSync::settle(world);
		world.query_once::<&Formulas>().len().xpect_eq(1);
		world.entity(layout).contains::<Formulas>().xpect_true();
		text(world, "A1").xpect_eq("7");
		world.despawn(later);
		RecordSync::settle(world);
		text(world, "A1").xpect_eq("#NAME?");
	}

	/// The title its author gave a cell is theirs.
	#[beet_core::test]
	fn an_authors_title_is_left_alone() {
		let (mut world, _) = html(
			"<table><tr><td title=\"mine\" data-formula=\"1/0\"></td></tr></table>",
		);
		text(&mut world, "A1").xpect_eq("#DIV/0!");
		reason(&mut world, "A1").xpect_eq("mine");
	}

	/// What is around a cell's one text is kept, and a control in a cell is
	/// read for its value.
	#[beet_core::test]
	fn keeps_what_is_around_the_text() {
		let (mut world, _) = html(
			r#"<table><tr>
	<td><input type="number" value="4"></td>
	<td><input type="checkbox" checked></td>
	<td data-formula="if(B1, A1 * 2, 0)"><a href="/x">old</a></td>
	<td data-formula="A1"><b>two</b> <i>texts</i></td>
</tr></table>"#,
		);
		let world = &mut world;
		text(world, "C1").xpect_eq("8");
		text(world, "D1").xpect_eq("4");
		world
			.query::<&Element>()
			.iter(world)
			.filter(|element| matches!(element.tag(), "a" | "b" | "i"))
			.map(|element| element.tag().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["a".to_string()]);
	}

	/// A record's change reaches a formula, its answer reaches the record a
	/// cell writes, in one settle, and an error never does.
	#[beet_core::test]
	fn records_are_read_and_written() {
		let mut world =
			(TemplatePlugin, RecordPlugin, ParsePlugin).into_world();
		let world = &mut world;
		let root = world
			.spawn((
				Record::inline(value!({ "price": 2i64, "total": 0i64 })),
				rsx! {
					<table>
						<tr>
							<td>{(Value::default(), FieldRef::new("price"))}</td>
							<td data-formula="A1 * 3">
								{(Value::default(), FieldRef::new("total"))}
							</td>
						</tr>
					</table>
				},
			))
			.id();
		let total = |world: &mut World, price: Value| {
			let mut record = world.get_mut::<Record>(root).unwrap();
			record.value.insert("price", price).unwrap();
			RecordSync::settle(world);
			world.get::<Record>(root).unwrap().value["total"].clone()
		};
		total(world, Value::Int(5)).xpect_eq(Value::Int(15));
		text(world, "B1").xpect_eq("15");
		total(world, Value::str("none")).xpect_eq(Value::Int(15));
		text(world, "B1").xpect_eq("#VALUE!");
		total(world, Value::Int(5)).xpect_eq(Value::Int(15));
		total(world, Value::Int(6)).xpect_eq(Value::Int(18));
		text(world, "B1").xpect_eq("18");
		// a formula removed while it is wrong leaves its cell to be written
		total(world, Value::str("none")).xpect_eq(Value::Int(18));
		let broken = cell(world, 0, "B1");
		ElementWorldMut::new(world.entity_mut(broken))
			.remove_attribute(html_ext::FORMULA_ATTRIBUTE);
		RecordSync::settle(world);
		write(world, "B1", "typed");
		world.get::<Record>(root).unwrap().value["total"]
			.clone()
			.xpect_eq(Value::str("typed"));
	}

	/// Every row of a list computes by the names its template wrote, and a
	/// row added to it is counted.
	#[beet_core::test]
	fn rows_of_a_list_compute() {
		let (mut world, _) = document(
			MediaType::Bsx,
			r#"<Entity {Record{value:{items:[{price:2,qty:3},{price:5,qty:1}]}}}>
	<table>
		<thead><tr><th>Price</th><th>Qty</th><th>Cost</th></tr></thead>
		<tbody bx:for="items">
			<tr><td>{$record:price}</td><td>{$record:qty}</td><td data-formula="Price * Qty"/></tr>
		</tbody>
		<tfoot><tr><td/><td/><td data-formula="sum(Cost)"/></tr></tfoot>
	</table>
</Entity>"#,
		);
		let world = &mut world;
		text(world, "C2").xpect_eq("6");
		text(world, "C4").xpect_eq("11");
		let mut record =
			world.query::<&mut Record>().single_mut(world).unwrap();
		record
			.value
			.get_mut("items")
			.unwrap()
			.push(value!({ "price": 10i64, "qty": 2i64 }))
			.unwrap();
		RecordSync::settle(world);
		text(world, "C4").xpect_eq("20");
		text(world, "C5").xpect_eq("31");
	}
}
