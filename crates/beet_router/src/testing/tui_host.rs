//! [`TuiHost`]: an entry booted into an in-process terminal and driven with
//! terminal bytes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use bevy::input::keyboard::Key;

/// A booted live terminal: an entry built into a router root ([`EntryHost`]),
/// a page host and an in-world navigator, driven through a channel terminal
/// exactly as the binary's `--server=tui` boot is.
#[derive(Deref, DerefMut)]
pub struct TuiHost {
	#[deref]
	entry: EntryHost,
	/// The viewport in cells.
	size: UVec2,
}

/// An SGR mouse sequence: button `button` at 0-indexed cell `(col, row)`,
/// pressed (`M`) or released (`m`).
fn sgr(button: u32, col: u32, row: u32, pressed: bool) -> Vec<u8> {
	let suffix = if pressed { 'M' } else { 'm' };
	format!("\x1b[<{button};{};{}{suffix}", col + 1, row + 1).into_bytes()
}

impl TuiHost {
	/// Boot the entry at `entry` within `store` at a `size`-cell viewport,
	/// then pair a channel terminal with a page host.
	pub async fn boot(store: BlobStore, entry: &str, size: UVec2) -> Self {
		let mut entry =
			EntryHost::load(store, entry, "tui", CharcellTuiPlugin).await;
		let (channel, terminal) =
			ChannelTerminal::new(TerminalConfig::default());
		entry.open((
			channel,
			terminal,
			PageHost::bundle(DoubleBuffer::new(size)),
			// deterministic frames whatever terminal runs the tests
			KittyGraphicsSupport { enabled: false },
		));
		Self { entry, size }
	}

	/// Push raw input bytes (keys, SGR mouse) into the channel terminal.
	pub fn send(&mut self, data: &[u8]) {
		let host = self.host;
		self.app
			.world_mut()
			.get_mut::<ChannelTerminal>(host)
			.unwrap()
			.send_input(data)
			.unwrap();
	}

	/// The painted frame as plain text.
	pub fn frame(&self) -> String {
		self.app
			.world()
			.get::<DoubleBuffer>(self.host)
			.unwrap()
			.front_buffer()
			.render_plain()
	}

	/// The painted frame as a person reads it: scaled text folded back to
	/// what was authored, and no-break spaces as spaces.
	pub fn folded_frame(&self) -> String {
		FontScale::from_fullwidth(&self.frame()).replace('\u{a0}', " ")
	}

	/// The painted frame as rows of cells, the grid a mouse coordinate
	/// indexes.
	///
	/// A cell, not a byte: every box a generated control paints is drawn in
	/// box-drawing characters, so a byte offset into a row holding one is
	/// three times the column the terminal reports for it. A no-break space
	/// reads as a space, as [`folded_frame`](Self::folded_frame) does.
	pub fn cells(&self) -> Vec<Vec<char>> {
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

	/// The 0-indexed start cell of every occurrence of `text`, scanning the
	/// frame top to bottom.
	pub fn cells_of(&self, text: &str) -> Vec<(u32, u32)> {
		let needle: Vec<char> = text.chars().collect();
		let mut found = Vec::new();
		for (row, line) in self.cells().into_iter().enumerate() {
			for col in 0..line.len().saturating_sub(needle.len() - 1) {
				if line[col..col + needle.len()] == needle[..] {
					found.push((col as u32, row as u32));
				}
			}
		}
		found
	}

	/// The 0-indexed start cell of the `nth` (0-based) occurrence of `text`,
	/// stepping frames until it paints, since what a gesture aims at may bind
	/// a frame after the layout it sits in. Several generated controls share
	/// a label (every collection has an `add`), so a click names which one.
	pub fn cell_of_nth(&mut self, text: &str, nth: usize) -> (u32, u32) {
		for _ in 0..EntryHost::MAX_FRAMES {
			if let Some(cell) = self.cells_of(text).get(nth) {
				return *cell;
			}
			self.app.update();
		}
		panic!(
			"text {text:?} occurs fewer than {} times in frame:\n{}",
			nth + 1,
			self.frame()
		);
	}

	/// Click (press and release) the cell at `(col, row)`.
	pub fn click(&mut self, col: u32, row: u32) {
		self.send(&sgr(0, col, row, true));
		self.app.update();
		self.send(&sgr(0, col, row, false));
		self.app.update();
	}

	/// Click the `nth` occurrence of `text`.
	pub fn click_nth(&mut self, text: &str, nth: usize) {
		let (col, row) = self.cell_of_nth(text, nth);
		self.click(col, row);
	}

	/// Click the last occurrence of `text`.
	pub fn click_last(&mut self, text: &str) {
		// none falls through to `cell_of_nth`, whose panic names the missing
		// text and prints the frame
		let count = self.cells_of(text).len();
		self.click_nth(text, count.saturating_sub(1));
	}

	/// Advance frames until one passes `done`, returning it, else fail naming
	/// `waiting` and the frame. Tasks progress between frames, since on wasm
	/// they share the thread and a page still loading would never paint.
	async fn step_until_frame(
		&mut self,
		waiting: &str,
		mut done: impl FnMut(&str) -> bool,
	) -> String {
		for _ in 0..EntryHost::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			let frame = self.folded_frame();
			if done(&frame) {
				return frame;
			}
		}
		panic!("{waiting}, frame:\n{}", self.folded_frame());
	}
}

impl SurfaceHost for TuiHost {
	type Focus = Entity;
	const KIND: SurfaceKind = SurfaceKind::Terminal;

	async fn goto(&mut self, path: &str) { self.entry.goto(path).await }

	async fn reload(&mut self) {
		let location = self.current_url();
		*self = Self::boot(
			self.store.clone(),
			self.entry.entry().as_str(),
			self.size,
		)
		.await;
		if location.path_and_query() != "/" {
			self.goto(&location.path_and_query()).await;
		}
	}

	async fn back(&mut self) { self.entry.back().await }

	async fn location(&mut self) -> String { self.entry.location() }

	async fn click_text(&mut self, text: &str) {
		self.click_nth(text, 0);
		self.settle(4);
	}

	async fn activate(&mut self, text: &str) { self.entry.activate(text) }

	async fn click_link(&mut self, text: &str) {
		if !self.entry.click_link(text).await {
			panic!("no link reads {text:?} in frame:\n{}", self.frame());
		}
	}

	async fn set_color(&mut self, current: &str, next: &str) {
		// the hex text field beside the swatch, its caret at the end
		self.click_control(current).await;
		for _ in current.chars() {
			self.press(Key::Backspace).await;
		}
		self.type_text(next).await;
		// the field writes as its focus leaves
		self.press(Key::Tab).await;
	}

	async fn click_control(&mut self, value: &str) {
		// a control boxes its value, so the occurrence a border precedes,
		// whatever padding sits between, is the control's and not a view's
		let boxed = |cells: &[Vec<char>], (col, row): (u32, u32)| {
			cells[row as usize][..col as usize]
				.iter()
				.rev()
				.find(|glyph| **glyph != ' ')
				== Some(&'\u{2502}')
		};
		for _ in 0..EntryHost::MAX_FRAMES {
			let cells = self.cells();
			if let Some((col, row)) = self
				.cells_of(value)
				.into_iter()
				.find(|cell| boxed(&cells, *cell))
			{
				self.click(col + 1, row);
				self.settle(4);
				return;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		panic!("no control holds {value:?} in frame:\n{}", self.frame());
	}

	async fn click_control_of(&mut self, label: &str, nth: usize) {
		// a generated form paints its key above the control it names, and an
		// empty control has no text to aim at, so the control is found from
		// its box: the first box top below the key, at or right of its
		// column (a range's number box sits beside its track), then that
		// box's bottom, and a click in the middle of the interior
		let (col, row) = self.cell_of_nth(label, nth);
		let (col, row) = (col as usize, row as usize);
		let cells = self.cells();
		let glyph = |row: usize, col: usize| {
			cells.get(row).and_then(|line| line.get(col)).copied()
		};
		let missing = |corner: char| -> ! {
			panic!(
				"no {corner:?} below occurrence {nth} of {label:?} at \
				 column {col} in frame:\n{}",
				self.frame()
			)
		};
		let (top, left) = (row + 1..cells.len())
			.find_map(|row| {
				(col..cells[row].len())
					.find(|&col| glyph(row, col) == Some('\u{250c}'))
					.map(|col| (row, col))
			})
			.unwrap_or_else(|| missing('\u{250c}'));
		let bottom = (top + 1..cells.len())
			.find(|&row| glyph(row, left) == Some('\u{2514}'))
			.unwrap_or_else(|| missing('\u{2514}'));
		let right = (left + 1..cells[top].len())
			.find(|&col| glyph(top, col) == Some('\u{2510}'))
			.unwrap();
		self.click(((left + right) / 2) as u32, ((top + bottom) / 2) as u32);
		self.settle(4);
	}

	async fn choose(&mut self, current: &str, option: &str) {
		self.click_last(&format!("{current} \u{25be}"));
		self.settle(8);
		self.click_last(option);
		self.settle(8);
	}

	async fn choose_of(&mut self, label: &str, option: &str) {
		self.click_control_of(label, 0).await;
		self.type_text(option).await;
		self.press(Key::Enter).await;
	}

	async fn type_text(&mut self, text: &str) {
		self.send(text.as_bytes());
		self.settle(8);
	}

	async fn press(&mut self, key: Key) {
		let bytes: &[u8] = match &key {
			Key::Enter => b"\r",
			Key::Tab => b"\t",
			Key::Escape => b"\x1b",
			Key::Backspace => b"\x7f",
			Key::End => b"\x1b[F",
			Key::Home => b"\x1b[H",
			Key::ArrowUp => b"\x1b[A",
			Key::ArrowDown => b"\x1b[B",
			Key::Character(text) => {
				let text = text.to_string();
				return self.type_text(&text).await;
			}
			other => panic!("no terminal bytes for {other:?}"),
		};
		self.send(bytes);
		self.settle(8);
	}

	async fn wait_for_count(&mut self, text: &str, count: usize) {
		self.step_until_frame(
			&format!("the frame never showed {text:?} {count} times"),
			|frame| frame.matches(text).count() >= count,
		)
		.await;
	}

	async fn wait_for_in_order(&mut self, texts: &[&str]) {
		self.step_until_frame(
			&format!("the frame never showed {texts:?} in order"),
			|frame| shows_in_order(frame, texts),
		)
		.await;
	}

	async fn wait_for_absence(&mut self, text: &str) {
		self.step_until_frame(
			&format!("the frame kept showing {text:?}"),
			|frame| !frame.contains(text),
		)
		.await;
	}

	async fn count_text(&mut self, text: &str) -> usize {
		self.folded_frame().matches(text).count()
	}

	async fn color_of(&mut self, text: &str) -> Option<Color> {
		let (col, row) = self.cell_of_nth(text, 0);
		self.app
			.world()
			.get::<DoubleBuffer>(self.host)
			.unwrap()
			.front_buffer()
			.get(UVec2::new(col, row))
			.and_then(|cell| cell.style.foreground)
	}

	async fn count_tag(&mut self, tag: &str) -> usize {
		self.entry.count_tag(tag)
	}

	async fn picture(&mut self, alt: &str) -> String { self.entry.picture(alt) }

	async fn wait_for_tags(&mut self, tag: &str, count: usize) {
		self.entry.wait_for_tags(tag, count).await
	}

	async fn focused(&mut self) -> Entity { self.entry.focused() }

	async fn stored(&self, path: &str) -> SeedDocument {
		ExampleStore::document(&self.store, path).await
	}

	async fn close(self) {}
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use super::*;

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
