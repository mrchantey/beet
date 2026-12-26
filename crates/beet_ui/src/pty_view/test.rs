//! A session on a terminal and on a panel of pixels at once, its program a
//! script: answered with nothing showing it, typed into through the lease,
//! scrolled back, selected and found again after its history passed by.
use super::*;
use crate::prelude::*;
use crate::render::test_host::TestHost;
use crate::style::material::MaterialStylePlugin;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButtonInput;
use bevy::input::mouse::MouseScrollUnit;
use bevy::input::mouse::MouseWheel;
use bevy::input::touch::TouchPhase;
use bevy::window::CursorMoved;

/// A terminal, a panel of pixels and a session, whoever runs the package at
/// both and the owner of the session.
struct Bench {
	host: TestHost,
	panel: Entity,
	session: Entity,
	script: ScriptedPty,
	/// All the program was typed.
	typed: String,
}

impl Bench {
	/// Thirty columns by five rows of the panel's face.
	const PANEL: UVec2 = UVec2::new(300, 100);

	/// A session of `size` keeping `history` rows.
	fn new(size: PtySize, history: usize) -> Self {
		let mut host = TestHost::sized(UVec2::new(40, 8));
		host.app.install_types::<(
			PixelPlugin,
			MaterialStylePlugin,
			PtySessionPlugin,
			PtyViewPlugin,
		)>();
		let world = host.app.world_mut();
		world.global_mut().get_or_init::<RuleSet>().extend_rules([
			Rule::class("bench")
				.with_value(Height, Length::ViewportHeight(100.))
				.with_value(OverflowYProp, Overflow::Hidden),
			Rule::new()
				.with_selector(Selector::state(View::ANY))
				.with_value(Height, Length::Percent(100.)),
		]);
		world
			.entity_mut(host.host)
			.insert(SurfaceCaller(Caller::Package));
		let panel = world
			.spawn((
				PixelBuffer::new(Self::PANEL, PixelFormat::Rgb888),
				SurfaceRef::self_referential(),
				SurfaceCaller(Caller::Package),
			))
			.id();
		let (process, script) = ScriptedPty::new();
		let (session, _) = PtySession::spawn(
			world,
			Caller::Package,
			"script",
			size,
			PtyLog::DEFAULT_BOUND,
			process,
		);
		world.flush();
		world
			.entity_mut(session)
			.insert(TerminalEmulator::new(size).with_history(history));
		Self {
			host,
			panel,
			session,
			script,
			typed: default(),
		}
	}

	fn world(&mut self) -> &mut World { self.host.app.world_mut() }

	/// Lets the script and the world take up what they were given.
	async fn settle(&mut self) {
		for _ in 0..8 {
			AsyncRunner::step(&mut self.host.app).await;
		}
	}

	async fn print(&mut self, text: &str) {
		self.script.print(text.to_string());
		self.settle().await;
	}

	/// What the program was typed since this was last asked.
	async fn typed(&mut self) -> String {
		self.settle().await;
		let script = &self.script;
		while let Some(Some(bytes)) =
			beet_core::exports::futures_lite::future::poll_once(script.typed())
				.await
		{
			self.typed.push_str(core::str::from_utf8(&bytes).unwrap());
			// a write is taken up only once the one before it is
			AsyncRunner::step(&mut self.host.app).await;
		}
		core::mem::take(&mut self.typed)
	}

	/// The sizes the program was told since this was last asked.
	async fn sizes(&mut self) -> Vec<String> {
		let mut sizes = Vec::new();
		while let Some(Some(size)) =
			beet_core::exports::futures_lite::future::poll_once(
				self.script.resized(),
			)
			.await
		{
			sizes.push(size.to_string());
		}
		sizes
	}

	/// Opens a page of `surface` with a view of the session, the page and the
	/// view.
	async fn open(&mut self, surface: Entity) -> (Entity, Entity) {
		let session = self.session;
		let world = self.world();
		let key = world.get::<Subject>(session).unwrap().key.clone();
		let body = BsxParser::body(
			world,
			&format!(
				r#"<div class="bench"><PtyView aria-label="a shell" {{View{{subject:"{key}"}}}}>gone</PtyView></div>"#
			),
		)
		.unwrap();
		let page = world.spawn(ChildOf(surface)).id();
		world.entity_mut(page).insert_template(body).unwrap();
		self.settle().await;
		let view = self
			.world()
			.with_state::<(Query<Entity, With<PtyView>>, SurfaceQuery), _>(
				|(views, surfaces)| {
					views
						.iter()
						.find(|view| surfaces.matches(*view, surface))
						.unwrap()
				},
			);
		(page, view)
	}

	/// Moves the pointer of `surface` to `position`, in its own units.
	fn move_to(&mut self, surface: Entity, position: (f32, f32)) {
		self.world().write_message(CursorMoved {
			window: surface,
			position: position.into(),
			delta: None,
		});
	}

	fn button(&mut self, surface: Entity, state: ButtonState) {
		self.world().write_message(MouseButtonInput {
			button: MouseButton::Left,
			state,
			window: surface,
		});
	}

	async fn click(&mut self, surface: Entity) {
		self.move_to(surface, (1., 1.));
		self.button(surface, ButtonState::Pressed);
		self.settle().await;
		self.button(surface, ButtonState::Released);
		self.settle().await;
	}

	/// Focuses `view` of `surface` and presses `Enter`, which takes the lease.
	async fn take(&mut self, surface: Entity, view: Entity) {
		self.world().entity_mut(view).insert(Focus);
		self.settle().await;
		self.press(surface, Key::Enter, KeyCode::Enter).await;
	}

	/// Drags from one position of `surface` to another.
	async fn drag(
		&mut self,
		surface: Entity,
		from: (f32, f32),
		to: (f32, f32),
	) {
		self.move_to(surface, from);
		self.button(surface, ButtonState::Pressed);
		self.settle().await;
		self.move_to(surface, to);
		self.settle().await;
		self.button(surface, ButtonState::Released);
		self.settle().await;
	}

	/// Turns the wheel of `surface` by `notches` toward the top, the pointer
	/// at its corner.
	async fn wheel(&mut self, surface: Entity, notches: i32) {
		self.move_to(surface, (1., 1.));
		for _ in 0..notches.abs() {
			self.world().write_message(MouseWheel {
				unit: MouseScrollUnit::Line,
				x: 0.,
				y: notches.signum() as f32,
				phase: TouchPhase::Moved,
				window: surface,
			});
		}
		self.settle().await;
	}

	/// Presses and releases a key of `surface`.
	async fn press(&mut self, surface: Entity, key: Key, code: KeyCode) {
		self.chord(surface, &[], key, code).await;
	}

	async fn chord(
		&mut self,
		surface: Entity,
		held: &[(Key, KeyCode)],
		key: Key,
		code: KeyCode,
	) {
		let keys = held.iter().cloned().chain([(key, code)]);
		let edges = keys
			.clone()
			.map(|key| (key, ButtonState::Pressed))
			.chain(
				keys.collect::<Vec<_>>()
					.into_iter()
					.rev()
					.map(|key| (key, ButtonState::Released)),
			)
			.collect::<Vec<_>>();
		for ((logical_key, key_code), state) in edges {
			let text = match &logical_key {
				Key::Character(text) => Some(text.clone()),
				_ => None,
			};
			self.world().write_message(KeyboardInput {
				key_code,
				logical_key,
				state,
				text,
				repeat: false,
				window: surface,
			});
		}
		self.settle().await;
	}

	async fn letter(&mut self, surface: Entity, letter: &str) {
		self.press(surface, Key::Character(letter.into()), KeyCode::KeyX)
			.await;
	}

	/// The rows `view` shows, whatever its surface.
	fn rows(&mut self, view: Entity) -> Vec<String> {
		let session = self.session;
		let world = self.world();
		let own = world.get::<CellGrid>(view);
		let grid = own.or_else(|| world.get::<CellGrid>(session)).unwrap();
		grid.buffer()
			.render_plain()
			.lines()
			.map(|row| row.trim_end().to_string())
			.collect()
	}

	/// What the session's own terminal shows.
	fn screen(&mut self) -> Vec<String> {
		let session = self.session;
		self.rows(session)
	}

	fn holder(&mut self) -> Option<Entity> {
		let session = self.session;
		self.world()
			.get::<LeaseHolder>(session)
			.map(LeaseHolder::view)
	}

	/// The panel as a picture.
	fn picture(&mut self) -> Raster {
		let panel = self.panel;
		let buffer = self.world().get::<PixelBuffer>(panel).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}
}

fn size(cols: u16, rows: u16) -> PtySize { PtySize::new(cols, rows).unwrap() }

/// `row 0`, `row 1` and on, each a line.
fn numbered(rows: core::ops::Range<u32>) -> String {
	rows.map(|row| format!("row {row}\r\n")).collect()
}

/// A program is answered with no view open, once, and carries on.
#[beet_core::test]
async fn answers_with_nothing_showing_it() {
	let mut bench = Bench::new(size(20, 4), 100);
	bench.print("before\x1b[6n").await;
	bench.typed().await.xpect_eq("\x1b[1;7R");
	let surface = bench.host.host;
	let (page, _) = bench.open(surface).await;
	bench.world().entity_mut(page).despawn();
	bench.settle().await;
	bench.print("\r\nafter\x1b[6n").await;
	bench.typed().await.xpect_eq("\x1b[2;6R");
	bench.print(" all").await;
	bench.screen()[..2]
		.to_vec()
		.xpect_eq(vec!["before".to_string(), "after all".to_string()]);
	// nothing shows it, so nothing was read twice
	bench.typed().await.xpect_eq("");
}

/// The lease passes between two surfaces as the program prints: each question
/// has one answer, and the view watching changes neither what is typed nor
/// the size.
#[beet_core::test]
async fn one_types_and_one_watches() {
	let mut bench = Bench::new(size(20, 4), 100);
	let (terminal, panel) = (bench.host.host, bench.panel);
	let (_, on_terminal) = bench.open(terminal).await;
	let (_, on_panel) = bench.open(panel).await;
	bench.sizes().await.xpect_empty();

	bench.click(terminal).await;
	bench.holder().xpect_eq(Some(on_terminal));
	bench.sizes().await.xpect_eq(vec!["40x8".to_string()]);
	bench.letter(terminal, "a").await;
	bench.print("\x1b[6n").await;
	// what the watching surface does is its own
	bench.print(&numbered(0..20)).await;
	bench.wheel(panel, 1).await;
	bench.drag(panel, (5., 5.), (45., 25.)).await;
	bench.letter(panel, "z").await;
	bench.typed().await.xpect_eq("a\x1b[1;1R");
	bench.sizes().await.xpect_empty();
	bench.holder().xpect_eq(Some(on_terminal));

	// taken while it prints, the lease types and sizes from the other
	bench.script.print("\x1b[6n");
	bench.take(panel, on_panel).await;
	bench.holder().xpect_eq(Some(on_panel));
	bench.letter(panel, "b").await;
	bench.letter(terminal, "z").await;
	bench.print("\x1b[6n").await;
	let typed = bench.typed().await;
	typed.matches('R').count().xpect_eq(2);
	typed
		.replace(|char| "\x1b[;R0123456789".contains(char), "")
		.xpect_eq("b");
	bench.sizes().await.xpect_eq(vec!["30x5".to_string()]);
}

/// A view reopened shows the session as it is now and says which rows went by
/// unseen, and one opened while another watched missed nothing.
#[beet_core::test]
async fn names_the_rows_nobody_saw() {
	let mut bench = Bench::new(size(20, 4), 10);
	let surface = bench.host.host;
	let (page, _) = bench.open(surface).await;
	bench.print("$ ").await;
	bench.world().entity_mut(page).despawn();
	bench.settle().await;
	bench.print(&numbered(0..40)).await;

	let (_, view) = bench.open(surface).await;
	bench.rows(view)[..3]
		.join(", ")
		.xpect_eq("row 37, row 38, row 39");
	let shown = bench.screen();
	bench.rows(view).xpect_eq(shown);
	// row 0 was printed on the prompt's line, which was seen
	bench
		.world()
		.get::<PtyMissed>(view)
		.unwrap()
		.rows()
		.clone()
		.xpect_eq(1..27);
	bench
		.host
		.frame_plain()
		.replace('\n', " ")
		.xpect_contains("Lines 2 to 27 are");
	// and what is kept is there to scroll to
	bench.wheel(surface, 9).await;
	bench.rows(view)[0].clone().xpect_eq("row 27");

	let panel = bench.panel;
	let (_, watching) = bench.open(panel).await;
	bench.world().get::<PtyMissed>(watching).xpect_none();
}

/// Scrolled back, a view stays on its rows while the program prints, until
/// history lets them go, the present is reached or something is typed.
#[beet_core::test]
async fn keeps_its_place_in_history() {
	let mut bench = Bench::new(size(20, 4), 10);
	let (terminal, panel) = (bench.host.host, bench.panel);
	let (_, scrolled) = bench.open(terminal).await;
	let (_, following) = bench.open(panel).await;
	bench.print(&numbered(0..20)).await;
	bench.wheel(terminal, 2).await;
	bench.rows(scrolled)[0].clone().xpect_eq("row 11");
	bench.print(&numbered(20..23)).await;
	bench.rows(scrolled)[0].clone().xpect_eq("row 11");
	bench.rows(following)[0].clone().xpect_eq("row 20");
	bench.typed().await.xpect_eq("");

	// a program covering the screen covers it in every view, for a while
	bench.print("\x1b[?1049h\x1b[Hbeets").await;
	bench.rows(scrolled)[0].clone().xpect_eq("beets");
	bench.print("\x1b[?1049l").await;
	bench.rows(scrolled)[0].clone().xpect_eq("row 11");

	// passed by history it is told, and follows the present
	bench.print(&numbered(23..30)).await;
	bench
		.world()
		.get::<PtyMissed>(scrolled)
		.unwrap()
		.rows()
		.clone()
		.xpect_eq(11..17);
	bench.rows(scrolled)[0].clone().xpect_eq("row 27");
	bench.world().get::<PtyMissed>(following).xpect_none();

	// a page at a time by the keys, and back by typing
	bench.click(terminal).await;
	let shift = [(Key::Shift, KeyCode::ShiftLeft)];
	let present = bench.rows(following);
	bench
		.chord(terminal, &shift, Key::PageUp, KeyCode::PageUp)
		.await;
	(bench.rows(scrolled) == present).xpect_false();
	bench.typed().await.xpect_eq("");
	bench.letter(terminal, "a").await;
	bench.typed().await.xpect_eq("a");
	bench.rows(scrolled).xpect_eq(present);
}

/// A drag selects in the view it is on alone, of the present or of history,
/// and copies it where whoever is there has a clipboard.
#[beet_core::test]
async fn selects_in_one_view() {
	let mut bench = Bench::new(size(20, 4), 10);
	let (terminal, panel) = (bench.host.host, bench.panel);
	let (_, on_terminal) = bench.open(terminal).await;
	let (_, on_panel) = bench.open(panel).await;
	bench.print("sweet beets\r\nand turnips").await;
	bench.host.frame_ansi();
	let selection = |bench: &mut Bench, view| {
		bench
			.world()
			.get::<PtyViewState>(view)
			.unwrap()
			.selection()
			.is_some()
	};

	// one watching selects, and letting go takes no lease
	bench.drag(terminal, (6., 0.), (2., 1.)).await;
	bench.holder().xpect_none();
	selection(&mut bench, on_terminal).xpect_true();
	selection(&mut bench, on_panel).xpect_false();
	String::from_utf8_lossy(&bench.host.frame_ansi())
		.into_owned()
		// `beets`, a line and `and`
		.xpect_contains("\x1b]52;c;YmVldHMKYW5k\x1b\\");
	bench.drag(panel, (65., 5.), (105., 5.)).await;
	selection(&mut bench, on_panel).xpect_true();
	bench.picture().xpect_file_snapshot_as("selected");

	// where the program reads the pointer a drag is its own, but with shift
	bench.click(terminal).await;
	selection(&mut bench, on_terminal).xpect_false();
	bench.print("\x1b[?1002h\x1b[?1006h").await;
	bench.typed().await.xpect_eq("");
	bench.drag(terminal, (1., 0.), (3., 0.)).await;
	bench
		.typed()
		.await
		.xpect_eq("\x1b[<0;2;1M\x1b[<32;4;1M\x1b[<0;4;1m");
	selection(&mut bench, on_terminal).xpect_false();
	bench.wheel(terminal, 1).await;
	bench.typed().await.xpect_eq("\x1b[<64;2;2M");
	bench.world().write_message(KeyboardInput {
		key_code: KeyCode::ShiftLeft,
		logical_key: Key::Shift,
		state: ButtonState::Pressed,
		text: None,
		repeat: false,
		window: terminal,
	});
	bench.drag(terminal, (1., 0.), (3., 0.)).await;
	bench.typed().await.xpect_eq("");
	selection(&mut bench, on_terminal).xpect_true();
}

/// Only its owner sees a session, whatever page names it, and one whose owner
/// leaves the surface is hidden there.
#[beet_core::test]
async fn shows_its_owner_alone() {
	let mut bench = Bench::new(size(20, 4), 10);
	let surface = bench.host.host;
	bench.print("a secret").await;
	bench
		.world()
		.entity_mut(surface)
		.insert(SurfaceCaller(Caller::Anonymous));
	let (_, view) = bench.open(surface).await;
	bench.world().get::<SubjectRef>(view).xpect_none();
	bench
		.host
		.frame_plain()
		.xpect_contains("gone")
		.xnot()
		.xpect_contains("secret");
	for (caller, is_shown) in
		[(Caller::Package, true), (Caller::Anonymous, false)]
	{
		bench
			.world()
			.entity_mut(surface)
			.insert(SurfaceCaller(caller));
		bench.settle().await;
		bench
			.host
			.frame_plain()
			.contains("secret")
			.xpect_eq(is_shown);
	}
}

/// A program tells of its focus only what it asked to know.
#[beet_core::test]
async fn tells_a_program_its_user_is_there() {
	let mut bench = Bench::new(size(20, 4), 10);
	let surface = bench.host.host;
	bench.open(surface).await;
	bench.click(surface).await;
	bench.typed().await.xpect_eq("");
	bench.print("\x1b[?1004h").await;
	let ctrl = [(Key::Control, KeyCode::ControlLeft)];
	bench
		.chord(
			surface,
			&ctrl,
			Key::Character("]".into()),
			KeyCode::BracketRight,
		)
		.await;
	bench.typed().await.xpect_eq("\x1b[O");
	bench.click(surface).await;
	bench.typed().await.xpect_eq("\x1b[I");
}

/// The last screen of a program that ended stays, saying how, until its owner
/// closes it.
#[beet_core::test]
async fn shows_how_it_ended() {
	let mut bench = Bench::new(size(40, 8), 10);
	let (session, surface) = (bench.session, bench.host.host);
	let (_, view) = bench.open(surface).await;
	bench.click(surface).await;
	bench.print("\x1b[?1049hhalf drawn").await;
	bench.script.exit(3);
	bench.settle().await;
	bench
		.rows(view)
		.join("\n")
		.xpect_contains("[ended with 3, Enter closes this]")
		.xnot()
		.xpect_contains("half drawn");
	bench.letter(surface, "a").await;
	bench.world().get_entity(session).unwrap();
	bench.press(surface, Key::Enter, KeyCode::Enter).await;
	bench.world().get_entity(session).is_err().xpect_true();
	bench.host.frame_plain().xpect_contains("gone");
}

/// Real programs' screens drawn on a panel of pixels, each glyph at its cell.
#[beet_core::test]
async fn draws_a_terminals_glyphs_in_pixels() {
	for (recording, screen, name) in [
		(Recording::shell(), "progress", "shell"),
		(Recording::nano(), "narrow", "nano"),
		(Recording::less(), "found", "less"),
	] {
		let mut bench = Bench::new(recording.size, 100);
		let (session, panel) = (bench.session, bench.panel);
		bench.world().entity_mut(panel).insert(PixelBuffer::new(
			UVec2::new(800, 480),
			PixelFormat::Rgb888,
		));
		bench.open(panel).await;
		bench
			.world()
			.get_mut::<TerminalFeed>(session)
			.unwrap()
			.extend(recording.until(screen));
		bench.settle().await;
		bench.picture().xpect_file_snapshot_as(name);
	}
}
