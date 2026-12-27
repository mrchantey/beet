//! [`TuiHost`]: an entry booted into an in-process terminal and driven with
//! terminal bytes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;
use bevy::input::keyboard::Key;
use bevy::math::IVec2;

/// A booted live terminal: an entry on a channel terminal ([`EntryHost`]),
/// exactly as the binary's `--server=tui` boot is.
pub type TuiHost = EntryHost<TerminalSurface>;

/// The surface of a [`TuiHost`], read as the cells painted and driven with the
/// bytes a terminal sends.
pub struct TerminalSurface;

/// An SGR mouse sequence: the left button at 0-indexed `cell`, pressed (`M`) or
/// released (`m`).
fn sgr(cell: IVec2, pressed: bool) -> Vec<u8> {
	let suffix = if pressed { 'M' } else { 'm' };
	format!("\x1b[<0;{};{}{suffix}", cell.x + 1, cell.y + 1).into_bytes()
}

impl TuiHost {
	/// Push raw input bytes (keys, SGR mouse) into the channel terminal.
	fn send(&mut self, data: &[u8]) {
		let host = self.host;
		self.app
			.world_mut()
			.get_mut::<ChannelTerminal>(host)
			.unwrap()
			.send_input(data)
			.unwrap();
	}

	/// The last frame painted.
	fn buffer(&self) -> &Buffer {
		self.app
			.world()
			.get::<DoubleBuffer>(self.host)
			.unwrap()
			.front_buffer()
	}

	/// The painted frame as rows of cells, the grid a mouse coordinate
	/// indexes.
	///
	/// A cell, not a byte: every box a generated control paints is drawn in
	/// box-drawing characters, so a byte offset into a row holding one is
	/// three times the column the terminal reports for it. A no-break space
	/// reads as a space, as in [`PaintedSurface::text`].
	fn cells(&self) -> Vec<Vec<char>> {
		self.frame()
			.lines()
			.map(|line| {
				// a scaled heading's full width glyph covers two cells, so a
				// blank stands for its second, keeping every later glyph at
				// the column the terminal paints it in
				line.chars()
					.map(|glyph| match glyph {
						'\u{a0}' => ' ',
						glyph => glyph,
					})
					.flat_map(|glyph| {
						let wide =
							FontScale::from_fullwidth(&glyph.to_string())
								!= glyph.to_string();
						core::iter::once(glyph).chain(wide.then_some('\0'))
					})
					.collect()
			})
			.collect()
	}
}

impl PaintedSurface for TerminalSurface {
	const KIND: SurfaceKind = SurfaceKind::Terminal;
	const FEATURE: &'static str = "tui";

	fn plugin() -> impl Plugin { CharcellTuiPlugin }

	fn bundle(size: UVec2) -> impl Bundle {
		(
			ChannelTerminal::new(TerminalConfig::default()),
			PageHost::bundle(DoubleBuffer::new(size)),
			// deterministic frames whatever terminal runs the tests
			KittyGraphicsSupport { enabled: false },
		)
	}

	fn frame(host: &TuiHost) -> String { host.buffer().render_plain() }

	/// The frame as a person reads it: scaled text folded back to what was
	/// authored, and no-break spaces as spaces.
	fn text(host: &TuiHost) -> String {
		FontScale::from_fullwidth(&host.frame()).replace('\u{a0}', " ")
	}

	/// The cell each starts at, scanning the frame top to bottom.
	fn points_of(host: &TuiHost, text: &str) -> Vec<IVec2> {
		let needle: Vec<char> = text.chars().collect();
		let mut found = Vec::new();
		for (row, line) in host.cells().into_iter().enumerate() {
			for col in 0..line.len().saturating_sub(needle.len() - 1) {
				if line[col..col + needle.len()] == needle[..] {
					found.push(IVec2::new(col as i32, row as i32));
				}
			}
		}
		found
	}

	fn control_holding(host: &mut TuiHost, value: &str) -> Option<IVec2> {
		// a control boxes its value, so the occurrence a border precedes,
		// whatever padding sits between, is the control's and not a view's
		let cells = host.cells();
		Self::points_of(host, value)
			.into_iter()
			.find(|cell| {
				cells[cell.y as usize][..cell.x as usize]
					.iter()
					.rev()
					.find(|glyph| **glyph != ' ')
					== Some(&'\u{2502}')
			})
			.map(|cell| cell + IVec2::X)
	}

	fn control_below(host: &mut TuiHost, label: IVec2) -> Option<IVec2> {
		// a generated form paints its key above the control it names, and an
		// empty control has no text to aim at, so the control is found from
		// its box: the first box top below the key, at or right of its
		// column (a range's number box sits beside its track), then that
		// box's bottom, and the middle of the interior
		let (col, row) = (label.x as usize, label.y as usize);
		let cells = host.cells();
		let glyph = |row: usize, col: usize| {
			cells.get(row).and_then(|line| line.get(col)).copied()
		};
		let (top, left) = (row + 1..cells.len()).find_map(|row| {
			(col..cells[row].len())
				.find(|&col| glyph(row, col) == Some('\u{250c}'))
				.map(|col| (row, col))
		})?;
		let bottom = (top + 1..cells.len())
			.find(|&row| glyph(row, left) == Some('\u{2514}'))?;
		let right = (left + 1..cells[top].len())
			.find(|&col| glyph(top, col) == Some('\u{2510}'))?;
		IVec2::new(((left + right) / 2) as i32, ((top + bottom) / 2) as i32)
			.xsome()
	}

	fn color_at(host: &TuiHost, point: IVec2) -> Option<Color> {
		host.buffer()
			.get(point.as_uvec2())
			.and_then(|cell| cell.style.foreground)
	}

	fn click(host: &mut TuiHost, point: IVec2) {
		for pressed in [true, false] {
			host.send(&sgr(point, pressed));
			host.app.update();
		}
	}

	fn type_text(host: &mut TuiHost, text: &str) { host.send(text.as_bytes()) }

	fn press(host: &mut TuiHost, key: &Key) {
		host.send(match key {
			Key::Enter => b"\r",
			Key::Tab => b"\t",
			Key::Escape => b"\x1b",
			Key::Backspace => b"\x7f",
			Key::End => b"\x1b[F",
			Key::Home => b"\x1b[H",
			Key::ArrowUp => b"\x1b[A",
			Key::ArrowDown => b"\x1b[B",
			other => panic!("no terminal bytes for {other:?}"),
		});
	}

	fn chord(host: &mut TuiHost, held: &[Key], key: &Key) {
		// what xterm adds to a key's own parameter for each modifier
		let modifier = held.iter().fold(1, |modifier, held| {
			modifier
				+ match held {
					Key::Shift => 1,
					Key::Alt => 2,
					Key::Control => 4,
					other => panic!("{other:?} is no modifier"),
				}
		});
		let bytes = match key {
			Key::ArrowUp => format!("\x1b[1;{modifier}A"),
			Key::ArrowDown => format!("\x1b[1;{modifier}B"),
			Key::ArrowRight => format!("\x1b[1;{modifier}C"),
			Key::ArrowLeft => format!("\x1b[1;{modifier}D"),
			Key::PageUp => format!("\x1b[5;{modifier}~"),
			Key::PageDown => format!("\x1b[6;{modifier}~"),
			Key::Character(text) if held.contains(&Key::Alt) => {
				match held.contains(&Key::Shift) {
					true => format!("\x1b{}", text.to_uppercase()),
					false => format!("\x1b{text}"),
				}
			}
			other => panic!("no terminal bytes for {held:?} and {other:?}"),
		};
		host.send(bytes.as_bytes());
	}
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use super::*;
	use beet_net::prelude::*;

	/// The load is held inert and the world it leaves is not: the entry's
	/// own call stays dormant, and a click runs the script under it.
	#[beet_core::test]
	async fn a_click_runs_its_script() {
		let store = BlobStore::new(InMemoryBlobStore::new());
		for (path, text) in [
			(
				"main.bsx",
				r#"<CallOnReady><Router><RoutesFolder src="routes"/></Router></CallOnReady>"#,
			),
			(
				"routes/index.bsx",
				r#"<article bx:scope="counter"><p>You have clicked {$record:count=0} times.</p><button bx:event:click="target.with_field('count', count => count + 1)">More</button></article>"#,
			),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let mut host =
			TuiHost::boot(store, "main.bsx", UVec2::new(60, 12)).await;
		host.wait_for("You have clicked 0 times.").await;
		host.click_text("More").await;
		host.wait_for("You have clicked 1 times.").await;
	}
}
