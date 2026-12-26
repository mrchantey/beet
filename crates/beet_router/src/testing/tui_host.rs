//! [`TuiHost`]: an entry booted into an in-process terminal and driven with
//! terminal bytes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use bevy::input::keyboard::Key;
use bevy::time::TimePlugin;
use bevy::time::TimeUpdateStrategy;

/// A booted live terminal: an entry built into a router root, a page host
/// and an in-world navigator, driven through a channel terminal exactly as
/// the binary's `--server=tui` boot is, the world in reach for a case that
/// inspects it.
pub struct TuiHost {
	/// The `App` the entry runs in.
	pub app: App,
	/// The terminal's page host, carrying its navigator.
	pub host: Entity,
	/// The store the entry was built from, so a case reads back what an edit
	/// persisted.
	pub store: BlobStore,
	/// The entry within the store.
	entry: FwdPath,
	/// The viewport in cells.
	size: UVec2,
	/// The router the navigator serves pages from.
	pub router: Entity,
}

/// An SGR mouse sequence: button `button` at 0-indexed cell `(col, row)`,
/// pressed (`M`) or released (`m`).
fn sgr(button: u32, col: u32, row: u32, pressed: bool) -> Vec<u8> {
	let suffix = if pressed { 'M' } else { 'm' };
	format!("\x1b[<{button};{};{}{suffix}", col + 1, row + 1).into_bytes()
}

impl TuiHost {
	/// How long the world is told each frame took, ie a transition is over
	/// after as many on any machine.
	const FRAME: Duration = Duration::from_millis(16);
	/// How many frames a wait steps before it fails.
	const MAX_FRAMES: usize = 200;

	/// Boot the entry at `entry` within `store` at a `size`-cell viewport:
	/// load it as the launch does, its package compiled and its entry
	/// activated onto a root carrying the store, settle the async reads, then
	/// pair a channel terminal with a page host and an in-world navigator.
	///
	/// The entry is built to be driven, not to boot: its `<CallOnReady>`
	/// would start the real stdio `TuiServer` inside the test process, giving
	/// a `FixedPage` tree a second surface that scoped input would be routed
	/// to, so the load is held [`Inert`]. Only the load: once its `Ready`
	/// sweep has passed, the root is released, so a click runs a
	/// `bx:event:<event>` script as a person's would.
	pub async fn boot(store: BlobStore, entry: &str, size: UVec2) -> Self {
		let entry = FwdPath::new(entry).unwrap();
		let mut app = App::new();
		app.add_plugins((
			RouterPlugin,
			CharcellTuiPlugin,
			NavigatorPlugin,
			PageHostPlugin,
			TimePlugin,
		))
		.insert_resource(TimeUpdateStrategy::ManualDuration(Self::FRAME))
		.insert_resource(pkg_config!())
		// a suite reads no lexicon over the network, only those it gives
		.insert_resource(CollectionLexicons::offline());
		// the primary registration a binary spawns, here one painting a
		// terminal, so an entry's `<RequireCfg>` checks against it
		app.world_mut().spawn(
			crate_registration!().with_feature("tui").with_skip_prefix(),
		);
		let resolved = ResolvedEntry::source(store.clone(), entry.clone());
		let root = app
			.world_mut()
			.run_async_local_then(async move |world| {
				entry_build::load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					Inert,
				)
				.await
			})
			.await
			.unwrap();
		// the store reads answering the documents are tasks, so the tree
		// exists frames before they do; settling here is the boot
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		app.world_mut().entity_mut(root).remove::<Inert>();
		let router = app
			.world_mut()
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		let (channel, terminal) =
			ChannelTerminal::new(TerminalConfig::default());
		let host = app
			.world_mut()
			.spawn((
				channel,
				terminal,
				PageHost::bundle(size),
				// whoever is at it runs the process, as at a served one
				SurfaceCaller(Caller::Package),
				// the session's own layer, as a served terminal's surface
				// carries it
				SessionTheme::layer(),
				Navigator::in_world(router, "/"),
				// deterministic frames whatever terminal runs the tests
				KittyGraphicsSupport { enabled: false },
			))
			.id();
		app.update();
		Self {
			app,
			host,
			store,
			entry,
			size,
			router,
		}
	}

	/// The path of every page the navigated router serves, sorted, read off
	/// its route tree, so a case sweeps a site's pages whatever names its
	/// posts take.
	pub fn page_paths(&self) -> Vec<String> {
		RouteTree::of(self.app.world(), self.router)
			.unwrap()
			.flatten_nodes()
			.into_iter()
			.filter(|node| node.is_page_route)
			.map(|node| {
				format!("/{}", node.path.to_string().trim_start_matches('/'))
			})
			.collect::<Vec<_>>()
			.xmap(|mut paths| {
				paths.sort();
				paths
			})
	}

	/// Push raw input bytes (keys, SGR mouse) into the channel terminal.
	pub fn send(&mut self, data: &[u8]) {
		self.app
			.world_mut()
			.get_mut::<ChannelTerminal>(self.host)
			.unwrap()
			.send_input(data)
			.unwrap();
	}

	/// Advance `frames` frames, for a settle with no distinctive needle.
	pub fn settle(&mut self, frames: usize) {
		for _ in 0..frames {
			self.app.update();
		}
	}

	/// Run frames and tasks until the async work a gesture started has
	/// landed: a navigation, a write, a reload.
	pub async fn settle_tasks(&mut self) {
		for _ in 0..8 {
			self.app.update();
			AsyncRunner::settle_async_tasks(self.app.world_mut()).await;
		}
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
		for _ in 0..Self::MAX_FRAMES {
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
		for _ in 0..Self::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			let frame = self.folded_frame();
			if done(&frame) {
				return frame;
			}
		}
		panic!("{waiting}, frame:\n{}", self.folded_frame());
	}

	/// The `<a>` whose text reads `text`.
	fn link(&mut self, text: &str) -> Option<Entity> {
		self.app
			.world_mut()
			.run_system_once_with(
				|text: In<String>,
				 values: Query<(Entity, &Value)>,
				 parents: Query<&ChildOf>,
				 elements: Query<&Element>| {
					values
						.iter()
						.filter(|(_, value)| {
							value.as_str().ok() == Some(text.as_str())
						})
						.find_map(|(entity, _)| {
							parents.iter_ancestors(entity).find(|ancestor| {
								elements
									.get(*ancestor)
									.is_ok_and(|element| element.tag() == "a")
							})
						})
				},
				text.to_string(),
			)
			.unwrap()
	}

	/// The navigator's url as the address the page is at.
	fn current_url(&self) -> Url {
		self.app
			.world()
			.get::<Navigator>(self.host)
			.unwrap()
			.current_url()
			.clone()
	}

	/// Run `step` on the terminal's navigator, then settle.
	async fn navigate(
		&mut self,
		step: impl 'static + AsyncFnOnce(AsyncEntity) -> Result,
	) {
		let navigator = self.host;
		self.app
			.world_mut()
			.run_async_local_then(async move |world| {
				step(world.entity(navigator)).await
			})
			.await
			.unwrap();
		self.settle_tasks().await;
	}
}

impl SurfaceHost for TuiHost {
	type Focus = Entity;
	const KIND: SurfaceKind = SurfaceKind::Terminal;

	async fn goto(&mut self, path: &str) {
		let url = Url::from(path);
		self.navigate(async move |navigator| {
			Navigator::navigate_to(navigator, url).await
		})
		.await;
	}

	async fn reload(&mut self) {
		let location = self.current_url();
		*self = Self::boot(self.store.clone(), self.entry.as_str(), self.size)
			.await;
		if location.path_and_query() != "/" {
			self.goto(&location.path_and_query()).await;
		}
	}

	async fn back(&mut self) {
		self.navigate(async move |navigator| Navigator::back(navigator).await)
			.await;
	}

	async fn location(&mut self) -> String {
		// a frame first, so a poll of it sees the world move
		self.app.update();
		self.current_url().path_and_query()
	}

	async fn click_text(&mut self, text: &str) {
		self.click_nth(text, 0);
		self.settle(4);
	}

	async fn activate(&mut self, text: &str) {
		let shown = self
			.app
			.world_mut()
			.query::<(Entity, &Value)>()
			.iter(self.app.world())
			.find(|(_, value)| value.as_str().ok() == Some(text))
			.map(|(entity, _)| entity)
			.unwrap_or_else(|| panic!("nothing shows {text:?}"));
		let pointer = self.host;
		self.app
			.world_mut()
			.entity_mut(shown)
			.trigger(PointerUp::new(pointer));
		self.settle(8);
	}

	async fn click_link(&mut self, text: &str) {
		let mut link = None;
		for _ in 0..Self::MAX_FRAMES {
			link = self.link(text);
			if link.is_some() {
				break;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		let link = link.unwrap_or_else(|| {
			panic!("no link reads {text:?} in frame:\n{}", self.frame())
		});
		let pointer = self.host;
		self.app
			.world_mut()
			.entity_mut(link)
			.trigger(PointerUp::new(pointer));
		self.settle_tasks().await;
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
		for _ in 0..Self::MAX_FRAMES {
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

	async fn chord(&mut self, held: &[Key], key: Key) {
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
		let bytes = match &key {
			Key::ArrowUp => format!("\x1b[1;{modifier}A"),
			Key::ArrowDown => format!("\x1b[1;{modifier}B"),
			Key::ArrowRight => format!("\x1b[1;{modifier}C"),
			Key::ArrowLeft => format!("\x1b[1;{modifier}D"),
			Key::Character(text) if held.contains(&Key::Alt) => {
				match held.contains(&Key::Shift) {
					true => format!("\x1b{}", text.to_uppercase()),
					false => format!("\x1b{text}"),
				}
			}
			other => panic!("no terminal bytes for {held:?} and {other:?}"),
		};
		self.send(bytes.as_bytes());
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
		self.app
			.world_mut()
			.query::<&Element>()
			.iter(self.app.world())
			.filter(|element| element.tag() == tag)
			.count()
	}

	async fn picture(&mut self, alt: &str) -> String {
		self.app.update();
		self.app
			.world_mut()
			.run_system_once_with(
				|In(alt): In<String>, elements: ElementQuery| {
					elements.iter().find_map(|element| {
						let shows = |key: &str| {
							element
								.attribute(key)
								.and_then(|attribute| {
									attribute.value.as_str().ok()
								})
								.map(str::to_string)
						};
						(element.tag() == "img"
							&& shows("alt").as_deref() == Some(alt.as_str()))
						.then(|| shows("src"))
						.flatten()
					})
				},
				alt.to_string(),
			)
			.unwrap()
			.unwrap_or_else(|| panic!("the page holds no image {alt:?}"))
	}

	async fn wait_for_tags(&mut self, tag: &str, count: usize) {
		for _ in 0..Self::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			if self.count_tag(tag).await == count {
				return;
			}
		}
		panic!(
			"the page never held {count} `{tag}`, but {}",
			self.count_tag(tag).await
		);
	}

	async fn focused(&mut self) -> Entity {
		// each persistent page keeps its own focus, so the one on the page
		// this terminal shows
		self.app
			.world_mut()
			.run_system_once_with(
				|surface: In<Entity>,
				 focused: Query<Entity, With<Focus>>,
				 surfaces: SurfaceQuery| {
					focused.iter().find(|entity| {
						surfaces.surface_of(*entity) == Some(*surface)
					})
				},
				self.host,
			)
			.unwrap()
			.expect("nothing focused on the page shown")
	}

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
