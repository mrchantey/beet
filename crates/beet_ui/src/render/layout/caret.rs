//! Where a caret stands in the rows a field's text is set in, one reading for
//! the keys that move it and every surface that paints it.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "keyboard")]
use bevy::ecs::system::SystemParam;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// How a leaf's text is set in rows: the columns it wraps at and the size of
/// its glyphs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextWrap {
	columns: u32,
	font_scale: FontScale,
}

/// A place a caret may stand in a field's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CaretStop {
	/// The bytes of the text before it.
	pub offset: usize,
	/// Its row, counted from the first.
	pub row: u32,
	/// The columns before it on its row.
	pub column: u32,
}

/// The caret of a focused field, placed where it paints.
pub(crate) struct PlacedCaret {
	/// The cell it is at the left edge of.
	pub rect: IRect,
	/// Whether no letter follows it.
	pub at_end: bool,
}

impl Default for TextWrap {
	/// One row however long, what a text set by nothing has.
	fn default() -> Self { Self::new(u32::MAX) }
}

impl TextWrap {
	/// Single cell glyphs in rows of `columns`.
	pub fn new(columns: u32) -> Self {
		Self {
			columns,
			font_scale: FontScale::Normal,
		}
	}

	/// How `node` sets its own text in a content box `width` units wide. A text
	/// field keeps the last column for a caret past a full row
	/// ([`measure_text`]).
	pub fn of(node: &LayoutNode, width: u32, setting: TextSetting) -> Self {
		let columns = setting.columns(width);
		Self {
			columns: match node.is_text_field() {
				true => columns.saturating_sub(1).max(1),
				false => columns,
			},
			font_scale: setting.font_scale,
		}
	}

	/// The glyph between words.
	fn space(&self) -> char {
		match self.font_scale {
			FontScale::Wide => FULLWIDTH_SPACE,
			_ => ' ',
		}
	}

	/// The rows `text` is set in, in the glyphs it is set in.
	pub fn rows(&self, text: &str) -> Vec<String> {
		match self.font_scale {
			FontScale::Wide => {
				word_wrap(&to_fullwidth(text), self.columns, self.space())
			}
			_ => word_wrap(text, self.columns, self.space()),
		}
	}

	/// Each place a caret may stand in `text`, before every letter a reader
	/// sees and after the last, in order. Spaces a row does not show, ie the
	/// one it wraps at, share the place at its end.
	pub fn stops(&self, text: &str) -> Vec<CaretStop> {
		let space = unicode_width(self.space()) as u32;
		let mut stops = Vec::new();
		// where the line starts, in bytes and in rows
		let (mut line_start, mut line_row) = (0, 0);
		for line in text.split('\n') {
			let rows = self.rows(line);
			// the row and columns of each character of a word, in order, which
			// are the line's own but for the spaces
			let mut placed = Vec::new();
			for (row, text) in rows.iter().enumerate() {
				let mut column = 0;
				for (ch, width) in char_widths(text.chars()) {
					let end = column + width as u32;
					if !collapsible(ch) {
						placed.push((row as u32, column, end));
					}
					column = end;
				}
			}
			let (mut passed, mut follows_space) = (0, false);
			let end = (line.len(), "");
			for (start, letter) in
				TextLength::grapheme_indices(line).chain([end])
			{
				let is_word =
					letter.chars().next().is_some_and(|ch| !collapsible(ch));
				let before = match passed {
					0 => None,
					passed => placed.get(passed - 1),
				};
				let (row, column) = match (is_word, before) {
					(true, _) => placed
						.get(passed)
						.map(|(row, start, _)| (*row, *start))
						.unwrap_or_default(),
					(false, Some((row, _, end))) => {
						let gap = if follows_space { space } else { 0 };
						(*row, (end + gap).min(self.columns))
					}
					(false, None) => (0, 0),
				};
				stops.push(CaretStop {
					offset: line_start + start,
					row: line_row + row,
					column,
				});
				passed += letter.chars().filter(|ch| !collapsible(*ch)).count();
				follows_space = !is_word;
			}
			line_start += line.len() + 1;
			line_row += rows.len() as u32;
		}
		stops
	}
}

/// Where the caret of `node` paints within its `content_rect`, `None` for what
/// is no focused text field.
pub(crate) fn place_caret(
	node: &LayoutNode,
	content_rect: IRect,
	surface: SurfaceContext,
) -> Option<PlacedCaret> {
	let visual = node.visual_style();
	let setting = TextSetting::of(visual, surface);
	let text = own_text(node).unwrap_or_default();
	// the block font's glyphs take no one cell
	let is_block = setting.font_scale == FontScale::Block;
	if !node.takes_caret() || is_block && !text.is_empty() {
		return None;
	}
	let width = content_rect.width().max(0) as u32;
	let wrap = TextWrap::of(node, width, setting);
	let offset = node.caret_offset(&text);
	let stop = wrap
		.stops(&text)
		.into_iter()
		.find(|stop| stop.offset == offset)?;
	let row_width = wrap
		.rows(&text)
		.get(stop.row as usize)
		.map(|row| text_ext::display_width(row) as u32)
		.unwrap_or_default();
	let indent =
		align_offset(row_width, setting.columns(width), visual.text_align);
	let cell = setting.extent(UVec2::ONE).as_ivec2();
	let min = content_rect.min
		+ IVec2::new((indent + stop.column) as i32, stop.row as i32) * cell;
	Some(PlacedCaret {
		rect: IRect::from_corners(min, min + cell),
		at_end: offset == text.len(),
	})
}

/// How each laid out field sets its text in rows, for the keys that move
/// between them.
#[cfg(feature = "keyboard")]
#[derive(SystemParam)]
pub(crate) struct TextWraps<'w, 's> {
	nodes: LayoutNodeQuery<'w, 's>,
	surfaces: SurfaceQuery<'w, 's>,
	contexts: SurfaceContexts<'w, 's>,
}

#[cfg(feature = "keyboard")]
impl TextWraps<'_, '_> {
	/// How `entity` sets its text, one row where it is not laid out or flows
	/// in another's rows, ie a table cell.
	pub fn of(&self, entity: Entity) -> TextWrap {
		self.field(entity).map(|(_, wrap)| wrap).unwrap_or_default()
	}

	/// Whether the text of `entity` takes more than one row.
	pub fn has_rows(&self, entity: Entity) -> bool {
		self.field(entity).is_some_and(|(node, wrap)| {
			own_text(&node).is_some_and(|text| wrap.rows(&text).len() > 1)
		})
	}

	/// The text field `entity` as it is laid out, and how it sets its text.
	fn field(&self, entity: Entity) -> Option<(LayoutNode<'_>, TextWrap)> {
		let node = self.nodes.unresolved_node(entity).ok()?;
		if !node.is_text_field() {
			return None;
		}
		let surface = self
			.surfaces
			.surface_of(entity)
			.and_then(|root| self.contexts.get(root))?;
		let width = BoxModel::from_node(&node, surface)
			.content_rect(node.layout_rect())
			.width()
			.max(0) as u32;
		let setting = TextSetting::of(node.visual_style(), surface);
		let wrap = TextWrap::of(&node, width, setting);
		Some((node, wrap))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Where each letter of `text` stands, and its end, in rows of `columns`.
	fn places(text: &str, columns: u32) -> Vec<(u32, u32)> {
		TextWrap::new(columns)
			.stops(text)
			.into_iter()
			.map(|stop| (stop.row, stop.column))
			.collect()
	}

	#[beet_core::test]
	fn stands_before_each_letter() {
		places("", 5).xpect_eq(vec![(0, 0)]);
		places("hi", 5).xpect_eq(vec![(0, 0), (0, 1), (0, 2)]);
		// an emoji of two characters is one letter two columns wide
		places("👍🏽a", 5).xpect_eq(vec![(0, 0), (0, 2), (0, 3)]);
	}

	/// The space a row wraps at is the end of that row, and a full row's end
	/// the column kept past it.
	#[beet_core::test]
	fn follows_a_wrap() {
		places("ab cd", 2).xpect_eq(vec![
			(0, 0),
			(0, 1),
			(0, 2),
			(1, 0),
			(1, 1),
			(1, 2),
		]);
		// a word longer than a row
		places("abc", 2).xpect_eq(vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
		// a line break, and a line of nothing
		places("a\n\nb", 5).xpect_eq(vec![
			(0, 0),
			(0, 1),
			(1, 0),
			(2, 0),
			(2, 1),
		]);
	}

	/// A run of spaces shows as one, and a space typed last shows.
	#[beet_core::test]
	fn follows_spaces() {
		places("a  b", 5).xpect_eq(vec![
			(0, 0),
			(0, 1),
			(0, 2),
			(0, 2),
			(0, 3),
		]);
		places("a ", 5).xpect_eq(vec![(0, 0), (0, 1), (0, 2)]);
	}
}
