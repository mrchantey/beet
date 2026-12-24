//! A chart drawn in character cells, from the same [`ChartData`] and in the
//! colors its marks have in the document.
use crate::prelude::*;
use bevy::math::IVec2;
use bevy::math::UVec2;
use bevy::math::ops;

/// How wide a chart's cells were last drawn.
#[derive(Debug, Clone, Copy, PartialEq, Component)]
pub(crate) struct DrawnWidth(u32);

/// ECS system: draw each chart a terminal shows in the width its column has,
/// where that, its figures or its colors changed.
pub(crate) fn draw_chart_cells(
	mut views: Populated<
		(
			Entity,
			&ChildOf,
			&Children,
			&LayoutRect,
			Ref<VisualStyle>,
			Option<&DrawnWidth>,
			&mut CellDrawing,
		),
		With<ChartView>,
	>,
	charts: Query<Ref<ChartData>>,
	parts: Query<Ref<ChartPart>>,
	restyled: Query<(), Changed<RuleSet>>,
	markup: SvgRasterMarkup,
	mut reflowed: MessageWriter<ContentReflowed>,
	mut commands: Commands,
) {
	for (view, chart, children, rect, style, drawn, mut drawing) in &mut views {
		let Ok(data) = charts.get(chart.parent()) else {
			continue;
		};
		let width = rect.0.width().max(0) as u32;
		if width == 0
			|| (drawn == Some(&DrawnWidth(width))
				&& !drawing.is_added()
				&& !data.is_changed()
				&& !style.is_changed()
				&& restyled.is_empty()
				&& !parts
					.iter_many(children)
					.flatten()
					.any(|part| part.is_changed()))
		{
			continue;
		}
		let pens = children
			.iter()
			.filter_map(|entity| {
				let part = parts.get(entity).ok()?;
				Some((part.key().clone(), part.pen(entity, &markup)))
			})
			.collect();
		let cells = ChartCells::draw(&data, width, view, pens);
		let cells = CellDrawing::from(cells);
		if drawing.rows != cells.rows {
			reflowed.write(ContentReflowed);
		}
		drawing.set_if_neq(cells);
		commands.entity(view).try_insert(DrawnWidth(width));
	}
}

impl ChartPart {
	/// A pen in the color this part is drawn in, the `entity` holding it.
	fn pen(&self, entity: Entity, markup: &SvgRasterMarkup) -> CellPen {
		let looks = markup.attributes(entity, false, SvgPaints::Hex);
		let paint = |key: &str| {
			let (_, paint) = looks.iter().find(|(found, _)| found == key)?;
			match Paint::parse(paint) {
				Ok(Paint::Color(color)) => Some(Color::from(color)),
				_ => None,
			}
		};
		// a mark's outline is its color only where it is hollow, else a ring
		let color = match self.is_outlined() {
			true => paint("stroke"),
			false => paint("fill"),
		};
		CellPen {
			link: self.link().cloned(),
			..CellPen::new(entity, color)
		}
	}
}

/// Draws a chart in cells.
struct ChartCells<'a> {
	data: &'a ChartData,
	scale: ValueScale,
	canvas: CellCanvas,
	/// The picture, what a cell shows that is no part of it.
	view: Entity,
	/// How each part of the picture looks, by its key.
	pens: HashMap<SmolStr, CellPen>,
}

/// Where a panel is in cells: the first column and row of its plot, and how
/// many.
#[derive(Clone, Copy)]
struct CellPlot {
	start: IVec2,
	size: IVec2,
}

impl<'a> ChartCells<'a> {
	/// The narrowest a panel is beside another.
	const PANEL: u32 = 38;
	/// How many dots each series' line is drawn and skipped in, in turn.
	const DASHES: [[u32; 2]; 4] = [[1, 0], [1, 1], [3, 1], [6, 2]];
	/// Each of [`Self::DASHES`] in a legend.
	const DASH_KEYS: [&'static str; 4] = ["──", "┄┄", "╌╌", "╴╴"];
	/// Where a line breaks for a figure it lacks.
	const BREAK: &'static str = "×";
	/// A bar on its side by eighths of a cell.
	const EIGHTHS: [&'static str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
	/// An upright bar's top by eighths of a cell.
	const RISES: [&'static str; 8] = ["", "▁", "▂", "▃", "▄", "▅", "▆", "▇"];

	/// `data` in `width` cells.
	fn draw(
		data: &'a ChartData,
		width: u32,
		view: Entity,
		pens: HashMap<SmolStr, CellPen>,
	) -> CellCanvas {
		let mut heading = Self::heading(data, width);
		let panels = match data.is_empty() {
			true => {
				heading.push(vec![("No data".into(), "empty".into())]);
				Vec::new()
			}
			false => data.panels(),
		};
		let columns = (width / Self::PANEL).clamp(1, 3) as usize;
		let columns = columns.min(panels.len()).max(1);
		let headed = panels.iter().any(|(name, _)| !name.is_empty()) as i32;
		let gap = 3;
		let panel_width =
			(width as i32 - gap * (columns as i32 - 1)) / columns as i32;
		let plot_rows = |members: &[usize]| match (data.is_sideways(), columns)
		{
			(true, _) => {
				// a row free between one category's bars and the next's
				let free = (members.len() > 1) as usize;
				((members.len() + free) * data.slots.len() - free) as i32
			}
			(false, 1) => 12,
			(false, _) => 7,
		};
		// each row of panels as tall as its tallest, its axis beneath
		let rows = panels
			.chunks(columns)
			.map(|panels| {
				let plot = panels
					.iter()
					.map(|(_, members)| plot_rows(members))
					.max()
					.unwrap_or(1);
				// the axis and its names beneath
				headed + plot + 2 * !data.is_sideways() as i32
			})
			.collect::<Vec<_>>();
		let height =
			heading.len() as i32 + rows.iter().sum::<i32>() + rows.len() as i32
				- !rows.is_empty() as i32;
		let mut cells = Self {
			data,
			scale: data.scale(),
			canvas: CellCanvas::new(UVec2::new(width, height.max(1) as u32)),
			view,
			pens,
		};
		for (row, line) in heading.iter().enumerate() {
			let mut column = 0;
			for (text, key) in line {
				let pen = cells.pen(key);
				cells
					.canvas
					.text(IVec2::new(column, row as i32), text, &pen);
				column += text_ext::display_width(text) as i32;
			}
		}
		let mut top = heading.len() as i32;
		for (row, panels) in panels.chunks(columns).enumerate() {
			for (column, (name, members)) in panels.iter().enumerate() {
				let index = row * columns + column;
				let left = column as i32 * (panel_width + gap);
				let start = IVec2::new(left, top + headed);
				if headed > 0 {
					let pen = cells.pen(&format!("heading/{index}"));
					let name = Self::fit(name, panel_width);
					cells.canvas.text(IVec2::new(left, top), &name, &pen);
				}
				let size = IVec2::new(panel_width, plot_rows(members));
				match data.is_sideways() {
					true => cells.sideways(index, members, start, size),
					false => cells.upright(
						index,
						members,
						start,
						size,
						columns == 1 && panels.len() == 1,
					),
				}
			}
			top += rows[row] + 1;
		}
		cells.canvas
	}

	/// How the part `key` looks, plain where the picture has none.
	fn pen(&self, key: &str) -> CellPen {
		self.pens
			.get(key)
			.cloned()
			.unwrap_or_else(|| CellPen::new(self.view, None))
	}

	/// How the mark of the figure `slot` of `series` looks.
	fn mark_pen(&self, series: usize, slot: usize) -> CellPen {
		self.pen(&PartSpec::mark_key(self.data, series, slot))
	}

	/// `text` in at most `width` cells, cut short where it is wider.
	fn fit(text: &str, width: i32) -> String {
		let width = width.max(1) as usize;
		if text_ext::display_width(text) <= width {
			return text.into();
		}
		let mut out = String::new();
		for letter in text.chars() {
			out.push(letter);
			if text_ext::display_width(&out) + 1 > width {
				out.pop();
				break;
			}
		}
		out.push('…');
		out
	}

	/// The title, the unit and the legend in lines, each a run of words and
	/// the part it looks like.
	fn heading(data: &ChartData, width: u32) -> Vec<Vec<(String, String)>> {
		let width = width as usize;
		let mut lines = ChartPicture::wrap(&data.title, width)
			.into_iter()
			.map(|line| vec![(line, "title/0".to_string())])
			.collect::<Vec<_>>();
		if !data.unit.is_empty() && !data.unit().is_sign() {
			lines.extend(
				ChartPicture::wrap(&data.unit, width)
					.into_iter()
					.map(|line| vec![(line, "unit".to_string())]),
			);
		}
		// the entries are the picture's, in its order
		let mut entries = Vec::new();
		for name in data.legend() {
			let is_line = data.series.iter().any(|series| {
				series.name == *name && series.kind != ChartKind::Bar
			});
			let swatch = match is_line {
				true => {
					Self::DASH_KEYS[data.color(name) % Self::DASH_KEYS.len()]
				}
				false => "█",
			};
			entries.push((swatch, name.to_string()));
		}
		for basis in data.bases() {
			entries.push((
				ChartBasis::glyph(Some(basis)),
				basis.name().to_string(),
			));
		}
		let has_band = !data.is_sideways()
			&& data
				.panels()
				.iter()
				.any(|(_, members)| !data.empty_slots(members).is_empty());
		let has_break =
			data.series.iter().enumerate().any(|(index, series)| {
				series.kind != ChartKind::Bar && !data.breaks(index).is_empty()
			});
		match (has_band, has_break) {
			(false, false) => {}
			(true, false) => entries.push(("░", "no data".into())),
			(false, true) => entries.push((Self::BREAK, "no data".into())),
			(true, true) => entries.push(("░ ×", "no data".into())),
		}
		let mut line = Vec::<(String, String)>::new();
		let mut used = 0;
		for (index, (swatch, name)) in entries.into_iter().enumerate() {
			let taken = text_ext::display_width(swatch)
				+ text_ext::display_width(&name)
				+ 4;
			if used > 0 && used + taken > width + 3 {
				lines.push(core::mem::take(&mut line));
				used = 0;
			}
			used += taken;
			line.push((swatch.into(), format!("legend/{index}")));
			line.push((format!(" {name}   "), format!("legend/{index}/name")));
		}
		if !line.is_empty() {
			lines.push(line);
		}
		if !lines.is_empty() {
			lines.push(Vec::new());
		}
		lines
	}

	/// The panel of `members` with its values up its side.
	fn upright(
		&mut self,
		index: usize,
		members: &[usize],
		start: IVec2,
		size: IVec2,
		is_alone: bool,
	) {
		let data = self.data;
		let unit = data.unit();
		let ticks = self.scale.ticks().to_vec();
		let labels = ticks
			.iter()
			.map(|tick| unit.write_short(*tick))
			.collect::<Vec<_>>();
		let left = labels
			.iter()
			.map(|label| text_ext::display_width(label) as i32)
			.max()
			.unwrap_or_default()
			+ 2;
		let names_ends = is_alone
			&& members.len() > 1
			&& members
				.iter()
				.all(|index| data.series[*index].kind != ChartKind::Bar);
		let right = match names_ends {
			true => {
				members
					.iter()
					.map(|index| {
						text_ext::display_width(&data.series[*index].name)
							as i32
					})
					.max()
					.unwrap_or_default()
					.min(size.x / 4)
					+ 2
			}
			false => 0,
		};
		let plot = CellPlot {
			start: start + IVec2::new(left, 0),
			size: IVec2::new((size.x - left - right).max(2), size.y),
		};
		// a period with no figure, behind everything
		for slot in data.empty_slots(members) {
			let pen =
				self.pen(&format!("gap/{index}/{}", data.slots[slot].label));
			let (from, to) = self.span(&plot, slot);
			for column in from..to {
				for row in 0..plot.size.y {
					let position = plot.start + IVec2::new(column, row);
					self.canvas.fill(position, "░", &pen);
				}
			}
		}
		let axis = self.pen(&format!("tick/{index}/0"));
		for row in 0..plot.size.y {
			let position = plot.start + IVec2::new(-1, row);
			self.canvas.text(position, "│", &axis);
		}
		let bottom = plot.start + IVec2::new(-1, plot.size.y);
		let line = "─".repeat(plot.size.x as usize);
		self.canvas.text(bottom, &format!("└{line}"), &axis);
		let mut free = i32::MAX;
		for (tick_index, (tick, label)) in ticks.iter().zip(&labels).enumerate()
		{
			let row = self.row(&plot, self.scale.place(*tick).fraction());
			if row >= free {
				continue;
			}
			free = row;
			let pen = self.pen(&format!("tick/{index}/{tick_index}/value"));
			let position = plot.start + IVec2::new(-1, row);
			self.canvas.text_ending(position, label, &pen);
			if row < plot.size.y {
				self.canvas.text(position, "┤", &axis);
			}
		}
		self.slot_labels(index, &plot);
		for is_bar in [true, false] {
			for (order, series) in members.iter().enumerate() {
				let is_drawn =
					(data.series[*series].kind == ChartKind::Bar) == is_bar;
				match (is_drawn, is_bar) {
					(false, _) => {}
					(true, true) => {
						self.columns(&plot, members, *series, order)
					}
					(true, false) => self.line(&plot, *series),
				}
			}
		}
		// marks are over every line
		for series in members {
			if data.series[*series].kind != ChartKind::Bar {
				self.points(&plot, *series);
			}
		}
		if names_ends {
			self.end_names(&plot, members, right - 2);
		}
	}

	/// The row `fraction` of the way up `plot` is in.
	fn row(&self, plot: &CellPlot, fraction: f32) -> i32 {
		let rows = plot.size.y as f32;
		((rows * (1. - fraction)) as i32).min(plot.size.y - 1)
	}

	/// How far across `plot` the `position` along the slots is, in cells.
	fn across(&self, plot: &CellPlot, position: f64) -> f32 {
		self.data.slots.fraction(position) as f32 * plot.size.x as f32
	}

	/// The columns `slot` covers in `plot`, one at least.
	fn span(&self, plot: &CellPlot, slot: usize) -> (i32, i32) {
		let slot = &self.data.slots[slot];
		let from = self.across(plot, slot.start) as i32;
		let to = self.across(plot, slot.end) as i32;
		let from = from.min(plot.size.x - 1);
		(from, to.max(from + 1).min(plot.size.x))
	}

	fn slot_labels(&mut self, index: usize, plot: &CellPlot) {
		let data = self.data;
		let extent = |slot: &ChartSlot| {
			let label = Self::fit(&slot.label, plot.size.x);
			let width = text_ext::display_width(&label) as i32;
			let middle = self.across(plot, slot.middle()) as i32;
			// one near an edge is moved within it
			let from = (middle - width / 2).clamp(0, plot.size.x - width);
			(label, from, from + width + 1)
		};
		let named = data
			.slots
			.named(|slot| {
				let (_, from, to) = extent(slot);
				(from as f32, to as f32)
			})
			.into_iter()
			.map(extent)
			.collect::<Vec<_>>();
		// the picture may name others, all in one look
		let pen = self.pen(&format!("tick/{index}/0/value"));
		for (label, from, _) in named {
			let position = plot.start + IVec2::new(from, plot.size.y + 1);
			self.canvas.text(position, &label, &pen);
		}
	}

	/// The upright bars of `series`, the `order`th of its panel's.
	fn columns(
		&mut self,
		plot: &CellPlot,
		members: &[usize],
		series: usize,
		order: usize,
	) {
		let data = self.data;
		let is_bar =
			|index: &&usize| data.series[**index].kind == ChartKind::Bar;
		let bars = members.iter().filter(is_bar).count() as i32;
		let order = members[..order].iter().filter(is_bar).count() as i32;
		let rows = plot.size.y as f32;
		let base = self.scale.base() * rows;
		let gaps = data.empty_slots(members);
		for (slot, figure) in data.series[series].figures.iter().enumerate() {
			let pen = self.mark_pen(series, slot);
			let (from, to) = self.span(plot, slot);
			// a column free between one period and the next, where there is
			// room for one
			let width = to - from;
			let width = match width > bars {
				true => width - 1,
				false => width,
			};
			let left = from + width * order / bars;
			let right = (from + width * (order + 1) / bars).max(left + 1);
			let Some(value) = figure.value else {
				if !gaps.contains(&slot) {
					let text = match right - left > 7 {
						true => "no data",
						false => "–",
					};
					let row = self.row(plot, self.scale.base());
					let half = text_ext::display_width(text) as i32 / 2;
					let column = (left + right) / 2 - half;
					self.note(
						plot,
						IVec2::new(column, row),
						text,
						series,
						slot,
					);
				}
				continue;
			};
			let place = self.scale.place(value);
			let tip = place.fraction() * rows;
			let is_hollow = figure.detail.basis == Some(ChartBasis::Estimated);
			let (low, high) = (base.min(tip), base.max(tip));
			for column in left..right.min(plot.size.x) {
				for row in 0..plot.size.y {
					let floor = row as f32;
					let covered =
						(high.min(floor + 1.) - low.max(floor)).max(0.);
					let glyph = match ops::round(covered * 8.) as usize {
						0 => continue,
						_ if is_hollow => "░",
						8 => "█",
						eighths => Self::RISES[eighths],
					};
					let position =
						plot.start + IVec2::new(column, plot.size.y - 1 - row);
					self.canvas.fill(position, glyph, &pen);
				}
				// nothing is still a figure
				if (high - low) * 8. < 0.5 {
					let row = self.row(plot, self.scale.base());
					let position = plot.start + IVec2::new(column, row);
					self.canvas.text(position, "▁", &pen);
				}
			}
			if let Some(arrow) = place.arrow(true) {
				let text = format!("{arrow}{}", data.unit().write_short(value));
				let row = self.row(plot, place.fraction());
				self.note(plot, IVec2::new(left, row), &text, series, slot);
			} else if let Some(basis) = figure.detail.basis
				&& basis != ChartBasis::Estimated
			{
				let row = self.row(plot, self.scale.base());
				let middle = (left + right - 1) / 2;
				let position = plot.start + IVec2::new(middle, row);
				self.canvas.text(
					position,
					ChartBasis::glyph(Some(basis)),
					&self.pen("title/0"),
				);
			}
		}
	}

	/// `text` over the figure at `position` in `plot`, moved within it.
	fn note(
		&mut self,
		plot: &CellPlot,
		position: IVec2,
		text: &str,
		series: usize,
		slot: usize,
	) {
		let width = text_ext::display_width(text) as i32;
		let pen = CellPen {
			style: self
				.pen(&format!("value/{series}/{}", self.data.slots[slot].label))
				.style,
			..self.mark_pen(series, slot)
		};
		let column = position.x.min(plot.size.x - width).max(0);
		let position = plot.start + IVec2::new(column, position.y);
		self.canvas.text(position, text, &pen);
	}

	/// Where the figure `slot` of `series` is in `plot`, in cells.
	fn point(&self, plot: &CellPlot, value: f64, position: f64) -> Vec2 {
		// within the plot, though it is on its edge
		let edge = 0.13;
		let place = self.scale.place(value).fraction();
		let across = self.across(plot, position);
		let down = plot.size.y as f32 * (1. - place);
		plot.start.as_vec2()
			+ Vec2::new(
				across.min(plot.size.x as f32 - edge),
				down.min(plot.size.y as f32 - edge),
			)
	}

	/// The line or the treads through the figures of `series`.
	fn line(&mut self, plot: &CellPlot, series: usize) {
		let data = self.data;
		let drawn = &data.series[series];
		let color = data.color(&drawn.name);
		let pen = CellPen {
			dash: match data.legend().is_empty() {
				true => [1, 0],
				false => Self::DASHES[color % Self::DASHES.len()],
			},
			..self.pen(&format!("line/{series}"))
		};
		for run in drawn.runs() {
			let corners = run
				.iter()
				.flat_map(|(slot, value)| {
					let slot = &data.slots[*slot];
					match drawn.kind {
						ChartKind::Step => vec![slot.start, slot.end],
						_ => vec![slot.middle()],
					}
					.into_iter()
					.map(|position| self.point(plot, *value, position))
					.collect::<Vec<_>>()
				})
				.collect::<Vec<_>>();
			self.canvas.line(&corners, &pen);
		}
	}

	/// The marks of `series` that say something its line does not: one alone,
	/// one past the scale, one saying how it is known, and every one where
	/// there is room between them.
	fn points(&mut self, plot: &CellPlot, series: usize) {
		let data = self.data;
		let drawn = &data.series[series];
		let has_room = plot.size.x >= data.slots.len() as i32 * 3;
		let count = drawn.runs().iter().map(Vec::len).sum::<usize>();
		// a break between two dashes is no more than a dash, so it is marked
		let pen = self.pen(&format!("line/{series}"));
		for position in self.breaks(plot, series) {
			self.canvas.text(position, Self::BREAK, &pen);
		}
		for run in drawn.runs() {
			for (slot, value) in &run {
				let basis = drawn.figures[*slot].detail.basis;
				let arrow = self.scale.place(*value).arrow(true);
				if !has_room
					&& run.len() > 1
					&& basis.is_none()
					&& arrow.is_none()
				{
					continue;
				}
				let point =
					self.point(plot, *value, data.slots[*slot].middle());
				let point = point.as_ivec2();
				let pen = self.mark_pen(series, *slot);
				if arrow.is_some() || count == 1 {
					let value = data.unit().write_short(*value);
					let text = format!("{}{value}", arrow.unwrap_or(" "));
					let position = point - plot.start + IVec2::X;
					self.note(plot, position, &text, series, *slot);
				}
				self.canvas.text(point, ChartBasis::glyph(basis), &pen);
			}
		}
	}

	/// Where the line of `series` breaks for a slot its panel has a figure
	/// in, between the figures either side.
	fn breaks(&self, plot: &CellPlot, series: usize) -> Vec<IVec2> {
		let data = self.data;
		let slots = data.breaks(series);
		let runs = data.series[series].runs();
		slots
			.into_iter()
			.filter_map(|slot| {
				let middle = data.slots[slot].middle();
				let (before, from) =
					*runs.iter().flatten().rfind(|(held, _)| *held < slot)?;
				let (after, to) =
					*runs.iter().flatten().find(|(held, _)| *held > slot)?;
				let (start, end) =
					(data.slots[before].middle(), data.slots[after].middle());
				let share = ((middle - start) / (end - start)) as f32;
				let from = self.point(plot, from, start);
				let to = self.point(plot, to, end);
				Some(from.lerp(to, share).as_ivec2())
			})
			.collect()
	}

	/// Each line's name at its end, a row each.
	fn end_names(&mut self, plot: &CellPlot, members: &[usize], width: i32) {
		let data = self.data;
		let mut names = members
			.iter()
			.filter_map(|index| {
				let runs = data.series[*index].runs();
				let (_, value) = *runs.last()?.last()?;
				let fraction = self.scale.place(value).fraction();
				Some((fraction, *index))
			})
			.collect::<Vec<_>>();
		names.sort_by(|first, second| second.0.total_cmp(&first.0));
		let count = names.len() as i32;
		let mut free = 0;
		for (order, (fraction, index)) in names.into_iter().enumerate() {
			// room is left beneath for each still to come
			let last = plot.size.y - (count - order as i32);
			let row = self.row(plot, fraction).min(last).max(free);
			free = row + 1;
			let name = Self::fit(&data.series[index].name, width);
			let pen = self.pen(&format!("line/{index}"));
			let position = plot.start + IVec2::new(plot.size.x + 1, row);
			self.canvas.text(position, &name, &pen);
		}
	}

	/// The panel of `members` as bars on their side, each category's name
	/// beside them.
	fn sideways(
		&mut self,
		index: usize,
		members: &[usize],
		start: IVec2,
		size: IVec2,
	) {
		let data = self.data;
		let unit = data.unit();
		let names = data
			.slots
			.iter()
			.map(|slot| Self::fit(&slot.label, size.x * 2 / 5))
			.collect::<Vec<_>>();
		let left = names
			.iter()
			.map(|name| text_ext::display_width(name) as i32)
			.max()
			.unwrap_or_default()
			+ 1;
		let right = members
			.iter()
			.flat_map(|index| data.series[*index].figures.iter())
			.filter_map(|figure| figure.value)
			.map(|value| {
				text_ext::display_width(&unit.write_short(value)) as i32 + 5
			})
			.max()
			.unwrap_or_default()
			.max(8);
		let plot = CellPlot {
			start: start + IVec2::new(left, 0),
			size: IVec2::new((size.x - left - right).max(2), size.y),
		};
		let columns = plot.size.x as f32;
		// bars start on a whole cell, only their tips finer
		let base = ops::round(self.scale.base() * columns);
		let step = members.len() + (members.len() > 1) as usize;
		for (slot, name) in names.iter().enumerate() {
			let top = (slot * step) as i32;
			let pen = self.pen(&format!("slot/{index}/{slot}"));
			let position = plot.start + IVec2::new(-1, top);
			self.canvas.text_ending(position, name, &pen);
			for (order, series) in members.iter().enumerate() {
				let figure = &data.series[*series].figures[slot];
				let row = plot.start + IVec2::new(0, top + order as i32);
				let value_pen = self.pen(&format!("value/{series}/{slot}"));
				let Some(value) = figure.value else {
					let position = row + IVec2::new(base as i32 + 1, 0);
					self.canvas.text(position, "no data", &value_pen);
					continue;
				};
				let pen = self.mark_pen(*series, slot);
				let place = self.scale.place(value);
				let tip = place.fraction() * columns;
				let (low, high) = (base.min(tip), base.max(tip));
				let is_hollow =
					figure.detail.basis == Some(ChartBasis::Estimated);
				let mut end = low as i32;
				for column in low as i32..plot.size.x {
					let floor = column as f32;
					let covered =
						(high.min(floor + 1.) - low.max(floor)).max(0.);
					// a tip on the left is a right half, the one such glyph
					if low > floor && covered > 0. {
						let glyph = match covered < 0.25 {
							true => " ",
							false if is_hollow => "░",
							false => "▐",
						};
						let position = row + IVec2::new(column, 0);
						self.canvas.fill(position, glyph, &pen);
						end = column + 1;
						continue;
					}
					let glyph = match ops::round(covered * 8.) as usize {
						0 => break,
						8 if !is_hollow => "█",
						_ if is_hollow => "░",
						eighths => Self::EIGHTHS[eighths],
					};
					let position = row + IVec2::new(column, 0);
					self.canvas.fill(position, glyph, &pen);
					end = column + 1;
				}
				if end == low as i32 {
					// nothing is still a figure
					self.canvas.text(row + IVec2::new(end, 0), "▏", &pen);
					end += 1;
				}
				let basis = figure
					.detail
					.basis
					.map(|basis| format!("{} ", ChartBasis::glyph(Some(basis))))
					.unwrap_or_default();
				let arrow = place
					.arrow(false)
					.map(|arrow| format!("{arrow} "))
					.unwrap_or_default();
				let text = format!("{basis}{arrow}{}", unit.write_short(value));
				let pen = CellPen {
					style: value_pen.style,
					..pen
				};
				self.canvas.text(row + IVec2::new(end + 1, 0), &text, &pen);
			}
		}
	}
}
