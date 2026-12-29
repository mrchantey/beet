use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Grid;
use alacritty_terminal::index::Column;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::Cell as EngineCell;
use alacritty_terminal::term::cell::Flags;
use beet_core::prelude::*;
use core::ops::Range;

/// Where each row of a [`TerminalEmulator`](super::TerminalEmulator) went as
/// a new width rewrapped the lines it holds, for whatever remembers one by its
/// number ([`kept_rows`](super::TerminalEmulator::kept_rows)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalRewrap {
	/// The numbers of the rows it held.
	from: Range<u64>,
	/// The number each of them has now.
	to: Vec<u64>,
	/// The numbers of the rows it holds.
	kept: Range<u64>,
}

impl TerminalRewrap {
	/// The number now of the row holding what `row` began with. One no longer
	/// held is numbered before those that are, and one yet to be printed after
	/// them.
	pub fn row(&self, row: u64) -> u64 {
		if row < self.from.start {
			self.kept.start.saturating_sub(self.from.start - row)
		} else if row >= self.from.end {
			self.kept.end + (row - self.from.end)
		} else {
			self.to[(row - self.from.start) as usize]
		}
	}
}

/// Where each row of a grid begins, told the same way before a new width and
/// after: by its line, counted from one the engine keeps
/// ([`AnchorLine`]), and by the cell of that line, counted from its last that
/// is not blank, since history may have let go of its start.
pub(super) struct WrappedLines {
	kept: Range<u64>,
	rows: Vec<(i64, i64)>,
}

/// The line others are counted from, one still held at the new width and
/// known there.
#[derive(Clone, Copy)]
pub(super) enum AnchorLine {
	/// The last, for a narrower grid: it lets go of rows at its top alone, and
	/// of a cursor whose row went there.
	Last,
	/// The cursor's, for a wider one: it may let go of rows below, and never
	/// of the cursor's.
	Cursor,
}

impl WrappedLines {
	/// Those of `grid`, whose rows are numbered `kept`.
	pub fn new(
		grid: &Grid<EngineCell>,
		kept: Range<u64>,
		anchor: AnchorLine,
	) -> Self {
		let blank = EngineCell::default();
		let top = -(grid.history_size() as i32);
		let bottom = grid.screen_lines() as i32 - 1;
		let columns = grid.columns();
		let mut rows = Vec::with_capacity(grid.total_lines());
		// of the line being read: its number, the first of its rows, how many
		// of its cells came before this row and up to the last not blank
		let (mut line, mut first, mut before, mut filled) = (0, 0, 0, 0);
		for row in top..=bottom {
			let cells = &grid[Line(row)][..];
			rows.push((line, before));
			if let Some(last) = cells.iter().rposition(|cell| *cell != blank) {
				filled = before + last as i64 + 1;
			}
			let flags = grid[Line(row)][Column(columns - 1)].flags;
			if row < bottom && flags.contains(Flags::WRAPLINE) {
				// a wide glyph that did not fit leaves the last cell unused
				let unused = flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
				before += (columns - usize::from(unused)) as i64;
				continue;
			}
			for (_, cell) in &mut rows[first..] {
				*cell -= filled;
			}
			(line, first, before, filled) = (line + 1, rows.len(), 0, 0);
		}
		let anchor = match anchor {
			AnchorLine::Last => bottom,
			AnchorLine::Cursor => grid.cursor.point.line.0,
		};
		let anchor = rows[(anchor - top) as usize].0;
		for (line, _) in &mut rows {
			*line -= anchor;
		}
		Self { kept, rows }
	}

	/// Where each of these rows went, `now` being the same grid's.
	pub fn rewrapped(self, now: Self) -> TerminalRewrap {
		let held = self.rows.len();
		let to = self
			.rows
			.iter()
			.enumerate()
			.map(|(index, place)| {
				// the last row beginning no later than this one did
				match now.rows.partition_point(|row| row <= place) {
					0 => {
						let lost = self.rows[index..held]
							.partition_point(|row| row < &now.rows[0]);
						now.kept.start.saturating_sub(lost as u64)
					}
					found => {
						let past = place.0 - now.rows[found - 1].0;
						now.kept.start + (found - 1) as u64 + past as u64
					}
				}
			})
			.collect();
		TerminalRewrap {
			from: self.kept,
			to,
			kept: now.kept,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::super::*;
	use beet_core::prelude::*;

	/// The first cells of each row an emulator holds, blank ones left out.
	fn beginnings(emulator: &TerminalEmulator) -> Vec<(u64, String)> {
		emulator
			.kept_rows()
			.map(|row| {
				let place = |column| TerminalPlace { row, column };
				(row, emulator.text(place(0), place(7)))
			})
			.filter(|(_, text)| !text.trim().is_empty())
			.collect()
	}

	/// Whatever a row began with is on the row it is said to have gone to,
	/// through every width, wherever the cursor is and beneath the alternate
	/// screen too.
	#[beet_core::test]
	fn finds_every_row_again() {
		for (covered, cursor) in [
			(false, ""),
			(true, ""),
			(false, "\x1b[H"),
			(true, "\x1b[2;5H"),
		] {
			let mut emulator =
				TerminalEmulator::new(PtySize::new(20, 4).unwrap());
			for number in 0..30u32 {
				// each word its own, of one, two or three rows of twenty, some
				// ending in blanks and some holding wide glyphs
				let words = (0..number % 13)
					.map(|word| match number % 4 {
						0 => format!("甜{number}x{word} "),
						_ => format!("{number}:{word} "),
					})
					.collect::<String>();
				emulator.replay(format!("{words}\r\n").as_bytes());
			}
			emulator.replay(b"$ peel beets");
			emulator.replay(cursor.as_bytes());
			if covered {
				emulator.replay(b"\x1b[?1049h\x1b[2;2Hborscht");
			}
			for (columns, rows) in
				[(40, 4), (9, 4), (11, 9), (2, 1), (57, 30), (20, 4)]
			{
				let shown = |emulator: &TerminalEmulator| {
					let mut shown = TerminalEmulator::default();
					let mut snapshot = emulator.snapshot();
					if covered {
						snapshot.output =
							[&snapshot.output[..], b"\x1b[?1049l"]
								.concat()
								.into();
					}
					shown.restore(snapshot);
					shown
				};
				let before = beginnings(&shown(&emulator));
				let rewrap = emulator
					.resize(PtySize::new(columns, rows).unwrap())
					.unwrap();
				let after = shown(&emulator);
				let kept = after.kept_rows();
				for (row, text) in before {
					// on the row it went to, whatever row it goes on to
					let row = rewrap.row(row);
					if row >= kept.end && !cursor.is_empty() {
						// below a cursor above it, as a wider screen let go of
						// it
						continue;
					}
					let place = |row| TerminalPlace { row, column: 0 };
					let held = after.text(place(row), place(row + 9));
					let found = held.find(text.trim()).map(|index| {
						held[..index].chars().count() <= columns as usize
					});
					(columns, row, &held, &text, found).xpect_eq((
						columns,
						row,
						&held,
						&text,
						Some(true),
					));
				}
			}
		}
	}

	/// Rows history lets go of as it holds more of them are numbered before
	/// those it keeps, and one yet to be printed after.
	#[beet_core::test]
	fn numbers_rows_let_go_before_those_kept() {
		let mut emulator =
			TerminalEmulator::new(PtySize::new(8, 2).unwrap()).with_history(4);
		emulator.replay(b"beetroot\r\nturnips.\r\ncarrots.\r\n$");
		emulator.kept_rows().xpect_eq(0..4);
		let rewrap = emulator.resize(PtySize::new(4, 2).unwrap()).unwrap();
		// seven rows, of which six are kept, the first line without its start
		let kept = emulator.kept_rows();
		kept.clone().xpect_eq(1..7);
		(0..5)
			.map(|row| rewrap.row(row))
			.collect::<Vec<_>>()
			.xpect_eq(vec![0, 2, 4, 6, 7]);
		// taller or shorter, a row keeps the number it had
		emulator.resize(PtySize::new(4, 3).unwrap()).xpect_none();
	}
}
