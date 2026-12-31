use super::SurfaceMetrics;
use crate::render::text_ext;
use crate::style::DecorationLine;
use crate::style::Length;
use beet_core::prelude::*;
use bevy::math::UVec2;
use core::ops::Range;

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
				(ops::round(size / face.cell_size().y as f32) as u32).max(1)
			}
		}
	}

	/// The units a column and a line take at `scale`.
	pub fn cell(&self, scale: u32) -> UVec2 {
		match self {
			Self::Cells => UVec2::ONE,
			Self::Bitmap(face) => face.cell_size() * scale.max(1),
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
/// at whole multiples so it stays crisp on a pixel display.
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
	pub fn cell_size(&self) -> UVec2 {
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

	/// The pixel rows of a line of text its decorations are drawn on: over,
	/// through and under its glyphs, as [`DecorationLine::across`] has them.
	pub fn line_rows(&self) -> [u32; 3] {
		[0, self.cell_size().y / 2, self.baseline() + 1]
	}

	/// The [`line_rows`](Self::line_rows) `lines` are drawn on.
	pub fn drawn_rows(
		&self,
		lines: DecorationLine,
	) -> impl Iterator<Item = u32> {
		self.line_rows()
			.into_iter()
			.zip(lines.across())
			.filter_map(|(row, is_drawn)| is_drawn.then_some(row))
	}

	/// The glyph drawing `symbol`, a character with any marks over it, across
	/// the columns that takes, or `None` where it draws nothing, ie a space or
	/// a joiner.
	///
	/// A character the face lacks is a box as wide as it is, so text is never
	/// silently short of one.
	pub fn glyph(&self, symbol: &str) -> Option<BitmapGlyph> {
		let columns = text_ext::unicode_width(symbol.chars().next()?);
		let mut shapes = symbol
			.chars()
			.filter(|ch| !text_ext::is_blank(*ch))
			.map(|ch| self.shape(ch));
		Some(BitmapGlyph {
			face: *self,
			size: self.cell_size() * UVec2::new(columns.max(1).into(), 1),
			shape: shapes.next()?,
			marks: shapes.collect(),
		})
	}

	/// What draws `ch`.
	fn shape(&self, ch: char) -> GlyphShape {
		self.sets()
			.iter()
			.find_map(|set| {
				set.bits(ch).map(|bits| GlyphShape::Packed {
					bits,
					size: set.size,
				})
			})
			.unwrap_or(GlyphShape::Missing)
	}
}

/// A symbol of a [`BitmapFace`], a character with any marks over it, read a
/// row at a time, equal to another drawn alike, as every character the face
/// lacks is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BitmapGlyph {
	face: BitmapFace,
	/// The pixels of every column it is drawn over.
	size: UVec2,
	shape: GlyphShape,
	/// What is drawn over `shape`.
	marks: Vec<GlyphShape>,
}

/// What a [`BitmapGlyph`] draws of one character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum GlyphShape {
	/// A packed glyph, centered across its columns.
	Packed { bits: &'static [u8], size: UVec2 },
	/// The box standing for a character the face lacks.
	Missing,
}

impl BitmapGlyph {
	/// The pixels of every column it is drawn over, by its line.
	pub fn size(&self) -> UVec2 { self.size }

	/// Whether it inks the pixel at `x`, `y` of its columns.
	pub fn inks(&self, x: u32, y: u32) -> bool {
		x < u32::BITS && self.row(y) << x & GlyphShape::LEFTMOST != 0
	}

	/// Each run of pixels it inks along its row `y`, from the left.
	pub fn runs(&self, y: u32) -> impl Iterator<Item = Range<u32>> {
		let mut row = self.row(y);
		core::iter::from_fn(move || {
			(row != 0).then(|| {
				let start = row.leading_zeros();
				let end = start + (row << start).leading_ones();
				// what is right of the run
				row &= u32::MAX.checked_shr(end).unwrap_or(0);
				start..end
			})
		})
	}

	/// The pixels it inks of its row `y`, see [`GlyphShape::row`].
	fn row(&self, y: u32) -> u32 {
		if y >= self.size.y {
			return 0;
		}
		let row = |shape: &GlyphShape| shape.row(self.face, self.size, y);
		self.marks
			.iter()
			.fold(row(&self.shape), |inked, mark| inked | row(mark))
	}
}

impl GlyphShape {
	/// The bit of a row's first pixel, those after it to the right, and no face
	/// is wider than there are bits.
	const LEFTMOST: u32 = 1 << 31;

	/// The pixels inked of row `y` of a glyph of `face` taking `glyph_size`, a
	/// bit for each from [`LEFTMOST`](Self::LEFTMOST).
	fn row(&self, face: BitmapFace, glyph_size: UVec2, y: u32) -> u32 {
		match self {
			Self::Packed { size, .. } if y >= size.y => 0,
			Self::Packed { bits, size } => {
				// rows follow one another within a byte
				let first = (y * size.x) as usize;
				let bytes = &bits[first / 8..];
				let word = (0..size_of::<u64>()).fold(0, |word, index| {
					word << 8 | bytes.get(index).copied().unwrap_or(0) as u64
				});
				let row = (word << (first % 8)) >> (u64::BITS - size.x);
				let inset = glyph_size.x.saturating_sub(size.x) / 2;
				(row as u32) << (u32::BITS - size.x) >> inset
			}
			Self::Missing => {
				// a pixel in from its columns, from the capitals' height to
				// the baseline
				let (top, bottom) = (3, face.baseline());
				let left = Self::LEFTMOST >> 1;
				let right = Self::LEFTMOST >> (glyph_size.x - 2);
				match y {
					y if y == top || y == bottom => (left << 1) - right,
					y if (top..bottom).contains(&y) => left | right,
					_ => 0,
				}
			}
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
		let glyph = face.glyph(ch.encode_utf8(&mut [0; 4]));
		(0..20)
			.map(|y| {
				(0..columns * 10)
					.map(|x| {
						match glyph
							.as_ref()
							.is_some_and(|glyph| glyph.inks(x, y))
						{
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

	/// A character with marks over it is one glyph, inked where any of them is.
	#[beet_core::test]
	fn marks_are_one_glyph() {
		let face = BitmapFace::Fixed10x20;
		let [letter, mark, both] = ["e", "\u{301}", "e\u{301}"]
			.map(|symbol| face.glyph(symbol).unwrap());
		for (x, y) in (0..20).flat_map(|y| (0..10).map(move |x| (x, y))) {
			both.inks(x, y)
				.xpect_eq(letter.inks(x, y) || mark.inks(x, y));
		}
		// its runs are what it inks
		for y in 0..20 {
			both.runs(y).flatten().collect::<Vec<_>>().xpect_eq(
				(0..10).filter(|x| both.inks(*x, y)).collect::<Vec<_>>(),
			);
		}
		// what draws nothing over a letter leaves it the letter
		face.glyph("e\u{FE0F}").xpect_eq(Some(letter));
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
