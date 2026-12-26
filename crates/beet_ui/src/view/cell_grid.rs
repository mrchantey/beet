//! [`CellGrid`], a subject's content in character cells.
use crate::prelude::*;
use crate::style::Visibility;
use beet_core::prelude::*;
use bevy::math::UVec2;

/// What a [`Subject`] shows as rows of character cells, ie a terminal
/// program's screen, painted in each view's box in cells on a terminal and in
/// the surface's face on a panel.
///
/// Only a cell's symbol, style and link are its own: a view paints it as the
/// view's, so a press on it lands on the view.
#[derive(Clone, Component, Get, SetWith)]
pub struct CellGrid {
	/// The cells.
	#[set_with(skip)]
	buffer: Buffer,
	/// The cell the subject's cursor stands on, drawn with its colors
	/// swapped. `None` while the subject hides it.
	#[get(copy)]
	cursor: Option<UVec2>,
}

impl CellGrid {
	/// A blank grid of `size` cells, no cursor shown.
	pub fn new(size: UVec2) -> Self {
		Self {
			buffer: Buffer::new(size),
			cursor: None,
		}
	}

	/// How many cells it is, across and down.
	pub fn size(&self) -> UVec2 { self.buffer.size() }

	/// The cells, to write.
	pub fn buffer_mut(&mut self) -> &mut Buffer { &mut self.buffer }

	/// Moves the cursor to `cursor`, or hides it.
	pub fn set_cursor(&mut self, cursor: Option<UVec2>) {
		self.cursor = cursor;
	}

	/// The cells `view` paints, each with its place: what is blank left out
	/// for the view's own background to show, and the cursor's drawn in the
	/// opposite of its colors, `base` those of a cell setting none.
	pub(crate) fn painted(
		&self,
		view: Entity,
		base: VisualStyle,
	) -> impl Iterator<Item = (UVec2, Cell)> + '_ {
		let width = self.size().x;
		self.buffer.cells().iter().enumerate().filter_map(
			move |(index, cell)| {
				let position =
					UVec2::new(index as u32 % width, index as u32 / width);
				let is_cursor = self.cursor == Some(position);
				if !is_cursor && *cell == Cell::BLANK {
					return None;
				}
				let mut painted = Cell {
					// the half of a wide glyph after its first keeps no
					// symbol, where a blank one is a space of its color
					symbol: match cell.is_wide_continuation() {
						true => None,
						false => Some(cell.symbol_str().into()),
					},
					entity: Some(view),
					..cell.clone()
				};
				if is_cursor {
					let style = &mut painted.style;
					let foreground = style.foreground.or(base.foreground);
					let background = style.background.or(base.background);
					style.foreground = background.or(Some(Color::BLACK));
					style.background = foreground.or(Some(Color::WHITE));
					style.visibility = Visibility::Visible;
				}
				Some((position, painted))
			},
		)
	}
}
