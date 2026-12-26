//! The acceptance suite for the workspace package, over `tests/workspace`: a
//! package depending on it that mounts two kinds of subject and a page, each
//! opened from its route, arranged with the keyboard alone and found again
//! where it was on the next launch, whose subjects are gone. Every case runs
//! in a terminal and in a tab, and one draws the same desk on a panel of pixels.
//!
//! ```sh
//! just test-workspace           # the terminal half
//! just test-workspace-browser   # the browser half too, building the fixture's runtime first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::keyboard::NativeKey;

/// The fixture's entry.
const ENTRY: &str = "tests/workspace/main.bsx";
/// What a store must hold: the fixture and the package it depends on, each
/// where the repository keeps it.
const SEEDED: &[&str] = &[
	ENTRY,
	"tests/workspace/Echo.bsx",
	"tests/workspace/EchoOf.bsx",
	"tests/workspace/Pattern.bsx",
	"tests/workspace/PatternOf.bsx",
	"tests/workspace/routes/notes.bsx",
	"packages/workspace/main.bsx",
	"packages/workspace/Workspace.bsx",
	"packages/workspace/routes/keys.bsx",
	"packages/workspace/templates/Shell.bsx",
];
/// The runtime a browser's page boots, as `just build-wasm-workspace` builds
/// it into the fixture.
const RUNTIME: &[&str] = &[
	"tests/workspace/runtime/beet-desk/browser/main.wasm",
	"tests/workspace/runtime/beet-desk/browser/main.js",
];
/// A terminal's viewport in cells.
const TERMINAL: UVec2 = UVec2::new(90, 20);

/// The fixture booted into a [`TERMINAL`].
async fn terminal() -> TuiHost {
	let store = ExampleStore::seeded("", SEEDED).await;
	TuiHost::boot(BlobStore::new(store), ENTRY, TERMINAL).await
}

/// The fixture served and its page opened, the runtime booting at once.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = ExampleStore::seeded("", &paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.load("/").await;
	host.painted("/").await;
	host
}

/// Activates the `nth` control of the page's menu, by the keyboard alone.
async fn open(host: &mut impl SurfaceHost, nth: usize) {
	host.wait_for("Notes").await;
	host.chord(&[Key::Alt], character("o")).await;
	for _ in 0..nth {
		host.press(Key::Tab).await;
	}
	host.press(Key::Enter).await;
}

/// The key writing `text`.
fn character(text: &str) -> Key { Key::Character(text.into()) }

/// Both subjects and a page are opened beside each other, stacked, resized and
/// closed by keys alone, and the next launch finds them where they were.
async fn arranges_by_keys_and_is_found_again(
	mut host: impl SurfaceHost + ArrangedPanes,
) {
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Echo Pattern Notes*").await;
	host.wait_for("beets need thinning").await;
	// each is focused as it opens, so what is typed is the page's
	host.press(Key::Tab).await;
	host.chord(&[Key::Control, Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo Pattern/Notes*").await;
	let width = host.share_of("Echo").await;
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo* Pattern/Notes").await;
	host.chord(&[Key::Shift, Key::Alt], Key::ArrowRight).await;
	host.wait_for_share("Echo", |share| share > width).await;
	let width = host.share_of("Echo").await;
	host.reload().await;
	host.wait_for_arrangement("Echo Pattern/Notes").await;
	host.share_of("Echo").await.xpect_eq(width);
	host.wait_for("beets need thinning").await;
	// a page of its own is gone as it is closed
	host.chord(&[Key::Alt], Key::ArrowRight).await;
	host.chord(&[Key::Alt], Key::ArrowDown).await;
	host.wait_for_arrangement("Echo Pattern/Notes*").await;
	host.chord(&[Key::Alt], character("w")).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.reload().await;
	host.wait_for_arrangement("Echo Pattern").await;
	host.close().await;
}

/// Ending a subject changes its own view alone, and its pane opens another in
/// its place or is dismissed.
async fn ends_one_and_only_its_view_changes(
	mut host: impl SurfaceHost + ArrangedPanes,
) {
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.shows("This has ended.").await.xpect_false();
	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	host.wait_for("This has ended.").await;
	host.count_text("This has ended.").await.xpect_eq(1);
	host.wait_for_arrangement("Echo Pattern*").await;
	host.click_text("Open again").await;
	host.wait_for_absence("This has ended.").await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	host.wait_for("This has ended.").await;
	host.click_text("Dismiss").await;
	host.wait_for_arrangement("Echo*").await;
	host.close().await;
}

/// Closing a view leaves its subject running and offers it again, and the next
/// launch, which runs neither, says both are gone.
async fn shows_a_closed_view_again(mut host: impl SurfaceHost + ArrangedPanes) {
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.chord(&[Key::Alt], character("w")).await;
	host.wait_for_arrangement("Echo*").await;
	// what is closed is listed past what may be opened
	open(&mut host, 3).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.shows("This has ended.").await.xpect_false();
	host.reload().await;
	host.wait_for_count("This has ended.", 2).await;
	host.close().await;
}

on_every_surface!(
	arranges_by_keys_and_is_found_again,
	ends_one_and_only_its_view_changes,
	shows_a_closed_view_again,
);

/// The desk on a panel of pixels, arranged by the panel's own keys: tabs beside a
/// stack beside a pane made wide, each line between them and the name of every
/// tab drawn.
#[beet::test(timeout_ms = 120_000)]
async fn is_drawn_on_a_panel_of_pixels() {
	let mut panel = Panel::open(UVec2::new(720, 360)).await;
	for (nth, arrangement) in ["Echo*", "Echo Pattern*", "Echo Pattern Notes*"]
		.iter()
		.enumerate()
	{
		panel.chord(&[Key::Alt], KeyCode::KeyO);
		for _ in 0..nth {
			panel.chord(&[], KeyCode::Tab);
		}
		panel.chord(&[], KeyCode::Enter);
		panel.wait_for_arrangement(arrangement).await;
	}
	panel.chord(&[Key::Control, Key::Alt], KeyCode::ArrowLeft);
	panel.wait_for_arrangement("Echo Pattern/Notes*").await;
	panel.chord(&[Key::Alt], KeyCode::ArrowLeft);
	panel.chord(&[Key::Shift, Key::Alt], KeyCode::ArrowLeft);
	panel.wait_for_share("Echo", |share| share < 50).await;
	panel.picture().await.xpect_file_snapshot_as("stacked_desk");
	panel.chord(&[Key::Alt], KeyCode::ArrowRight);
	panel.chord(&[Key::Alt], KeyCode::KeyT);
	panel.wait_for_arrangement("Echo Notes*").await;
	panel.picture().await.xpect_file_snapshot_as("tabbed_desk");
}

/// A panel of pixels beside a terminal of the same runtime, each showing the
/// desk.
struct Panel {
	host: TuiHost,
	surface: Entity,
}

impl Panel {
	/// The fixture's home page opened on a panel of `size` pixels.
	async fn open(size: UVec2) -> Self {
		let mut host = terminal().await;
		host.app.install_types::<PixelPlugin>();
		let router = host.router;
		let surface = host
			.app
			.world_mut()
			.spawn((
				PixelBuffer::new(size, PixelFormat::Rgb888),
				PageHost::viewport(),
				SurfaceCaller(Caller::Package),
				SessionTheme::layer(),
				Navigator::in_world(router, "/"),
			))
			.id();
		host.settle_tasks().await;
		Self { host, surface }
	}

	/// Presses `key` with each of `held` down, each an edge of its own.
	fn chord(&mut self, held: &[Key], key: KeyCode) {
		let held = held.iter().map(|held| match held {
			Key::Shift => (KeyCode::ShiftLeft, Key::Shift),
			Key::Alt => (KeyCode::AltLeft, Key::Alt),
			Key::Control => (KeyCode::ControlLeft, Key::Control),
			other => panic!("{other:?} is no modifier"),
		});
		let logical_key = match key {
			KeyCode::Tab => Key::Tab,
			KeyCode::Enter => Key::Enter,
			_ => Key::Unidentified(NativeKey::Unidentified),
		};
		let pressed = held.chain([(key, logical_key)]).collect::<Vec<_>>();
		let edges =
			pressed.iter().map(|key| (key, ButtonState::Pressed)).chain(
				pressed.iter().rev().map(|key| (key, ButtonState::Released)),
			);
		for ((key_code, logical_key), state) in edges {
			self.host.app.world_mut().write_message(KeyboardInput {
				key_code: *key_code,
				logical_key: logical_key.clone(),
				state,
				text: None,
				repeat: false,
				window: self.surface,
			});
		}
		self.host.settle(8);
	}

	/// The panel as it is painted once nothing is loading, every transition
	/// over.
	async fn picture(&mut self) -> Raster {
		self.host.settle_tasks().await;
		self.host.settle(60);
		let buffer = self
			.host
			.app
			.world()
			.get::<PixelBuffer>(self.surface)
			.unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}
}

impl ArrangedPanes for Panel {
	async fn panes(&mut self) -> Vec<ShownPane> {
		AsyncRunner::step(&mut self.host.app).await;
		let surface = self.surface;
		shown_panes(self.host.app.world_mut(), surface)
	}
}

/// A pane as a surface lays it out.
struct ShownPane {
	/// Its shown tab.
	title: String,
	/// Where it starts and how wide it is, each of the box all share.
	left: f32,
	top: f32,
	width: f32,
	/// Whether it is the one its user is in.
	is_current: bool,
}

/// What this suite reads of a surface beyond [`SurfaceHost`]: where its panes
/// sit.
trait ArrangedPanes {
	/// Every pane shown.
	async fn panes(&mut self) -> Vec<ShownPane>;

	/// The panes shown, left to right, those of one column joined by `/` and
	/// the one its user is in marked `*`.
	async fn arrangement(&mut self) -> String {
		let mut panes = self.panes().await;
		panes.sort_by(|a, b| {
			(a.left, a.top).partial_cmp(&(b.left, b.top)).unwrap()
		});
		panes
			.chunk_by(|above, below| (above.left - below.left).abs() < 0.01)
			.map(|column| {
				column
					.iter()
					.map(|pane| match pane.is_current {
						true => format!("{}*", pane.title),
						false => pane.title.clone(),
					})
					.collect::<Vec<_>>()
					.join("/")
			})
			.collect::<Vec<_>>()
			.join(" ")
	}
	/// Wait until the panes sit as `expected`.
	async fn wait_for_arrangement(&mut self, expected: &str) {
		let mut last = String::new();
		poll_ext::poll_async_with(
			async || {
				last = self.arrangement().await;
				Ok(match last == expected {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the panes never sat {expected:?}, last {last:?}: {err}")
		})
	}
	/// The width of the pane titled `title`, in hundredths of what all share.
	async fn share_of(&mut self, title: &str) -> u32 {
		self.panes()
			.await
			.into_iter()
			.find(|pane| pane.title == title)
			.map(|pane| (pane.width * 100.).round() as u32)
			.unwrap_or_default()
	}
	/// Wait until `is_met` by the share of the pane titled `title`.
	async fn wait_for_share(
		&mut self,
		title: &str,
		is_met: impl Fn(u32) -> bool,
	) {
		poll_ext::poll_async_with(
			async || {
				Ok(match is_met(self.share_of(title).await) {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the pane {title:?} never took its width: {err}")
		})
	}
}

impl ArrangedPanes for TuiHost {
	async fn panes(&mut self) -> Vec<ShownPane> {
		AsyncRunner::step(&mut self.app).await;
		let surface = self.host;
		shown_panes(self.app.world_mut(), surface)
	}
}

/// The panes of `surface` as they are arranged.
fn shown_panes(world: &mut World, surface: Entity) -> Vec<ShownPane> {
	world.with_state::<(
		Query<Entity, With<Panes>>,
		Query<(), With<CurrentPane>>,
		PaneQuery,
		SurfaceQuery,
	), _>(|(containers, current, panes, surfaces)| {
		let Some(container) = containers
			.iter()
			.find(|container| surfaces.matches(*container, surface))
		else {
			return Vec::new();
		};
		let columns = panes.columns(container);
		let whole = columns.iter().map(|column| column.width).sum::<f32>();
		let mut left = 0.;
		let mut shown = Vec::new();
		for column in columns {
			let width = column.width / whole;
			for (row, (pane, _)) in column.panes.iter().enumerate() {
				if !column.tabbed || row == column.shown {
					shown.push(ShownPane {
						title: panes.place(*pane).unwrap().title.to_string(),
						left,
						top: row as f32,
						width,
						is_current: current.contains(*pane),
					});
				}
			}
			left += width;
		}
		shown
	})
}

impl ArrangedPanes for BrowserHost {
	async fn panes(&mut self) -> Vec<ShownPane> {
		let shown = self
			.evaluate(
				"JSON.stringify([...document.querySelectorAll('.pane')]
					.filter(pane => pane.getClientRects().length)
					.map(pane => {
						const box = pane.getBoundingClientRect();
						const whole = pane.parentElement.getBoundingClientRect();
						return {
							title: pane.querySelector('.shown-pane-tab')?.textContent ?? '',
							left: (box.left - whole.left) / whole.width,
							top: (box.top - whole.top) / whole.height,
							width: box.width / whole.width,
							current: pane.classList.contains('current-pane'),
						};
					}))",
			)
			.await
			.unwrap();
		Value::parse_json(shown.as_str().unwrap())
			.unwrap()
			.as_list()
			.unwrap()
			.iter()
			.map(|pane| {
				let number = |field: &str| {
					pane.get(field).unwrap().as_f64().unwrap() as f32
				};
				ShownPane {
					title: pane.get("title").unwrap().as_str().unwrap().into(),
					left: number("left"),
					top: number("top"),
					width: number("width"),
					is_current: pane.get("current").unwrap().as_bool().unwrap(),
				}
			})
			.collect()
	}
}
