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
///
/// On a view it is what that view alone shows in place of its subject's, ie
/// an earlier part of it or a selection made there.
#[derive(Clone, Component, Get, SetWith)]
pub struct CellGrid {
	/// The cells.
	#[set_with(skip)]
	buffer: Buffer,
	/// The cell the subject's cursor stands on, drawn with its colors
	/// swapped. `None` while the subject hides it.
	#[get(copy)]
	cursor: Option<UVec2>,
	/// The first and last cell selected, every cell between them in reading
	/// order with them, drawn with their colors swapped.
	#[get(copy)]
	selection: Option<(UVec2, UVec2)>,
}

impl CellGrid {
	/// A blank grid of `size` cells, no cursor shown.
	pub fn new(size: UVec2) -> Self {
		Self {
			buffer: Buffer::new(size),
			cursor: None,
			selection: None,
		}
	}

	/// The grid of `buffer`'s cells, no cursor shown.
	pub fn from_buffer(buffer: Buffer) -> Self {
		Self {
			buffer,
			cursor: None,
			selection: None,
		}
	}

	/// How many cells it is, across and down.
	pub fn size(&self) -> UVec2 { self.buffer.size() }

	/// The cells, to write.
	pub fn buffer_mut(&mut self) -> &mut Buffer { &mut self.buffer }

	/// Whether `position` is among the cells selected.
	fn is_selected(&self, position: UVec2) -> bool {
		let place = |position: UVec2| (position.y, position.x);
		self.selection.is_some_and(|(first, last)| {
			(place(first)..=place(last)).contains(&place(position))
		})
	}

	/// Moves the cursor to `cursor`, or hides it.
	pub fn set_cursor(&mut self, cursor: Option<UVec2>) {
		self.cursor = cursor;
	}

	/// Each cell with something to show, by its position, and whether it is
	/// drawn with its colors [swapped](Self::drawn_colors), as the cursor's
	/// and those selected are.
	pub(crate) fn shown(&self) -> impl Iterator<Item = (UVec2, &Cell, bool)> {
		let width = self.size().x;
		self.buffer.cells().iter().enumerate().filter_map(
			move |(index, cell)| {
				let position =
					UVec2::new(index as u32 % width, index as u32 / width);
				let is_swapped =
					self.cursor == Some(position) || self.is_selected(position);
				(is_swapped || *cell != Cell::BLANK)
					.then_some((position, cell, is_swapped))
			},
		)
	}

	/// The foreground and background a cell of its own `foreground` and
	/// `background` is drawn in: the opposite of them where it `is_swapped`,
	/// one it sets none of being that of `base`.
	pub(crate) fn drawn_colors<T>(
		is_swapped: bool,
		(foreground, background): (Option<T>, Option<T>),
		base: (T, T),
	) -> (Option<T>, Option<T>) {
		match is_swapped {
			true => (
				Some(background.unwrap_or(base.1)),
				Some(foreground.unwrap_or(base.0)),
			),
			false => (foreground, background),
		}
	}

	/// Whether the text of `cell` is drawn, as one hidden is where the cursor
	/// or a selection shows it.
	pub(crate) fn is_text_drawn(cell: &Cell, is_swapped: bool) -> bool {
		is_swapped || cell.style.visibility == Visibility::Visible
	}

	/// The cells `view` paints, each with its position: what is blank left out
	/// for the view's own background to show, and the cursor's and those
	/// selected drawn in the opposite of their colors, `base` those of a cell
	/// setting none.
	pub(crate) fn painted(
		&self,
		view: Entity,
		base: VisualStyle,
	) -> impl Iterator<Item = (UVec2, Cell)> + '_ {
		let base_colors = (
			base.foreground.unwrap_or(Color::WHITE),
			base.background.unwrap_or(Color::BLACK),
		);
		self.shown().map(move |(position, cell, is_swapped)| {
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
			let style = &mut painted.style;
			(style.foreground, style.background) = Self::drawn_colors(
				is_swapped,
				(style.foreground.or(base.foreground), style.background),
				base_colors,
			);
			if Self::is_text_drawn(cell, is_swapped) {
				style.visibility = Visibility::Visible;
			}
			(position, painted)
		})
	}
}
