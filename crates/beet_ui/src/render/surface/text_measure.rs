use super::SurfaceMetrics;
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
	/// X11's misc-fixed 10x20, public domain, its printable ASCII packed as
	/// embedded-graphics 0.8 packs it: sixteen glyphs a row, each row of
	/// pixels most significant bit first.
	#[default]
	Fixed10x20,
}

impl BitmapFace {
	/// How many printable ASCII characters there are, the first of
	/// [`Self::GLYPHS`].
	const ASCII: usize = 95;

	/// The shapes a document's markers draw, which the packed glyphs lack: each
	/// says whether it inks a pixel by its center from the cell's middle at
	/// x-height, given half the x-height, a marker's extent about it.
	const SHAPES: [(char, fn(Vec2, f32) -> bool); 9] = [
		// a bullet, `•`
		('\u{2022}', |place, half| place.length() <= half * 0.75),
		// a light horizontal line, `─`, across the whole cell
		('\u{2500}', |place, _| ops::floor(place.y + 0.5) == 0.),
		// a light vertical line, `│`, down the whole cell
		('\u{2502}', |place, _| ops::floor(place.x + 0.5) == 0.),
		// a full block, `█`
		('\u{2588}', |_, _| true),
		// a left half block, `▌`
		('\u{258C}', |place, _| place.x < 0.),
		// a heavy horizontal line, `━`, a slider's filled track
		('\u{2501}', |place, _| ops::floor(place.y / 3. + 0.5) == 0.),
		// a filled circle, `●`, a slider's thumb
		('\u{25CF}', |place, half| place.length() <= half),
		// a small right-pointing triangle, `▸`
		('\u{25B8}', |place, half| {
			place.x >= -half * 0.6
				&& place.y.abs() <= (half * 0.6 - place.x) * 0.66
		}),
		// a small down-pointing triangle, `▾`
		('\u{25BE}', |place, half| {
			place.y >= -half * 0.6
				&& place.x.abs() <= (half * 0.6 - place.y) * 0.66
		}),
	];

	/// Every character the face has a glyph of: its printable ASCII, then the
	/// shapes a document's markers draw.
	pub const GLYPHS: [char; Self::ASCII + Self::SHAPES.len()] = {
		let mut glyphs = [' '; Self::ASCII + Self::SHAPES.len()];
		let mut index = 0;
		while index < glyphs.len() {
			glyphs[index] = match index < Self::ASCII {
				true => (b' ' + index as u8) as char,
				false => Self::SHAPES[index - Self::ASCII].0,
			};
			index += 1;
		}
		glyphs
	};

	/// Where `ch`'s glyph is in [`Self::GLYPHS`], that of `?` for every
	/// character the face lacks.
	pub fn glyph_index(&self, ch: char) -> usize {
		match ch {
			' '..='~' => ch as usize - ' ' as usize,
			_ => Self::SHAPES
				.iter()
				.position(|(shape, _)| *shape == ch)
				.map(|index| Self::ASCII + index)
				.unwrap_or('?' as usize - ' ' as usize),
		}
	}

	/// The packed glyphs, sixteen to a row.
	fn atlas(&self) -> &'static [u8] {
		match self {
			Self::Fixed10x20 => include_bytes!("fixed_10x20.raw"),
		}
	}

	/// A glyph's cell in pixels, its advance by its line height.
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

	/// Whether `ch`'s glyph inks the pixel at `x`, `y` of its cell.
	pub fn inks(&self, ch: char, x: u32, y: u32) -> bool {
		let size = self.glyph_size();
		if x >= size.x || y >= size.y {
			return false;
		}
		let index = self.glyph_index(ch);
		if let Some(shape) = index.checked_sub(Self::ASCII) {
			let (_, inks) = Self::SHAPES[shape];
			let cell = size.as_vec2();
			let middle =
				Vec2::new(cell.x / 2., self.baseline() as f32 - cell.y / 4.);
			let center = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
			return inks(center - middle, cell.y / 5.);
		}
		let index = index as u32;
		let row_bytes = (size.x * 16).div_ceil(8);
		let px = (index % 16) * size.x + x;
		let py = (index / 16) * size.y + y;
		self.atlas()
			.get((py * row_bytes + px / 8) as usize)
			.is_some_and(|byte| byte >> (7 - px % 8) & 1 == 1)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The glyph `ch` as rows of `#` and `.`.
	fn glyph(ch: char) -> String {
		let face = BitmapFace::Fixed10x20;
		(0..20)
			.map(|y| {
				(0..10)
					.map(|x| if face.inks(ch, x, y) { '#' } else { '.' })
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

	#[beet_core::test]
	fn lacking_glyphs_draw_a_question_mark() {
		glyph('é').xpect_eq(glyph('?'));
	}

	/// The markers a document draws are drawn from their shapes, never `?`.
	#[beet_core::test]
	fn draws_marker_shapes() {
		for ch in BitmapFace::GLYPHS.into_iter().skip(BitmapFace::ASCII) {
			let index = BitmapFace::Fixed10x20.glyph_index(ch);
			BitmapFace::GLYPHS[index].xpect_eq(ch);
			glyph(ch).contains('#').xpect_true();
			(glyph(ch) != glyph('?')).xpect_true();
		}
		glyph('─')
			.lines()
			.filter(|line| line.contains('#'))
			.count()
			.xpect_eq(1);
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
