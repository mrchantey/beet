//! The acceptance suite for the workspace package, over `tests/workspace`: a
//! package depending on it that mounts two kinds of subject and a page, each
//! opened from its route, arranged with the keyboard alone and found again
//! where it was on the next launch, whose subjects are gone. Every case runs
//! in a terminal, on pixels and in a tab, and one compares the desk as a picture.
//!
//! ```sh
//! just test-workspace           # the terminal and the pixels
//! just test-workspace-browser   # the browser too, building the fixture's runtime first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The fixture's directory, the root of the store it boots from, as a launch
/// roots it.
const ENTRY_DIR: FwdPath = fwd_path!("tests/workspace");
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// What a store must hold: the fixture and the package it depends on, each
/// where the repository keeps it.
const SEEDED: &[&str] = &[
	"tests/workspace/main.bsx",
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
/// A viewport of pixels, in css px.
const PIXELS: UVec2 = UVec2::new(720, 360);

/// The files at `paths` in memory, the store rooted at the fixture's.
async fn seeded(paths: &[&str]) -> InMemoryBlobStore {
	ExampleStore::seeded("", paths)
		.await
		.with_subfolder(ENTRY_DIR)
}

/// The fixture booted into a [`TERMINAL`].
async fn terminal() -> TuiHost {
	let store = seeded(SEEDED).await;
	TuiHost::boot(BlobStore::new(store), ENTRY, TERMINAL).await
}

/// The fixture booted onto [`PIXELS`].
async fn pixels() -> PixelHost {
	let store = seeded(SEEDED).await;
	PixelHost::boot(BlobStore::new(store), ENTRY, PIXELS).await
}

/// The fixture served and its page opened, the runtime booting at once.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = seeded(&paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.load("/").await;
	host.painted("/").await;
	host
}

/// Activates the `nth` control of the page's menu once it shows.
async fn open(host: &mut impl ArrangedPanes, nth: usize) {
	host.wait_for("Notes").await;
	host.open_from_menu(nth).await;
}

/// The key writing `text`.
fn character(text: &str) -> Key { Key::Character(text.into()) }

/// Both subjects and a page are opened beside each other, stacked, resized and
/// closed by keys alone, and the next launch finds them where they were.
async fn arranges_by_keys_and_is_found_again(mut host: impl ArrangedPanes) {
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
	// the edge beneath the one above, then the edge beside the column
	let share = host.share_of("Pattern").await;
	host.chord(&[Key::Alt], Key::ArrowUp).await;
	host.chord(&[Key::Shift, Key::Alt], Key::ArrowDown).await;
	host.wait_for_share("Pattern", |next| next.y > share.y)
		.await;
	let share = host.share_of("Echo").await;
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo* Pattern/Notes").await;
	host.chord(&[Key::Shift, Key::Alt], Key::ArrowRight).await;
	host.wait_for_share("Echo", |next| next.x > share.x).await;
	let shares = [host.share_of("Echo").await, host.share_of("Pattern").await];
	host.reload().await;
	host.wait_for_arrangement("Echo Pattern/Notes").await;
	[host.share_of("Echo").await, host.share_of("Pattern").await]
		.xpect_eq(shares);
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

/// Ending a subject changes its own view alone and leaves its user there,
/// where its pane opens another in its place or is dismissed.
async fn ends_one_and_only_its_view_changes(mut host: impl ArrangedPanes) {
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.shows("This has ended.").await.xpect_false();
	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	host.wait_for("This has ended.").await;
	host.count_text("This has ended.").await.xpect_eq(1);
	host.wait_for_arrangement("Echo Pattern*").await;
	// the first of what its pane offers
	host.press(Key::Tab).await;
	host.press(Key::Enter).await;
	host.wait_for_absence("This has ended.").await;
	host.wait_for_arrangement("Echo Pattern*").await;
	// which is no record its user lost
	host.shows("Undo").await.xpect_false();
	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	host.wait_for("This has ended.").await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.chord(&[Key::Alt], character("w")).await;
	host.wait_for_arrangement("Echo*").await;
	// and by a pointer alone
	host.click_text("End").await;
	host.wait_for("This has ended.").await;
	host.click_text("Close").await;
	host.wait_for_absence("This has ended.").await;
	host.wait_for_arrangement("").await;
	host.close().await;
}

/// Closing a view leaves its subject running and offers it again, and the next
/// launch, which runs neither, says both are gone.
async fn shows_a_closed_view_again(mut host: impl ArrangedPanes) {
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

/// A column made tabs is tabs on the next launch, the same one shown.
async fn finds_its_tabs_again(mut host: impl ArrangedPanes) {
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	host.chord(&[Key::Control, Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo/Pattern*").await;
	host.chord(&[Key::Alt], character("t")).await;
	host.wait_for_arrangement("Pattern*").await;
	host.reload().await;
	host.wait_for_arrangement("Pattern").await;
	host.chord(&[Key::Alt], Key::PageUp).await;
	host.wait_for_arrangement("Echo*").await;
	host.close().await;
}

on_every_surface!(
	arranges_by_keys_and_is_found_again,
	finds_its_tabs_again,
	ends_one_and_only_its_view_changes,
	shows_a_closed_view_again,
);

/// Panes asked for at once, before the first is there, each take a place of
/// their own.
#[beet::test(timeout_ms = 120_000)]
async fn opens_two_at_once() {
	let mut host = terminal().await;
	host.wait_for("Notes").await;
	let world = host.app.world_mut();
	let entity = world
		.query_filtered::<Entity, With<Panes>>()
		.single(world)
		.unwrap();
	for route in ["echo", "echo"] {
		world.trigger(OpenPane {
			entity,
			route: route.into(),
			title: None,
			opener: None,
			replaces: None,
		});
	}
	// which of them its user is in is up to which came first
	poll_ext::poll_async_with(
		async || {
			Ok(match host.panes().await.len() {
				2 => ControlFlow::Break(()),
				_ => ControlFlow::Continue(()),
			})
		},
		Duration::from_secs(30),
		Duration::from_millis(50),
	)
	.await
	.unwrap();
	let world = host.app.world_mut();
	let mut columns = world
		.query::<&Pane>()
		.iter(world)
		.map(|pane| pane.column)
		.collect::<Vec<_>>();
	columns.sort();
	columns.xpect_eq(vec![0, 1]);
	host.close().await;
}

/// An opener left off the menu is offered by a page of its own, in whose place
/// it opens.
#[beet::test]
async fn opens_in_the_place_of_the_page_offering_it() {
	const ROUTES: &str = "<RoutesFolder src=\"routes\"/>";
	const OPENER: &str = r#"
		<Route path="more/echo" {(EchoOpen, HttpMethod::Post, PaneOpener, RouteMeta{sidebar_label:"Unlisted", visibility:Unlisted})}/>
		<Route path="more/echo/:key" {ScenePage{document:"Echo.bsx"}}/>"#;
	const DOCUMENT: &str = r#"<main {DocMeta{title:"More"}}>
		<button {OpenPaneControl{route:"more/echo", in_place:true}}>Open it</button>
	</main>"#;
	let store = BlobStore::new(seeded(SEEDED).await);
	let entry = FwdPath::new(ENTRY).unwrap();
	let text = store.get(&entry).await.unwrap().to_vec();
	let text = String::from_utf8(text).unwrap();
	text.matches(ROUTES).count().xpect_eq(1);
	store
		.insert(&entry, text.replace(ROUTES, &format!("{ROUTES}{OPENER}")))
		.await
		.unwrap();
	store
		.insert(&FwdPath::new("routes/more.bsx").unwrap(), DOCUMENT)
		.await
		.unwrap();
	let mut host = PixelHost::boot(store, ENTRY, PIXELS).await;
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	host.shows("Unlisted").await.xpect_false();
	host.click_text("More").await;
	host.wait_for_arrangement("Echo More*").await;
	host.click_text("Open it").await;
	host.wait_for_arrangement("Echo Unlisted*").await;
	host.close().await;
}

/// A route that opens nothing says so where it was asked, and raises why.
#[beet::test]
async fn says_what_did_not_open() {
	let mut host = pixels().await;
	host.wait_for("Notes").await;
	let world = host.app.world_mut();
	RaisedErrors::record(world);
	let entity = world
		.query_filtered::<Entity, With<Panes>>()
		.single(world)
		.unwrap();
	world.trigger(OpenPane {
		entity,
		route: "nowhere".into(),
		title: None,
		opener: None,
		replaces: None,
	});
	host.wait_for("nowhere did not open").await;
	RaisedErrors::take().len().xpect_eq(1);
	host.count_text("This has ended.").await.xpect_eq(0);
	host.close().await;
}

/// A pane that opens once its user has moved on leaves them where they are.
#[beet::test]
async fn opens_beside_a_user_who_moved_on() {
	let mut host = pixels().await;
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	let world = host.app.world_mut();
	let entity = world
		.query_filtered::<Entity, With<Panes>>()
		.single(world)
		.unwrap();
	world.trigger(OpenPane {
		entity,
		route: "pattern".into(),
		title: None,
		opener: None,
		replaces: None,
	});
	// as its route is still being asked
	let elsewhere = world
		.query_filtered::<Entity, With<OpenPaneControl>>()
		.iter(world)
		.next()
		.unwrap();
	world.entity_mut(elsewhere).insert(Focus);
	host.wait_for_arrangement("Echo* Pattern").await;
	host.settle_tasks().await;
	host.app
		.world()
		.entity(elsewhere)
		.contains::<Focus>()
		.xpect_true();
	host.close().await;
}

/// What the echo was typed.
fn typed(host: &mut PixelHost) -> String {
	let world = host.app.world_mut();
	world
		.query::<&EchoSubject>()
		.single(world)
		.unwrap()
		.typed
		.clone()
}

/// A user who leaves the page finds the same subjects running as they come
/// back to it.
#[beet::test(timeout_ms = 120_000)]
async fn comes_back_to_what_was_running() {
	let mut host = pixels().await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Pattern*").await;
	open(&mut host, 0).await;
	host.wait_for_arrangement("Pattern Echo*").await;
	host.type_text("abc").await;
	host.wait_for("abc").await;
	host.goto("/notes").await;
	host.wait_for("beets need thinning").await;
	host.panes().await.len().xpect_eq(0);
	host.back().await;
	host.wait_for_arrangement("Pattern Echo").await;
	host.wait_for("abc").await;
	host.shows("This has ended.").await.xpect_false();
	host.close().await;
}

/// A second surface shows the same panes, and what is typed reaches only the
/// focused one of the surface typed at, the lease going where its user types.
#[beet::test(timeout_ms = 120_000)]
async fn shows_one_desk_on_two_surfaces() {
	let mut host = pixels().await;
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	let first = host.host;
	let second = host.open_another().await;
	host.host = second;
	host.wait_for_arrangement("Echo Pattern").await;
	// typed at the pattern, which hears it in place of the echo beside it
	host.host = first;
	host.type_text("abc").await;
	host.settle_tasks().await;
	typed(&mut host).xpect_eq("");
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo* Pattern").await;
	host.type_text("def").await;
	host.wait_for("def").await;
	typed(&mut host).xpect_eq("def");
	// the second watches, its own user in no pane
	host.host = second;
	host.wait_for("def").await;
	host.type_text("ghi").await;
	host.settle_tasks().await;
	typed(&mut host).xpect_eq("def");
	host.close().await;
}

/// The package booted by its own entry opens the one page beside it, which
/// says what each key does.
#[beet::test(timeout_ms = 120_000)]
async fn boots_by_its_own_entry() {
	let paths = SEEDED
		.iter()
		.copied()
		.filter(|path| path.starts_with("packages/"))
		.collect::<Vec<_>>();
	let store = ExampleStore::seeded("", &paths)
		.await
		.with_subfolder(fwd_path!("packages/workspace"));
	let mut host = PixelHost::boot(BlobStore::new(store), ENTRY, PIXELS).await;
	host.wait_for("Keys").await;
	host.open_from_menu(0).await;
	host.wait_for_arrangement("Keys*").await;
	host.wait_for("Goes to the pane to the left.").await;
	host.close().await;
}

/// The desk in pixels: tabs beside a stack beside a pane made wide, each line
/// between them and the name of every tab drawn.
#[beet::test(timeout_ms = 120_000)]
async fn is_drawn_in_pixels() {
	let mut host = pixels().await;
	for (nth, arrangement) in ["Echo*", "Echo Pattern*", "Echo Pattern Notes*"]
		.iter()
		.enumerate()
	{
		open(&mut host, nth).await;
		host.wait_for_arrangement(arrangement).await;
	}
	host.chord(&[Key::Control, Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo Pattern/Notes*").await;
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	let share = host.share_of("Echo").await;
	host.chord(&[Key::Shift, Key::Alt], Key::ArrowLeft).await;
	host.wait_for_share("Echo", |next| next.x < share.x).await;
	host.picture().await.xpect_file_snapshot_as("stacked_desk");
	host.chord(&[Key::Alt], Key::ArrowRight).await;
	host.chord(&[Key::Alt], character("t")).await;
	host.wait_for_arrangement("Echo Notes*").await;
	host.picture().await.xpect_file_snapshot_as("tabbed_desk");
}
