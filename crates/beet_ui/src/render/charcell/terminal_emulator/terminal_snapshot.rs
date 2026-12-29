use alacritty_terminal::grid::Cursor;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Grid;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Cell as EngineCell;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::cell::Hyperlink;
use alacritty_terminal::vte::ansi;
use alacritty_terminal::vte::ansi::CharsetIndex;
use alacritty_terminal::vte::ansi::NamedColor;
use beet_core::prelude::*;
use bytes::Bytes;
use core::fmt::Write;

/// All a [`TerminalEmulator`] holds at one moment, so another
/// [taking it up](TerminalEmulator::restore) reads what follows as it would
/// have.
///
/// It is output a program could have written, history, both screens, the
/// cursor and the modes drawn again, so an engine of another version reads it
/// too.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TerminalSnapshot {
	/// The size its output is read at.
	pub size: PtySize,
	/// The number of the first row it holds, see
	/// [`TerminalEmulator::kept_rows`].
	pub first_row: u64,
	/// What draws it on an empty terminal, a sequence the program had not
	/// ended among it.
	pub output: Bytes,
	/// The character the program last drew, which it may ask to have repeated,
	/// the output ending in others than it drew.
	pub last_drawn: Option<char>,
}

/// Writes the output drawing a terminal again.
#[derive(Default)]
pub(super) struct SnapshotWriter {
	output: String,
	/// The cell the next is styled as.
	template: EngineCell,
}

impl SnapshotWriter {
	/// The modes a program sets by number, in the order they are set again.
	const PRIVATE_MODES: [(TermMode, u16); 12] = [
		(TermMode::APP_CURSOR, 1),
		(TermMode::LINE_WRAP, 7),
		(TermMode::SHOW_CURSOR, 25),
		(TermMode::MOUSE_REPORT_CLICK, 1000),
		(TermMode::MOUSE_DRAG, 1002),
		(TermMode::MOUSE_MOTION, 1003),
		(TermMode::FOCUS_IN_OUT, 1004),
		(TermMode::UTF8_MOUSE, 1005),
		(TermMode::SGR_MOUSE, 1006),
		(TermMode::ALTERNATE_SCROLL, 1007),
		(TermMode::URGENCY_HINTS, 1042),
		(TermMode::BRACKETED_PASTE, 2004),
	];

	/// The output drawing `term` again on an empty terminal of its size.
	pub fn write<T>(term: &alacritty_terminal::Term<T>) -> String {
		let mut writer = Self::default();
		writer.colors(term.colors());
		writer.titles(term.title(), term.title_stack());
		writer.tab_stops(term.tab_stops());

		// the screen in use last, a program's cursor being on it
		let alternate = term.mode().contains(TermMode::ALT_SCREEN);
		if alternate {
			writer.rows(term.inactive_grid());
			writer.cursor(
				term.inactive_grid(),
				&term.inactive_grid().cursor,
				0,
			);
			writer.push("\x1b[?1049h");
			writer.ready();
			writer.push("\x1b[H");
		}
		let grid = term.grid();
		if !alternate {
			writer.unshown_cursor(term.inactive_grid());
		}
		writer.rows(grid);
		writer.cursor(grid, &grid.saved_cursor, 0);
		writer.push("\x1b7");

		// a region and the origin at it each send the cursor home
		let region = term.scroll_region();
		if region != &(Line(0)..Line(grid.screen_lines() as i32)) {
			writer.sequence(format_args!(
				"\x1b[{};{}r",
				region.start.0 + 1,
				region.end.0
			));
		}
		let origin = match term.mode().contains(TermMode::ORIGIN) {
			true => {
				writer.push("\x1b[?6h");
				region.start.0
			}
			false => 0,
		};
		writer.cursor(grid, &grid.cursor, origin);
		if term.active_charset() == CharsetIndex::G1 {
			writer.push("\x0e");
		}
		// after everything they would have changed the drawing of
		writer.modes(*term.mode());
		writer.cursor_style(term.cursor_style());
		writer.output
	}

	/// The cursor saved on the alternate screen while it is not shown, the one
	/// thing on it its next program finds.
	fn unshown_cursor(&mut self, alternate: &Grid<EngineCell>) {
		if alternate.saved_cursor != Cursor::default() {
			self.push("\x1b[?1049h");
			self.cursor(alternate, &alternate.saved_cursor, 0);
			self.push("\x1b7\x1b[?1049l");
			self.ready();
		}
	}

	fn push(&mut self, output: &str) { self.output.push_str(output); }

	fn sequence(&mut self, sequence: core::fmt::Arguments) {
		self.output.write_fmt(sequence).ok();
	}

	fn colors(&mut self, colors: &alacritty_terminal::term::color::Colors) {
		for index in 0..alacritty_terminal::term::color::COUNT {
			let Some(ansi::Rgb { r, g, b }) = colors[index] else {
				continue;
			};
			let color = format!("rgb:{r:02x}/{g:02x}/{b:02x}\x07");
			match index.checked_sub(NamedColor::Foreground as usize) {
				None => self.sequence(format_args!("\x1b]4;{index};{color}")),
				Some(place @ 0..=2) => {
					self.sequence(format_args!("\x1b]{};{color}", 10 + place))
				}
				// no sequence sets the rest
				Some(_) => {}
			}
		}
	}

	/// The titles saved below the one shown. Those of a terminal with none
	/// yet come first, as no sequence takes a title away.
	fn titles(&mut self, title: Option<&str>, saved: &[Option<String>]) {
		for title in saved {
			self.title(title.as_deref());
			self.push("\x1b[22;0t");
		}
		self.title(title);
	}

	fn title(&mut self, title: Option<&str>) {
		if let Some(title) = title {
			self.sequence(format_args!("\x1b]2;{title}\x07"));
		}
	}

	fn tab_stops(&mut self, stops: &[bool]) {
		if stops
			.iter()
			.enumerate()
			.all(|(i, stop)| *stop == (i % 8 == 0))
		{
			return;
		}
		self.push("\x1b[3g");
		for (i, _) in stops.iter().enumerate().filter(|(_, stop)| **stop) {
			self.sequence(format_args!("\x1b[{}G\x1bH", i + 1));
		}
		self.push("\r");
	}

	/// Every row of `grid` from its history down, from the screen's start.
	fn rows(&mut self, grid: &Grid<EngineCell>) {
		let last = grid.screen_lines() as i32 - 1;
		for line in -(grid.history_size() as i32)..=last {
			let wrap = self.row(&grid[Line(line)][..], line < last);
			if line < last && !wrap {
				self.push("\r\n");
			}
		}
	}

	/// One row from its start, styled as an empty terminal's after it, and
	/// answers whether it went on to the next, as a line too long for one
	/// does where another row `follows`.
	fn row(&mut self, row: &[EngineCell], follows: bool) -> bool {
		let last = row.len() - 1;
		let wrap = follows && row[last].flags.contains(Flags::WRAPLINE);
		let end = match wrap {
			true => row.len(),
			false => row
				.iter()
				.rposition(|cell| *cell != EngineCell::default())
				.map_or(0, |last| last + 1),
		};
		// a tab stands where the cursor passed a blank
		let tabs: Vec<usize> =
			(0..end.min(last)).filter(|i| row[*i].c == '\t').collect();
		// drawn before the last cell, which leaves the cursor to wrap
		let tail = match row[last].flags.contains(Flags::WIDE_CHAR_SPACER) {
			true => last - 1,
			false => last,
		};
		self.cells(row, 0..end.min(tail));
		if !tabs.is_empty() {
			for column in tabs {
				self.sequence(format_args!("\x1b[{}G\t", column + 1));
			}
			self.sequence(format_args!("\x1b[{}G", tail + 1));
		}

		if wrap && row[last].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
			// a wide glyph too wide for its row leaves one, wrapping whatever
			// comes next, so the row it lands on is cleared of it
			self.style(&row[last]);
			self.push("\u{3000}");
			self.ready();
			self.push("\r\x1b[K");
		} else {
			self.cells(row, tail..end);
			let is_tab = end > last && row[last].c == '\t';
			if is_tab && !wrap {
				self.sequence(format_args!("\x1b[{}G\t", last + 1));
			}
			self.ready();
			if wrap {
				// a tab past the last column wraps, drawing nothing
				self.push("\t");
			}
		}
		wrap
	}

	/// The cells of `row` at `columns`, from the first of them.
	fn cells(&mut self, row: &[EngineCell], columns: core::ops::Range<usize>) {
		let spacer = |column: usize| {
			row.get(column).is_some_and(|cell| {
				cell.flags.contains(Flags::WIDE_CHAR_SPACER)
			})
		};
		let wide = |column: usize| {
			row[column].flags.contains(Flags::WIDE_CHAR) && spacer(column + 1)
		};
		for column in columns {
			// drawn by the glyph before it
			if column > 0 && spacer(column) && wide(column - 1) {
				continue;
			}
			let cell = &row[column];
			self.style(cell);
			// half a wide glyph alone is no glyph
			let half = cell
				.flags
				.intersects(Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER)
				&& !wide(column);
			match cell.c == '\t' || half {
				true => self.output.push(' '),
				false => self.output.push(cell.c),
			}
			self.output.extend(cell.zerowidth().into_iter().flatten());
		}
	}

	/// Styles what comes next as an empty terminal's.
	fn ready(&mut self) { self.style(&EngineCell::default()); }

	/// Styles what comes next as `cell` is.
	fn style(&mut self, cell: &EngineCell) {
		let hyperlink = cell.hyperlink();
		if hyperlink != self.template.hyperlink() {
			self.hyperlink(hyperlink.as_ref());
			self.template.set_hyperlink(hyperlink);
		}
		let flags = cell.flags & Self::STYLED;
		if (cell.fg, cell.bg, flags, cell.underline_color())
			== (
				self.template.fg,
				self.template.bg,
				self.template.flags,
				self.template.underline_color(),
			) {
			return;
		}
		self.push("\x1b[0");
		for (_, code) in Self::STYLES
			.iter()
			.filter(|(style, _)| flags.contains(*style))
		{
			self.sequence(format_args!(";{code}"));
		}
		self.color(cell.fg, 30);
		self.color(cell.bg, 40);
		if let Some(color) = cell.underline_color() {
			self.color(color, 50);
		}
		self.push("m");
		self.template.fg = cell.fg;
		self.template.bg = cell.bg;
		self.template.flags = flags;
		self.template.set_underline_color(cell.underline_color());
	}

	/// The flags a program styles its characters with, and the number of each.
	const STYLES: [(Flags, &'static str); 11] = [
		(Flags::BOLD, "1"),
		(Flags::DIM, "2"),
		(Flags::ITALIC, "3"),
		(Flags::UNDERLINE, "4"),
		(Flags::DOUBLE_UNDERLINE, "4:2"),
		(Flags::UNDERCURL, "4:3"),
		(Flags::DOTTED_UNDERLINE, "4:4"),
		(Flags::DASHED_UNDERLINE, "4:5"),
		(Flags::INVERSE, "7"),
		(Flags::HIDDEN, "8"),
		(Flags::STRIKEOUT, "9"),
	];

	const STYLED: Flags = Flags::ALL_UNDERLINES
		.union(Flags::BOLD)
		.union(Flags::DIM)
		.union(Flags::ITALIC)
		.union(Flags::INVERSE)
		.union(Flags::HIDDEN)
		.union(Flags::STRIKEOUT);

	/// A color as one more number of a style, `base` saying what it colors.
	fn color(&mut self, color: ansi::Color, base: u16) {
		match color {
			ansi::Color::Named(name) => match name as u16 {
				index @ 0..=7 => {
					self.sequence(format_args!(";{}", base + index))
				}
				index @ 8..=15 => {
					self.sequence(format_args!(";{}", base + 60 + index - 8))
				}
				// the terminal's own, which it was just reset to
				_ => {}
			},
			ansi::Color::Indexed(index) => {
				self.sequence(format_args!(";{};5;{index}", base + 8))
			}
			ansi::Color::Spec(ansi::Rgb { r, g, b }) => {
				self.sequence(format_args!(";{};2;{r};{g};{b}", base + 8))
			}
		}
	}

	fn hyperlink(&mut self, link: Option<&Hyperlink>) {
		match link {
			Some(link) => self.sequence(format_args!(
				"\x1b]8;id={};{}\x07",
				link.id(),
				link.uri()
			)),
			None => self.push("\x1b]8;;\x07"),
		}
	}

	/// Puts the cursor where `cursor` is on `grid`, whose rows are drawn, with
	/// what it draws as, a row being counted from `origin`.
	fn cursor(
		&mut self,
		grid: &Grid<EngineCell>,
		cursor: &Cursor<EngineCell>,
		origin: i32,
	) {
		let row = &grid[cursor.point.line][..];
		let last = row.len() - 1;
		let mut column = cursor.point.column.0.min(last);
		// at the end of a full row, the next character wraps, as after drawing
		// the row's last
		let wraps = cursor.input_needs_wrap && column == last;
		if wraps && row[last].flags.contains(Flags::WIDE_CHAR_SPACER) {
			column -= 1;
		}
		self.sequence(format_args!(
			"\x1b[{};{}H",
			cursor.point.line.0 - origin + 1,
			column + 1
		));
		if wraps {
			self.cells(row, column..row.len());
		}
		self.style(&cursor.template);
		for (index, designator) in [
			(CharsetIndex::G0, '('),
			(CharsetIndex::G1, ')'),
			(CharsetIndex::G2, '*'),
			(CharsetIndex::G3, '+'),
		] {
			let charset = match cursor.charsets[index] {
				ansi::StandardCharset::Ascii => 'B',
				ansi::StandardCharset::SpecialCharacterAndLineDrawing => '0',
			};
			self.sequence(format_args!("\x1b{designator}{charset}"));
		}
	}

	fn modes(&mut self, modes: TermMode) {
		// one way of reporting the pointer replaces another, so those set
		// come after those that are not
		for set in [false, true] {
			for (mode, number) in Self::PRIVATE_MODES {
				if modes.contains(mode) == set {
					self.sequence(format_args!(
						"\x1b[?{number}{}",
						if set { 'h' } else { 'l' }
					));
				}
			}
		}
		for (mode, sequence) in [
			(TermMode::INSERT, "\x1b[4h"),
			(TermMode::LINE_FEED_NEW_LINE, "\x1b[20h"),
			(TermMode::APP_KEYPAD, "\x1b="),
		] {
			if modes.contains(mode) {
				self.push(sequence);
			}
		}
	}

	fn cursor_style(&mut self, style: ansi::CursorStyle) {
		let shape = match style.shape {
			ansi::CursorShape::Underline => 4,
			ansi::CursorShape::Beam => 6,
			_ => 2,
		};
		self.sequence(format_args!(
			"\x1b[{} q",
			shape - u8::from(style.blinking)
		));
	}
}

#[cfg(all(test, feature = "json"))]
mod tests {
	use super::super::*;
	use super::*;
	use alacritty_terminal::index::Column;

	/// An emulator that took up what `emulator` holds, having checked it is
	/// the same wherever a program's next output could tell.
	fn restored(emulator: &TerminalEmulator, place: &str) -> TerminalEmulator {
		let mut restored = TerminalEmulator::default();
		// what it held before is gone
		restored.replay(b"\x1b[?6h\x1b[31mbeets\x1b]0;borscht");
		restored.restore(emulator.snapshot());
		same(emulator, &restored, place);
		restored
	}

	fn same(left: &TerminalEmulator, right: &TerminalEmulator, place: &str) {
		(place, left.size(), left.kept_rows(), left.screen_start()).xpect_eq((
			place,
			right.size(),
			right.kept_rows(),
			right.screen_start(),
		));
		// what is drawn again is read as it was, its cells to the last flag
		let shows_alternate =
			left.engine_modes().contains(TermMode::ALT_SCREEN);
		for (i, (left, right)) in
			left.grids().into_iter().zip(right.grids()).enumerate()
		{
			(place, &left.saved_cursor).xpect_eq((place, &right.saved_cursor));
			if i == 1 && !shows_alternate {
				// the alternate screen is cleared before it is shown again
				continue;
			}
			(place, &left.cursor).xpect_eq((place, &right.cursor));
			let (first, last) =
				(-(left.history_size() as i32), left.screen_lines() as i32);
			for line in (first..last).map(Line) {
				for column in (0..left.columns()).map(Column) {
					(place, line, column, &left[line][column]).xpect_eq((
						place,
						line,
						column,
						&right[line][column],
					));
				}
			}
		}
		// and so is a snapshot of it, holding all that is not a cell
		(place, left.snapshot()).xpect_eq((place, right.snapshot()));
	}

	/// Splits `bytes` in two at each of `places`, an emulator that read the
	/// first half and one that took it up reading the second the same.
	fn split(size: PtySize, bytes: &[u8], places: impl Iterator<Item = usize>) {
		for split in places {
			let mut emulator = TerminalEmulator::new(size);
			emulator.replay(&bytes[..split]);
			let place = format!("split at {split}");
			let mut restored = restored(&emulator, &place);
			let live = emulator.read(&bytes[split..]);
			(place.as_str(), restored.read(&bytes[split..]))
				.xpect_eq((place.as_str(), live));
			same(&emulator, &restored, &format!("{place}, then read on"));
		}
	}

	/// A recorded program's terminal is taken up at any of its moments, those
	/// after a new size among them.
	#[beet_core::test]
	fn takes_up_a_recorded_program() {
		for recording in
			[Recording::shell(), Recording::nano(), Recording::less()]
		{
			let mut emulator = TerminalEmulator::new(recording.size);
			let mut following = restored(&emulator, "empty");
			for (i, (kind, data)) in recording.events.iter().enumerate() {
				for emulator in [&mut emulator, &mut following] {
					match kind {
						'o' => emulator.replay(data.as_bytes()),
						'r' => {
							emulator.resize(Recording::size(data));
						}
						_ => {}
					}
				}
				let place = format!("event {i}");
				same(&emulator, &following, &place);
				following = restored(&emulator, &place);
			}
		}
	}

	/// Whatever a program has set, and wherever its output stops, ie halfway
	/// through a sequence or a character.
	#[beet_core::test]
	fn takes_up_every_state() {
		let size = PtySize::new(10, 4).unwrap();
		for program in [
			// styles, colors and links
			"\x1b[1;3;4:3;58;2;1;2;3;9mst\x1b[0;2;7;91;44myl\x1b[38;5;1mes\x1b[48;2;9;8;7;8m  x\x1b[m\x1b]8;id=a;https://example.com/?a;b\x07link\x1b]8;;\x07 on",
			// lines wrapped at a wide glyph, with marks, over tabs, scrolled away
			"\x1b[41m123456789界\x1b[m界界界界界a\u{301}\u{302}\ta\tb\r\nabcdefghij\x1b[45mklm\x1b[m\n\n\r\n\x1b[42m\n\n\x1b[Kx",
			// the alternate screen over a saved cursor
			"one\r\ntwo\x1b7\x1b[32m\x1b[?1049h\x1b[2;3Halt\x1b7\x1b[1mb\x1b[?1049lback\x1b8at two",
			// a region with its origin, saved outside it
			"a\r\nb\r\nc\x1b7\x1b[2;3r\x1b[?6h\x1b[2;4Hin\n\nx\x1b8y",
			// modes, tab stops, characters and the cursor's shape
			"\x1b[?1;1003;1006;2004;1004h\x1b[?7;25;1007l\x1b[4;20h\x1b=\x1b[3g\x1b[4G\x1bH\r\x1b(0\x1b)0lqk\x0eab\x1b[5 q\rins\tx0123456789",
			// titles and colors
			"\x1b[22;0t\x1b]2;soup\x07\x1b[22;0t\x1b]2;beets\x07\x1b]4;1;#010203\x07\x1b]11;#0a0b0c\x07\x1b]10;?\x07\x1b[23;0t\x1b[23;0t",
			// a full row with its last character to wrap after
			"\x1b[4;1H012345678\x1b[35m9\x1b[mab\x1b[1;9H界\x1b[1;1Hq",
			// a character repeated, after what draws none
			"\x1b[2;8Hx\x1b[31m\x1b[3b甜\r\n\x1b[2b",
			// a device control string, and a question answered once
			"\x1bP1$rq\x1b\\ab\x1b[6nc\x1b[?25$p",
		] {
			// in the middle of characters too
			split(size, program.as_bytes(), 0..=program.len());
		}
	}

	/// A command the engine has stopped holding is not held here either.
	#[beet_core::test]
	fn takes_up_a_command_without_end() {
		let mut emulator = TerminalEmulator::default();
		emulator.replay(b"\x1b]2;");
		for _ in 0..40 {
			emulator.replay(&[b'x'; 64 * 1024]);
		}
		let snapshot = emulator.snapshot();
		(snapshot.output.len() < 2 * 1024 * 1024).xpect_true();
		let mut restored = TerminalEmulator::default();
		restored.restore(snapshot);
		for emulator in [&mut emulator, &mut restored] {
			emulator.replay(b"\x07beets");
			let mut screen = TerminalScreen::default();
			emulator.project(Entity::PLACEHOLDER, &mut screen);
			screen.title.xpect_none();
			screen.cells.render_plain().xpect_starts_with("beets");
		}
	}
}
