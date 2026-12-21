use super::*;
use crate::prelude::BitmapFace;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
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

	/// Fill `region` with `color`, its opacity ignored.
	pub fn clear(&mut self, region: IRect, color: Rgba8) {
		let [red, green, blue, _] = color.0;
		for y in region.min.y..region.max.y {
			for x in region.min.x..region.max.x {
				let index = self.index(x, y);
				self.format
					.write(&mut self.bytes[index..], [red, green, blue]);
			}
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
				self.cover(region, Fill::NonZero.into(), None, *color, scratch);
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
				self.cover(region, Fill::EvenOdd.into(), None, *color, scratch);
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
				scratch.commands.clear();
				scratch.commands.extend_from_slice(commands);
				let style = match style {
					PathStyle::Fill(fill) => Style::Fill(*fill),
					PathStyle::Stroke(width) => {
						Style::Stroke(zeno::Stroke::new(*width))
					}
				};
				self.cover(
					region,
					style,
					Some(to_transform(transform)),
					*color,
					scratch,
				);
			}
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
		for y in rect.min.y..rect.max.y {
			for x in rect.min.x..rect.max.x {
				self.blend(x, y, color, 255);
			}
		}
	}

	/// Blend `color` over `region` through the coverage of the path in
	/// `scratch.commands` drawn in `style`, placed by `transform`.
	fn cover(
		&mut self,
		region: IRect,
		style: Style,
		transform: Option<zeno::Transform>,
		color: Rgba8,
		scratch: &mut PaintScratch,
	) {
		let size = region.size().as_uvec2();
		scratch.coverage.clear();
		scratch.coverage.resize((size.x * size.y) as usize, 0);
		// the mask's first pixel is the region's corner on the surface
		Mask::with_scratch(&scratch.commands, &mut scratch.paths)
			.style(style)
			.transform(transform)
			.size(size.x, size.y)
			.offset((-region.min.as_vec2()).to_array())
			.render_into(&mut scratch.coverage, None);
		for row in 0..size.y as i32 {
			for column in 0..size.x as i32 {
				let coverage =
					scratch.coverage[(row * size.x as i32 + column) as usize];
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
		let cell = face.glyph_size().as_ivec2() * multiple;
		for (column, ch) in text.chars().enumerate() {
			let corner = origin + IVec2::new(column as i32 * cell.x, 0);
			let glyph =
				IRect::from_corners(corner, corner + cell).intersect(region);
			for y in glyph.min.y..glyph.max.y {
				for x in glyph.min.x..glyph.max.x {
					let at = (IVec2::new(x, y) - corner) / multiple;
					if face.inks(ch, at.x as u32, at.y as u32) {
						self.blend(x, y, color, 255);
					}
				}
			}
		}
	}
}

/// Add `rect` to `commands`, its corners rounded by `radii` clockwise from the
/// top left, each held within half the shorter side.
pub(crate) fn add_rounded_rect(
	commands: &mut Vec<Command>,
	rect: IRect,
	radii: [f32; 4],
) {
	let (min, max) = (rect.min.as_vec2(), rect.max.as_vec2());
	let limit = (max - min).min_element().max(0.) / 2.;
	let [top_left, top_right, bottom_right, bottom_left] =
		radii.map(|radius| radius.clamp(0., limit));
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
	commands.move_to([min.x + top_left, min.y]);
	commands.line_to([max.x - top_right, min.y]);
	if top_right > 0. {
		corner(
			commands,
			Vec2::new(max.x - top_right, min.y),
			Vec2::new(max.x, min.y + top_right),
			Vec2::new(max.x, min.y),
		);
	}
	commands.line_to([max.x, max.y - bottom_right]);
	if bottom_right > 0. {
		corner(
			commands,
			Vec2::new(max.x, max.y - bottom_right),
			Vec2::new(max.x - bottom_right, max.y),
			Vec2::new(max.x, max.y),
		);
	}
	commands.line_to([min.x + bottom_left, max.y]);
	if bottom_left > 0. {
		corner(
			commands,
			Vec2::new(min.x + bottom_left, max.y),
			Vec2::new(min.x, max.y - bottom_left),
			Vec2::new(min.x, max.y),
		);
	}
	commands.line_to([min.x, min.y + top_left]);
	if top_left > 0. {
		corner(
			commands,
			Vec2::new(min.x, min.y + top_left),
			Vec2::new(min.x + top_left, min.y),
			Vec2::new(min.x, min.y),
		);
	}
	commands.close();
}
