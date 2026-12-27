//! [`CellSheet`], a grid of character cells as one thing a surface paints.
use crate::prelude::BitmapFace;
use crate::prelude::BitmapGlyph;
use crate::prelude::Rgba8;
use crate::style::DecorationLine;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::platform::sync::Arc;

/// A grid of character cells set in a bitmap face, ie a terminal's screen:
/// each cell's background, then the lines across it, then its glyph.
///
/// It is one primitive however many colors it holds, so what a grid costs to
/// list, compare and paint is its cells' and never its runs'. Cheap to clone,
/// its cells shared.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSheet {
	/// The top left of its first cell on the surface.
	origin: IVec2,
	/// The cells across and down.
	size: UVec2,
	face: BitmapFace,
	/// The whole multiple of the face's size it is set at.
	multiple: u32,
	/// Its cells in reading order.
	cells: Arc<Vec<SheetCell>>,
}

/// A cell of a [`CellSheet`], what it shows and nothing of where it is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetCell {
	/// The character drawn here, a space for none.
	pub symbol: char,
	/// The columns `symbol` takes.
	pub columns: u8,
	/// Which of those columns this cell is.
	pub column: u8,
	/// The lines drawn across it.
	pub lines: DecorationLine,
	/// The color of `symbol`.
	pub ink: Rgba8,
	/// The color beneath, seen through where it is transparent.
	pub background: Rgba8,
	/// The color of `lines`.
	pub line_color: Rgba8,
}

impl Default for SheetCell {
	fn default() -> Self { Self::BLANK }
}

impl SheetCell {
	/// A cell showing what is beneath the sheet.
	pub const BLANK: Self = Self {
		symbol: ' ',
		columns: 1,
		column: 0,
		lines: DecorationLine::DEFAULT,
		ink: Rgba8([0; 4]),
		background: Rgba8([0; 4]),
		line_color: Rgba8([0; 4]),
	};

	/// The rows of a cell of `face` its lines are drawn on, over, through and
	/// under its glyph.
	pub fn line_rows(face: BitmapFace) -> [u32; 3] {
		[0, face.cell_size().y / 2, face.baseline() + 1]
	}

	/// Those of [`Self::line_rows`] this cell draws.
	pub(crate) fn drawn_rows(
		&self,
		face: BitmapFace,
	) -> impl Iterator<Item = u32> {
		let DecorationLine {
			underline,
			overline,
			line_through,
		} = self.lines;
		Self::line_rows(face)
			.into_iter()
			.zip([overline, line_through, underline])
			.filter_map(|(row, is_drawn)| is_drawn.then_some(row))
	}

	/// The glyph drawing its symbol over every column it takes, `None` for a
	/// blank.
	pub(crate) fn glyph(&self, face: BitmapFace) -> Option<BitmapGlyph> {
		match self.symbol {
			' ' => None,
			symbol => face.glyph(symbol, self.columns as u32),
		}
	}
}

impl CellSheet {
	/// `cells` in reading order, `size` of them, each set in `face` at
	/// `multiple` of its size from `origin`. What `cells` lacks is blank.
	pub fn new(
		origin: IVec2,
		size: UVec2,
		face: BitmapFace,
		multiple: u32,
		mut cells: Vec<SheetCell>,
	) -> Self {
		cells.resize(size.element_product() as usize, SheetCell::BLANK);
		Self {
			origin,
			size,
			face,
			multiple: multiple.max(1),
			cells: Arc::new(cells),
		}
	}

	/// The top left of its first cell on the surface.
	pub fn origin(&self) -> IVec2 { self.origin }

	/// The cells across and down.
	pub fn size(&self) -> UVec2 { self.size }

	/// The face its symbols are set in.
	pub fn face(&self) -> BitmapFace { self.face }

	/// The whole multiple of the face's size it is set at.
	pub fn multiple(&self) -> u32 { self.multiple }

	/// The pixels a cell takes.
	pub fn cell_size(&self) -> IVec2 {
		(self.face.cell_size() * self.multiple).as_ivec2()
	}

	/// The pixels it covers.
	pub fn bounds(&self) -> IRect {
		self.rect(URect::from_corners(UVec2::ZERO, self.size))
	}

	/// The pixels the cells of `region` cover.
	pub fn rect(&self, region: URect) -> IRect {
		let cell = self.cell_size();
		IRect::from_corners(
			self.origin + region.min.as_ivec2() * cell,
			self.origin + region.max.as_ivec2() * cell,
		)
	}

	/// Its rows from the top.
	pub fn rows(&self) -> impl Iterator<Item = &[SheetCell]> {
		self.cells.chunks(self.size.x.max(1) as usize)
	}

	/// The cells holding any of the pixels of `region`.
	pub(crate) fn covering(&self, region: IRect) -> URect {
		let region = region.intersect(self.bounds());
		if region.is_empty() {
			return default();
		}
		let cell = self.cell_size();
		let place = |point: IVec2| ((point - self.origin) / cell).as_uvec2();
		URect::from_corners(
			place(region.min),
			place(region.max - IVec2::ONE) + UVec2::ONE,
		)
	}

	/// The cells of each row that differ from those of `before`, from the
	/// first to the last, `None` where the two are not alike in size, face and
	/// place.
	pub(crate) fn damage_since(&self, before: &Self) -> Option<Vec<URect>> {
		if self.origin != before.origin || !self.is_alike(before) {
			return None;
		}
		if Arc::ptr_eq(&self.cells, &before.cells) {
			return Some(Vec::new());
		}
		self.rows()
			.zip(before.rows())
			.enumerate()
			.filter_map(|(row, (now, before))| {
				let differs = |(now, before)| now != before;
				let first = now.iter().zip(before).position(differs)?;
				let last = now.iter().zip(before).rposition(differs)?;
				let row = row as u32;
				URect::new(first as u32, row, last as u32 + 1, row + 1).xsome()
			})
			.collect::<Vec<_>>()
			.xsome()
	}

	/// Whether it has the size and face of `other`, wherever each is.
	pub(crate) fn is_alike(&self, other: &Self) -> bool {
		self.size == other.size
			&& self.face == other.face
			&& self.multiple == other.multiple
	}
}
