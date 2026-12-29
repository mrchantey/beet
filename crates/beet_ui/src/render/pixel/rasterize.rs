use super::*;
use crate::prelude::BitmapFace;
use crate::prelude::BitmapGlyph;
use crate::prelude::PixelFrame;
use crate::render::text_ext;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::Rect;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::math::Vec2;
use zeno::Command;
use zeno::Fill;
use zeno::Mask;
use zeno::PathBuilder;
use zeno::Style;

/// The memory a frame's coverage is drawn in, kept between frames so a
/// panel paints without allocating.
#[derive(Default)]
pub struct PaintScratch {
	/// zeno's own working memory.
	paths: zeno::Scratch,
	/// One coverage value a pixel of the region being drawn.
	coverage: Vec<u8>,
	/// The path a rectangle or ring is built into.
	commands: Vec<Command>,
}

/// A frame's bytes as a surface composites into them, each primitive's
/// coverage blended over what lies beneath in srgb.
pub(crate) struct Canvas<'a> {
	bytes: &'a mut [u8],
	size: UVec2,
	format: PixelFormat,
}

impl<'a> Canvas<'a> {
	pub fn new(bytes: &'a mut [u8], size: UVec2, format: PixelFormat) -> Self {
		Self {
			bytes,
			size,
			format,
		}
	}

	/// Fill `region`, which lies on the surface, with `color`, its opacity
	/// ignored: its first row written, and the rest copied from it.
	pub fn clear(&mut self, region: IRect, color: Rgba8) {
		if region.is_empty() {
			return;
		}
		let [red, green, blue, _] = color.0;
		let pixel_bytes = self.format.bytes_per_pixel();
		let row_bytes = region.width() as usize * pixel_bytes;
		let first_row = self.index(region.min.x, region.min.y);
		self.format
			.write(&mut self.bytes[first_row..], [red, green, blue]);
		let mut written = pixel_bytes;
		while written < row_bytes {
			let copied = written.min(row_bytes - written);
			self.bytes.copy_within(
				first_row..first_row + copied,
				first_row + written,
			);
			written += copied;
		}
		for y in region.min.y + 1..region.max.y {
			let row = self.index(region.min.x, y);
			self.bytes
				.copy_within(first_row..first_row + row_bytes, row);
		}
	}

	/// Draw `paint` within `region` of the surface.
	pub fn draw(
		&mut self,
		paint: &Paint,
		region: IRect,
		scratch: &mut PaintScratch,
	) {
		let region = paint.bounds.intersect(region);
		if region.is_empty() {
			return;
		}
		match &paint.primitive {
			Primitive::Rect { rect, radii, color } if *radii == [0.; 4] => {
				self.fill(rect.intersect(region), *color);
			}
			Primitive::Rect { rect, radii, color } => {
				scratch.commands.clear();
				add_rounded_rect(&mut scratch.commands, *rect, *radii);
				self.cover(region, Fill::NonZero, *color, scratch);
			}
			Primitive::Ring {
				outer,
				outer_radii,
				inner,
				inner_radii,
				color,
			} => {
				scratch.commands.clear();
				add_rounded_rect(&mut scratch.commands, *outer, *outer_radii);
				add_rounded_rect(&mut scratch.commands, *inner, *inner_radii);
				self.cover(region, Fill::EvenOdd, *color, scratch);
			}
			Primitive::Glyphs {
				origin,
				text,
				face,
				multiple,
				color,
			} => self.glyphs(region, *origin, text, *face, *multiple, *color),
			Primitive::Path {
				commands,
				transform,
				style,
				color,
			} => {
				scratch.cover_path(region, commands, transform, *style);
				self.blend_coverage(region, *color, scratch);
			}
			Primitive::Image { rect, frame } => {
				self.image(region, *rect, frame);
			}
			Primitive::Cells(sheet) => self.cells(region, sheet),
		}
	}

	/// The byte index of the pixel at `x`, `y`, which lies on the surface.
	fn index(&self, x: i32, y: i32) -> usize {
		self.format.index(self.size, UVec2::new(x as u32, y as u32))
	}

	/// Blend `color` over the pixel at `x`, `y` at `coverage`, 0 to 255.
	fn blend(&mut self, x: i32, y: i32, color: Rgba8, coverage: u8) {
		let alpha = color.alpha() as u32 * coverage as u32 / 255;
		if alpha == 0 {
			return;
		}
		let index = self.index(x, y);
		let [red, green, blue, _] = color.0;
		let rgb = match alpha {
			255 => [red, green, blue],
			alpha => {
				let under = self.format.read(&self.bytes[index..]);
				let mix = |over: u8, under: u8| {
					((over as u32 * alpha + under as u32 * (255 - alpha) + 127)
						/ 255) as u8
				};
				[
					mix(red, under[0]),
					mix(green, under[1]),
					mix(blue, under[2]),
				]
			}
		};
		self.format.write(&mut self.bytes[index..], rgb);
	}

	/// Fill `rect`, which lies on the surface, with `color`.
	fn fill(&mut self, rect: IRect, color: Rgba8) {
		if color.alpha() == 255 {
			self.clear(rect, color);
			return;
		}
		for y in rect.min.y..rect.max.y {
			for x in rect.min.x..rect.max.x {
				self.blend(x, y, color, 255);
			}
		}
	}

	/// Blend `color` over `region` through the coverage of the path in
	/// `scratch.commands` filled by `fill`.
	fn cover(
		&mut self,
		region: IRect,
		fill: Fill,
		color: Rgba8,
		scratch: &mut PaintScratch,
	) {
		scratch.cover(region, fill.into(), None);
		self.blend_coverage(region, color, scratch);
	}

	/// Blend `color` over `region` through the coverage `scratch` holds of it.
	fn blend_coverage(
		&mut self,
		region: IRect,
		color: Rgba8,
		scratch: &PaintScratch,
	) {
		let size = region.size();
		for row in 0..size.y {
			for column in 0..size.x {
				let coverage =
					scratch.coverage[(row * size.x + column) as usize];
				if coverage > 0 {
					self.blend(
						region.min.x + column,
						region.min.y + row,
						color,
						coverage,
					);
				}
			}
		}
	}

	/// Draw `frame` over `rect`, within `region`.
	fn image(&mut self, region: IRect, rect: IRect, frame: &PixelFrame) {
		if frame.size().cmpeq(UVec2::ZERO).any() {
			return;
		}
		for y in region.min.y..region.max.y {
			for x in region.min.x..region.max.x {
				let color = picture_color(frame, rect, IVec2::new(x, y));
				self.blend(x, y, color, 255);
			}
		}
	}

	/// Draw `text` from `origin` in `face` at `multiple`, within `region`.
	fn glyphs(
		&mut self,
		region: IRect,
		origin: IVec2,
		text: &str,
		face: BitmapFace,
		multiple: u32,
		color: Rgba8,
	) {
		let multiple = multiple.max(1) as i32;
		let advance = face.cell_size().x as i32 * multiple;
		for (symbol, column, columns) in text_ext::place_symbols(text) {
			let Some(glyph) = face.glyph(&symbol, columns) else {
				continue;
			};
			let corner = origin + IVec2::new(column as i32 * advance, 0);
			self.glyph(region, corner, &glyph, multiple, color);
		}
	}

	/// Draw `glyph` from `corner` at `multiple`, within `region`.
	fn glyph(
		&mut self,
		region: IRect,
		corner: IVec2,
		glyph: &BitmapGlyph,
		multiple: i32,
		color: Rgba8,
	) {
		let size = glyph.size().as_ivec2() * multiple;
		let shown =
			IRect::from_corners(corner, corner + size).intersect(region);
		if shown.is_empty() {
			return;
		}
		// each run of ink along a line of the glyph is one rectangle
		let first = (shown.min - corner) / multiple;
		let last = (shown.max - corner - IVec2::ONE) / multiple;
		for y in first.y..=last.y {
			let inks = |x: i32| glyph.inks(x as u32, y as u32);
			let mut x = first.x;
			while x <= last.x {
				if !inks(x) {
					x += 1;
					continue;
				}
				let start = x;
				while x <= last.x && inks(x) {
					x += 1;
				}
				let run = IRect::new(start, y, x, y + 1);
				self.fill(
					IRect::from_corners(
						corner + run.min * multiple,
						corner + run.max * multiple,
					)
					.intersect(shown),
					color,
				);
			}
		}
	}

	/// Draw what of `sheet` lies within `region`.
	fn cells(&mut self, region: IRect, sheet: &CellSheet) {
		let shown = sheet.covering(region);
		let (face, multiple) = (sheet.face(), sheet.multiple() as i32);
		for (y, row) in (shown.min.y..shown.max.y)
			.zip(sheet.rows().skip(shown.min.y as usize))
		{
			let row = &row[shown.min.x as usize..shown.max.x as usize];
			let rect = |start: u32, end: u32| {
				sheet.rect(URect::new(start, y, end, y + 1))
			};
			// 1. each run of one background a rectangle
			let mut start = shown.min.x;
			for run in row
				.chunk_by(|before, next| before.background == next.background)
			{
				let end = start + run.len() as u32;
				if run[0].background.alpha() > 0 {
					self.fill(
						rect(start, end).intersect(region),
						run[0].background,
					);
				}
				start = end;
			}
			// 2. each cell's lines, then its part of its glyph
			for (x, cell) in (shown.min.x..).zip(row) {
				let place = rect(x, x + 1);
				let region = place.intersect(region);
				for row in face.drawn_rows(cell.lines) {
					let top = place.min.y + row as i32 * multiple;
					self.fill(
						IRect {
							min: IVec2::new(place.min.x, top),
							max: IVec2::new(place.max.x, top + multiple),
						}
						.intersect(region),
						cell.line_color,
					);
				}
				let glyph = cell
					.symbol
					.as_deref()
					.and_then(|symbol| face.glyph(symbol, cell.columns.into()));
				if let Some(glyph) = glyph {
					let before = cell.column as i32 * place.width();
					let corner = place.min - IVec2::new(before, 0);
					self.glyph(region, corner, &glyph, multiple, cell.ink);
				}
			}
		}
	}
}

impl PaintScratch {
	/// The coverage of a [`Primitive::Path`] over `region`, one value a pixel
	/// row by row.
	pub fn cover_path(
		&mut self,
		region: IRect,
		commands: &[Command],
		transform: &[f32; 6],
		style: PathStyle,
	) -> &[u8] {
		self.commands.clear();
		self.commands.extend_from_slice(commands);
		let style = match style {
			PathStyle::Fill(fill) => Style::Fill(fill),
			PathStyle::Stroke(width) => Style::Stroke(zeno::Stroke::new(width)),
		};
		self.cover(region, style, Some(to_transform(transform)));
		&self.coverage
	}

	/// Cover `region` by the path in `commands` drawn in `style`, placed by
	/// `transform`.
	fn cover(
		&mut self,
		region: IRect,
		style: Style,
		transform: Option<zeno::Transform>,
	) {
		let size = region.size().as_uvec2();
		self.coverage.clear();
		self.coverage.resize((size.x * size.y) as usize, 0);
		// the mask's first pixel is the region's corner on the surface
		Mask::with_scratch(&self.commands, &mut self.paths)
			.style(style)
			.transform(transform)
			.size(size.x, size.y)
			.offset((-region.min.as_vec2()).to_array())
			.render_into(&mut self.coverage, None);
	}
}

/// The color a surface shows at `position` of `frame` drawn over `rect`: the
/// mean of the pixels it covers where the frame is larger, and the one it
/// falls in where it is smaller, so a picture scaled up stays crisp.
pub(crate) fn picture_color(
	frame: &PixelFrame,
	rect: IRect,
	position: IVec2,
) -> Rgba8 {
	let (size, extent) = (frame.size(), rect.size().as_uvec2());
	let within = (position - rect.min).as_uvec2();
	if size == extent {
		return Rgba8(frame.pixel(within));
	}
	let start = within * size / extent;
	let end = ((within + UVec2::ONE) * size / extent).max(start + UVec2::ONE);
	mean_color(frame, start, end)
}

/// The mean of the pixels of `frame` from `start` to before `end`, each
/// weighed by its opacity so what is transparent lends no color.
fn mean_color(frame: &PixelFrame, start: UVec2, end: UVec2) -> Rgba8 {
	if end - start == UVec2::ONE {
		return Rgba8(frame.pixel(start));
	}
	let mut sums = [0u64; 4];
	for y in start.y..end.y {
		for x in start.x..end.x {
			let [red, green, blue, alpha] =
				frame.pixel(UVec2::new(x, y)).map(u64::from);
			sums[0] += red * alpha;
			sums[1] += green * alpha;
			sums[2] += blue * alpha;
			sums[3] += alpha;
		}
	}
	let [red, green, blue, alpha] = sums;
	if alpha == 0 {
		return Rgba8([0; 4]);
	}
	let count = (end - start).as_u64vec2().element_product();
	Rgba8(
		[red / alpha, green / alpha, blue / alpha, alpha / count]
			.map(|channel| channel as u8),
	)
}

/// Add `rect` to `commands`, its corners rounded by `radii` clockwise from the
/// top left, each held within half the shorter side.
pub(crate) fn add_rounded_rect(
	commands: &mut Vec<Command>,
	rect: IRect,
	radii: [f32; 4],
) {
	add_elliptic_rect(
		commands,
		rect.as_rect(),
		hold_radii(radii, rect).map(Vec2::splat),
	);
}

/// The corner `radii` of `rect`, each held within half its shorter side.
pub(crate) fn hold_radii(radii: [f32; 4], rect: IRect) -> [f32; 4] {
	let limit = rect.size().min_element().max(0) as f32 / 2.;
	radii.map(|radius| radius.clamp(0., limit))
}

/// Add `rect` to `commands`, each corner a quarter ellipse of its radii in
/// `radii`, clockwise from the top left, held within half of each side.
///
/// Its curves come of arithmetic alone, where zeno's own arcs come of
/// trigonometry, whose last bit differs between native and wasm.
pub(crate) fn add_elliptic_rect(
	commands: &mut Vec<Command>,
	rect: Rect,
	radii: [Vec2; 4],
) {
	let (min, max) = (rect.min, rect.max);
	let limit = (max - min).max(Vec2::ZERO) / 2.;
	let [top_left, top_right, bottom_right, bottom_left] =
		radii.map(|radius| match radius.clamp(Vec2::ZERO, limit) {
			// a corner flat on either axis is square
			radius if radius.min_element() == 0. => Vec2::ZERO,
			radius => radius,
		});
	// the cubic handle length placing a quarter circle's midpoint on the arc
	const KAPPA: f32 = 0.552_284_8;
	let corner =
		|commands: &mut Vec<Command>, from: Vec2, to: Vec2, center: Vec2| {
			commands.curve_to(
				(from + (center - from) * KAPPA).to_array(),
				(to + (center - to) * KAPPA).to_array(),
				to.to_array(),
			);
		};
	commands.move_to([min.x + top_left.x, min.y]);
	commands.line_to([max.x - top_right.x, min.y]);
	if top_right != Vec2::ZERO {
		corner(
			commands,
			Vec2::new(max.x - top_right.x, min.y),
			Vec2::new(max.x, min.y + top_right.y),
			Vec2::new(max.x, min.y),
		);
	}
	commands.line_to([max.x, max.y - bottom_right.y]);
	if bottom_right != Vec2::ZERO {
		corner(
			commands,
			Vec2::new(max.x, max.y - bottom_right.y),
			Vec2::new(max.x - bottom_right.x, max.y),
			Vec2::new(max.x, max.y),
		);
	}
	commands.line_to([min.x + bottom_left.x, max.y]);
	if bottom_left != Vec2::ZERO {
		corner(
			commands,
			Vec2::new(min.x + bottom_left.x, max.y),
			Vec2::new(min.x, max.y - bottom_left.y),
			Vec2::new(min.x, max.y),
		);
	}
	commands.line_to([min.x, min.y + top_left.y]);
	if top_left != Vec2::ZERO {
		corner(
			commands,
			Vec2::new(min.x, min.y + top_left.y),
			Vec2::new(min.x + top_left.x, min.y),
			Vec2::new(min.x, min.y),
		);
	}
	commands.close();
}
