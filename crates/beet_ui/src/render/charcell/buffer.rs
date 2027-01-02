use crate::render::Clip;
use crate::render::DoubleBuffer;
use crate::render::text_ext;
use crate::render::unicode_width;
use crate::style::VisualStyle;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// Shared interface over the fixed [`Buffer`], the auto-growing [`FlexBuffer`],
/// and [`DoubleBuffer`].
///
/// Paint helpers take `&mut impl AsBuffer` so the same box-model and text-flow
/// code drives any backing store. Implementors provide cell storage; the text
/// and rectangle writers are derived from it.
pub trait AsBuffer {
	/// Logical size available to layout. For a [`FlexBuffer`] the height is a
	/// sentinel rather than the allocated row count.
	fn size(&self) -> UVec2;

	/// Number of rows currently backed by cells. Equals `size().y` for fixed
	/// buffers; grows with paints for a [`FlexBuffer`].
	fn allocated_rows(&self) -> u32;

	/// Cell at `pos`, or `None` when out of the allocated bounds.
	fn get(&self, pos: UVec2) -> Option<&Cell>;

	/// Write a cell at `pos`. Out-of-bounds writes are dropped.
	fn set(&mut self, pos: UVec2, cell: Cell);

	/// Set a cell, composing it over the destination: a cell with no background
	/// of its own keeps the background already present. Terminal cells are
	/// opaque, so this is how a glyph or border shows the fill beneath it rather
	/// than punching a transparent hole in it.
	fn set_composite(&mut self, pos: UVec2, mut cell: Cell) {
		if cell.style.background.is_none() {
			cell.style.background =
				self.get(pos).and_then(|existing| existing.style.background);
		}
		self.set(pos, cell);
	}

	/// Write a cell at a signed position through a [`Clip`], the paint boundary
	/// between signed layout space and the unsigned cell grid. A position outside
	/// the clip (or with a negative component) is dropped; the rest delegates to
	/// [`set`](Self::set), which drops anything `>= size`. This is the single
	/// place the signed-to-unsigned clamp and the overflow clip are applied.
	fn set_clipped(&mut self, pos: IVec2, cell: Cell, clip: Clip) {
		if let Some(pos) = clip.cell(pos) {
			self.set(pos, cell);
		}
	}

	/// Composite variant of [`set_clipped`](Self::set_clipped): drops a clipped
	/// position, otherwise composes over the destination like
	/// [`set_composite`](Self::set_composite).
	fn set_composite_clipped(&mut self, pos: IVec2, cell: Cell, clip: Clip) {
		if let Some(pos) = clip.cell(pos) {
			self.set_composite(pos, cell);
		}
	}

	/// Note that the cell just painted at `pos` shows a caret, `beneath` being
	/// the cell without it, for a buffer whose surface has a cursor of its own
	/// to place there instead ([`DoubleBuffer::lift_caret`]).
	fn mark_caret(&mut self, _pos: IVec2, _beneath: Cell, _clip: Clip) {}

	/// Reset all cells to [`Cell::BLANK`].
	fn clear(&mut self);

	/// Alias for [`clear`](Self::clear).
	fn reset(&mut self) { self.clear(); }

	/// Attach an OSC-8 hyperlink target to the glyph cell at `pos`.
	///
	/// Stored on the [`Cell`] itself, so every backing carries links uniformly:
	/// the stdout [`render_cells_ansi`] and the live TUI draw both read them. A
	/// position with no glyph (blank padding) is skipped, so a link covers only its
	/// text run rather than the row-filling padding.
	fn set_link(&mut self, pos: UVec2, url: &str) {
		let Some(mut cell) =
			self.get(pos).filter(|cell| cell.symbol.is_some()).cloned()
		else {
			return;
		};
		cell.link = Some(url.into());
		self.set(pos, cell);
	}

	/// Write text starting at signed `pos`, advancing by each character's display
	/// width, dropping any cell outside `clip`.
	///
	/// Wide (CJK/fullwidth) characters occupy 2 columns; the trailing column is
	/// written as a `None`-symbol placeholder so the diff sees it as changed. A
	/// combining mark joins the cell of the character it is drawn over.
	fn write_text(
		&mut self,
		pos: IVec2,
		text: &str,
		style: VisualStyle,
		entity: Entity,
		clip: Clip,
	) {
		for (symbol, col, w) in text_ext::place_symbols(text) {
			let (col, w) = (col as i32, w as i32);
			let cell_pos = IVec2::new(pos.x + col, pos.y);
			// a wide glyph displays 2 columns, so stop before one that can't fit
			// both rather than overflowing the right edge by a column.
			if cell_pos.x + w > self.size().x as i32 {
				break;
			}
			// glyphs compose over the cell beneath them (see `set_composite`),
			// keeping the page/code surface fill rather than punching a hole.
			self.set_composite_clipped(
				cell_pos,
				Cell::new(symbol, style.clone(), entity),
				clip,
			);
			// placeholder for the trailing column of a wide character
			if w == 2 {
				self.set_composite_clipped(
					IVec2::new(cell_pos.x + 1, pos.y),
					Cell {
						symbol: None,
						style: style.clone(),
						entity: Some(entity),
						link: None,
					},
					clip,
				);
			}
		}
	}

	/// Fill all cells in the signed `rect` that fall within `clip`.
	///
	/// Cells outside the clip (including negative coordinates) are dropped, and
	/// the fill is clamped to the [allocated rows](Self::allocated_rows) so a
	/// sentinel-tall background can't explode a [`FlexBuffer`] allocation; only
	/// painted rows are filled.
	fn fill_rect(&mut self, rect: IRect, cell: Cell, clip: Clip) {
		let rect = clip.intersect(rect);
		let max_y = rect.max.y.min(self.allocated_rows() as i32);
		for y in rect.min.y.max(0)..max_y {
			for x in rect.min.x.max(0)..rect.max.x.max(0) {
				self.set(UVec2::new(x as u32, y as u32), cell.clone());
			}
		}
	}
}

/// A fixed `width × height` rectangular grid of cells, indexed by position.
///
/// The terminal-sized buffer used by the TUI path (via [`DoubleBuffer`]) and by
/// fixed-size one-shot rendering. For unbounded stdout output see [`FlexBuffer`].
#[derive(Clone)]
pub struct Buffer {
	size: UVec2,
	cells: Vec<Cell>,
}

impl Default for Buffer {
	fn default() -> Self { Self::new(terminal_ext::size()) }
}

impl Buffer {
	/// Create a new buffer filled with blank cells.
	pub fn new(size: UVec2) -> Self {
		let len = (size.x * size.y) as usize;
		Self {
			size,
			cells: alloc::vec![Cell::BLANK; len],
		}
	}

	pub fn new_half_terminal() -> Self {
		let size = terminal_ext::size();
		Self::new(UVec2::new(size.x, size.y / 2))
	}

	/// Reallocate to `size`, clearing all cells. Used on a terminal resize, where
	/// the previous contents are invalidated and a full repaint follows.
	pub fn resize(&mut self, size: UVec2) {
		self.size = size;
		self.cells = alloc::vec![Cell::BLANK; (size.x * size.y) as usize];
	}

	pub fn into_double_buffer(self) -> DoubleBuffer {
		DoubleBuffer::from_buffer(self)
	}

	/// Raw cell slice.
	pub fn cells(&self) -> &[Cell] { &self.cells }

	/// The cells in reading order, to restyle.
	#[cfg(feature = "pty_view")]
	pub(crate) fn cells_mut(&mut self) -> &mut [Cell] { &mut self.cells }

	/// Convert position to buffer index, or `None` when out of bounds.
	fn index(&self, pos: UVec2) -> Option<usize> {
		if pos.x >= self.size.x || pos.y >= self.size.y {
			return None;
		}
		Some((pos.y * self.size.x + pos.x) as usize)
	}

	/// Iterate over all non-blank cells with their positions.
	pub fn iter_cells(&self) -> impl Iterator<Item = (UVec2, &Cell)> + '_ {
		let width = self.size.x;
		self.cells
			.iter()
			.enumerate()
			.filter_map(move |(idx, cell)| {
				cell.symbol.as_ref().map(|_| {
					let x = idx as u32 % width;
					let y = idx as u32 / width;
					(UVec2::new(x, y), cell)
				})
			})
	}

	/// Render the buffer to plain text (no ANSI styling).
	pub fn render_plain(&self) -> String {
		render_cells_plain(
			&self.cells,
			self.size.x as usize,
			self.size.y as usize,
		)
	}

	/// Render the buffer to a string with ANSI styling.
	pub fn render(&self) -> String {
		render_cells_ansi(
			&self.cells,
			self.size.x as usize,
			self.size.y as usize,
		)
	}
}

impl AsBuffer for Buffer {
	fn size(&self) -> UVec2 { self.size }

	fn allocated_rows(&self) -> u32 { self.size.y }

	fn get(&self, pos: UVec2) -> Option<&Cell> {
		self.index(pos).map(|idx| &self.cells[idx])
	}

	fn set(&mut self, pos: UVec2, cell: Cell) {
		if let Some(idx) = self.index(pos) {
			self.cells[idx] = cell;
		}
	}

	fn clear(&mut self) {
		for cell in &mut self.cells {
			*cell = Cell::BLANK;
		}
	}
}

// ── Rendering ───────────────────────────────────────────────────────────────

/// Exclusive end column for a row: one past its last [significant](Cell::is_significant)
/// cell, so trailing blank padding is dropped while background fills are kept.
pub(super) fn row_render_end(cells: &[Cell], width: usize, y: usize) -> usize {
	let row = &cells[y * width..y * width + width];
	row.iter()
		.rposition(Cell::is_significant)
		.map(|idx| idx + 1)
		.unwrap_or(0)
}

/// Render a row-major cell grid (`width × height`) to plain text.
///
/// Trailing blank padding is trimmed per row (see [`row_render_end`]) so rows
/// render ragged rather than padded to the full width.
pub(crate) fn render_cells_plain(
	cells: &[Cell],
	width: usize,
	height: usize,
) -> String {
	let mut result = String::with_capacity(cells.len());
	for y in 0..height {
		for x in 0..row_render_end(cells, width, y) {
			let cell = &cells[y * width + x];
			// skip trailing columns of wide characters
			if cell.is_wide_continuation() {
				continue;
			}
			result.push_str(cell.symbol_str());
		}
		if y + 1 < height {
			result.push('\n');
		}
	}
	result
}

/// Render a row-major cell grid to a string with ANSI styling.
///
/// Each glyph cell's [`link`](Cell::link) is emitted as an
/// [OSC-8 hyperlink](https://gist.github.com/egmontkob/eb114294efbcd5adb1944c9f3cb5feda),
/// opened and closed as the active link changes across the run. This stdout
/// backend emits every link; the live TUI draw filters to external links only
/// (internal links navigate in-world through its hit-test).
pub(crate) fn render_cells_ansi(
	cells: &[Cell],
	width: usize,
	height: usize,
) -> String {
	let mut out = String::with_capacity(cells.len() * 8);
	let mut prev_style: Option<VisualStyle> = None;
	let mut prev_link: Option<SmolStr> = None;

	for y in 0..height {
		for x in 0..row_render_end(cells, width, y) {
			let cell = &cells[y * width + x];
			// trailing column of a wide char emits nothing and keeps the
			// current link/style state intact.
			if cell.is_wide_continuation() {
				continue;
			}
			// open/close OSC-8 hyperlinks as the active link changes
			let link =
				cell.symbol.is_some().then(|| cell.link.clone()).flatten();
			if link != prev_link {
				write_osc8(&mut out, link.as_deref());
				prev_link = link;
			}

			if cell.symbol.is_some() {
				cell.style
					.write_style(&mut out, prev_style.as_ref())
					// writing to a string, cannot fail
					.ok();
				out.push_str(cell.symbol_str());
				prev_style = Some(cell.style.clone());
			} else {
				if prev_style.is_some() {
					out.push_str(escape::RESET);
					prev_style = None;
				}
				out.push(' ');
			}
		}
		// reset at the end of each row so an active background (eg an app bar
		// fill reaching the edge) can't bleed across the newline via the
		// terminal's back-color-erase.
		if prev_style.is_some() {
			out.push_str(escape::RESET);
			prev_style = None;
		}
		if prev_link.is_some() {
			write_osc8(&mut out, None);
			prev_link = None;
		}
		if y + 1 < height {
			out.push('\n');
		}
	}
	out
}

/// Write an OSC-8 hyperlink sequence: opening with `url`, or closing for `None`.
fn write_osc8(out: &mut String, url: Option<&str>) {
	out.push_str(escape::OSC8_LINK);
	if let Some(url) = url {
		out.push_str(url);
	}
	out.push_str(escape::ST);
}

/// A single terminal cell with text and styling.
#[derive(Debug, Clone, PartialEq, SetWith)]
pub struct Cell {
	/// Symbol to display. `None` represents a blank/placeholder cell
	/// (eg. trailing cell of a wide unicode character), rendered as a space.
	pub symbol: Option<SmolStr>,
	pub style: VisualStyle,
	/// The entity that last wrote this cell. `None` for truly blank cells.
	pub entity: Option<Entity>,
	/// OSC-8 hyperlink target (the source `<a>`/`<img>` href), attached over the
	/// link's glyph cells by [`AsBuffer::set_link`]. Emitted as an OSC-8 sequence
	/// by the stdout [`render_cells_ansi`] and the live TUI's terminal draw.
	pub link: Option<SmolStr>,
}

impl Cell {
	/// A blank cell with no symbol and default style.
	pub const BLANK: Self = Self {
		symbol: None,
		style: VisualStyle::DEFAULT,
		entity: None,
		link: None,
	};

	/// Create a cell with a symbol.
	pub fn new(
		symbol: impl Into<SmolStr>,
		style: impl Into<VisualStyle>,
		entity: Entity,
	) -> Self {
		Self {
			symbol: Some(symbol.into()),
			style: style.into(),
			entity: Some(entity),
			link: None,
		}
	}

	/// Display character, defaulting to a space for blank cells.
	pub fn symbol_str(&self) -> &str { self.symbol.as_deref().unwrap_or(" ") }

	/// Returns `true` if this cell is the trailing placeholder of a wide character.
	///
	/// Wide-char continuation cells have no symbol but retain the entity that
	/// wrote them. Renderers should skip these cells entirely (the wide char
	/// occupies both columns).
	pub fn is_wide_continuation(&self) -> bool {
		self.symbol.is_none() && self.entity.is_some()
	}

	/// Whether the cell must be emitted rather than trimmed as trailing padding.
	///
	/// A glyph other than a blank space is always significant, as is any cell
	/// carrying a background fill (so a full-width app bar or code surface keeps
	/// its color to the edge). Truly blank padding (`Cell::BLANK` or an
	/// unstyled space) is trimmed from the end of each row.
	pub fn is_significant(&self) -> bool {
		self.symbol.as_deref().is_some_and(|symbol| symbol != " ")
			|| self.style.background.is_some()
	}

	/// Display width in terminal columns. Wide chars (CJK, fullwidth) = 2.
	pub fn cell_width(&self) -> u16 {
		self.symbol
			.as_deref()
			.and_then(|s| s.chars().next())
			.map(unicode_width)
			.unwrap_or(1)
	}

	/// Visual equality: same symbol, style, and link. `None` != `Some(" ")`.
	///
	/// The link participates so a cell whose hyperlink changed (even with an
	/// unchanged glyph) is repainted by the [diff](DoubleBuffer::diff), letting the
	/// terminal draw open or close its OSC-8 sequence. Entity is disregarded.
	pub fn visual_eq(&self, other: &Self) -> bool {
		match (&self.symbol, &other.symbol) {
			(None, None) => true,
			(Some(a), Some(b)) => {
				a == b && self.style == other.style && self.link == other.link
			}
			_ => false,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::style::*;

	/// Render a bundle to a 40×5 buffer and return the trimmed plain string.
	fn render(bundle: impl Bundle) -> String {
		Buffer::render_oneshot_sized(UVec2::new(40, 5), bundle).trim_lines()
	}

	fn bordered() -> BoxStyle {
		BoxStyle::default().with_border(Spacing::all(Length::Px(1.)))
	}

	/// A combining mark shares the cell of the character it is drawn over, so
	/// what follows it keeps its column.
	#[beet_core::test]
	fn a_mark_joins_its_character() {
		let mut buffer = Buffer::new(UVec2::new(6, 1));
		buffer.write_text(
			IVec2::ZERO,
			"e\u{301}中\u{3099}a",
			VisualStyle::DEFAULT,
			Entity::PLACEHOLDER,
			Clip::NONE,
		);
		let symbol = |x| buffer.get(UVec2::new(x, 0)).unwrap().symbol.clone();
		symbol(0).unwrap().xpect_eq("e\u{301}");
		symbol(1).unwrap().xpect_eq("中\u{3099}");
		symbol(2).xpect_none();
		symbol(3).unwrap().xpect_eq("a");
	}

	#[beet_core::test]
	fn underline_does_not_bleed_into_border() {
		let out = render((LayoutStyle::flex_row(), children![(
			rsx! { "Hello" },
			bordered(),
			VisualStyle {
				decoration_line: DecorationLine::underline(),
				..default()
			}
		)]));
		out.as_str().xpect_contains("┌");
		out.xpect_contains("Hello");
	}

	#[beet_core::test]
	fn strike_does_not_bleed_into_border() {
		let out = render((LayoutStyle::flex_row(), children![(
			rsx! { "Hi" },
			bordered(),
			VisualStyle {
				decoration_line: DecorationLine::line_through(),
				..default()
			}
		)]));
		out.as_str().xpect_contains("┌");
		out.xpect_contains("Hi");
	}

	#[beet_core::test]
	fn italic_renders() {
		let out = render((LayoutStyle::flex_row(), children![(
			rsx! { "Italic" },
			VisualStyle {
				font_style: FontStyle::Italic,
				..default()
			}
		)]));
		out.xpect_contains("\x1b[3m");
	}

	#[beet_core::test]
	fn bold_renders() {
		let out = render((LayoutStyle::flex_row(), children![(
			rsx! { "Bold" },
			VisualStyle {
				font_weight: FontWeight::Bold,
				..default()
			}
		)]));
		out.xpect_contains("\x1b[1m");
	}

	/// Wide (> 1em) text is always bold regardless of the cascade weight: thin
	/// fullwidth glyphs read spindly, so the font render hardcodes the weight
	/// (see the `font` module docs).
	#[beet_core::test]
	fn wide_text_is_always_bold() {
		let plain = render((LayoutStyle::flex_row(), children![(
			rsx! { "Hi" },
			VisualStyle {
				font_size: Length::Rem(1.5),
				..default()
			}
		)]));
		plain.xpect_contains("\x1b[1m");
	}

	#[beet_core::test]
	fn full_box_border_carries_fill_background() {
		// a bordered box with a background clips the fill to the border edge, so
		// its corner glyph sits on the box's own surface, not the page beneath.
		let bg = Color::srgb(0.5, 0., 0.5);
		let buffer = Buffer::new(UVec2::new(10, 4)).populate((
			LayoutStyle::flex_row(),
			children![(rsx! { "X" }, bordered(), VisualStyle {
				background: Some(bg),
				..default()
			})],
		));
		let corner = buffer.get(UVec2::new(0, 0)).unwrap();
		corner.symbol_str().xpect_eq("┌");
		corner.style.background.xpect_eq(Some(bg));
	}

	#[beet_core::test]
	fn divider_carries_node_background() {
		// a bottom-border-only node (eg an app bar / footer) renders its divider
		// in its own surface color, so the edge reads as part of the bar rather
		// than the page beneath it.
		let bg = Color::srgb(0.5, 0., 0.5);
		let buffer = Buffer::new(UVec2::new(10, 4)).populate((
			LayoutStyle::flex_row(),
			children![(
				rsx! { "Bar" },
				BoxStyle::default().with_border(Spacing {
					bottom: Length::Px(1.),
					..Spacing::DEFAULT
				}),
				VisualStyle {
					background: Some(bg),
					..default()
				}
			)],
		));
		buffer
			.iter_cells()
			.find(|(_, cell)| cell.symbol_str() == "─")
			.unwrap()
			.1
			.style
			.background
			.xpect_eq(Some(bg));
	}

	#[beet_core::test]
	fn blink_renders() {
		let out = render((LayoutStyle::flex_row(), children![(
			rsx! { "Blink" },
			VisualStyle {
				blink: BlinkStyle::Blink,
				..default()
			}
		)]));
		out.xpect_contains("\x1b[5m");
	}

	/// A buffer of a bounded size, a signed origin that may sit off any edge, a
	/// clip rect that may be anywhere, and arbitrary text to lay from there.
	#[derive(Clone, Debug)]
	struct PaintCase {
		size: UVec2,
		pos: IVec2,
		clip: Clip,
		text: String,
	}

	impl Arbitrary for PaintCase {
		fn arbitrary(source: &mut PropGen) -> Self {
			let size = UVec2::new(
				source.below(16) as u32 + 1,
				source.below(16) as u32 + 1,
			);
			let pos = IVec2::new(
				source.below(32) as i32 - 8,
				source.below(32) as i32 - 8,
			);
			// a quarter of the time no clip, else a rect that may fall partly
			// or wholly off the buffer.
			let clip = if source.ratio(1, 4) {
				Clip::NONE
			} else {
				let min = IVec2::new(
					source.below(32) as i32 - 8,
					source.below(32) as i32 - 8,
				);
				let max = min
					+ IVec2::new(
						source.below(20) as i32,
						source.below(20) as i32,
					);
				Clip(IRect { min, max })
			};
			Self {
				size,
				pos,
				clip,
				text: String::arbitrary(source),
			}
		}

		fn shrink(&self) -> Vec<Self> {
			// the text is the richest axis; cut it down, hold the geometry.
			self.text
				.shrink()
				.into_iter()
				.map(|text| Self {
					text,
					..self.clone()
				})
				.collect()
		}
	}

	/// Whatever text, from whatever origin, under whatever clip the renderer
	/// lays, no cell it writes lands outside that clip, over every input and
	/// not one example. A clip off by one, or a write that skipped it, would
	/// put a glyph where another box owns the screen.
	#[beet_core::test]
	fn no_write_lands_outside_its_clip() -> Result<(), String> {
		check(|case: &PaintCase| {
			let mut buffer = Buffer::new(case.size);
			buffer.write_text(
				case.pos,
				&case.text,
				VisualStyle::DEFAULT,
				Entity::PLACEHOLDER,
				case.clip,
			);
			for y in 0..case.size.y {
				for x in 0..case.size.x {
					let written = buffer
						.get(UVec2::new(x, y))
						.and_then(|cell| cell.entity)
						.is_some();
					if written {
						case.clip
							.cell(IVec2::new(x as i32, y as i32))
							.is_some()
							.xpect_true();
					}
				}
			}
		})
	}
}
