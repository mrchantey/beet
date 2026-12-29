//! [`CellSheet`], a grid of character cells as one thing a surface paints.
use crate::prelude::BitmapFace;
use crate::prelude::Rgba8;
use crate::style::DecorationLine;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::platform::sync::Arc;

/// The cells a view of a [`CellGrid`](crate::prelude::CellGrid) paints on a
/// pixel surface, set in a bitmap face at a place of its own: each cell's
/// background, then the lines across it, then its glyph.
///
/// Where the grid holds what a program wrote, its style and its links, this
/// holds what is drawn of it: every color settled, the cursor and the selection
/// among them.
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetCell {
	/// The character drawn here with any marks over it, `None` for a blank.
	pub symbol: Option<SmolStr>,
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
		symbol: None,
		columns: 1,
		column: 0,
		lines: DecorationLine::DEFAULT,
		ink: Rgba8([0; 4]),
		background: Rgba8([0; 4]),
		line_color: Rgba8([0; 4]),
	};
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

	/// All of its cells.
	pub(crate) fn whole(&self) -> URect {
		URect::from_corners(UVec2::ZERO, self.size)
	}

	/// The pixels it covers.
	pub fn bounds(&self) -> IRect { self.rect(self.whole()) }

	/// The pixels the cells of `region` cover.
	pub fn rect(&self, region: URect) -> IRect {
		let cell = self.cell_size();
		IRect::from_corners(
			self.origin + region.min.as_ivec2() * cell,
			self.origin + region.max.as_ivec2() * cell,
		)
	}

	/// Its rows from the top.
	pub fn rows(&self) -> impl Clone + Iterator<Item = &[SheetCell]> {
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

	/// The cells of `region` as a sheet of their own, each where it was.
	pub(crate) fn part(&self, region: URect) -> Self {
		let cells = self
			.rows_of(region)
			.flat_map(|row| row.iter().cloned())
			.collect();
		Self {
			origin: self.rect(region).min,
			size: region.size(),
			cells: Arc::new(cells),
			..*self
		}
	}

	/// The cells of each row of `region` from the top.
	pub(crate) fn rows_of(
		&self,
		region: URect,
	) -> impl Clone + Iterator<Item = &[SheetCell]> {
		let URect { min, max } = region;
		self.rows()
			.skip(min.y as usize)
			.take(region.height() as usize)
			.map(move |row| &row[min.x as usize..max.x as usize])
	}

	/// The pixels that differ where this is painted in the place of `before`,
	/// `None` where the two are not set alike in one place.
	pub(crate) fn damage_since(&self, before: &Self) -> Option<Vec<IRect>> {
		if self.origin != before.origin || self.multiple != before.multiple {
			return None;
		}
		self.changed_since(before)?
			.into_iter()
			.map(|cells| self.rect(cells))
			.collect::<Vec<_>>()
			.xsome()
	}

	/// The cells of each row that differ from those of `before`, from the
	/// first to the last, wherever each is, `None` where the two are not of one
	/// size and face.
	pub(crate) fn changed_since(&self, before: &Self) -> Option<Vec<URect>> {
		if self.size != before.size || self.face != before.face {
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
}
