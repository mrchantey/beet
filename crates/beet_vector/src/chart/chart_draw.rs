//! Drawing a chart into the document: its svg of shapes, its notes and,
//! where its figures are entities, their table.
use crate::prelude::*;

/// The mark of one figure of a chart, a point or a bar, on the shape drawing
/// it.
#[derive(Debug, Default, Clone, PartialEq, Component)]
pub struct ChartMark {
	/// Its series, the group before the name.
	pub series: SmolStr,
	/// Its period or category.
	pub period: SmolStr,
	/// The figure, `None` where there is none.
	pub value: Option<f64>,
	/// What it rests on.
	pub detail: ChartDetail,
	/// All of it as a sentence, ie `North bed, 2021: 120 kilograms,
	/// estimated, from the picker's diary`, which a page shows over it.
	pub words: SmolStr,
}

/// The cell or [`ChartPoint`] a [`ChartMark`] shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[relationship(relationship_target = ChartMarks)]
pub struct ChartMarkOf(#[entities] pub Entity);

/// The [`ChartMark`]s showing the figure an entity holds, one for each chart
/// drawing it.
#[derive(Debug, Default, Clone, Deref, Component)]
#[relationship_target(relationship = ChartMarkOf)]
pub struct ChartMarks(Vec<Entity>);

/// A shape of a chart's picture as last drawn, what it is found again by and
/// written only where it differs from.
#[derive(Debug, Clone, PartialEq, Component)]
pub struct ChartPart(PartSpec);

impl ChartPart {
	/// What finds the part again when its chart is next drawn, ie
	/// `mark/12v0`.
	pub fn key(&self) -> &SmolStr { &self.0.key }

	/// Whether its color is its outline's, a line or a hollow mark, rather
	/// than what fills it.
	pub(super) fn is_outlined(&self) -> bool {
		[CHART_LINE, CHART_HOLLOW, CHART_GRID, CHART_AXIS]
			.iter()
			.any(|class| self.0.classes.contains(class))
	}

	/// Where the source of the figure it marks is read.
	pub(super) fn link(&self) -> Option<&SmolStr> {
		self.0
			.figure
			.as_ref()
			.map(|(mark, _)| &mark.detail.link)
			.filter(|link| !link.is_empty())
	}
}

/// The `<svg>` of a chart.
#[derive(Debug, Default, Clone, Copy, Component)]
pub(crate) struct ChartView;

/// The notes beneath a chart, as last drawn.
#[derive(Debug, Default, Clone, PartialEq, Component)]
struct DrawnNotes(Vec<ChartNote>);

/// The table of a chart of entities, as last drawn.
#[derive(Debug, Clone, PartialEq, Component)]
struct DrawnTable(ChartData);

/// Draws the figure `chart` from `data`, touching only what differs.
pub(crate) fn draw_chart(world: &mut World, chart: Entity, data: &ChartData) {
	ChartDraw { world, chart }.draw(data);
}

struct ChartDraw<'a> {
	world: &'a mut World,
	chart: Entity,
}

impl ChartDraw<'_> {
	/// The most lines on what the figures rest on shown unfolded.
	const NOTES: usize = 12;

	fn draw(&mut self, data: &ChartData) {
		// the picture is first, whatever the author wrote after it
		let svg = match self.child::<ChartView>() {
			Some(svg) => svg,
			None => {
				let svg =
					self.world.spawn((ChartView, Derived, CellPicture)).id();
				self.world.entity_mut(self.chart).insert_children(0, &[svg]);
				self.attribute(svg, "role", "img");
				svg
			}
		};
		let picture = ChartPicture::new(data);
		let view = ShapeView {
			size: picture.size,
			min: Some(Vec2::ZERO),
		};
		if self.world.get::<ShapeView>(svg) != Some(&view) {
			self.world.entity_mut(svg).insert(view);
		}
		let description = data.describe();
		if ElementWorldMut::new(self.world.entity_mut(svg))
			.attribute("aria-label")
			.is_none_or(|label| label.to_string() != description)
		{
			self.attribute(svg, "aria-label", description);
		}
		self.parts(svg, picture.parts);
		self.notes(data);
		self.table(data);
	}

	/// The chart's child holding `C`.
	fn child<C: Component>(&self) -> Option<Entity> {
		self.world
			.get::<Children>(self.chart)?
			.iter()
			.find(|child| self.world.get::<C>(*child).is_some())
	}

	/// Draws `parts` beneath `svg`, each found again by its key.
	fn parts(&mut self, svg: Entity, parts: Vec<PartSpec>) {
		let drawn = self
			.world
			.get::<Children>(svg)
			.map(|children| children.to_vec())
			.unwrap_or_default();
		let mut held = drawn
			.iter()
			.filter_map(|entity| {
				let part = self.world.get::<ChartPart>(*entity)?;
				Some((part.0.key.clone(), *entity))
			})
			.collect::<HashMap<_, _>>();
		let order = parts
			.into_iter()
			.map(|part| match held.remove(&part.key) {
				Some(entity) => self.redraw(entity, part),
				None => self.spawn(part),
			})
			.collect::<Vec<_>>();
		// what is no longer drawn, a part of another shape included
		for entity in drawn.iter().filter(|entity| !order.contains(*entity)) {
			self.world.entity_mut(*entity).despawn();
		}
		let children = self
			.world
			.get::<Children>(svg)
			.map(|children| children.to_vec())
			.unwrap_or_default();
		if children != order {
			self.world.entity_mut(svg).replace_children(&order);
		}
	}

	fn spawn(&mut self, part: PartSpec) -> Entity {
		let entity = self.world.spawn(Derived).id();
		self.write(entity, part);
		entity
	}

	/// `entity` as `part`, another where it is now another kind of shape.
	fn redraw(&mut self, entity: Entity, part: PartSpec) -> Entity {
		let held = &self.world.get::<ChartPart>(entity).unwrap().0;
		if *held == part {
			return entity;
		}
		match core::mem::discriminant(&held.shape)
			== core::mem::discriminant(&part.shape)
			&& held.figure.is_some() == part.figure.is_some()
		{
			true => {
				self.write(entity, part);
				entity
			}
			false => self.spawn(part),
		}
	}

	fn write(&mut self, entity: Entity, part: PartSpec) {
		let mut written = self.world.entity_mut(entity);
		match part.shape.clone() {
			PartShape::Line(vertices) => {
				written.insert(LineShape { vertices });
			}
			PartShape::Path(data) => {
				written.insert(PathShape {
					data: PathData::parse(&data).unwrap_or_default(),
				});
			}
			PartShape::Circle(radius) => {
				written.insert(CircleShape { radius });
			}
			PartShape::Polygon(vertices) => {
				written.insert(PolygonShape {
					vertices,
					round: 0.,
				});
			}
			PartShape::Rect { half_size, round } => {
				written.insert(RectShape { half_size, round });
			}
			PartShape::Text(text) => {
				written.insert(TextShape { text });
			}
		}
		let place = Transform::from_translation(part.position.extend(0.));
		if written.get::<Transform>() != Some(&place) {
			written.insert(place);
		}
		written.insert(Classes::new(part.classes.iter().cloned()));
		if let Some((mark, datum)) = &part.figure {
			// its words, shown over it by a page
			let words = mark.words.to_string();
			written.insert(mark.clone());
			if let Some(datum) = datum {
				written.insert(ChartMarkOf(*datum));
			}
			written.despawn_children();
			let title = self.element(entity, "title");
			self.text(title, words);
		}
		self.world.entity_mut(entity).insert(ChartPart(part));
	}

	/// What the figures rest on, in words.
	fn notes(&mut self, data: &ChartData) {
		let notes = DrawnNotes(data.notes());
		let drawn = self.child::<DrawnNotes>();
		if drawn.map(|drawn| self.world.get::<DrawnNotes>(drawn).unwrap())
			== Some(&notes)
			|| (drawn.is_none() && notes.0.is_empty())
		{
			return;
		}
		if let Some(drawn) = drawn {
			self.world.entity_mut(drawn).despawn();
		}
		if notes.0.is_empty() {
			return;
		}
		let list = self.world.spawn(Element::new("ul")).id();
		// more than are read at a glance are folded away
		let drawn = match notes.0.len() > Self::NOTES {
			true => {
				let details = self.world.spawn(Element::new("details")).id();
				let summary = self.element(details, "summary");
				self.text(summary, "What the figures rest on");
				self.world.entity_mut(details).add_child(list);
				details
			}
			false => list,
		};
		// beneath the picture, before the table it may be drawn from
		self.world
			.entity_mut(self.chart)
			.insert_children(1, &[drawn]);
		for note in &notes.0 {
			let item = self.element(list, "li");
			let basis = note.detail.basis.map(ChartBasis::name);
			let lead = match (basis, note.detail.source_name().is_empty()) {
				(Some(basis), true) => {
					format!("{}{}", basis[..1].to_uppercase(), &basis[1..])
				}
				(Some(basis), false) => {
					format!(
						"{}{}, from ",
						basis[..1].to_uppercase(),
						&basis[1..]
					)
				}
				(None, _) => "From ".into(),
			};
			self.text(item, lead);
			if !note.detail.source_name().is_empty() {
				let source = note.detail.source_name().to_string();
				match note.detail.link.is_empty() {
					true => self.text(item, source),
					false => {
						let link = self.element(item, "a");
						self.attribute(
							link,
							"href",
							note.detail.link.to_string(),
						);
						self.text(link, source);
					}
				}
			}
			self.text(item, format!(": {}", note.figures));
		}
		self.world
			.entity_mut(list)
			.insert(Classes::new([CHART_NOTES]));
		self.world.entity_mut(drawn).insert((notes, Derived));
	}

	/// The figures of a chart of entities as a table, folded beneath it.
	fn table(&mut self, data: &ChartData) {
		let drawn = self.child::<DrawnTable>();
		if !data.needs_table {
			if let Some(drawn) = drawn {
				self.world.entity_mut(drawn).despawn();
			}
			return;
		}
		let details = match drawn {
			Some(drawn)
				if self.world.get::<DrawnTable>(drawn).unwrap().0 == *data =>
			{
				return;
			}
			// open or folded as its user left it
			Some(drawn) => {
				let table = self
					.world
					.get::<Children>(drawn)
					.and_then(|children| children.last().copied());
				if let Some(table) = table {
					self.world.entity_mut(table).despawn();
				}
				drawn
			}
			None => {
				let details = self.element(self.chart, "details");
				let summary = self.element(details, "summary");
				self.text(summary, "The figures as a table");
				self.world
					.entity_mut(details)
					.insert((Derived, Classes::new([CHART_TABLE])));
				details
			}
		};
		let table = self.element(details, "table");
		let head = self.element(table, "thead");
		let row = self.element(head, "tr");
		let first = match data.slots.is_time() {
			true => "Period",
			false => "Category",
		};
		let names = data.series.iter().map(ChartDataSeries::full_name);
		for name in [SmolStr::from(first)].into_iter().chain(names) {
			let cell = self.element(row, "th");
			self.attribute(cell, "scope", "col");
			self.text(cell, name.to_string());
		}
		let body = self.element(table, "tbody");
		for (slot, label) in data.slots.iter().enumerate() {
			let row = self.element(body, "tr");
			let cell = self.element(row, "th");
			self.attribute(cell, "scope", "row");
			self.text(cell, label.label.to_string());
			for series in &data.series {
				let cell = self.element(row, "td");
				let value = match series.figures[slot].value {
					Some(value) => data.unit().write(value),
					None => "no data".into(),
				};
				self.text(cell, value);
			}
		}
		self.world
			.entity_mut(details)
			.insert(DrawnTable(data.clone()));
	}

	fn element(&mut self, parent: Entity, tag: &'static str) -> Entity {
		self.world.spawn((Element::new(tag), ChildOf(parent))).id()
	}

	fn attribute(
		&mut self,
		entity: Entity,
		key: &str,
		value: impl Into<Value>,
	) {
		ElementWorldMut::new(self.world.entity_mut(entity))
			.set_attribute(key, value);
	}

	fn text(&mut self, parent: Entity, text: impl Into<String>) {
		self.world.spawn((Value::str(text.into()), ChildOf(parent)));
	}
}
