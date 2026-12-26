use super::SurfaceMetrics;
use crate::render::text_ext;
use crate::style::Length;
use beet_core::prelude::*;
use bevy::math::UVec2;
use bevy::math::Vec2;

/// How a surface measures text in its units. Lines wrap in columns either
/// way, as a monospace face sets them, and a column and a line become units
/// here.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub enum TextMeasure {
	/// A unit per `unicode_width` column and a line per row, larger text
	/// taking fullwidth glyphs or the block font (`FontScale`).
	#[default]
	Cells,
	/// A compiled-in monospace bitmap face at a whole multiple of its size.
	Bitmap(BitmapFace),
}

impl TextMeasure {
	/// The multiple a run of text at `font_size` is set at, the nearest whole
	/// multiple of the face's line height and at least one. Cells set every
	/// size at one, their scaling being glyphs rather than units.
	pub fn scale(&self, font_size: Length, metrics: &SurfaceMetrics) -> u32 {
		match self {
			Self::Cells => 1,
			Self::Bitmap(face) => {
				let size = metrics.font_units(font_size);
				(ops::round(size / face.glyph_size().y as f32) as u32).max(1)
			}
		}
	}

	/// The units a column and a line take at `scale`.
	pub fn cell(&self, scale: u32) -> UVec2 {
		match self {
			Self::Cells => UVec2::ONE,
			Self::Bitmap(face) => face.glyph_size() * scale.max(1),
		}
	}

	/// `columns` by `lines` of text at `scale`, in units.
	pub fn extent(&self, columns_lines: UVec2, scale: u32) -> UVec2 {
		columns_lines * self.cell(scale)
	}

	/// The whole columns `units` hold at `scale`.
	pub fn columns(&self, units: u32, scale: u32) -> u32 {
		units / self.cell(scale).x.max(1)
	}
}

/// A monospace bitmap face compiled into the binary, one bit a pixel, drawn
/// at whole multiples so it stays crisp on a panel.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum BitmapFace {
	/// X11's misc-fixed 10x20, public domain: its printable ASCII and the
	/// markers a document draws.
	///
	/// With the `pixel_unicode` feature, all it draws of the Basic
	/// Multilingual Plane, ie accents, box drawing and braille, and for a
	/// character two columns wide its companion 18x18, ie Chinese, Japanese
	/// and Korean.
	#[default]
	Fixed10x20,
}

impl BitmapFace {
	/// The sets of glyphs this face is drawn from, the first holding a
	/// character drawing it.
	fn sets(&self) -> &'static [GlyphSet] {
		cfg_if! {
			if #[cfg(feature = "pixel_unicode")] {
				const FIXED_10X20: &[GlyphSet] = &[
					GlyphSet {
						size: UVec2::new(10, 20),
						bytes: include_bytes!("fixed_10x20.glyphs"),
					},
					GlyphSet {
						size: UVec2::new(18, 18),
						bytes: include_bytes!("fixed_18x18_wide.glyphs"),
					},
				];
			} else {
				const FIXED_10X20: &[GlyphSet] = &[GlyphSet {
					size: UVec2::new(10, 20),
					bytes: include_bytes!("fixed_10x20_ascii.glyphs"),
				}];
			}
		}
		match self {
			Self::Fixed10x20 => FIXED_10X20,
		}
	}

	/// A column's cell in pixels, its advance by its line height.
	pub fn glyph_size(&self) -> UVec2 {
		match self {
			Self::Fixed10x20 => UVec2::new(10, 20),
		}
	}

	/// The pixel row the glyphs stand on, counted from a line's top.
	pub fn baseline(&self) -> u32 {
		match self {
			Self::Fixed10x20 => 15,
		}
	}

	/// The glyph drawing `ch` over `columns` columns, or `None` for a
	/// character that draws nothing, ie a space or a joiner.
	///
	/// A character the face lacks is a box as wide as it is, so text is never
	/// silently short of one.
	pub fn glyph(&self, ch: char, columns: u32) -> Option<BitmapGlyph> {
		if text_ext::is_blank(ch) {
			return None;
		}
		let size = self.glyph_size() * UVec2::new(columns.max(1), 1);
		let shape = self
			.sets()
			.iter()
			.find_map(|set| {
				set.bits(ch).map(|bits| GlyphShape::Packed {
					bits,
					size: set.size,
				})
			})
			.unwrap_or(match ch {
				'\u{2022}' | '\u{2500}' | '\u{2501}' | '\u{2502}'
				| '\u{2588}' | '\u{258C}' | '\u{25B8}' | '\u{25BE}'
				| '\u{25CF}' => GlyphShape::Marker(ch),
				_ => GlyphShape::Missing,
			});
		Some(BitmapGlyph {
			face: *self,
			size,
			shape,
		})
	}
}

/// A character of a [`BitmapFace`], read a pixel at a time, equal to another
/// that draws the same pixels, as every character the face lacks does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BitmapGlyph {
	face: BitmapFace,
	/// The pixels of every column it is drawn over.
	size: UVec2,
	shape: GlyphShape,
}

/// What a [`BitmapGlyph`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GlyphShape {
	/// A packed glyph, centered across its columns.
	Packed { bits: &'static [u8], size: UVec2 },
	/// A geometric glyph a document's markers draw, for a face without it.
	Marker(char),
	/// The box standing for a character the face lacks.
	Missing,
}

impl BitmapGlyph {
	/// The pixels of every column it is drawn over, by its line.
	pub fn size(&self) -> UVec2 { self.size }

	/// Whether it inks the pixel at `x`, `y` of its columns.
	pub fn inks(&self, x: u32, y: u32) -> bool {
		if x >= self.size.x || y >= self.size.y {
			return false;
		}
		match self.shape {
			GlyphShape::Packed { bits, size } => {
				let inset = self.size.x.saturating_sub(size.x) / 2;
				let Some(x) = x.checked_sub(inset) else {
					return false;
				};
				let bit = y * size.x + x;
				x < size.x
					&& y < size.y && bits[(bit / 8) as usize] >> (7 - bit % 8) & 1
					== 1
			}
			GlyphShape::Marker(ch) => self.marker_inks(ch, x, y),
			GlyphShape::Missing => {
				// a pixel in from its columns, from the capitals' height to
				// the baseline
				let (left, right) = (1, self.size.x - 2);
				let (top, bottom) = (3, self.face.baseline());
				(left..=right).contains(&x)
					&& (top..=bottom).contains(&y)
					&& (x == left || x == right || y == top || y == bottom)
			}
		}
	}

	/// Whether the pixel at `x`, `y` is inked for the marker `ch`, drawn from
	/// its shape about the cell's middle.
	fn marker_inks(&self, ch: char, x: u32, y: u32) -> bool {
		let size = self.size.as_vec2();
		// the pixel's center against the cell's center at x-height
		let middle =
			Vec2::new(size.x / 2., self.face.baseline() as f32 - size.y / 4.);
		let offset = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - middle;
		// half the x-height, the extent of a marker about its middle
		let half = size.y / 5.;
		match ch {
			// a bullet, `•`
			'\u{2022}' => offset.length() <= half * 0.75,
			// a light horizontal line, `─`, across the whole cell
			'\u{2500}' => ops::floor(offset.y + 0.5) == 0.,
			// a heavy horizontal line, `━`, a slider's filled track
			'\u{2501}' => ops::floor(offset.y / 3. + 0.5) == 0.,
			// a filled circle, `●`, a slider's thumb
			'\u{25CF}' => offset.length() <= half,
			// a light vertical line, `│`, down the whole cell
			'\u{2502}' => ops::floor(offset.x + 0.5) == 0.,
			// a full block, `█`
			'\u{2588}' => true,
			// a left half block, `▌`
			'\u{258C}' => offset.x < 0.,
			// a small right-pointing triangle, `▸`
			'\u{25B8}' => {
				offset.x >= -half * 0.6
					&& offset.y.abs() <= (half * 0.6 - offset.x) * 0.66
			}
			// a small down-pointing triangle, `▾`
			'\u{25BE}' => {
				offset.y >= -half * 0.6
					&& offset.x.abs() <= (half * 0.6 - offset.y) * 0.66
			}
			_ => false,
		}
	}
}

/// Glyphs of one size packed by `pack_glyphs.py`, which says how.
struct GlyphSet {
	/// Each glyph's pixels, across and down.
	size: UVec2,
	bytes: &'static [u8],
}

impl GlyphSet {
	/// The pixels of `ch`, rows from the top, or `None` where it holds none.
	fn bits(&self, ch: char) -> Option<&'static [u8]> {
		let code = u16::try_from(ch as u32).ok()?;
		let read = |index: usize| {
			u16::from_le_bytes([
				self.bytes[index * 2],
				self.bytes[index * 2 + 1],
			])
		};
		let count = read(0) as usize;
		// the first character not before `code`
		let (mut low, mut high) = (0, count);
		while low < high {
			let middle = (low + high) / 2;
			match read(1 + middle) < code {
				true => low = middle + 1,
				false => high = middle,
			}
		}
		if low == count || read(1 + low) != code {
			return None;
		}
		let len = (self.size.x * self.size.y).div_ceil(8) as usize;
		let start = 2 + count * 2 + low * len;
		Some(&self.bytes[start..start + len])
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The glyph `ch` as rows of `#` and `.` over its columns.
	fn glyph(ch: char) -> String {
		let face = BitmapFace::Fixed10x20;
		let columns = text_ext::unicode_width(ch).max(1) as u32;
		let glyph = face.glyph(ch, columns);
		(0..20)
			.map(|y| {
				(0..columns * 10)
					.map(|x| {
						match glyph.is_some_and(|glyph| glyph.inks(x, y)) {
							true => '#',
							false => '.',
						}
					})
					.collect::<String>()
			})
			.collect::<Vec<_>>()
			.join("\n")
	}

	#[beet_core::test]
	fn reads_a_glyph() {
		glyph('A').lines().nth(10).unwrap().xpect_eq(".########.");
		glyph(' ').contains('#').xpect_false();
	}

	/// A character no face holds is a box as wide as the character, and one
	/// that draws nothing anywhere is no box.
	#[beet_core::test]
	fn a_lacking_glyph_is_a_box() {
		// a private use character, and an emoji two columns wide
		let narrow = glyph('\u{F8FE}');
		narrow.lines().nth(3).unwrap().xpect_eq(".########.");
		narrow.lines().nth(9).unwrap().xpect_eq(".#......#.");
		narrow.lines().nth(15).unwrap().xpect_eq(".########.");
		glyph('🦀')
			.lines()
			.nth(3)
			.unwrap()
			.xpect_eq(".##################.");
		for ch in ['\u{a0}', '\u{200D}', '\u{FE0F}', '\u{3000}', '\t'] {
			glyph(ch).contains('#').xpect_false();
		}
	}

	/// The markers a document draws are drawn by every face, never as a box.
	#[beet_core::test]
	fn draws_markers() {
		for ch in ['•', '─', '━', '●', '│', '█', '▌', '▸', '▾']
		{
			glyph(ch).contains('#').xpect_true();
			glyph(ch).xpect_not_eq(glyph('\u{F8FE}'));
		}
		glyph('─')
			.lines()
			.filter(|line| line.contains('#'))
			.count()
			.xpect_eq(1);
	}

	/// Lines drawn in neighboring cells meet, across and down.
	#[cfg(feature = "pixel_unicode")]
	#[beet_core::test]
	fn box_drawing_joins() {
		let row = |ch, y| glyph(ch).lines().nth(y).unwrap().to_string();
		row('─', 9).xpect_eq("##########");
		row('┼', 9).xpect_eq("##########");
		row('┐', 9).xpect_eq("#####.....");
		row('┌', 9).xpect_eq("....######");
		row('┌', 19).xpect_eq(row('│', 0));
		row('└', 0).xpect_eq(row('│', 0));
	}

	/// A wide character is centered over both its columns.
	#[cfg(feature = "pixel_unicode")]
	#[beet_core::test]
	fn draws_a_wide_character() {
		glyph('中').lines().nth(1).unwrap().len().xpect_eq(20);
		glyph('中').xpect_not_eq(glyph('🦀'));
		// its eighteen pixels leave one clear either side
		glyph('中')
			.lines()
			.all(|line| line.starts_with('.') && line.ends_with('.'))
			.xpect_true();
	}

	#[beet_core::test]
	fn scales_by_font_size() {
		let text = TextMeasure::Bitmap(BitmapFace::Fixed10x20);
		let metrics = SurfaceMetrics::pixel(20.);
		text.scale(Length::Rem(1.), &metrics).xpect_eq(1);
		text.scale(Length::Rem(2.), &metrics).xpect_eq(2);
		text.scale(Length::Px(8.), &metrics).xpect_eq(1);
		text.scale(Length::Rem(1.), &metrics.with_scale(2.))
			.xpect_eq(2);
		text.extent(UVec2::new(3, 2), 2)
			.xpect_eq(UVec2::new(60, 80));
		TextMeasure::Cells
			.scale(Length::Rem(3.), &SurfaceMetrics::CHARCELL)
			.xpect_eq(1);
	}
}
