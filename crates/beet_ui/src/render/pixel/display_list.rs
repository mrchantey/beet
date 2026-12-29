use super::*;
use crate::prelude::BitmapFace;
use crate::prelude::PixelFrame;
use crate::render::text_ext;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::URect;
use bevy::math::UVec2;
use zeno::Command;
use zeno::Fill;
use zeno::Transform;

/// Every primitive a frame paints, grouped by the entity painting it in
/// paint order, compared with the last frame's to find what changed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DisplayList {
	items: Vec<(Entity, Vec<Paint>)>,
}

/// One primitive clipped to the region its box may paint, with the pixels
/// it can touch.
#[derive(Debug, Clone, PartialEq)]
pub struct Paint {
	pub primitive: Primitive,
	/// The region the primitive is clipped to, the surface where unclipped.
	pub clip: IRect,
	/// The pixels the primitive can touch, within its clip.
	pub bounds: IRect,
}

/// A shape a box paints.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
	/// A rectangle filled, its corners rounded by `radii` clockwise from the
	/// top left.
	Rect {
		rect: IRect,
		radii: [f32; 4],
		color: Rgba8,
	},
	/// The band between `outer` and `inner`, each rounded by its radii, a
	/// border drawn whole.
	Ring {
		outer: IRect,
		outer_radii: [f32; 4],
		inner: IRect,
		inner_radii: [f32; 4],
		color: Rgba8,
	},
	/// A line of text in a bitmap face at a whole `multiple` of its size,
	/// `origin` its top left.
	Glyphs {
		origin: IVec2,
		text: String,
		face: BitmapFace,
		multiple: u32,
		color: Rgba8,
	},
	/// A path in its own units, placed on the surface by `transform`.
	Path {
		commands: Vec<Command>,
		transform: [f32; 6],
		style: PathStyle,
		color: Rgba8,
	},
	/// A picture filling `rect`, a pixel each where their sizes agree and
	/// scaled where they do not.
	Image { rect: IRect, frame: PixelFrame },
	/// What is drawn of a grid of character cells, ie a terminal's screen.
	Cells(CellSheet),
}

/// How a [`Primitive::Path`] covers its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathStyle {
	/// Its inside filled by a rule.
	Fill(Fill),
	/// Its outline stroked this wide, in its own units.
	Stroke(f32),
}

impl DisplayList {
	/// Paints `paints` as `entity`'s, after every entity added before it.
	pub fn push(&mut self, entity: Entity, paints: Vec<Paint>) {
		if !paints.is_empty() {
			self.items.push((entity, paints));
		}
	}

	/// Each entity with what it paints, in paint order.
	pub fn items(&self) -> &[(Entity, Vec<Paint>)] { &self.items }

	/// Every paint in paint order.
	pub fn paints(&self) -> impl Iterator<Item = &Paint> {
		self.items.iter().flat_map(|(_, paints)| paints)
	}

	/// The regions within `surface` that differ between this list and
	/// `previous`: the bounds of each primitive an entity painted then or
	/// paints now and not both, and of an [`Image`](Primitive::Image) or
	/// [`Cells`](Primitive::Cells) in its place, only what changed of it. A
	/// change in paint order, which may restack any overlap, damages the whole
	/// surface. None overlap, and those close together along a line are one
	/// ([`join_line`]).
	pub fn damage(&self, previous: &DisplayList, surface: IRect) -> Vec<IRect> {
		let order = |list: &DisplayList| {
			list.items
				.iter()
				.map(|(entity, _)| *entity)
				.collect::<Vec<_>>()
		};
		let (now, before) = (order(self), order(previous));
		let kept = now.iter().filter(|entity| before.contains(entity));
		let kept_before = before.iter().filter(|entity| now.contains(entity));
		if !kept.eq(kept_before) {
			return vec![surface];
		}
		let mut painted = previous
			.items
			.iter()
			.map(|(entity, paints)| (*entity, paints.as_slice()))
			.collect::<HashMap<_, _>>();
		let mut changed = Vec::<IRect>::new();
		let mut add = |rect: IRect| {
			let rect = rect.intersect(surface);
			if !rect.is_empty() {
				changed.push(rect);
			}
		};
		for (entity, paints) in &self.items {
			let painted = painted.remove(entity).unwrap_or_default();
			for (paint, painted) in changed_paints(paints, painted) {
				match (paint, painted) {
					(Some(paint), Some(painted)) => {
						paint.damage(painted).into_iter().for_each(&mut add)
					}
					(paint, painted) => paint
						.into_iter()
						.chain(painted)
						.for_each(|paint| add(paint.bounds)),
				}
			}
		}
		// what is gone since
		for (_, paints) in painted {
			paints.iter().for_each(|paint| add(paint.bounds));
		}
		let mut damage = Vec::new();
		for rect in join_line(changed) {
			merge_damage(&mut damage, rect);
		}
		damage
	}
}

/// The paints of `now` and `before` that differ, each beside the one it
/// replaced: place by place where as many are painted, else all between
/// those the two lists begin and end with alike, ie the rows either side of
/// one now broken into more runs.
fn changed_paints<'a>(
	now: &'a [Paint],
	before: &'a [Paint],
) -> Vec<(Option<&'a Paint>, Option<&'a Paint>)> {
	if now.len() == before.len() {
		return now
			.iter()
			.zip(before)
			.filter(|(now, before)| now != before)
			.map(|(now, before)| (Some(now), Some(before)))
			.collect();
	}
	let start = now
		.iter()
		.zip(before)
		.take_while(|(now, before)| now == before)
		.count();
	let (now, before) = (&now[start..], &before[start..]);
	let end = now
		.iter()
		.rev()
		.zip(before.iter().rev())
		.take_while(|(now, before)| now == before)
		.count();
	let (now, before) =
		(&now[..now.len() - end], &before[..before.len() - end]);
	now.iter()
		.map(|paint| (Some(paint), None))
		.chain(before.iter().map(|paint| (None, Some(paint))))
		.collect()
}

/// Those of `rects` with one top and one bottom joined along that line, where
/// what lies between two is no more than [`JOINED_GAP`]: a line of text changed
/// in many places is a region or two, not one a run.
fn join_line(mut rects: Vec<IRect>) -> Vec<IRect> {
	rects.sort_unstable_by_key(|rect| (rect.min.y, rect.max.y, rect.min.x));
	let mut joined = Vec::<IRect>::new();
	for rect in rects {
		match joined.last_mut() {
			Some(last)
				if last.min.y == rect.min.y
					&& last.max.y == rect.max.y
					&& (rect.min.x - last.max.x) * rect.height()
						<= JOINED_GAP =>
			{
				*last = last.union(rect);
			}
			_ => joined.push(rect),
		}
	}
	joined
}

/// The most unchanged pixels repainted to spare a region, each of which tests
/// every paint of the surface: ten cells of a line of text, and little of what
/// lies between two pictures.
const JOINED_GAP: i32 = 2048;

/// Add `rect` to `damage`, merging it with every rectangle it overlaps so no
/// pixel repaints twice.
fn merge_damage(damage: &mut Vec<IRect>, mut rect: IRect) {
	while let Some(index) = damage
		.iter()
		.position(|other| !other.intersect(rect).is_empty())
	{
		rect = rect.union(damage.swap_remove(index));
	}
	damage.push(rect);
}

impl Paint {
	/// `primitive` clipped to `clip`, its bounds measured.
	pub fn new(primitive: Primitive, clip: IRect) -> Self {
		let bounds = primitive.bounds().intersect(clip);
		Self {
			primitive,
			clip,
			bounds,
		}
	}

	/// The regions that differ where this replaces `before`: the bounds of
	/// both, or for a frame or cells written since in the same place, what
	/// was written.
	fn damage(&self, before: &Self) -> Vec<IRect> {
		match (&self.primitive, &before.primitive) {
			(
				Primitive::Image { rect, frame },
				Primitive::Image {
					rect: rect_before,
					frame: frame_before,
				},
			) if rect == rect_before
				&& self.clip == before.clip
				&& frame.size() == frame_before.size()
				&& let Some(written) =
					frame.damage_since(frame_before.revision()) =>
			{
				written
					.into_iter()
					.map(|written| {
						scale_damage(written, frame.size(), *rect)
							.intersect(self.bounds)
					})
					.collect()
			}
			(Primitive::Cells(sheet), Primitive::Cells(sheet_before))
				if self.clip == before.clip
					&& let Some(changed) = sheet.damage_since(sheet_before) =>
			{
				changed
					.into_iter()
					.map(|rect| rect.intersect(self.bounds))
					.collect()
			}
			_ => vec![self.bounds, before.bounds],
		}
	}
}

/// The pixels of `rect` showing any of `written`, part of a picture `size`
/// large drawn over it.
pub(crate) fn scale_damage(written: URect, size: UVec2, rect: IRect) -> IRect {
	let extent = rect.size().as_uvec2();
	let start = written.min * extent / size;
	let end = UVec2::new(
		(written.max.x * extent.x).div_ceil(size.x),
		(written.max.y * extent.y).div_ceil(size.y),
	);
	IRect::from_corners(rect.min + start.as_ivec2(), rect.min + end.as_ivec2())
}

impl Primitive {
	/// Each symbol of the text it draws, a character with any marks over it,
	/// with the pixels it covers and its color: none of a box or a picture, nor
	/// of a cell showing none.
	pub fn symbols(&self) -> Vec<(SmolStr, IRect, Rgba8)> {
		match self {
			Self::Glyphs {
				origin,
				text,
				face,
				multiple,
				color,
			} => {
				let cell = (face.cell_size() * *multiple).as_ivec2();
				text_ext::place_symbols(text)
					.map(|(symbol, column, columns)| {
						let start =
							*origin + IVec2::new(column as i32, 0) * cell;
						let size = IVec2::new(columns as i32, 1) * cell;
						let rect = IRect::from_corners(start, start + size);
						(symbol, rect, *color)
					})
					.collect()
			}
			Self::Cells(sheet) => (0..)
				.zip(sheet.rows())
				.flat_map(|(y, row)| {
					(0..)
						.zip(row)
						.map(move |(x, cell)| (UVec2::new(x, y), cell))
				})
				// a wide one once, over every column it takes
				.filter(|(_, cell)| cell.column == 0)
				.filter_map(|(start, cell)| {
					let size = UVec2::new(cell.columns.into(), 1);
					let rect =
						sheet.rect(URect::from_corners(start, start + size));
					Some((cell.symbol.clone()?, rect, cell.ink))
				})
				.collect(),
			_ => default(),
		}
	}

	/// The pixels this primitive can touch.
	pub fn bounds(&self) -> IRect {
		match self {
			Self::Rect { rect, .. } | Self::Image { rect, .. } => *rect,
			Self::Ring { outer, .. } => *outer,
			Self::Cells(sheet) => sheet.bounds(),
			Self::Glyphs {
				origin,
				text,
				face,
				multiple,
				..
			} => {
				let cell = face.cell_size() * *multiple;
				let columns = text_ext::display_width(text) as i32;
				IRect::from_corners(
					*origin,
					*origin
						+ IVec2::new(columns * cell.x as i32, cell.y as i32),
				)
			}
			Self::Path {
				commands,
				transform,
				style,
				..
			} => {
				let bounds = match style {
					PathStyle::Fill(fill) => zeno::bounds(
						commands,
						*fill,
						Some(to_transform(transform)),
					),
					PathStyle::Stroke(width) => zeno::bounds(
						commands,
						zeno::Stroke::new(*width),
						Some(to_transform(transform)),
					),
				};
				// a pixel of margin for the coverage of a partial edge
				IRect::new(
					ops::floor(bounds.min.x) as i32 - 1,
					ops::floor(bounds.min.y) as i32 - 1,
					ops::ceil(bounds.max.x) as i32 + 1,
					ops::ceil(bounds.max.y) as i32 + 1,
				)
			}
		}
	}
}

/// A zeno [`Transform`] from its six numbers, svg's `matrix(a b c d e f)`.
pub(crate) fn to_transform([a, b, c, d, e, f]: &[f32; 6]) -> Transform {
	Transform::new(*a, *b, *c, *d, *e, *f)
}

/// The six numbers of a zeno [`Transform`], svg's `matrix(a b c d e f)`.
pub(crate) fn from_transform(transform: &Transform) -> [f32; 6] {
	[
		transform.xx,
		transform.xy,
		transform.yx,
		transform.yy,
		transform.x,
		transform.y,
	]
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::style::DecorationLine;

	/// Paint only `regions` of `list` onto the `size` surface `bytes` holds.
	fn paint(
		bytes: &mut [u8],
		size: UVec2,
		list: &DisplayList,
		regions: &[IRect],
	) {
		let mut canvas = Canvas::new(bytes, size, PixelFormat::Rgb888);
		let mut scratch = PaintScratch::default();
		for region in regions {
			canvas.clear(*region, Rgba8([255; 4]));
			for paint in list.paints() {
				canvas.draw(paint, *region, &mut scratch);
			}
		}
	}

	/// The regions `after` damages of `before`, repainting which alone leaves
	/// the surface as repainting all of it does.
	fn repainted(
		size: UVec2,
		before: &DisplayList,
		after: &DisplayList,
	) -> Vec<IRect> {
		let surface = IRect::from_corners(IVec2::ZERO, size.as_ivec2());
		let mut bytes = vec![0; PixelFormat::Rgb888.len(size)];
		paint(&mut bytes, size, before, &[surface]);
		let mut whole = bytes.clone();
		let damage = after.damage(before, surface);
		paint(&mut bytes, size, after, &damage);
		paint(&mut whole, size, after, &[surface]);
		(bytes == whole).xpect_true();
		damage
	}

	/// Repainting only what a write to a picture damaged leaves the surface
	/// as repainting all of it does, at its own size, scaled either way and
	/// clipped, and never repaints it whole.
	#[beet_core::test]
	fn repaints_what_a_picture_wrote() {
		let size = UVec2::new(40, 40);
		let clip = IRect::new(0, 0, 30, 40);
		let list = |rect: IRect, frame: &PixelFrame| {
			let mut list = DisplayList::default();
			let frame = frame.clone();
			let image = Primitive::Image { rect, frame };
			list.push(Entity::PLACEHOLDER, vec![Paint::new(image, clip)]);
			list
		};
		for rect in [
			IRect::new(3, 5, 19, 21),
			IRect::new(3, 5, 40, 34),
			IRect::new(3, 5, 10, 14),
		] {
			for position in [UVec2::ZERO, UVec2::new(5, 9), UVec2::new(14, 13)]
			{
				let mut frame =
					PixelFrame::filled(UVec2::new(16, 16), [90, 0, 0, 255]);
				let before = list(rect, &frame);
				let written =
					URect::from_corners(position, position + UVec2::new(2, 3));
				frame
					.copy_from(written, &[0, 200, 40, 255].repeat(6))
					.unwrap();
				repainted(size, &before, &list(rect, &frame))
					.iter()
					.map(|rect| rect.width() * rect.height())
					.sum::<i32>()
					.xpect_less_than(rect.width() * rect.height() / 4);
			}
		}
	}

	/// A line changed in many places is one region, repainted as it would be
	/// whole, at any scale and clipped.
	#[beet_core::test]
	fn repaints_a_line_once() {
		let size = UVec2::new(400, 120);
		let clip = IRect::new(3, 2, 391, 118);
		let list = |multiple: u32, shade: u8| {
			let cell = BitmapFace::Fixed10x20.cell_size() * multiple;
			let paints = (0..60 / multiple.pow(2))
				.flat_map(|index| {
					let columns = 40 / multiple;
					let corner = UVec2::new(index % columns, index / columns);
					let origin = (corner * cell).as_ivec2();
					[
						Primitive::Rect {
							rect: IRect::from_corners(
								origin,
								origin + cell.as_ivec2(),
							),
							radii: [0.; 4],
							color: Rgba8([shade, index as u8 * 4, 90, 255]),
						},
						Primitive::Glyphs {
							origin,
							text: "g".into(),
							face: BitmapFace::Fixed10x20,
							multiple,
							// one in three seen through
							color: Rgba8([
								0,
								shade,
								0,
								255 - (index % 3 / 2) as u8 * 100,
							]),
						},
					]
				})
				.map(|primitive| Paint::new(primitive, clip))
				.collect();
			let mut list = DisplayList::default();
			list.push(Entity::PLACEHOLDER, paints);
			list
		};
		for (multiple, lines) in [(1, 2), (2, 1)] {
			repainted(size, &list(multiple, 40), &list(multiple, 200))
				.len()
				.xpect_eq(lines);
		}
	}

	/// A short gap in a line is repainted with it, and what lies between two
	/// pictures or two lines is not.
	#[beet_core::test]
	fn joins_only_across_a_short_gap() {
		let pair = |gap: i32, height: i32| {
			vec![
				IRect::new(0, 0, 10, height),
				IRect::new(10 + gap, 0, 20 + gap, height),
			]
		};
		join_line(pair(30, 20)).xpect_eq(vec![IRect::new(0, 0, 50, 20)]);
		for apart in [pair(200, 20), pair(30, 400), vec![
			IRect::new(0, 0, 10, 20),
			IRect::new(0, 20, 10, 40),
		]] {
			join_line(apart.clone()).xpect_eq(apart);
		}
	}

	/// Only the cells of a sheet that changed are repainted, a line at a time,
	/// each half of a wide glyph alone, and all of one that moved.
	#[beet_core::test]
	fn repaints_the_cells_that_changed() {
		let size = UVec2::new(200, 100);
		let surface = IRect::new(0, 0, 200, 100);
		let sheet = |origin: IVec2, change: &dyn Fn(usize, &mut SheetCell)| {
			let cells = (0..24)
				.map(|index| {
					let mut cell = SheetCell {
						symbol: Some("中".into()),
						columns: 2,
						column: index as u8 % 2,
						lines: DecorationLine {
							underline: true,
							line_through: index % 3 == 0,
							overline: index % 4 == 0,
						},
						ink: Rgba8([200, 30, 40, 255 - index as u8 * 5]),
						background: Rgba8([20, 90, 40, index as u8 * 10]),
						line_color: Rgba8([20, 30, 240, 180]),
					};
					change(index, &mut cell);
					cell
				})
				.collect();
			let sheet = CellSheet::new(
				origin,
				UVec2::new(8, 3),
				BitmapFace::Fixed10x20,
				2,
				cells,
			);
			let mut list = DisplayList::default();
			// its first cell and its last line partly clipped away
			let clip = IRect::new(5, 3, 190, 97);
			let paint = Paint::new(Primitive::Cells(sheet), clip);
			list.push(Entity::PLACEHOLDER, vec![paint]);
			list
		};
		let still = sheet(IVec2::ZERO, &|_, _| {});
		repainted(size, &still, &still).xpect_empty();
		let changed = sheet(IVec2::ZERO, &|index, cell| {
			if [2, 5, 17].contains(&index) {
				cell.ink = Rgba8::BLACK;
			}
		});
		repainted(size, &still, &changed).xpect_eq(vec![
			IRect::new(40, 3, 120, 40),
			IRect::new(20, 80, 40, 97),
		]);
		repainted(size, &still, &sheet(IVec2::new(7, 0), &|_, _| {}))
			.xpect_eq(vec![IRect::new(5, 3, 167, 97)]);
		still.damage(&default(), surface).len().xpect_eq(1);
	}

	/// A picture moved, or replaced by another, is repainted whole, where it
	/// was and where it is.
	#[beet_core::test]
	fn repaints_a_picture_moved_or_replaced() {
		let surface = IRect::new(0, 0, 40, 40);
		let list = |rect: IRect, frame: &PixelFrame| {
			let mut list = DisplayList::default();
			let frame = frame.clone();
			let image = Primitive::Image { rect, frame };
			list.push(Entity::PLACEHOLDER, vec![Paint::new(image, surface)]);
			list
		};
		let (here, there) = (IRect::new(0, 0, 8, 8), IRect::new(20, 9, 28, 17));
		let frame = PixelFrame::filled(UVec2::new(8, 8), [0; 4]);
		let other = PixelFrame::filled(UVec2::new(8, 8), [0; 4]);
		let before = list(here, &frame);
		before.damage(&before, surface).xpect_empty();
		list(there, &frame)
			.damage(&before, surface)
			.xpect_eq(vec![here, there]);
		list(here, &other)
			.damage(&before, surface)
			.xpect_eq(vec![here]);
	}
}
