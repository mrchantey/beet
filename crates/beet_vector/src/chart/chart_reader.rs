//! [`ChartReader`], reading a chart's figures from its table or entities.
use crate::prelude::*;
use bevy::math::UVec2;

/// Reads the [`ChartData`] of a [`Chart`].
#[derive(SystemParam)]
pub(crate) struct ChartReader<'w, 's> {
	charts: Query<'w, 's, &'static Chart>,
	groups: Query<'w, 's, &'static ChartGroup>,
	series: Query<'w, 's, &'static ChartSeries>,
	points: Query<'w, 's, &'static ChartPoint>,
	details: Query<'w, 's, &'static ChartDetail>,
	grid: TableGrid<'w, 's>,
	cells: CellValues<'w, 's>,
	elements: ElementQuery<'w, 's>,
	tree: RenderTreeQuery<'w, 's>,
}

/// A series before its chart's slots are known: its figures by the index of
/// their label.
struct ReadSeries {
	name: SmolStr,
	group: SmolStr,
	kind: Option<ChartKind>,
	figures: Vec<(usize, ChartFigure)>,
}

impl ChartReader<'_, '_> {
	/// The figures of the chart `entity`: its [`ChartSeries`] where it holds
	/// any, else those of its table.
	pub fn read(&self, entity: Entity) -> Result<ChartData> {
		let chart = self.charts.get(entity)?;
		let (labels, series) = self.read_entities(entity);
		let needs_table = !series.is_empty();
		let (labels, series) = match (needs_table, self.table(entity, chart)) {
			(false, Some(table)) => self.read_table(table, &chart.unit),
			_ => (labels, series),
		};
		let slots = ChartSlots::read(&labels);
		let kind = chart.kind.unwrap_or(match slots.is_time() {
			true => ChartKind::Line,
			false => ChartKind::Bar,
		});
		let series = series
			.into_iter()
			.map(|series| ChartDataSeries {
				name: series.name,
				group: series.group,
				kind: series.kind.unwrap_or(kind),
				figures: slots
					.iter()
					.map(|slot| {
						series
							.figures
							.iter()
							.find(|(label, _)| Some(*label) == slot.source)
							.map(|(_, figure)| figure.clone())
							.unwrap_or_default()
					})
					.collect(),
			})
			.collect();
		ChartData {
			title: chart.title.clone(),
			unit: chart.unit.clone(),
			split: chart.split,
			min: chart.min,
			max: chart.max,
			needs_table,
			slots,
			series,
		}
		.xok()
	}

	/// The table `chart` draws: the one it names anywhere in its document,
	/// else the first within it.
	fn table(&self, entity: Entity, chart: &Chart) -> Option<Entity> {
		let scope = match &chart.table {
			Some(_) => self.tree.iter_ancestors_inclusive(entity).last()?,
			None => entity,
		};
		self.tree
			.iter_descendants_inclusive_depth_first(scope)
			.find(|entity| {
				self.elements.get(*entity).is_ok_and(|element| {
					element.tag() == "table"
						&& chart.table.as_ref().is_none_or(|id| {
							element.attribute_string("id") == id.as_str()
						})
				})
			})
	}

	/// The labels and series of the [`ChartSeries`] beneath `entity`.
	fn read_entities(&self, entity: Entity) -> (Vec<SmolStr>, Vec<ReadSeries>) {
		let mut labels = Vec::<SmolStr>::new();
		let mut read = Vec::<ReadSeries>::new();
		for entity in self.tree.iter_descendants_inclusive_depth_first(entity) {
			if let Ok(series) = self.series.get(entity) {
				let group = self
					.tree
					.iter_ancestors_inclusive(entity)
					.find_map(|ancestor| self.groups.get(ancestor).ok());
				read.push(ReadSeries {
					name: series.name.clone(),
					group: group.cloned().unwrap_or_default().name,
					kind: series.kind,
					figures: Vec::new(),
				});
			} else if let Ok(point) = self.points.get(entity)
				// a point is its series', which is before it depth first
				&& let Some(series) = read.last_mut()
			{
				let label = labels
					.iter()
					.position(|label| *label == point.period)
					.unwrap_or_else(|| {
						labels.push(point.period.clone());
						labels.len() - 1
					});
				series.figures.push((label, ChartFigure {
					value: point.value.filter(|value| value.is_finite()),
					detail: self.detail(entity),
					datum: Some(entity),
				}));
			}
		}
		(labels, read)
	}

	/// The labels and series of `table`, its first column the labels and each
	/// after it a series, one holding only words left out.
	fn read_table(
		&self,
		table: Entity,
		unit: &str,
	) -> (Vec<SmolStr>, Vec<ReadSeries>) {
		let cells = self.grid.cells(table);
		let size = self.grid.size(table);
		let cell = |column: u32, row: u32| {
			let slot = UVec2::new(column, row);
			cells.iter().find(|cell| cell.contains(slot))
		};
		let words = |column: u32, row: u32| {
			cell(column, row)
				.map(|cell| self.cells.words(cell.entity))
				.unwrap_or_default()
		};
		let sections = self.grid.sections(table);
		// each row of only headers it opens with is one more
		let is_header = |row: &u32| {
			let mut row_cells =
				cells.iter().filter(|cell| cell.start.y == *row).peekable();
			row_cells.peek().is_some()
				&& row_cells.all(|cell| {
					self.elements
						.get(cell.entity)
						.is_ok_and(|element| element.tag() == "th")
				})
		};
		let last = size.y.saturating_sub(sections.footer);
		let header = match size.x > 1 {
			true => (0..last).take_while(is_header).count() as u32,
			false => 0,
		}
		.max(sections.header);
		let rows = (header..last)
			.filter(|row| {
				(0..size.x).any(|column| !words(column, *row).is_empty())
			})
			.collect::<Vec<_>>();
		let labels = rows.iter().map(|row| words(0, *row)).collect();
		let mut read = Vec::new();
		for column in 1..size.x {
			let mut has_words = false;
			let figures = rows
				.iter()
				.enumerate()
				.filter_map(|(label, row)| {
					let cell = cell(column, *row)?;
					let value = self.number(cell.entity, unit);
					has_words |= value.is_none()
						&& !self.cells.words(cell.entity).is_empty();
					Some((label, ChartFigure {
						value,
						detail: self.detail(cell.entity),
						datum: Some(cell.entity),
					}))
				})
				.collect::<Vec<_>>();
			if has_words
				&& figures.iter().all(|(_, figure)| figure.value.is_none())
			{
				continue;
			}
			read.push(ReadSeries {
				name: match header {
					0 => SmolStr::default(),
					header => words(column, header - 1),
				},
				group: match header {
					0 | 1 => SmolStr::default(),
					header => words(column, header - 2),
				},
				kind: None,
				figures,
			});
		}
		(labels, read)
	}

	/// The number `cell` holds, `None` for a blank or for words. A percentage
	/// in a chart of them is what it is written as, `45` rather than `0.45`.
	fn number(&self, cell: Entity, unit: &str) -> Option<f64> {
		let FormulaValue::Number(number) = self.cells.value(cell).ok()? else {
			return None;
		};
		let number = number.to_f64();
		match unit == "%" && self.cells.words(cell).ends_with('%') {
			true => math_ext::round(number * 1e12) / 1e10,
			false => number,
		}
		.xsome()
		.filter(|number| number.is_finite())
	}

	fn detail(&self, entity: Entity) -> ChartDetail {
		self.details.get(entity).cloned().unwrap_or_default()
	}
}
