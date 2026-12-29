use super::super::*;
use super::terminal_rewrap::AnchorLine;
use super::terminal_rewrap::WrappedLines;
use super::*;
use crate::style::*;
use alacritty_terminal::Term;
use alacritty_terminal::event::Event as EngineEvent;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Grid;
use alacritty_terminal::index::Column;
use alacritty_terminal::index::Line;
use alacritty_terminal::index::Point;
use alacritty_terminal::term::Config;
use alacritty_terminal::term::Osc52;
use alacritty_terminal::term::TermDamage;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Cell as EngineCell;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::cell::Hyperlink;
use alacritty_terminal::vte::ansi;
use alacritty_terminal::vte::ansi::NamedColor;
use beet_core::prelude::*;
use core::cmp::Ordering;
use core::ops::Range;
use std::sync::Arc;
use std::sync::Mutex;

/// A terminal a program is running in: the state its output has left, its
/// history among it.
///
/// Fed by its [`TerminalFeed`] under [`TerminalEmulatorPlugin`], or by hand,
/// and shown as its [`TerminalScreen`].
#[derive(Component)]
#[require(TerminalFeed, TerminalScreen)]
pub struct TerminalEmulator {
	term: Term<EngineEvents>,
	parser: ansi::Processor<Unsynchronized>,
	events: EngineEvents,
	palette: TerminalPalette,
	config: Config,
	/// Whether every row is projected again, whatever the engine changed.
	stale: bool,
	/// The number of the primary screen's first row.
	screen_start: u64,
	/// The number of the engine's own first row, more than zero where it took
	/// up a [`TerminalSnapshot`].
	first_row: u64,
	/// The sequence the program has begun and not ended, or as much of it as
	/// tells one longer than the engine holds.
	unfinished: Vec<u8>,
}

/// A cell of what a [`TerminalEmulator`] holds, in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub struct TerminalPlace {
	/// Its row's number, see [`TerminalEmulator::kept_rows`].
	pub row: u64,
	/// Its column.
	pub column: u32,
}

/// What a [`TerminalEmulator`] shows.
#[derive(Clone, Component)]
pub struct TerminalScreen {
	/// Its cell grid. The [`entity`](Cell::entity) of a cell holding anything
	/// is the emulator's, and a blank one has none.
	pub cells: Buffer,
	/// Its cursor, `None` where the program hid it.
	pub cursor: Option<TerminalCursor>,
	/// What the program asks of its input.
	pub modes: TerminalModes,
	/// What the program titled itself, if anything.
	pub title: Option<SmolStr>,
}

impl Default for TerminalScreen {
	fn default() -> Self {
		Self {
			cells: Buffer::new(UVec2::ZERO),
			cursor: None,
			modes: default(),
			title: None,
		}
	}
}

/// Where a terminal's cursor is and how it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub struct TerminalCursor {
	/// Its cell.
	pub position: UVec2,
	/// Its shape.
	pub shape: TerminalCursorShape,
	/// Whether it blinks.
	pub blinking: bool,
}

/// The shape a program gives its terminal's cursor.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum TerminalCursorShape {
	/// The whole cell.
	#[default]
	Block,
	/// The cell's bottom edge.
	Underline,
	/// The cell's left edge.
	Beam,
}

/// What live output asked for past the grid.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TerminalEffects {
	/// The answers to its queries, to be written to the program.
	pub reply: Vec<u8>,
	/// Each text it asked to have written to the user's clipboard, none unless
	/// the emulator [allows it](TerminalEmulator::with_clipboard_writes).
	pub clipboard: Vec<SmolStr>,
}

impl Default for TerminalEmulator {
	fn default() -> Self { Self::new(default()) }
}

impl TerminalEmulator {
	/// The `TERM` to give a program run in one: every system describes this
	/// terminal, and the engine answers to it.
	pub const TERM: &str = "xterm-256color";
	/// The `COLORTERM` to give it, which says the colors it may use.
	pub const COLORTERM: &str = "truecolor";
	/// How many rows of history are kept, unless [set](Self::with_history).
	pub const DEFAULT_HISTORY: usize = 10_000;
	/// An empty terminal of `size`, at least two columns, which a wide glyph
	/// takes.
	pub fn new(size: PtySize) -> Self {
		let events = EngineEvents::default();
		let config = Config {
			scrolling_history: Self::DEFAULT_HISTORY,
			osc52: Osc52::Disabled,
			..default()
		};
		Self {
			term: Term::new(config.clone(), &EngineSize(size), events.clone()),
			parser: default(),
			events,
			palette: default(),
			config,
			stale: true,
			screen_start: 0,
			first_row: 0,
			unfinished: default(),
		}
	}

	/// Keeps `rows` of history above the screen, the oldest dropped.
	pub fn with_history(mut self, rows: usize) -> Self {
		self.config.scrolling_history = rows;
		self.term.set_options(self.config.clone());
		self
	}

	/// Lets the program write to its user's clipboard, as a
	/// [`TerminalClipboardWrite`]. It may never read it.
	pub fn with_clipboard_writes(mut self) -> Self {
		self.config.osc52 = Osc52::OnlyCopy;
		self.term.set_options(self.config.clone());
		self
	}

	/// Shows the colors a program names as `palette` has them.
	pub fn with_palette(mut self, palette: TerminalPalette) -> Self {
		self.set_palette(palette);
		self
	}

	/// Shows the colors a program names as `palette` has them, those already
	/// drawn among them.
	pub fn set_palette(&mut self, palette: TerminalPalette) {
		self.palette = palette;
		self.stale = true;
	}

	/// The colors it shows a program's as.
	pub fn palette(&self) -> &TerminalPalette { &self.palette }

	/// What a program about to end would write to leave its terminal as it
	/// found it: the primary screen, its characters read as they are, wrapping
	/// at its edge and scrolling whole, the pointer the user's and the cursor
	/// where it was. `DECSTR` ends it, which is all of that but the screen and
	/// the pointer.
	pub const SOFT_RESET: &'static str =
		"\x1b[?1049l\x1b[?1000;1002;1003l\x1b[!p";

	/// The size of its cell grid.
	pub fn size(&self) -> UVec2 {
		UVec2::new(self.term.columns() as u32, self.term.screen_lines() as u32)
	}

	/// How many rows of history it holds.
	pub fn history(&self) -> usize { self.term.history_size() }

	/// The numbers of the rows it holds, history and screen. A row is numbered
	/// once, from zero, and keeps its number until history lets it go, so one
	/// remembered is found again or known to be gone. Only a new width, which
	/// rewraps every line, numbers them anew, telling where each went
	/// ([`TerminalRewrapped`]).
	///
	/// The alternate screen's rows are numbered as those of the screen it
	/// covers.
	pub fn kept_rows(&self) -> Range<u64> {
		self.screen_start.saturating_sub(self.history() as u64)
			..self.screen_start + u64::from(self.size().y)
	}

	/// The number of the screen's first row.
	pub fn screen_start(&self) -> u64 { self.screen_start }

	/// The number of the row its cursor is on, shown or not.
	pub fn cursor_row(&self) -> u64 {
		self.screen_start + self.term.grid().cursor.point.line.0.max(0) as u64
	}

	/// What the cells from `first` to `last` say, both included: a line
	/// wrapped over several rows whole, and the blanks ending one left out.
	/// Rows it no longer holds say nothing.
	pub fn text(&self, first: TerminalPlace, last: TerminalPlace) -> String {
		let kept = self.kept_rows();
		let first = first.max(TerminalPlace {
			row: kept.start,
			column: 0,
		});
		let last = last.min(TerminalPlace {
			row: kept.end - 1,
			column: u32::MAX,
		});
		if first > last {
			return default();
		}
		let point = |place: TerminalPlace| {
			let row = place.row as i64 - self.screen_start as i64;
			let column = place.column.min(self.size().x - 1);
			Point::new(Line(row as i32), Column(column as usize))
		};
		self.term.bounds_to_string(point(first), point(last))
	}

	/// Takes up where the engine's rows now are, the primary screen's whichever
	/// is shown, since a new size moves them beneath the alternate one too.
	fn number_rows(&mut self) {
		self.screen_start =
			self.first_row + self.primary_grid().scrolled_lines() as u64;
	}

	/// The primary screen and its history, whichever screen is shown.
	fn primary_grid(&self) -> &Grid<EngineCell> {
		match self.term.mode().contains(TermMode::ALT_SCREEN) {
			true => self.term.inactive_grid(),
			false => self.term.grid(),
		}
	}

	/// The numbers of the primary screen's rows, whichever screen is shown.
	fn primary_rows(&self) -> Range<u64> {
		let grid = self.primary_grid();
		self.screen_start - grid.history_size() as u64
			..self.screen_start + grid.screen_lines() as u64
	}

	/// Reads `bytes` a program is writing now, however they are split, and
	/// answers with what they ask for.
	pub fn read(&mut self, bytes: &[u8]) -> TerminalEffects {
		let mut effects = TerminalEffects::default();
		// a control string is answered where it ends, before what follows
		// changes the answer
		for part in bytes
			.split_inclusive(|byte| matches!(byte, 0x07 | 0x18 | 0x1a | 0x1b))
		{
			self.parser.advance(&mut self.term, part);
			self.keep_unfinished(part);
			self.take_effects(&mut effects);
			// before a later part covers the screen with the alternate one
			self.number_rows();
		}
		effects
	}

	/// The longest unfinished sequence kept whole. The engine lets go of a
	/// command longer than it holds, and does as much with one cut short here,
	/// which is longer by more than what begins it.
	const UNFINISHED: usize = alacritty_terminal::vte::MAX_OSC_STD + 64;

	/// Keeps what of `part`, just read, is a sequence yet to end. A part ends
	/// at an escape, which begins one whatever it interrupts.
	fn keep_unfinished(&mut self, part: &[u8]) {
		if self.parser.parser().is_ground() {
			self.unfinished.clear();
		} else if part.ends_with(b"\x1b") {
			self.unfinished.clear();
			self.unfinished.push(0x1b);
		} else {
			let room = Self::UNFINISHED - self.unfinished.len();
			self.unfinished
				.extend_from_slice(&part[..part.len().min(room)]);
		}
	}

	/// All it holds now but its palette, its history as much as it keeps.
	pub fn snapshot(&self) -> TerminalSnapshot {
		let primary = self.primary_grid();
		let mut output = SnapshotWriter::write(&self.term).into_bytes();
		output.extend_from_slice(&self.unfinished);
		output.extend_from_slice(self.parser.parser().partial_utf8());
		TerminalSnapshot {
			size: PtySize::new(self.size().x as u16, self.size().y as u16)
				.unwrap_or_default(),
			first_row: self.first_row
				+ (primary.scrolled_lines() - primary.history_size()) as u64,
			output: output.into(),
			last_drawn: self.parser.preceding_char(),
		}
	}

	/// Holds what `snapshot` does in place of all it held, its palette and what
	/// it was told to keep and allow its own.
	pub fn restore(&mut self, snapshot: TerminalSnapshot) {
		self.events = default();
		self.term = Term::new(
			self.config.clone(),
			&EngineSize(snapshot.size),
			self.events.clone(),
		);
		self.parser = default();
		self.unfinished = default();
		self.first_row = snapshot.first_row;
		self.screen_start = snapshot.first_row;
		self.stale = true;
		self.replay(&snapshot.output);
		self.parser.set_preceding_char(snapshot.last_drawn);
	}

	#[cfg(test)]
	pub(super) fn engine_modes(&self) -> TermMode { *self.term.mode() }

	/// The grid in use, then the other.
	#[cfg(test)]
	pub(super) fn grids(&self) -> [&Grid<EngineCell>; 2] {
		[self.term.grid(), self.term.inactive_grid()]
	}

	/// Reads `bytes` a program wrote before, whose queries were answered then
	/// and are not again.
	pub fn replay(&mut self, bytes: &[u8]) { self.read(bytes); }

	/// Adds what the engine asked for since this was last called.
	fn take_effects(&self, effects: &mut TerminalEffects) {
		for event in self.events.take() {
			match event {
				EngineEvent::PtyWrite(text) => {
					effects.reply.extend(text.into_bytes())
				}
				EngineEvent::ColorRequest(index, format) => effects
					.reply
					.extend(format(self.color_at(index)).into_bytes()),
				EngineEvent::ClipboardStore(_, text) => {
					effects.clipboard.push(text.into())
				}
				_ => {}
			}
		}
	}

	/// Applies a size, at least two columns, rewrapping the lines it holds as
	/// wide, and answers where each of its rows went where another width moved
	/// them.
	pub fn resize(&mut self, size: PtySize) -> Option<TerminalRewrap> {
		let columns = EngineSize(size).columns() as u32;
		let anchor = match columns.cmp(&self.size().x) {
			Ordering::Less => AnchorLine::Last,
			Ordering::Greater => AnchorLine::Cursor,
			Ordering::Equal => {
				self.term.resize(EngineSize(size));
				self.number_rows();
				return None;
			}
		};
		// its height first, which moves no row's number, as the engine would
		if let Ok(taller) = PtySize::new(self.size().x as u16, size.rows()) {
			self.term.resize(EngineSize(taller));
			self.number_rows();
		}
		let lines = |emulator: &Self| {
			WrappedLines::new(
				emulator.primary_grid(),
				emulator.primary_rows(),
				anchor,
			)
		};
		let before = lines(self);
		self.term.resize(EngineSize(size));
		self.number_rows();
		before.rewrapped(lines(self)).xsome()
	}

	/// Its cells at `rows`, the screen's first row zero and the row of
	/// history above it `-1`, those holding anything `entity`'s. A row it does
	/// not hold is blank.
	pub fn rows(&self, entity: Entity, rows: Range<i32>) -> Buffer {
		let mut buffer =
			Buffer::new(UVec2::new(self.size().x, rows.len() as u32));
		for (y, row) in rows.enumerate() {
			self.project_row(entity, row, &mut buffer, y as u32);
		}
		buffer
	}

	/// Shows what it holds as `entity`'s `screen`, reading only the rows
	/// changed since it last did, and answers whether anything shown changed.
	pub(super) fn project(
		&mut self,
		entity: Entity,
		screen: &mut TerminalScreen,
	) -> bool {
		let size = self.size();
		let mut changed = screen.cells.size() != size;
		if changed {
			screen.cells.resize(size);
		}

		// the rows the engine wrote to
		let rows: Vec<i32> = match self.term.damage() {
			TermDamage::Partial(lines) if !changed && !self.stale => {
				lines.map(|line| line.line as i32).collect()
			}
			_ => (0..size.y as i32).collect(),
		};
		self.term.reset_damage();
		self.stale = false;
		for row in rows {
			changed |=
				self.project_row(entity, row, &mut screen.cells, row as u32);
		}

		// and what is beside them
		let title = self.term.title().map(SmolStr::from);
		let shown = (self.cursor(), self.modes(), title);
		if shown != (screen.cursor, screen.modes, screen.title.clone()) {
			(screen.cursor, screen.modes, screen.title) = shown;
			changed = true;
		}
		changed
	}

	/// Writes one of its rows to row `y` of `buffer`, answering whether any
	/// cell of it changed.
	fn project_row(
		&self,
		entity: Entity,
		row: i32,
		buffer: &mut Buffer,
		y: u32,
	) -> bool {
		let held = -(self.history() as i32)..self.term.screen_lines() as i32;
		if !held.contains(&row) {
			return false;
		}
		let row = &self.term.grid()[Line(row)];
		let mut changed = false;
		// the cells of one link share it
		let mut link: Option<(Hyperlink, Option<SmolStr>)> = None;
		for x in 0..self.size().x {
			let engine_cell = &row[Column(x as usize)];
			link = engine_cell.hyperlink().map(|hyperlink| match link.take() {
				Some((last, link)) if last == hyperlink => (last, link),
				_ => {
					let link = Self::safe_link(hyperlink.uri());
					(hyperlink, link)
				}
			});
			let cell = self.project_cell(
				entity,
				engine_cell,
				link.as_ref().and_then(|(_, link)| link.clone()),
			);
			let position = UVec2::new(x, y);
			if buffer.get(position) != Some(&cell) {
				buffer.set(position, cell);
				changed = true;
			}
		}
		changed
	}

	fn project_cell(
		&self,
		entity: Entity,
		cell: &EngineCell,
		link: Option<SmolStr>,
	) -> Cell {
		let flags = cell.flags;
		let mut foreground = self.color(cell.fg);
		let mut background = self.color(cell.bg);
		// reversed, a color left to the terminal is needed after all
		if flags.contains(Flags::INVERSE) {
			(foreground, background) = (
				Some(background.unwrap_or(self.palette.background)),
				Some(foreground.unwrap_or(self.palette.foreground)),
			);
		}
		let decoration_line = DecorationLine {
			underline: flags.intersects(Flags::ALL_UNDERLINES),
			overline: false,
			line_through: flags.contains(Flags::STRIKEOUT),
		};
		// a tab is one where the cursor passed it
		let blank = matches!(cell.c, ' ' | '\t')
			&& cell.zerowidth().is_none()
			&& decoration_line == DecorationLine::DEFAULT;
		// of a blank only its fill is seen, so nothing else tells two apart
		let style = match blank {
			true => VisualStyle {
				background,
				..VisualStyle::DEFAULT
			},
			false => VisualStyle {
				foreground: match flags.contains(Flags::DIM) {
					true => foreground
						.unwrap_or(self.palette.foreground)
						.with_alpha(0.5)
						.xmap(Some),
					false => foreground,
				},
				background,
				decoration_color: cell
					.underline_color()
					.and_then(|color| self.color(color)),
				decoration_line,
				decoration_style: if flags.contains(Flags::UNDERCURL) {
					DecorationStyle::Wavy
				} else if flags.contains(Flags::DOUBLE_UNDERLINE) {
					DecorationStyle::Double
				} else if flags.intersects(
					Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE,
				) {
					DecorationStyle::Dash
				} else {
					DecorationStyle::Solid
				},
				font_weight: match flags.contains(Flags::BOLD) {
					true => FontWeight::Bold,
					false => FontWeight::Normal,
				},
				font_style: match flags.contains(Flags::ITALIC) {
					true => FontStyle::Italic,
					false => FontStyle::Normal,
				},
				visibility: match flags.contains(Flags::HIDDEN) {
					true => Visibility::Hidden,
					false => Visibility::Visible,
				},
				..VisualStyle::DEFAULT
			},
		};
		// the second half of a wide glyph, drawn by the first
		if flags.contains(Flags::WIDE_CHAR_SPACER) {
			return Cell {
				symbol: None,
				style,
				entity: Some(entity),
				link: None,
			};
		}
		if blank && background.is_none() && link.is_none() {
			return Cell::BLANK;
		}
		let symbol: SmolStr = match cell.c {
			'\t' => " ".into(),
			char => core::iter::once(char)
				.chain(cell.zerowidth().into_iter().flatten().copied())
				.collect(),
		};
		Cell {
			symbol: Some(symbol),
			style,
			entity: Some(entity),
			link,
		}
	}

	/// A link a program wrote, where it may be followed: a page or an address,
	/// never a script a browser showing the screen would run.
	fn safe_link(link: &str) -> Option<SmolStr> {
		Url::parse(link)
			.is_ok_and(|url| {
				url.scheme().is_http() || *url.scheme() == Scheme::MailTo
			})
			.then(|| link.into())
	}

	/// A color as the screen holds it, `None` where it is left to whatever
	/// shows the terminal.
	fn color(&self, color: ansi::Color) -> Option<Color> {
		match color {
			ansi::Color::Spec(rgb) => Some(from_rgb(rgb)),
			ansi::Color::Indexed(index) => Some(self.indexed(index)),
			ansi::Color::Named(name) if (name as usize) < 16 => {
				Some(self.indexed(name as u8))
			}
			ansi::Color::Named(name) => self.term.colors()[name].map(from_rgb),
		}
	}

	/// One of the 256 numbered colors, as the program last set it.
	fn indexed(&self, index: u8) -> Color {
		self.term.colors()[index as usize]
			.map(from_rgb)
			.unwrap_or_else(|| self.palette.indexed(index))
	}

	/// The color a program asks for by the engine's own index.
	fn color_at(&self, index: usize) -> ansi::Rgb {
		let color = match u8::try_from(index) {
			Ok(index) => self.indexed(index),
			Err(_) => self.term.colors()[index].map(from_rgb).unwrap_or(
				match index == NamedColor::Background as usize {
					true => self.palette.background,
					false => self.palette.foreground,
				},
			),
		}
		.to_srgba()
		.to_u8_array();
		ansi::Rgb {
			r: color[0],
			g: color[1],
			b: color[2],
		}
	}

	fn cursor(&self) -> Option<TerminalCursor> {
		// on the first half of a wide glyph wherever on it the program is
		let cursor = self.term.renderable_content().cursor;
		Some(TerminalCursor {
			position: UVec2::new(
				cursor.point.column.0 as u32,
				cursor.point.line.0 as u32,
			),
			shape: match cursor.shape {
				ansi::CursorShape::Block | ansi::CursorShape::HollowBlock => {
					TerminalCursorShape::Block
				}
				ansi::CursorShape::Underline => TerminalCursorShape::Underline,
				ansi::CursorShape::Beam => TerminalCursorShape::Beam,
				ansi::CursorShape::Hidden => return None,
			},
			blinking: self.term.cursor_style().blinking,
		})
	}

	fn modes(&self) -> TerminalModes {
		[
			(TermMode::APP_CURSOR, TerminalModes::SS3_ARROWS),
			(TermMode::BRACKETED_PASTE, TerminalModes::BRACKETED_PASTE),
			(TermMode::MOUSE_REPORT_CLICK, TerminalModes::MOUSE_CLICK),
			(TermMode::MOUSE_DRAG, TerminalModes::MOUSE_DRAG),
			(TermMode::MOUSE_MOTION, TerminalModes::MOUSE_MOTION),
			(TermMode::SGR_MOUSE, TerminalModes::SGR_MOUSE),
			(TermMode::UTF8_MOUSE, TerminalModes::UTF8_MOUSE),
			(TermMode::ALT_SCREEN, TerminalModes::ALTERNATE_SCREEN),
			(TermMode::ALTERNATE_SCROLL, TerminalModes::ALTERNATE_SCROLL),
			(TermMode::FOCUS_IN_OUT, TerminalModes::FOCUS),
			(TermMode::LINE_FEED_NEW_LINE, TerminalModes::NEW_LINE),
		]
		.into_iter()
		.filter(|(mode, _)| self.term.mode().contains(*mode))
		.map(|(_, mode)| mode)
		.collect()
	}
}

fn from_rgb(rgb: ansi::Rgb) -> Color { Color::srgb_u8(rgb.r, rgb.g, rgb.b) }

/// A size as the engine asks for one, never narrower than the wide glyph it
/// would write past the end of.
struct EngineSize(PtySize);

impl Dimensions for EngineSize {
	fn total_lines(&self) -> usize { self.screen_lines() }
	fn screen_lines(&self) -> usize { self.0.rows() as usize }
	fn columns(&self) -> usize { self.0.cols().max(2) as usize }
}

/// What the engine asks for while it reads, kept until it has.
#[derive(Default, Clone)]
struct EngineEvents(Arc<Mutex<Vec<EngineEvent>>>);

impl EngineEvents {
	/// Every event since it was last asked.
	fn take(&self) -> Vec<EngineEvent> {
		core::mem::take(&mut self.0.lock().unwrap())
	}
}

impl EventListener for EngineEvents {
	fn send_event(&self, event: EngineEvent) {
		if matches!(
			event,
			EngineEvent::PtyWrite(_)
				| EngineEvent::ColorRequest(..)
				| EngineEvent::ClipboardStore(..)
		) {
			self.0.lock().unwrap().push(event);
		}
	}
}

/// Applies a synchronized update as it arrives. Holding one back until it
/// ends needs a clock for the program that never ends it, and then the same
/// bytes could leave two different screens. A program asking is told of the
/// mode as the engine has it, which costs it nothing: it draws as it would
/// have without.
#[derive(Default)]
struct Unsynchronized;

impl ansi::Timeout for Unsynchronized {
	fn set_timeout(&mut self, _: Duration) {}
	fn clear_timeout(&mut self) {}
	fn pending_timeout(&self) -> bool { false }
}

#[cfg(test)]
mod tests {
	use super::*;

	fn size(cols: u16, rows: u16) -> PtySize {
		PtySize::new(cols, rows).unwrap()
	}

	fn emulator(size: PtySize, bytes: &str) -> TerminalEmulator {
		let mut emulator = TerminalEmulator::new(size);
		emulator.replay(bytes.as_bytes());
		emulator
	}

	/// The cells of the first row `bytes` leave.
	fn cells(bytes: &str) -> Vec<Cell> {
		emulator(size(12, 2), bytes)
			.rows(Entity::PLACEHOLDER, 0..1)
			.cells()
			.to_vec()
	}

	fn text(emulator: &TerminalEmulator, rows: Range<i32>) -> String {
		emulator.rows(Entity::PLACEHOLDER, rows).render_plain()
	}

	#[beet_core::test]
	fn styles_cells() {
		let style = |bytes: &str| cells(&format!("{bytes}x"))[0].style.clone();
		let palette = TerminalPalette::default();

		style("").xpect_eq(VisualStyle::DEFAULT);
		style("\x1b[1;3;31m").xpect_eq(VisualStyle {
			foreground: Some(palette.named[1]),
			font_weight: FontWeight::Bold,
			font_style: FontStyle::Italic,
			..VisualStyle::DEFAULT
		});
		style("\x1b[4:3;58;2;1;2;3;9m").xpect_eq(VisualStyle {
			decoration_line: DecorationLine {
				underline: true,
				overline: false,
				line_through: true,
			},
			decoration_style: DecorationStyle::Wavy,
			decoration_color: Some(Color::srgb_u8(1, 2, 3)),
			..VisualStyle::DEFAULT
		});
		// reversed and dim need the colors left to the terminal
		style("\x1b[7m").xpect_eq(VisualStyle {
			foreground: Some(palette.background),
			background: Some(palette.foreground),
			..VisualStyle::DEFAULT
		});
		style("\x1b[7;31;44m").xpect_eq(VisualStyle {
			foreground: Some(palette.named[4]),
			background: Some(palette.named[1]),
			..VisualStyle::DEFAULT
		});
		style("\x1b[48;5;196m")
			.background
			.xpect_eq(Some(Color::srgb_u8(255, 0, 0)));
		for (sequence, decoration) in [
			("\x1b[4m", DecorationStyle::Solid),
			("\x1b[4:2m", DecorationStyle::Double),
			("\x1b[4:3m", DecorationStyle::Wavy),
			("\x1b[4:4m", DecorationStyle::Dash),
			("\x1b[4:5m", DecorationStyle::Dash),
		] {
			let style = style(sequence);
			style.decoration_line.underline.xpect_true();
			(sequence, style.decoration_style).xpect_eq((sequence, decoration));
		}
		style("\x1b[2m").dim_foreground().xpect_true();
		style("\x1b[8m").visibility.xpect_eq(Visibility::Hidden);
		// a program may set a color it names
		style("\x1b]4;1;#010203\x07\x1b[31m")
			.foreground
			.xpect_eq(Some(Color::srgb_u8(1, 2, 3)));
	}

	#[beet_core::test]
	fn a_palette_recolors_what_is_drawn() {
		let mut emulator = emulator(size(4, 1), "\x1b[31mx");
		let mut screen = TerminalScreen::default();
		emulator
			.project(Entity::PLACEHOLDER, &mut screen)
			.xpect_true();
		let mut palette = TerminalPalette::default();
		palette.named[1] = Color::srgb_u8(199, 0, 57);
		emulator.set_palette(palette);
		emulator
			.project(Entity::PLACEHOLDER, &mut screen)
			.xpect_true();
		screen
			.cells
			.get(UVec2::ZERO)
			.unwrap()
			.style
			.foreground
			.xpect_eq(Some(Color::srgb_u8(199, 0, 57)));
	}

	#[beet_core::test]
	fn joins_and_clears_wide_and_combined_glyphs() {
		let row = cells("甜e\u{301}");
		row[0].symbol_str().xpect_eq("甜");
		row[1].is_wide_continuation().xpect_true();
		row[2].symbol_str().xpect_eq("e\u{301}");
		// no cell holds marks without end
		cells(&format!("e{}", "\u{301}".repeat(1000)))[0]
			.symbol_str()
			.chars()
			.count()
			.xpect_eq(33);
		// writing over either half leaves nothing of the other
		let row = cells("甜\x1b[1;2Hx");
		row[0].clone().xpect_eq(Cell::BLANK);
		row[1].symbol_str().xpect_eq("x");
		let row = cells("甜\x1b[1;1Hx");
		row[0].symbol_str().xpect_eq("x");
		row[1].clone().xpect_eq(Cell::BLANK);
	}

	#[beet_core::test]
	fn links_only_to_pages_and_addresses() {
		let link = |uri: &str| {
			cells(&format!("\x1b]8;;{uri}\x1b\\x\x1b]8;;\x1b\\"))[0]
				.link
				.clone()
		};
		link("https://beetmania.example/beets")
			.xpect_eq(Some("https://beetmania.example/beets".into()));
		link("javascript:alert(1)").xpect_none();
		link("file:///etc/passwd").xpect_none();
	}

	#[beet_core::test]
	fn answers_queries() {
		let mut emulator = emulator(size(20, 5), "beets");
		let mut reply = |query: &str| {
			emulator
				.read(query.as_bytes())
				.reply
				.xmap(|bytes| String::from_utf8(bytes).unwrap())
		};
		reply("\x1b[5n").xpect_eq("\x1b[0n");
		reply("\x1b[6n").xpect_eq("\x1b[1;6R");
		reply("\x1b[c").xpect_eq("\x1b[?6c");
		reply("\x1b[?2004$p").xpect_eq("\x1b[?2004;2$y");
		reply("\x1b[18t").xpect_eq("\x1b[8;5;20t");
		reply("\x1b]11;?\x07").xpect_eq("\x1b]11;rgb:0000/0000/0000\x07");
		reply("\x1b]4;1;?\x07").xpect_eq("\x1b]4;1;rgb:cdcd/0000/0000\x07");
		// answered as it was when asked, with what follows in the same bytes
		reply("\x1b]11;?\x07\x1b]11;#010203\x07")
			.xpect_eq("\x1b]11;rgb:0000/0000/0000\x07");
		reply("\x1b]11;?\x07").xpect_eq("\x1b]11;rgb:0101/0202/0303\x07");
		// no pixels to measure and no keyboard protocol to report
		reply("\x1b[14t").xpect_eq("");
		reply("\x1b[?u").xpect_eq("");
	}

	#[beet_core::test]
	fn keeps_bounded_history() {
		let mut emulator = TerminalEmulator::new(size(8, 2)).with_history(3);
		for i in 0..100 {
			emulator.replay(format!("row {i}\r\n").as_bytes());
		}
		emulator.history().xpect_eq(3);
		text(&emulator, -3..1).xpect_eq("row 96\nrow 97\nrow 98\nrow 99");
		// what it no longer holds is blank
		text(&emulator, -5..-3).trim().xpect_eq("");
		// the alternate screen keeps none
		emulator.replay(b"\x1b[?1049h");
		emulator.replay(&b"beets\r\n".repeat(50));
		emulator.history().xpect_eq(0);
		emulator.replay(b"\x1b[?1049l");
		emulator.history().xpect_eq(3);
	}

	/// A row keeps its number however far it scrolls, and one history let go
	/// of is not among those kept.
	#[beet_core::test]
	fn numbers_every_row_once() {
		let mut printed = TerminalEmulator::new(size(8, 2)).with_history(3);
		printed.kept_rows().xpect_eq(0..2);
		for number in 0..100 {
			printed.replay(format!("row {number}\r\n").as_bytes());
		}
		printed.kept_rows().xpect_eq(96..101);
		printed.screen_start().xpect_eq(99);
		printed.cursor_row().xpect_eq(100);
		let place = |row, column| TerminalPlace { row, column };
		printed.text(place(97, 4), place(98, 2)).xpect_eq("97\nrow");
		printed.text(place(0, 0), place(96, 9)).xpect_eq("row 96");
		printed.text(place(0, 0), place(9, 9)).xpect_eq("");
		// a program covering the screen moves none of them
		printed.replay(b"\x1b[?1049h");
		printed.replay(&b"beets\r\n".repeat(50));
		printed.kept_rows().xpect_eq(99..101);
		printed.replay(b"\x1b[?1049l");
		printed.kept_rows().xpect_eq(96..101);
		// a taller screen takes rows back from history, each its own number
		printed.resize(size(8, 4));
		printed.kept_rows().xpect_eq(96..101);
		printed.screen_start().xpect_eq(97);
		// and a narrower one makes more rows than were ever printed
		let mut narrowed = emulator(size(12, 3), "beetroot soup\r\n");
		narrowed.resize(size(3, 1));
		narrowed.kept_rows().xpect_eq(0..6);
		// which are the rows they were, none of them let go, once it is wide
		narrowed.resize(size(12, 3));
		narrowed.kept_rows().xpect_eq(0..3);
		narrowed
			.text(place(0, 0), place(2, 9))
			.xpect_eq("beetroot soup");
	}

	/// Whatever a program left its terminal drawing, what is written after a
	/// [`SOFT_RESET`](TerminalEmulator::SOFT_RESET) is read as it is.
	#[beet_core::test]
	fn a_soft_reset_leaves_the_screen_as_it_is() {
		let mut emulator = emulator(
			size(12, 5),
			// line drawing in both sets, a region, insertion, reverse video
			"beets\r\nand\x1b)0\x1b(0\x0e\x1b[1;2r\x1b[?6h\x1b[4h\x1b[?7l\x1b[2;2H\x1b[7m",
		);
		emulator.replay(TerminalEmulator::SOFT_RESET.as_bytes());
		emulator.replay(b"\r\nlqk turnips are");
		let place = |row, column| TerminalPlace { row, column };
		emulator
			.text(place(0, 0), place(4, 9))
			.trim_end()
			.xpect_eq("beets\nand\nlqk turnips are");
		emulator
			.rows(Entity::PLACEHOLDER, 2..3)
			.get(UVec2::ZERO)
			.unwrap()
			.style
			.xpect_eq(VisualStyle::DEFAULT);
	}

	/// A line wrapped over two rows is one line of text, and a wide glyph is
	/// whole from either half.
	#[beet_core::test]
	fn reads_text_as_it_was_printed() {
		let emulator = emulator(size(8, 4), "beetroot soup  \r\n甜x");
		let place = |row, column| TerminalPlace { row, column };
		emulator
			.text(place(0, 4), place(2, 1))
			.xpect_eq("root soup\n甜");
		emulator.text(place(2, 1), place(2, 2)).xpect_eq("甜x");
	}

	#[beet_core::test]
	fn rewraps_lines_as_it_is_resized() {
		let mut emulator = emulator(size(10, 3), "beetroot soup");
		text(&emulator, 0..2).xpect_eq("beetroot s\noup");
		emulator.resize(size(20, 3));
		text(&emulator, 0..1).xpect_eq("beetroot soup");
		// one column holds no wide glyph
		emulator.resize(size(1, 1));
		emulator.size().xpect_eq(UVec2::new(2, 1));
		emulator.replay("甜".as_bytes());
	}

	/// What no program should write leaves a terminal that still reads.
	#[beet_core::test]
	fn survives_malformed_sequences() {
		for malformed in [
			&b"\x1b[999999999999;99999999999H"[..],
			b"\x1b[38;2;300;300m",
			b"\x1b[4294967295@\x1b[4294967295P\x1b[4294967295L",
			b"\x1b[99999r\x1b[0;0r\x1b[5;2r",
			b"\x1b[;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;m",
			b"\x1b]4;999;nocolor\x07\x1b]52;c;!!!\x07",
			b"\xff\xfe\xc3\x28\xe2\x82\xf0\x9f",
			b"\x1b]0;a title never ended",
			b"\x1bPq#0;2;0;0;0never ended",
			b"\x1b[?2026h an update never ended",
		] {
			let mut emulator = TerminalEmulator::new(size(10, 3));
			emulator.replay(malformed);
			// ended, and reset as a user would
			emulator.replay(b"\x1b\\\x1bcbeets");
			text(&emulator, 0..1).xpect_eq("beets");
		}
	}

	/// A control string longer than is held is dropped whole, none of it shown
	/// as text.
	#[beet_core::test]
	fn drops_an_overlong_control_string() {
		let mut emulator = emulator(size(10, 2), "beets");
		for start in ["\x1b]0;", "\x1b]52;c;", "\x1bPq"] {
			emulator.replay(start.as_bytes());
			emulator.replay(&b"x".repeat(1 << 21));
			emulator.replay(b"\x1b\\");
		}
		text(&emulator, 0..1).xpect_eq("beets");
		emulator.history().xpect_eq(0);
		emulator.term.title().xpect_none();
	}

	/// However many cells a link runs through, it is held once.
	#[beet_core::test]
	fn shares_a_link_between_its_cells() {
		let uri = format!("https://beetmania.example/{}", "beets/".repeat(20));
		let row = cells(&format!("\x1b]8;;{uri}\x1b\\peel"));
		let start = |x: usize| row[x].link.as_ref().unwrap().as_str().as_ptr();
		start(3).xpect_eq(start(0));
	}

	/// The engine places a glyph by the width Beet draws it at.
	#[beet_core::test]
	fn agrees_on_how_wide_a_glyph_is() {
		for char in "b甜é🖥🌡✅⚠⭐🥕\u{20000}".chars() {
			let row = cells(&format!("{char}x"));
			(char, row[row[0].cell_width() as usize].symbol_str())
				.xpect_eq((char, "x"));
		}
	}

	/// A synchronized update shows as it arrives, whether it ends or not.
	#[beet_core::test]
	fn shows_an_update_as_it_arrives() {
		emulator(size(8, 1), "\x1b[?2026hbeets")
			.xref()
			.xmap(|emulator| text(emulator, 0..1))
			.xpect_eq("beets");
	}

	#[beet_core::test]
	fn shows_the_cursor_the_title_and_the_modes() {
		let mut screen = TerminalScreen::default();
		let mut emulator = emulator(
			size(8, 2),
			"\x1b]0;Borscht\x07\x1b[5 q\x1b[?1h\x1b[?2004h\x1b[?1000;1006hab",
		);
		emulator.project(Entity::PLACEHOLDER, &mut screen);
		screen.title.clone().xpect_eq(Some("Borscht".into()));
		screen.cursor.xpect_eq(Some(TerminalCursor {
			position: UVec2::new(2, 0),
			shape: TerminalCursorShape::Beam,
			blinking: true,
		}));
		screen.modes.xpect_eq(
			TerminalModes::SS3_ARROWS
				| TerminalModes::BRACKETED_PASTE
				| TerminalModes::MOUSE_CLICK
				| TerminalModes::SGR_MOUSE
				| TerminalModes::ALTERNATE_SCROLL,
		);
		// either half of a wide glyph is the glyph
		emulator.replay("\r甜\x1b[1;2H".as_bytes());
		emulator.project(Entity::PLACEHOLDER, &mut screen);
		screen.cursor.unwrap().position.xpect_eq(UVec2::ZERO);
		// a reset clears the title and the modes
		emulator.replay(b"\x1b[?25l\x1bc\x1b[?25l");
		emulator
			.project(Entity::PLACEHOLDER, &mut screen)
			.xpect_true();
		screen.cursor.xpect_none();
		screen.title.xpect_none();
		screen.modes.xpect_eq(TerminalModes::ALTERNATE_SCROLL);
	}
}
