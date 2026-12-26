//! [`CellDrawing`], a picture painted in character cells, and the
//! [`CellCanvas`] one is drawn on.
//!
//! A terminal shows an `<svg>` only as a raster, and only where it has kitty
//! graphics. A picture with a form of its own in cells, ie a chart, carries
//! [`CellPicture`], and is drawn by whoever knows how once the layout has
//! given it a width:
//!
//! ```mermaid
//! flowchart TD
//!     picture[CellPicture] -->|on a terminal| drawing[an empty CellDrawing]
//!     drawing --> layout[laid out as wide as its column]
//!     layout -->|SurfaceReflowSet| filled[drawn at that width, ContentReflowed where its rows changed]
//!     filled --> paint[its cells painted, each naming the entity it shows]
//! ```
use super::*;
use crate::prelude::*;
use crate::style::VisualStyle;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::math::IVec2;
use bevy::math::UVec2;
use bevy::math::Vec2;

/// An element drawn in character cells wherever its surface is a terminal,
/// ie a chart's `<svg>`: [`CellDrawing`] is attached there and taken away on
/// any other surface.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct CellPicture;

/// A picture painted in character cells, a replaced box as wide as its
/// column and `rows` tall, its children never laid out. Drawn in
/// [`SurfaceReflowSet`] for the width the layout gave it, announcing
/// [`ContentReflowed`] where its rows changed.
#[derive(Debug, Default, Clone, PartialEq, Component)]
#[component(on_add = Self::on_add, on_remove = Self::on_remove)]
pub struct CellDrawing {
	/// How many rows it takes.
	pub rows: u32,
	/// Each cell drawn and its place from the top left, a cell's
	/// [`entity`](Cell::entity) the part of the picture it shows, so a press
	/// on it lands there.
	pub cells: Vec<(UVec2, Cell)>,
}

impl CellDrawing {
	/// The part of the picture drawn at `position` from its top left.
	pub fn entity_at(&self, position: IVec2) -> Option<Entity> {
		self.cells
			.iter()
			.find(|(cell, _)| cell.as_ivec2() == position)
			.and_then(|(_, cell)| cell.entity)
	}

	/// The picture has a box of its own, as a raster gives it one.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		world.commands().entity(cx.entity).queue_silenced(
			|mut entity: EntityWorldMut| match entity
				.get_mut::<ElementStateMap>()
			{
				Some(mut states) => {
					states.insert(graphics_state());
				}
				None => {
					entity.insert(ElementStateMap::with(graphics_state()));
				}
			},
		);
	}

	fn on_remove(mut world: DeferredWorld, cx: HookContext) {
		world.commands().entity(cx.entity).queue_silenced(
			|mut entity: EntityWorldMut| {
				if let Some(mut states) = entity.get_mut::<ElementStateMap>() {
					states.remove(&graphics_state());
				}
			},
		);
	}
}

/// ECS system: give each [`CellPicture`] its [`CellDrawing`] where its
/// surface is a terminal, and take it away where it is not.
pub(crate) fn attach_cell_drawings(
	pictures: Populated<(Entity, Has<CellDrawing>), With<CellPicture>>,
	surfaces: Query<&SurfaceMetrics>,
	tree: RenderTreeQuery,
	mut commands: Commands,
) {
	for (entity, drawn) in pictures.iter() {
		let on_terminal = tree
			.iter_ancestors_inclusive(entity)
			.find_map(|ancestor| surfaces.get(ancestor).ok())
			.is_some_and(|metrics| *metrics == SurfaceMetrics::CHARCELL);
		match (on_terminal, drawn) {
			(true, false) => {
				commands.entity(entity).try_insert(CellDrawing::default());
			}
			(false, true) => {
				commands.entity(entity).try_remove::<CellDrawing>();
			}
			_ => {}
		}
	}
}

/// Character cells drawn on by hand: text, glyphs, and lines finer than a
/// cell in braille dots, two across and four down. Whatever falls outside is
/// dropped, and the last drawn is on top.
#[derive(Debug, Clone)]
pub struct CellCanvas {
	size: UVec2,
	cells: BTreeMap<(u32, u32), CanvasCell>,
}

/// One cell of a [`CellCanvas`] and what a line through it does.
#[derive(Debug, Clone)]
struct CanvasCell {
	cell: Cell,
	kind: CanvasCellKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CanvasCellKind {
	/// A letter or a mark, on top of every line.
	Glyph,
	/// The braille dots lines passed through.
	Line(u8),
	/// Part of a filled shape, beneath every line.
	Fill,
}

/// What draws a part of a [`CellCanvas`]: its style, the entity it shows and
/// where a press on it leads.
#[derive(Debug, Clone, PartialEq)]
pub struct CellPen {
	/// How its cells look.
	pub style: VisualStyle,
	/// The part of the picture its cells are.
	pub entity: Entity,
	/// Where its cells link, if anywhere.
	pub link: Option<SmolStr>,
	/// A line's dots drawn then skipped, in turn, so lines told apart by
	/// color are also told apart without it. Solid where nothing is skipped.
	pub dash: [u32; 2],
}

impl CellPen {
	/// A pen drawing `entity` in `color`, solid.
	pub fn new(entity: Entity, color: Option<Color>) -> Self {
		Self {
			style: VisualStyle {
				foreground: color,
				..default()
			},
			entity,
			link: None,
			dash: [1, 0],
		}
	}
}

impl CellCanvas {
	/// The first of the braille glyphs, with no dots.
	const BRAILLE: u32 = 0x2800;
	/// The bit of each dot of a braille glyph, by column then row.
	const DOTS: [[u8; 4]; 2] =
		[[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

	/// An empty canvas of `size` cells.
	pub fn new(size: UVec2) -> Self {
		Self {
			size,
			cells: default(),
		}
	}

	/// How many cells it is, across and down.
	pub fn size(&self) -> UVec2 { self.size }

	/// Whether nothing is drawn in the `width` cells from `position`, those
	/// off the canvas never free.
	pub fn is_free(&self, position: IVec2, width: u32) -> bool {
		(0..width as i32).all(|offset| {
			self.index(position + IVec2::new(offset, 0))
				.is_some_and(|index| !self.cells.contains_key(&index))
		})
	}

	/// Writes `text` from `position` rightward.
	pub fn text(&mut self, position: IVec2, text: &str, pen: &CellPen) {
		for (glyph, column, width) in text_ext::place_chars(text) {
			let position = position + IVec2::new(column as i32, 0);
			if text_ext::unicode_width(glyph) == 0 {
				// one with nothing before it has nothing to be drawn over
				if width > 0 {
					self.join_mark(position, glyph);
				}
				continue;
			}
			let kind = CanvasCellKind::Glyph;
			self.put(position, Some(SmolStr::from_iter([glyph])), kind, pen);
			// a wide glyph holds the cell after it
			if width > 1 {
				self.put(position + IVec2::X, None, kind, pen);
			}
		}
	}

	/// Draws the combining mark `ch` over the character at `position`.
	fn join_mark(&mut self, position: IVec2, ch: char) {
		if let Some(symbol) = self
			.index(position)
			.and_then(|index| self.cells.get_mut(&index))
			.and_then(|canvas| canvas.cell.symbol.as_mut())
		{
			*symbol = format!("{symbol}{ch}").into();
		}
	}

	/// Writes `text` so it ends just before `position`.
	pub fn text_ending(&mut self, position: IVec2, text: &str, pen: &CellPen) {
		let width = text_ext::display_width(text) as i32;
		self.text(position - IVec2::new(width, 0), text, pen);
	}

	/// Fills the cell at `position` with `glyph`, a block or a shade, part of
	/// a shape a line drawn later passes over.
	pub fn fill(&mut self, position: IVec2, glyph: &str, pen: &CellPen) {
		self.put(position, Some(glyph.into()), CanvasCellKind::Fill, pen);
	}

	/// Draws a line through `points`, in cells from the top left, in braille
	/// dots. A cell already holding a glyph keeps it, a filled one shows the
	/// line over its color, and one another line passed through shows both,
	/// in this one's style.
	pub fn line(&mut self, points: &[Vec2], pen: &CellPen) {
		let scale = Vec2::new(2., 4.);
		let [drawn, skipped] = pen.dash;
		// one count through every corner, so its dashes stay even
		let mut count = 0;
		let mut last = None;
		for pair in points.windows(2) {
			let (from, to) = (pair[0] * scale, pair[1] * scale);
			let span = to - from;
			let steps = span.abs().max_element().max(1.) as u32;
			for step in 0..=steps {
				let dot = from + span * (step as f32 / steps as f32);
				let dot = IVec2::new(
					bevy::math::ops::floor(dot.x) as i32,
					bevy::math::ops::floor(dot.y) as i32,
				);
				if last == Some(dot) {
					continue;
				}
				last = Some(dot);
				if count % (drawn + skipped).max(1) < drawn {
					self.dot(dot, pen);
				}
				count += 1;
			}
		}
	}

	/// Draws the braille dot at `dot`, in dots from the top left.
	fn dot(&mut self, dot: IVec2, pen: &CellPen) {
		let position = dot.div_euclid(IVec2::new(2, 4));
		let within = dot.rem_euclid(IVec2::new(2, 4));
		let Some(index) = self.index(position) else {
			return;
		};
		let held = self.cells.get(&index);
		let dots = match held.map(|held| held.kind) {
			Some(CanvasCellKind::Glyph) => return,
			Some(CanvasCellKind::Line(dots)) => dots,
			Some(CanvasCellKind::Fill) | None => 0,
		} | Self::DOTS[within.x as usize][within.y as usize];
		// a whole block's color stays behind the line
		let background = held.and_then(|held| match held.kind {
			CanvasCellKind::Fill
				if held.cell.symbol.as_deref() == Some("█") =>
			{
				held.cell.style.foreground
			}
			_ => held.cell.style.background,
		});
		let glyph = char::from_u32(Self::BRAILLE + dots as u32).unwrap_or(' ');
		let mut cell = Self::cell(Some(SmolStr::from_iter([glyph])), pen);
		cell.style.background = background.or(cell.style.background);
		self.cells.insert(index, CanvasCell {
			cell,
			kind: CanvasCellKind::Line(dots),
		});
	}

	fn put(
		&mut self,
		position: IVec2,
		glyph: Option<SmolStr>,
		kind: CanvasCellKind,
		pen: &CellPen,
	) {
		if let Some(index) = self.index(position) {
			self.cells.insert(index, CanvasCell {
				cell: Self::cell(glyph, pen),
				kind,
			});
		}
	}

	fn cell(symbol: Option<SmolStr>, pen: &CellPen) -> Cell {
		Cell {
			symbol,
			style: pen.style.clone(),
			entity: Some(pen.entity),
			link: pen.link.clone(),
		}
	}

	/// The row and column of `position`, `None` off the canvas.
	fn index(&self, position: IVec2) -> Option<(u32, u32)> {
		(position.cmpge(IVec2::ZERO).all()
			&& position.cmplt(self.size.as_ivec2()).all())
		.then_some((position.y as u32, position.x as u32))
	}
}

impl From<CellCanvas> for CellDrawing {
	fn from(canvas: CellCanvas) -> Self {
		Self {
			rows: canvas.size.y,
			cells: canvas
				.cells
				.into_iter()
				.map(|((row, column), cell)| {
					(UVec2::new(column, row), cell.cell)
				})
				.collect(),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The rows of `canvas`, trailing blanks trimmed.
	fn rows(canvas: CellCanvas) -> Vec<String> {
		let size = canvas.size();
		let mut buffer = Buffer::new(size);
		for (position, cell) in CellDrawing::from(canvas).cells {
			buffer.set(position, cell);
		}
		buffer
			.render_plain()
			.lines()
			.map(|line| line.trim_end().to_string())
			.collect()
	}

	/// A line is drawn finer than a cell, over a filled shape and beneath a
	/// glyph, and whatever falls outside is dropped.
	#[beet_core::test]
	fn draws_lines_beneath_glyphs() {
		let pen = CellPen::new(Entity::PLACEHOLDER, None);
		let mut canvas = CellCanvas::new(UVec2::new(4, 2));
		canvas.fill(
			IVec2::ZERO,
			"█",
			&CellPen::new(Entity::PLACEHOLDER, Some(Color::WHITE)),
		);
		canvas.text(IVec2::new(1, 0), "o", &pen);
		canvas.line(&[Vec2::new(0., 0.9), Vec2::new(9., 0.9)], &pen);
		canvas.cells[&(0, 0)]
			.cell
			.style
			.background
			.xpect_eq(Some(Color::WHITE));
		canvas.text(IVec2::new(2, 1), "far", &pen);
		rows(canvas).xpect_eq(vec!["⣀o⣀⣀".to_string(), "  fa".to_string()]);
	}

	/// Two lines through one cell both show, and a dashed one skips dots.
	#[beet_core::test]
	fn joins_and_dashes_lines() {
		let pen = CellPen::new(Entity::PLACEHOLDER, None);
		let mut canvas = CellCanvas::new(UVec2::new(2, 1));
		canvas.line(&[Vec2::ZERO, Vec2::new(1.9, 0.)], &pen);
		canvas.line(&[Vec2::new(0., 0.9), Vec2::new(1.9, 0.9)], &CellPen {
			dash: [1, 1],
			..pen
		});
		rows(canvas).xpect_eq(vec!["⡉⡉".to_string()]);
	}

	/// A picture draws in cells on a terminal at the width it was given, the
	/// layout settling beneath the rows it took, and each cell answers for
	/// the part it shows.
	#[beet_core::test]
	fn is_drawn_at_its_width() {
		fn draw(
			mut pictures: Query<(Entity, &mut CellDrawing, &LayoutRect)>,
			mut reflowed: MessageWriter<ContentReflowed>,
		) {
			for (entity, mut drawing, rect) in pictures.iter_mut() {
				let width = rect.0.width() as u32;
				let mut canvas = CellCanvas::new(UVec2::new(width, 2));
				canvas.text(
					IVec2::new(0, 1),
					&"=".repeat(width as usize),
					&CellPen::new(entity, None),
				);
				let canvas = CellDrawing::from(canvas);
				if drawing.rows != canvas.rows {
					reflowed.write(ContentReflowed);
				}
				drawing.set_if_neq(canvas);
			}
		}
		let mut app = App::new();
		app.add_plugins((
			CharcellPlugin,
			crate::style::material::MaterialStylePlugin::default(),
		))
		.add_systems(PostParseTree, draw.in_set(SurfaceReflowSet));
		let world = app.world_mut();
		let root = world
			.spawn((FlexBuffer::new(6), rsx! {
				<div>
					<svg {CellPicture}><text>"never"</text></svg>
					<p>"after"</p>
				</div>
			}))
			.id();
		world.run_schedule(PostParseTree);
		world
			.entity_mut(root)
			.take::<FlexBuffer>()
			.unwrap()
			.render_plain()
			.lines()
			.map(|line| line.trim_end().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"".to_string(),
				"======".to_string(),
				"after".to_string(),
			]);
		let (svg, drawing) = world.query_once::<(Entity, &CellDrawing)>()[0];
		drawing.entity_at(IVec2::new(0, 1)).xpect_eq(Some(svg));
		drawing.entity_at(IVec2::ZERO).xpect_eq(None);
	}
}
