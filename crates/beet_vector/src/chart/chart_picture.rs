//! [`ChartPicture`], a chart laid out as the shapes of one svg.
use crate::prelude::*;

/// The shapes a [`ChartData`] is drawn as on a page and in a picture, in the
/// order painted.
#[derive(Debug, Default)]
pub(crate) struct ChartPicture {
	/// How large the picture is.
	pub size: Vec2,
	/// Its shapes.
	pub parts: Vec<PartSpec>,
}

/// One shape of a [`ChartPicture`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PartSpec {
	/// What finds it again when the chart is next drawn.
	pub key: SmolStr,
	/// What it is.
	pub shape: PartShape,
	/// Where its origin is.
	pub position: Vec2,
	/// What it is styled by.
	pub classes: Vec<ClassName>,
	/// The figure it shows, for a mark: its series and its slot.
	pub figure: Option<(ChartMark, Option<Entity>)>,
}

impl PartSpec {
	/// The key of the mark of the figure `slot` of `series`, the same
	/// wherever a row added above moves it.
	pub fn mark_key(data: &ChartData, series: usize, slot: usize) -> SmolStr {
		match data.series[series].figures[slot].datum {
			Some(datum) => format!("mark/{datum}"),
			None => format!("mark/{series}/{}", data.slots[slot].label),
		}
		.into()
	}
}

/// The shape of a [`PartSpec`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PartShape {
	Line([Vec2; 2]),
	Path(String),
	Circle(f32),
	Polygon(Vec<Vec2>),
	Rect { half_size: Vec2, round: f32 },
	Text(SmolStr),
}

/// Where one panel of a chart is drawn.
struct Panel<'a> {
	data: &'a ChartData,
	scale: &'a ValueScale,
	/// Its place among the panels.
	index: usize,
	/// The series in it.
	members: Vec<usize>,
	/// Its plot, axes and labels outside it.
	plot: Rect,
}

impl PartShape {
	/// How far a mark is from its middle to its edge.
	const MARK_RADIUS: f32 = 5.;

	/// The shape saying a figure is known by `basis`.
	fn basis(basis: Option<ChartBasis>) -> Self {
		let radius = Self::MARK_RADIUS;
		match basis {
			None | Some(ChartBasis::Estimated) => Self::Circle(radius),
			Some(ChartBasis::Measured) => Self::Rect {
				half_size: Vec2::splat(radius - 0.25),
				round: 0.,
			},
			Some(ChartBasis::Reported) => Self::Polygon(vec![
				Vec2::new(0., -radius - 1.5),
				Vec2::new(radius + 1.5, 0.),
				Vec2::new(0., radius + 1.5),
				Vec2::new(-radius - 1.5, 0.),
			]),
		}
	}
}

/// Which way a line of a picture's text runs from where it is placed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Anchor {
	Start,
	Middle,
	End,
}

impl ChartPicture {
	const WIDTH: f32 = 640.;
	/// The width a letter of a label takes, on average and a little over.
	const LETTER: f32 = 6.6;
	/// A line of labels.
	const LINE: f32 = 18.;
	/// The most letters of a category's name beside its bar.
	const NAME_LETTERS: usize = 28;
	/// How thick a bar on its side is.
	const BAR: f32 = 14.;

	/// `data` laid out.
	pub fn new(data: &ChartData) -> Self {
		let mut picture = Self::default();
		let scale = data.scale();
		let mut top = picture.heading(data, &scale);
		if data.is_empty() {
			picture.text(
				"empty",
				"No data",
				Vec2::new(0., top + 14.),
				CHART_LABEL,
				Anchor::Start,
			);
			picture.size = Vec2::new(Self::WIDTH, top + 24.);
			return picture;
		}
		let panels = data.panels();
		// each panel as wide as it reads at, in rows
		let columns = match (panels.len(), data.is_sideways()) {
			(0 | 1, _) => 1,
			(2..=4, _) | (_, true) => 2,
			_ => 3,
		};
		let gap = 20.;
		let width =
			(Self::WIDTH - gap * (columns as f32 - 1.)) / columns as f32;
		let headed = panels.iter().any(|(name, _)| !name.is_empty());
		for (row, panels) in panels.chunks(columns).enumerate() {
			let mut height = 0f32;
			for (column, (name, members)) in panels.iter().enumerate() {
				let left = column as f32 * (width + gap);
				let index = row * columns + column;
				let mut panel_top = top;
				if headed {
					picture.text(
						format!("heading/{index}"),
						name.as_str(),
						Vec2::new(left, top + 14.),
						CHART_HEADING,
						Anchor::Start,
					);
					panel_top += 20.;
				}
				let area = Rect::new(left, panel_top, left + width, panel_top);
				let bottom = match data.is_sideways() {
					true => {
						picture.sideways(data, &scale, index, members, area)
					}
					false => picture.upright(
						data,
						&scale,
						index,
						members,
						area,
						columns == 1,
					),
				};
				height = height.max(bottom - top);
			}
			top += height + 12.;
		}
		picture.size = Vec2::new(Self::WIDTH, top);
		picture
	}

	/// The width `text` takes as a label.
	fn width(text: &str) -> f32 { text.chars().count() as f32 * Self::LETTER }

	/// `text` within `letters`, cut short where it is longer.
	fn shorten(text: &str, letters: usize) -> SmolStr {
		match text.chars().count() > letters {
			true => text
				.chars()
				.take(letters - 1)
				.chain(['…'])
				.collect::<String>()
				.into(),
			false => text.into(),
		}
	}

	fn part(
		&mut self,
		key: impl Into<SmolStr>,
		shape: PartShape,
		position: Vec2,
		classes: impl IntoIterator<Item = ClassName>,
	) -> &mut PartSpec {
		self.parts.push(PartSpec {
			key: key.into(),
			shape,
			position,
			classes: classes.into_iter().collect(),
			figure: None,
		});
		self.parts.last_mut().unwrap()
	}

	fn text(
		&mut self,
		key: impl Into<SmolStr>,
		text: impl Into<SmolStr>,
		position: Vec2,
		class: ClassName,
		anchor: Anchor,
	) {
		let anchor = match anchor {
			Anchor::Start => None,
			Anchor::Middle => Some(CHART_LABEL_MIDDLE),
			Anchor::End => Some(CHART_LABEL_END),
		};
		self.part(
			key,
			PartShape::Text(text.into()),
			position,
			[class].into_iter().chain(anchor),
		);
	}

	/// The title, the unit and the legend, returning where they end.
	fn heading(&mut self, data: &ChartData, scale: &ValueScale) -> f32 {
		let mut top = 0.;
		for (index, line) in Self::wrap(&data.title, 62).iter().enumerate() {
			top += 24.;
			self.text(
				format!("title/{index}"),
				line.as_str(),
				Vec2::new(0., top - 6.),
				CHART_TITLE,
				Anchor::Start,
			);
		}
		if !data.unit.is_empty() && !data.unit().is_sign() {
			top += Self::LINE;
			self.text(
				"unit",
				data.unit.clone(),
				Vec2::new(0., top - 5.),
				CHART_LABEL,
				Anchor::Start,
			);
		}
		top + self.legend(data, scale, top) + 10.
	}

	/// `text` in lines of at most `letters`, broken between words.
	pub(super) fn wrap(text: &str, letters: usize) -> Vec<String> {
		let mut lines = Vec::<String>::new();
		for word in text.split_whitespace() {
			match lines.last_mut() {
				Some(line)
					if line.chars().count() + word.chars().count()
						< letters =>
				{
					line.push(' ');
					line.push_str(word);
				}
				_ => lines.push(word.into()),
			}
		}
		lines
	}

	/// What the colors and the shapes say, returning its height.
	fn legend(
		&mut self,
		data: &ChartData,
		scale: &ValueScale,
		top: f32,
	) -> f32 {
		let mut entries = Vec::<(SmolStr, PartShape, Vec<ClassName>)>::new();
		for name in data.legend() {
			let color = data.color(name);
			let is_line = data.series.iter().any(|series| {
				series.name == *name && !matches!(series.kind, ChartKind::Bar)
			});
			let (shape, class) = match is_line {
				true => (
					PartShape::Line([Vec2::new(-7., 0.), Vec2::new(7., 0.)]),
					vec![CHART_LINE, ChartStyle::stroke_class(color)],
				),
				false => (
					PartShape::Rect {
						half_size: Vec2::splat(5.),
						round: 2.,
					},
					vec![ChartStyle::fill_class(color)],
				),
			};
			entries.push((name.clone(), shape, class));
		}
		for basis in data.bases() {
			let mut classes = vec![CHART_KEY];
			if basis == ChartBasis::Estimated {
				classes.push(CHART_HOLLOW);
			}
			entries.push((
				basis.name().into(),
				PartShape::basis(Some(basis)),
				classes,
			));
		}
		let has_gap = !data.is_sideways()
			&& data
				.panels()
				.iter()
				.any(|(_, members)| !data.empty_slots(members).is_empty());
		if has_gap {
			entries.push((
				"no data".into(),
				PartShape::Rect {
					half_size: Vec2::splat(6.),
					round: 0.,
				},
				vec![CHART_GAP],
			));
		}
		let arrow = data
			.series
			.iter()
			.flat_map(|series| series.figures.iter())
			.filter_map(|figure| {
				scale.place(figure.value?).arrow(!data.is_sideways())
			})
			.next();
		let (mut left, mut line) = (0., 0.);
		for (index, (name, shape, classes)) in entries.into_iter().enumerate() {
			let width = 30. + Self::width(&name);
			if left > 0. && left + width > Self::WIDTH {
				(left, line) = (0., line + Self::LINE);
			}
			let middle = top + line + Self::LINE / 2. + 2.;
			self.part(
				format!("legend/{index}"),
				shape,
				Vec2::new(left + 7., middle),
				classes,
			);
			self.text(
				format!("legend/{index}/name"),
				name,
				Vec2::new(left + 20., middle + 4.),
				CHART_LABEL,
				Anchor::Start,
			);
			(left, line) = (left + width, line);
		}
		if let Some(arrow) = arrow {
			let note = format!("{arrow} past the scale");
			if left > 0. && left + Self::width(&note) > Self::WIDTH {
				(left, line) = (0., line + Self::LINE);
			}
			self.text(
				"legend/arrow",
				note,
				Vec2::new(left, top + line + Self::LINE / 2. + 6.),
				CHART_LABEL,
				Anchor::Start,
			);
			left += 1.;
		}
		match left > 0. {
			true => line + Self::LINE + 4.,
			false => 0.,
		}
	}

	/// The mark of the figure `slot` of `series`.
	fn mark(
		&mut self,
		data: &ChartData,
		(series, slot): (usize, usize),
		shape: PartShape,
		position: Vec2,
		classes: impl IntoIterator<Item = ClassName>,
	) {
		let drawn = &data.series[series];
		let figure = &drawn.figures[slot];
		let mark = ChartMark {
			series: drawn.full_name(),
			period: data.slots[slot].label.clone(),
			value: figure.value,
			detail: figure.detail.clone(),
			words: data.describe_figure(series, slot).into(),
		};
		self.part(
			PartSpec::mark_key(data, series, slot),
			shape,
			position,
			[CHART_MARK].into_iter().chain(classes),
		)
		.figure = Some((mark, figure.datum));
	}

	/// The classes of a mark of `basis` in `color`.
	fn mark_classes(basis: Option<ChartBasis>, color: usize) -> Vec<ClassName> {
		match basis {
			Some(ChartBasis::Estimated) => {
				vec![CHART_HOLLOW, ChartStyle::stroke_class(color)]
			}
			_ => vec![ChartStyle::fill_class(color)],
		}
	}

	/// The panel of `members` with its values up its side, returning where it
	/// ends.
	fn upright(
		&mut self,
		data: &ChartData,
		scale: &ValueScale,
		index: usize,
		members: &[usize],
		area: Rect,
		is_alone: bool,
	) -> f32 {
		let unit = data.unit();
		let ticks = scale.ticks();
		let left = ticks
			.iter()
			.map(|tick| Self::width(&unit.write_short(*tick)))
			.fold(0f32, f32::max)
			+ 8.;
		// lines are named at their ends where there is room to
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
						Self::width(&Self::shorten(
							&data.series[*index].name,
							20,
						))
					})
					.fold(0f32, f32::max)
					+ 14.
			}
			false => 12.,
		};
		let height = match is_alone {
			true => 250.,
			false => 130.,
		};
		let top = area.min.y + 14.;
		let plot = Rect::new(
			area.min.x + left,
			top,
			(area.max.x - right).max(area.min.x + left + 40.),
			top + height,
		);
		let panel = Panel {
			data,
			scale,
			index,
			members: members.to_vec(),
			plot,
		};
		// a period with no figure, behind everything
		for slot in data.empty_slots(members) {
			let span = panel.span(slot);
			self.part(
				format!("gap/{index}/{}", data.slots[slot].label),
				PartShape::Rect {
					half_size: Vec2::new((span.y - span.x) / 2., height / 2.),
					round: 0.,
				},
				Vec2::new((span.x + span.y) / 2., plot.center().y),
				[CHART_GAP],
			);
		}
		for (tick_index, tick) in ticks.iter().enumerate() {
			let y = panel.y(scale.place(*tick).fraction());
			let class = match *tick == 0. || (tick_index == 0 && ticks[0] > 0.)
			{
				true => CHART_AXIS,
				false => CHART_GRID,
			};
			self.part(
				format!("tick/{index}/{tick_index}"),
				PartShape::Line([Vec2::ZERO, Vec2::new(plot.width(), 0.)]),
				Vec2::new(plot.min.x, y),
				[class],
			);
			self.text(
				format!("tick/{index}/{tick_index}/value"),
				unit.write_short(*tick),
				Vec2::new(plot.min.x - 6., y + 4.),
				CHART_LABEL,
				Anchor::End,
			);
		}
		self.slot_labels(&panel);
		// lines are over bars, whichever is written first
		for is_bar in [true, false] {
			for (order, series) in members.iter().enumerate() {
				let is_drawn =
					(data.series[*series].kind == ChartKind::Bar) == is_bar;
				match (is_drawn, is_bar) {
					(false, _) => {}
					(true, true) => self.columns(&panel, *series, order),
					(true, false) => self.line(&panel, *series),
				}
			}
		}
		if names_ends {
			self.end_names(&panel);
		}
		plot.max.y + 22.
	}

	/// The periods or categories beneath a panel, as many as fit.
	fn slot_labels(&mut self, panel: &Panel) {
		let named = panel.data.slots.named(|slot| {
			let half = Self::width(&Self::shorten(&slot.label, 20)) / 2. + 4.;
			let x = panel.x(slot.middle());
			(x - half, x + half)
		});
		for slot in named {
			self.text(
				format!("slot/{}/{}", panel.index, slot.label),
				Self::shorten(&slot.label, 20),
				Vec2::new(panel.x(slot.middle()), panel.plot.max.y + 16.),
				CHART_LABEL,
				Anchor::Middle,
			);
		}
	}

	/// The figure's value written beside its mark, past its edge where it is
	/// off the scale.
	fn value_label(
		&mut self,
		data: &ChartData,
		(series, slot): (usize, usize),
		arrow: Option<&str>,
		position: Vec2,
		anchor: Anchor,
	) {
		let Some(value) = data.series[series].figures[slot].value else {
			return;
		};
		let value = data.unit().write_short(value);
		let text = match arrow {
			Some(arrow) => format!("{arrow} {value}"),
			None => value,
		};
		self.text(
			format!("value/{series}/{}", data.slots[slot].label),
			text,
			position,
			CHART_LABEL,
			anchor,
		);
	}

	/// The upright bars of `series`, the `order`th in its panel, each across
	/// its share of its period.
	fn columns(&mut self, panel: &Panel, series: usize, order: usize) {
		let data = panel.data;
		let drawn = &data.series[series];
		let color = data.color(&drawn.name);
		let bars = panel
			.members
			.iter()
			.filter(|index| data.series[**index].kind == ChartKind::Bar)
			.count() as f32;
		let order = panel.members[..order]
			.iter()
			.filter(|index| data.series[**index].kind == ChartKind::Bar)
			.count() as f32;
		let base = panel.y(panel.scale.base());
		let names_values = panel.members.len() == 1 && data.slots.len() <= 12;
		let gaps = data.empty_slots(&panel.members);
		for (slot, figure) in drawn.figures.iter().enumerate() {
			let span = panel.span(slot);
			// a sliver between one period and the next, and one bar and the
			// next
			let width = (span.y - span.x) * 0.92 / bars;
			let left = span.x + (span.y - span.x) * 0.04 + width * order;
			let Some(value) = figure.value else {
				if !gaps.contains(&slot) {
					let text = match width > Self::width("no data") {
						true => "no data",
						false => "–",
					};
					self.text(
						format!("value/{series}/{}", data.slots[slot].label),
						text,
						Vec2::new(left + width / 2., base - 5.),
						CHART_LABEL,
						Anchor::Middle,
					);
				}
				continue;
			};
			let place = panel.scale.place(value);
			let gap = (width * 0.1).min(2.);
			let tip = panel.y(place.fraction());
			// a zero is a sliver on the line, and so seen
			let half = ((base - tip).abs() / 2.).max(0.75);
			let middle = Vec2::new(left + width / 2., match value < 0. {
				true => base + half,
				false => base - half,
			});
			let half_size = Vec2::new(((width - gap) / 2.).max(0.5), half);
			self.mark(
				data,
				(series, slot),
				PartShape::Rect {
					half_size,
					round: half_size.min_element().min(2.),
				},
				middle,
				Self::mark_classes(figure.detail.basis, color),
			);
			let arrow = place.arrow(true);
			let above = match value < 0. {
				true => tip + 14.,
				false => tip - 5.,
			};
			if arrow.is_some() || names_values {
				self.value_label(
					data,
					(series, slot),
					arrow,
					Vec2::new(middle.x, above),
					Anchor::Middle,
				);
			}
			// an estimate is hollow already, the rest say so by a shape
			if let Some(basis) = figure.detail.basis
				&& basis != ChartBasis::Estimated
				&& width > 12.
			{
				self.part(
					format!("basis/{series}/{}", data.slots[slot].label),
					PartShape::basis(Some(basis)),
					Vec2::new(middle.x, base - 10.),
					[CHART_KEY, CHART_POINT],
				);
			}
		}
	}

	/// The line or the treads through the figures of `series`, broken where
	/// it holds none, and a mark on each.
	fn line(&mut self, panel: &Panel, series: usize) {
		let data = panel.data;
		let drawn = &data.series[series];
		let color = data.color(&drawn.name);
		let runs = drawn.runs();
		let mut path = String::new();
		for run in &runs {
			for (index, (slot, value)) in run.iter().enumerate() {
				let y = panel.y(panel.scale.place(*value).fraction());
				let points = match drawn.kind {
					// a tread covers its period, a riser between two
					ChartKind::Step => {
						let span = panel.span(*slot);
						vec![Vec2::new(span.x, y), Vec2::new(span.y, y)]
					}
					_ => {
						vec![Vec2::new(panel.x(data.slots[*slot].middle()), y)]
					}
				};
				for (corner, point) in points.into_iter().enumerate() {
					path.push(match index == 0 && corner == 0 {
						true => 'M',
						false => 'L',
					});
					path.push_str(&format!("{:.2} {:.2}", point.x, point.y));
				}
			}
		}
		if !path.is_empty() {
			self.part(
				format!("line/{series}"),
				PartShape::Path(path),
				Vec2::ZERO,
				[CHART_LINE, ChartStyle::stroke_class(color)],
			);
		}
		let count = runs.iter().map(Vec::len).sum::<usize>();
		let nearest = drawn.kind != ChartKind::Step
			&& panel.plot.width() / (data.slots.len().max(1) as f32) < 10.;
		for run in &runs {
			for (slot, value) in run {
				let figure = &drawn.figures[*slot];
				let place = panel.scale.place(*value);
				let position = Vec2::new(
					panel.x(data.slots[*slot].middle()),
					panel.y(place.fraction()),
				);
				let arrow = place.arrow(true);
				let mut classes =
					Self::mark_classes(figure.detail.basis, color);
				if figure.detail.basis != Some(ChartBasis::Estimated) {
					classes.push(CHART_POINT);
				}
				// one alone has no line to be seen by, and one that says how
				// it is known says so by its shape
				if nearest
					&& run.len() > 1
					&& arrow.is_none()
					&& figure.detail.basis.is_none()
				{
					classes.push(CHART_QUIET);
				}
				self.mark(
					data,
					(series, *slot),
					PartShape::basis(figure.detail.basis),
					position,
					classes,
				);
				if arrow.is_some() || count == 1 {
					let offset = match place {
						ScalePlace::Below => 18.,
						_ => -9.,
					};
					self.value_label(
						data,
						(series, *slot),
						arrow,
						position + Vec2::new(0., offset),
						Anchor::Middle,
					);
				}
			}
		}
	}

	/// Each line's name at its end, moved apart where two would meet.
	fn end_names(&mut self, panel: &Panel) {
		let mut names = panel
			.members
			.iter()
			.filter_map(|index| {
				let series = &panel.data.series[*index];
				let (_, value) = *series.runs().last()?.last()?;
				let y = panel.y(panel.scale.place(value).fraction());
				Some((y, *index))
			})
			.collect::<Vec<_>>();
		names.sort_by(|first, second| first.0.total_cmp(&second.0));
		let mut free = f32::NEG_INFINITY;
		for (y, _) in &mut names {
			*y = y.max(free);
			free = *y + 14.;
		}
		// a stack running off the bottom is moved back up
		let mut limit = panel.plot.max.y;
		for (y, _) in names.iter_mut().rev() {
			*y = y.min(limit);
			limit = *y - 14.;
		}
		for (y, index) in names {
			self.text(
				format!("end/{index}"),
				Self::shorten(&panel.data.series[index].name, 20),
				Vec2::new(panel.plot.max.x + 10., y + 4.),
				CHART_LABEL,
				Anchor::Start,
			);
		}
	}

	/// The panel of `members` as bars on their side, each category's name
	/// beside them, returning where it ends.
	fn sideways(
		&mut self,
		data: &ChartData,
		scale: &ValueScale,
		index: usize,
		members: &[usize],
		area: Rect,
	) -> f32 {
		let unit = data.unit();
		let values = members
			.iter()
			.flat_map(|index| data.series[*index].figures.iter())
			.filter_map(|figure| figure.value);
		let letters = (area.width() * 0.4 / Self::LETTER) as usize;
		let letters = letters.min(Self::NAME_LETTERS);
		let left = data
			.slots
			.iter()
			.map(|slot| Self::width(&Self::shorten(&slot.label, letters)))
			.fold(0f32, f32::max)
			+ 10.;
		let right = values
			.map(|value| Self::width(&unit.write_short(value)))
			.fold(Self::width("no data"), f32::max)
			+ 32.;
		let row = Self::BAR * members.len() as f32 + 10.;
		let top = area.min.y + 4.;
		let plot = Rect::new(
			area.min.x + left,
			top,
			(area.max.x - right).max(area.min.x + left + 40.),
			top + (row * data.slots.len() as f32).max(row),
		);
		let across = |fraction: f32| plot.min.x + plot.width() * fraction;
		let mut free = f32::NEG_INFINITY;
		for (tick_index, tick) in scale.ticks().iter().enumerate() {
			let x = across(scale.place(*tick).fraction());
			let class = match *tick == 0. {
				true => CHART_AXIS,
				false => CHART_GRID,
			};
			self.part(
				format!("tick/{index}/{tick_index}"),
				PartShape::Line([Vec2::ZERO, Vec2::new(0., plot.height())]),
				Vec2::new(x, plot.min.y),
				[class],
			);
			let text = unit.write_short(*tick);
			let half = Self::width(&text) / 2.;
			if x - half >= free {
				free = x + half + 8.;
				self.text(
					format!("tick/{index}/{tick_index}/value"),
					text,
					Vec2::new(x, plot.max.y + 16.),
					CHART_LABEL,
					Anchor::Middle,
				);
			}
		}
		let base = across(scale.base());
		for (slot, label) in data.slots.iter().enumerate() {
			let row_top = plot.min.y + row * slot as f32 + 5.;
			self.text(
				format!("slot/{index}/{slot}"),
				Self::shorten(&label.label, letters),
				Vec2::new(plot.min.x - 6., row_top + (row - 10.) / 2. + 4.),
				CHART_LABEL,
				Anchor::End,
			);
			for (order, series) in members.iter().enumerate() {
				let drawn = &data.series[*series];
				let figure = &drawn.figures[slot];
				let middle = row_top + Self::BAR * (order as f32 + 0.5);
				let Some(value) = figure.value else {
					self.text(
						format!("value/{series}/{slot}"),
						"no data",
						Vec2::new(base + 6., middle + 4.),
						CHART_LABEL,
						Anchor::Start,
					);
					continue;
				};
				let place = scale.place(value);
				let tip = across(place.fraction());
				let half = ((tip - base).abs() / 2.).max(0.75);
				let is_left = value < 0.;
				let half_size = Vec2::new(half, Self::BAR / 2. - 1.);
				self.mark(
					data,
					(*series, slot),
					PartShape::Rect {
						half_size,
						round: half_size.min_element().min(3.),
					},
					Vec2::new(
						match is_left {
							true => base - half,
							false => base + half,
						},
						middle,
					),
					Self::mark_classes(
						figure.detail.basis,
						data.color(&drawn.name),
					),
				);
				// what it rests on, then its value, past the tip, a bar to
				// the left named to the right of where it starts
				let mut next = tip.max(base) + 6.;
				if let Some(basis) = figure.detail.basis {
					let mut classes = vec![CHART_KEY];
					if basis == ChartBasis::Estimated {
						classes.push(CHART_HOLLOW);
					}
					self.part(
						format!("basis/{series}/{slot}"),
						PartShape::basis(Some(basis)),
						Vec2::new(next + 5., middle),
						classes,
					);
					next += 14.;
				}
				self.value_label(
					data,
					(*series, slot),
					place.arrow(false),
					Vec2::new(next, middle + 4.),
					Anchor::Start,
				);
			}
		}
		plot.max.y + 22.
	}
}

impl Panel<'_> {
	/// Where `position` along the slots is, across.
	fn x(&self, position: f64) -> f32 {
		self.plot.min.x
			+ self.plot.width() * self.data.slots.fraction(position) as f32
	}

	/// Where `fraction` of the scale is, down.
	fn y(&self, fraction: f32) -> f32 {
		self.plot.max.y - self.plot.height() * fraction
	}

	/// Where `slot` starts and ends, across.
	fn span(&self, slot: usize) -> Vec2 {
		let slot = &self.data.slots[slot];
		Vec2::new(self.x(slot.start), self.x(slot.end))
	}
}
