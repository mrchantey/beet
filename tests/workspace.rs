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
	"tests/workspace/Almanac.bsx",
	"tests/workspace/AlmanacOf.bsx",
	"tests/workspace/Journal.bsx",
	"tests/workspace/routes/notes.bsx",
	"packages/workspace/main.bsx",
	"packages/workspace/Workspace.bsx",
	"packages/workspace/routes/keys.bsx",
	"packages/workspace/routes/panes.bsx",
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

/// The fixture served to a tab, no page of it opened.
async fn served() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	BrowserHost::serve(seeded(&paths).await, ENTRY, "").await
}

/// The fixture served and its page opened, the runtime booting at once.
async fn browser() -> BrowserHost {
	let mut host = served().await;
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

/// Goes back in the pane its user is in.
async fn go_back(host: &mut impl ArrangedPanes) {
	host.chord(&[Key::Shift, Key::Alt], Key::PageUp).await;
}

/// Goes forward in the pane its user is in.
async fn go_forward(host: &mut impl ArrangedPanes) {
	host.chord(&[Key::Shift, Key::Alt], Key::PageDown).await;
}

/// A link goes where its own page says, in its own pane, whose user stays in
/// it, the subject beside it hearing what is typed before and after, and the
/// pane goes back and forward through where it has been across a launch.
async fn goes_from_page_to_page_in_its_pane(mut host: impl ArrangedPanes) {
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	host.type_text("abc").await;
	host.wait_for("abc").await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Echo Notes*").await;
	// nowhere to go yet
	host.shows("Back").await.xpect_false();
	host.click_link("Spring").await;
	host.wait_for_arrangement("Echo Almanac*").await;
	host.wait_for("The spring almanac").await;
	// beside the page it is on, which the workspace's url says nothing of
	host.click_link("Autumn").await;
	host.wait_for("The autumn almanac").await;
	host.location().await.xpect_ends_with("/");
	// its user is on the page's first line
	host.wait_for_arrangement("Echo Almanac*").await;
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo* Almanac").await;
	host.type_text("def").await;
	host.wait_for("abcdef").await;
	host.chord(&[Key::Alt], Key::ArrowRight).await;
	host.wait_for_arrangement("Echo Almanac*").await;
	go_back(&mut host).await;
	host.wait_for("The spring almanac").await;
	host.click_text("Back").await;
	host.wait_for_arrangement("Echo Notes*").await;
	host.wait_for("beets need thinning").await;
	host.click_text("Forward").await;
	host.wait_for("The spring almanac").await;
	host.reload().await;
	host.wait_for_arrangement("Echo Almanac").await;
	host.wait_for("The spring almanac").await;
	host.click_text("Forward").await;
	host.wait_for("The autumn almanac").await;
	go_back(&mut host).await;
	host.wait_for("The spring almanac").await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Echo Notes*").await;
	// what was ahead is gone as a link is followed
	host.click_link("When to sow").await;
	host.wait_for("sow in a warm bed").await;
	host.shows("Forward").await.xpect_false();
	host.close().await;
}

/// A link to a place in the page shown scrolls to it and is nowhere to go back
/// from, one to a place in another arrives there, and each page is as it was
/// left as its pane goes back to it.
async fn scrolls_to_what_a_link_names(mut host: impl ArrangedPanes) {
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("When to sow").await;
	host.wait_for_arrangement("Almanac*").await;
	let sowing = host.wait_for_scroll("Almanac", |down| down > 5.).await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Spring").await;
	host.wait_for_arrangement("Almanac*").await;
	host.wait_for("The spring almanac").await;
	host.wait_for_scroll("Almanac", |down| down == 0.).await;
	host.click_link("To sowing").await;
	host.wait_for_scroll("Almanac", |down| down == sowing).await;
	// left by a key, as a link is scrolled to before a driver clicks it
	go_back(&mut host).await;
	host.wait_for_arrangement("Notes*").await;
	host.wait_for_scroll("Notes", |down| down == 0.).await;
	go_forward(&mut host).await;
	host.wait_for_scroll("Almanac", |down| down == sowing).await;
	host.wait_for("sow in a warm bed").await;
	host.click_link("Autumn").await;
	host.wait_for("The autumn almanac").await;
	host.wait_for_scroll("Almanac", |down| down == 0.).await;
	host.close().await;
}

/// A subject its pane goes past runs on, there as the pane goes back to it, and
/// a pane that has one behind it is kept as it is closed.
async fn keeps_a_subject_it_goes_past(mut host: impl ArrangedPanes) {
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Start a journal").await;
	host.wait_for_arrangement("Journal*").await;
	host.wait_for_view().await;
	host.type_text("abc").await;
	host.wait_for("abc").await;
	host.click_link("Leave it").await;
	host.wait_for_arrangement("Notes*").await;
	host.wait_for_absence("abc").await;
	// what is typed is the page's now
	host.type_text("xyz").await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Journal*").await;
	host.wait_for("abc").await;
	host.shows("xyz").await.xpect_false();
	host.wait_for_view().await;
	host.type_text("def").await;
	host.wait_for("abcdef").await;
	go_forward(&mut host).await;
	host.wait_for_arrangement("Notes*").await;
	host.chord(&[Key::Alt], character("w")).await;
	host.wait_for_arrangement("").await;
	open(&mut host, 3).await;
	host.wait_for_arrangement("Notes*").await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Journal*").await;
	host.wait_for("abcdef").await;
	host.close().await;
}

/// What a page keeps in its url it keeps in its pane's, the workspace's own
/// address left alone, and is found there on the next launch.
async fn keeps_a_pages_params_in_its_pane(mut host: impl ArrangedPanes) {
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Spring").await;
	host.wait_for("planted 0").await;
	host.click_text("Plant a row").await;
	host.wait_for("planted 1").await;
	host.click_text("Plant a row").await;
	host.wait_for("planted 2").await;
	host.click_link("Autumn").await;
	host.wait_for("The autumn almanac").await;
	host.wait_for("planted 0").await;
	go_back(&mut host).await;
	host.wait_for("The spring almanac").await;
	host.wait_for("planted 2").await;
	host.location().await.xpect_ends_with("/");
	host.reload().await;
	host.wait_for_arrangement("Almanac").await;
	host.wait_for("planted 2").await;
	host.close().await;
}

on_every_surface!(
	goes_from_page_to_page_in_its_pane,
	scrolls_to_what_a_link_names,
	keeps_a_subject_it_goes_past,
	keeps_a_pages_params_in_its_pane,
	arranges_by_keys_and_is_found_again,
	finds_its_tabs_again,
	ends_one_and_only_its_view_changes,
	shows_a_closed_view_again,
);

/// The ring of a focused control of a pane's heading and of the menu is whole in
/// a tab, within everything that cuts off what is past it.
#[beet::test(timeout_ms = 120_000)]
#[ignore = "requires webdriver and the workspace runtime"]
async fn rings_a_focused_control_whole_in_a_tab() {
	/// Whether the focused button has a ring as it settles, 2px wide, and no
	/// element around it that scrolls or hides what is past it starts within.
	const IS_WHOLE: &str = "(() => {
		const button = document.activeElement;
		const style = getComputedStyle(button);
		if (button.tagName !== 'BUTTON' || style.outlineWidth !== '2px') return false;
		const past = 2 + parseFloat(style.outlineOffset);
		const box = button.getBoundingClientRect();
		for (let holder = button.parentElement; holder; holder = holder.parentElement) {
			if (getComputedStyle(holder).overflowX === 'visible') continue;
			const port = holder.getBoundingClientRect();
			if (box.top - past < port.top || box.left - past < port.left
				|| box.bottom + past > port.bottom || box.right + past > port.right) return false;
		}
		return true;
	})()";
	let mut host = browser().await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	for (held, key) in [
		(&[Key::Shift][..], Key::Tab),
		(&[Key::Alt][..], character("o")),
	] {
		host.chord(held, key).await;
		// once it has faded in
		host.wait_until(IS_WHOLE).await;
	}
	host.close().await;
}

/// Keys pressed on the served page, its runtime still on its way, are answered
/// once it has painted: the menu focused, a step along it, and that opened.
#[beet::test(timeout_ms = 120_000)]
#[ignore = "requires webdriver and the workspace runtime"]
async fn keys_before_a_tab_paints_wait_for_it() {
	let mut host = served().await;
	host.load("/").await;
	host.evaluate(&format!("!!globalThis.{}", PreBoot::GLOBAL))
		.await
		.unwrap()
		.as_bool()
		.unwrap()
		.xpect_true();
	host.open_from_menu(1).await;
	host.painted("/").await;
	host.wait_for_arrangement("Pattern*").await;
	host.close().await;
}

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
			place: OpenPlace::NewPane,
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

/// An opener left off the menu is offered by a page of its own, whose pane goes
/// to it and back.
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
	go_back(&mut host).await;
	host.wait_for_arrangement("Echo More*").await;
	host.wait_for("Open it").await;
	host.close().await;
}

/// What is shown already takes no other pane's place, which is closed all the
/// same, and kept where its subject still runs.
#[beet::test]
async fn closes_what_the_one_shown_replaces() {
	let mut host = pixels().await;
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 1).await;
	host.wait_for_arrangement("Echo Pattern*").await;
	let world = host.app.world_mut();
	let panes = world
		.query::<(Entity, &Pane)>()
		.iter(world)
		.map(|(entity, pane)| (entity, pane.page().unwrap().clone()))
		.collect::<Vec<_>>();
	let [echo, pattern] = ["echo", "pattern"].map(|route| {
		panes
			.iter()
			.find(|(_, page)| page.contains(route))
			.unwrap()
			.clone()
	});
	world.trigger(OpenPane {
		entity: pattern.0,
		route: echo.1,
		title: None,
		opener: None,
		place: OpenPlace::Instead(pattern.0),
	});
	host.wait_for_arrangement("Echo*").await;
	host.app
		.world()
		.get::<Pane>(pattern.0)
		.unwrap()
		.closed
		.xpect_true();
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
		place: OpenPlace::NewPane,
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
		place: OpenPlace::NewPane,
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

/// A pane is on one page wherever it is shown: a second surface goes where a
/// link followed on the first leads, its own user left where they were.
#[beet::test(timeout_ms = 120_000)]
async fn goes_from_page_to_page_on_two_surfaces() {
	let mut host = pixels().await;
	open(&mut host, 0).await;
	host.wait_for_arrangement("Echo*").await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Echo Notes*").await;
	let first = host.host;
	let second = host.open_another().await;
	host.host = second;
	host.wait_for_arrangement("Echo Notes").await;
	// the first is where a user in none starts from
	host.chord(&[Key::Alt], Key::ArrowRight).await;
	host.wait_for_arrangement("Echo Notes*").await;
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	host.wait_for_arrangement("Echo* Notes").await;
	host.host = first;
	host.click_link("Spring").await;
	host.wait_for_arrangement("Echo Almanac*").await;
	host.wait_for("The spring almanac").await;
	host.host = second;
	host.wait_for_arrangement("Echo* Almanac").await;
	host.wait_for("The spring almanac").await;
	// and what the page keeps in its url, read by the page as it stands
	let records = |host: &mut PixelHost| {
		let world = host.app.world_mut();
		let mut records = world
			.query_filtered::<Entity, With<RecordParams>>()
			.iter(world)
			.collect::<Vec<_>>();
		records.sort();
		records
	};
	host.settle_tasks().await;
	let shown = records(&mut host);
	shown.len().xpect_eq(2);
	host.host = first;
	host.click_text("Plant a row").await;
	host.wait_for("planted 1").await;
	host.host = second;
	host.wait_for("planted 1").await;
	host.click_text("Plant a row").await;
	host.wait_for("planted 2").await;
	host.host = first;
	host.wait_for("planted 2").await;
	host.settle_tasks().await;
	records(&mut host).xpect_eq(shown);
	host.close().await;
}

/// A subject is opened once, the pane showing it shown again, while one its
/// pane has gone past opens a pane of its own.
#[beet::test(timeout_ms = 120_000)]
async fn opens_a_subject_its_pane_has_left() {
	let mut host = pixels().await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Start a journal").await;
	host.wait_for_arrangement("Journal*").await;
	let world = host.app.world_mut();
	let journal = world
		.query::<&Pane>()
		.single(world)
		.unwrap()
		.page()
		.unwrap()
		.clone();
	let container = world
		.query_filtered::<Entity, With<Panes>>()
		.single(world)
		.unwrap();
	let open_journal = OpenPane {
		entity: container,
		route: journal,
		title: None,
		opener: None,
		place: OpenPlace::NewPane,
	};
	world.trigger(open_journal.clone());
	host.settle_tasks().await;
	host.wait_for_arrangement("Journal*").await;
	host.click_link("Leave it").await;
	host.wait_for_arrangement("Notes*").await;
	host.app.world_mut().trigger(open_journal);
	host.wait_for_arrangement("Notes Journal*").await;
	host.close().await;
}

/// A subject that has ended is opened again where it was, the pane's way back
/// as it was, a subject still running along it.
#[beet::test(timeout_ms = 120_000)]
async fn opens_another_along_its_way() {
	let mut host = pixels().await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Start a journal").await;
	host.wait_for_arrangement("Journal*").await;
	host.wait_for_view().await;
	host.type_text("abc").await;
	host.wait_for("abc").await;
	host.click_link("Leave it").await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Start a journal").await;
	host.wait_for_arrangement("Journal*").await;
	host.wait_for_absence("abc").await;
	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	host.wait_for("This has ended.").await;
	host.click_text("Open another").await;
	host.wait_for_absence("This has ended.").await;
	host.wait_for_arrangement("Journal*").await;
	host.shows("Forward").await.xpect_false();
	// the one that ended is nowhere along it
	go_back(&mut host).await;
	host.wait_for_arrangement("Notes*").await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Journal*").await;
	host.wait_for("abc").await;
	host.close().await;
}

/// The element showing the page of the one pane there is.
fn pane_page(host: &mut PixelHost) -> Entity {
	let world = host.app.world_mut();
	world
		.query_filtered::<Entity, With<PanePage>>()
		.single(world)
		.unwrap()
}

/// What a link starts once its user has followed another is in a pane of its
/// own, its user left where they are, and one pressed twice starts one.
#[beet::test(timeout_ms = 120_000)]
async fn keeps_what_a_link_given_up_on_started() {
	let mut host = pixels().await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	let entity = pane_page(&mut host);
	let world = host.app.world_mut();
	for route in ["/journal", "/journal", "/almanac/spring"] {
		world.trigger(FollowLink {
			entity,
			url: Url::from(route),
		});
		world.flush();
	}
	host.wait_for_arrangement("Almanac* Journal").await;
	host.settle_tasks().await;
	host.wait_for_arrangement("Almanac* Journal").await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Notes* Journal").await;
	host.close().await;
}

/// A link is read in its own pane, whatever other pane is on its page.
#[beet::test(timeout_ms = 120_000)]
async fn reads_a_page_another_pane_is_on() {
	let mut host = pixels().await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	host.click_link("Spring").await;
	host.wait_for_arrangement("Almanac*").await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Almanac Notes*").await;
	host.click_link("Spring").await;
	host.wait_for_arrangement("Almanac Almanac*").await;
	host.close().await;
}

/// A link in a pane of a site served below a path is told, and followed, below
/// it.
#[beet::test(timeout_ms = 120_000)]
async fn follows_a_link_below_a_mount() {
	const MOUNT: &str = "/@beetmania.beet.org";
	let mut host = pixels().await;
	host.wait_for("Notes").await;
	let surface = host.host;
	let world = host.app.world_mut();
	let navigator = world.get::<Navigator>(surface).unwrap().clone();
	world
		.entity_mut(surface)
		.insert(navigator.with_mount(UrlMount::new(MOUNT)));
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	let hrefs = |host: &mut PixelHost| {
		let page = pane_page(host);
		let mut hrefs = host
			.app
			.world_mut()
			.with_state::<LinkQuery, _>(|links| links.resolved_hrefs(page))
			.into_values()
			.collect::<Vec<_>>();
		hrefs.sort();
		hrefs
	};
	hrefs(&mut host).xpect_eq(
		[
			"/almanac/spring",
			"/almanac/spring#sowing",
			"/journal",
			"/nowhere",
		]
		.map(|href| format!("{MOUNT}{href}"))
		.to_vec(),
	);
	host.click_link("Spring").await;
	host.wait_for_arrangement("Almanac*").await;
	hrefs(&mut host)
		.contains(&format!("{MOUNT}/almanac/autumn"))
		.xpect_true();
	// what its page keeps in its url is its pane's, below no mount
	host.click_text("Plant a row").await;
	host.wait_for("planted 1").await;
	host.settle_tasks().await;
	let world = host.app.world_mut();
	world
		.query::<&Pane>()
		.single(world)
		.unwrap()
		.page()
		.unwrap()
		.as_str()
		.xpect_eq("/almanac/spring?rows=1");
	host.click_link("To the notes").await;
	host.wait_for_arrangement("Notes*").await;
	host.close().await;
}

/// A link the runtime serves no page for says so and goes nowhere.
#[beet::test(timeout_ms = 120_000)]
async fn says_what_a_link_did_not_open() {
	let mut host = pixels().await;
	open(&mut host, 2).await;
	host.wait_for_arrangement("Notes*").await;
	RaisedErrors::record(host.app.world_mut());
	host.click_link("Nowhere").await;
	host.wait_for("did not open").await;
	RaisedErrors::take().len().xpect_eq(1);
	host.wait_for_arrangement("Notes*").await;
	host.shows("Back").await.xpect_false();
	host.close().await;
}

/// The package booted by its own entry opens the pages beside it, one saying what
/// a pane is, read on from there by its link and by the keys that says.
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
	host.open_from_menu(1).await;
	host.wait_for_arrangement("Panes*").await;
	host.wait_for("goes on without its pane").await;
	host.click_link("What each key does").await;
	host.wait_for_arrangement("Keys*").await;
	host.wait_for("Goes to the pane to the left.").await;
	go_back(&mut host).await;
	host.wait_for_arrangement("Panes*").await;
	go_forward(&mut host).await;
	host.wait_for_arrangement("Keys*").await;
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
	// the ring of a focused control is whole, in the heading and in the menu
	host.click_link("Spring").await;
	host.wait_for_arrangement("Echo Almanac*").await;
	host.chord(&[Key::Shift], Key::Tab).await;
	host.picture()
		.await
		.xpect_file_snapshot_as("focused_heading");
	host.chord(&[Key::Alt], character("o")).await;
	host.picture().await.xpect_file_snapshot_as("focused_menu");
}
