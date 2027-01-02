//! The acceptance suite for beet.org, the `site/` package, every shared case
//! run on every surface: booted into an in-process terminal and onto pixels over
//! the site's own folder, and served as the binary serves it to a real tab, where a
//! page needing a live world boots the site's declared runtime on the same
//! entry and adopts the served page untouched.
//!
//! The counter is the site's thin page: its buttons run event scripts and the
//! count they write repaints in place, in a tab with no wasm, as the header's
//! scheme toggle does on every page. The color schemes page boots a full
//! runtime, its inspector editing the user's theme, and the logo designer,
//! its designs listed beside a generated form and a live picture, and no other
//! page boots, which the browser's sweep over every page the site serves
//! proves, its console and responses free of errors throughout. A user who set a theme is answered by the site's service
//! worker, each page arriving in their tones before any runtime boots. The
//! site is served as the binary serves it, its package tables the
//! `PartitionHost` its `<DurableObjectStore/>` resolves to locally, so a
//! page's visit records as it does there.
//! The tab also drives the site's own chrome: the app bar at every width and
//! the sidebar's drawer on a phone. The splash page plays the logo's splash
//! in its three forms, the static player's animated svg, the same player
//! live once the runtime boots, and the derived mp4, each picture agreeing
//! with the others at the same instants. Beside them the entry's deploy
//! declarations are read from its source, what the lean binary must still
//! bind and which compute publishes which hostname at which stage.
//!
//! Every case compiles the one `site/` folder, so the recipes run them
//! one at a time: a compile retires the blobs its own record no longer
//! names, which a concurrent one's world may still be reading.
//!
//! ```sh
//! just test-site           # the terminal half
//! just test-site-browser   # the browser half too, building the site's runtime first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The site's directory, the entry's source directory.
const ENTRY_DIR: &str = "site";
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// The command serving the site's pages.
const SERVE: &str = "serve";
/// The site's thin page.
const COUNTER: &str = "/docs/design/counter";
/// The form whose submit runs a script, which only a full runtime does.
const FORM: &str = "/docs/design/form";
/// The page editing the user's theme, the inspector aimed at the site's.
const COLOR_SCHEMES: &str = "/docs/design/color_schemes";
/// The logo designer, the published design open beside the user's own.
const LOGO: &str = "/docs/design/logo";
/// The logo designer's picture on the background it is published on.
const LOGO_PICTURE: &str = "Background";

/// The guestbook tutorial quotes its example, so what a reader pastes is what
/// the workspace builds.
#[beet_core::test]
fn the_guestbook_tutorial_quotes_its_example() {
	let tutorial =
		include_str!("../site/routes/docs/tutorials/guestbook-plugins.md");
	quotes(
		tutorial,
		"```rust\n",
		include_str!("../examples/guestbook/guestbook.rs"),
	);
	quotes(
		tutorial,
		"```jsx\n<CallOnReady",
		include_str!("../examples/guestbook/main.bsx"),
	);
}

/// The guide to sharing a shape quotes the two packages `tests/records.rs`
/// releases and runs.
#[beet_core::test]
fn the_shape_how_to_quotes_its_example() {
	let how_to = include_str!("../site/routes/docs/how-to/share-a-shape.md");
	for (path, example) in [
		(
			"todos/TodoItem.bsx",
			include_str!("../examples/shared_shape/todos/TodoItem.bsx"),
		),
		(
			"todos/main.bsx",
			include_str!("../examples/shared_shape/todos/main.bsx"),
		),
		(
			"planner/Day.bsx",
			include_str!("../examples/shared_shape/planner/Day.bsx"),
		),
	] {
		quotes(how_to, &format!("```html\n<!-- {path} -->\n"), example);
	}
}

/// Assert each block of `page` opening with `fence` is in `example`.
fn quotes(page: &str, fence: &str, example: &str) {
	let blocks = page
		.split(fence)
		.skip(1)
		.map(|rest| rest.split("```").next().unwrap())
		.collect::<Vec<_>>();
	blocks.is_empty().xpect_false();
	for block in blocks {
		example.xpect_contains(block);
	}
}

/// What the site's own runtimes add on every surface: the deploy blocks, so
/// its package tables bind, and its shapes and players, so the splash page's
/// player renders.
fn runtime_plugin(app: &mut App) {
	app.add_plugins((InfraPlugin, VectorPlugin));
}

/// The site booted into a terminal tall enough that no case scrolls.
async fn terminal() -> TuiHost {
	TuiHost::boot_with(
		BlobStore::new(ExampleStore::disk(ENTRY_DIR)),
		ENTRY,
		UVec2::new(120, 120),
		runtime_plugin,
	)
	.await
}

/// The site's pages on pixels.
async fn pixels() -> PixelHost {
	PixelHost::boot_with(
		BlobStore::new(ExampleStore::disk(ENTRY_DIR)),
		ENTRY,
		UVec2::new(1200, 3600),
		runtime_plugin,
	)
	.await
}

/// The site served and a tab opened on nothing yet.
async fn browser() -> BrowserHost {
	BrowserHost::serve_with_plugins(
		ExampleStore::disk(ENTRY_DIR),
		ENTRY,
		SERVE,
		runtime_plugin,
	)
	.await
}

/// The counter counts: each button's script runs and the count it writes
/// repaints in place.
async fn the_counter_counts(mut host: impl SurfaceHost) {
	host.goto(COUNTER).await;
	host.wait_for("You have clicked 0 times.").await;
	host.click_text("More").await;
	host.wait_for("You have clicked 1 times.").await;
	host.click_text("More").await;
	host.wait_for("You have clicked 2 times.").await;
	host.click_text("Less").await;
	host.wait_for("You have clicked 1 times.").await;
	host.close().await;
}

/// Each kind of page renders in the site's chrome: a doc, the blog index, a
/// post and the live page.
async fn the_pages_render(mut host: impl SurfaceHost) {
	for (path, heading) in [
		("/docs/about", "About"),
		("/blog", "The Full Moon Harvest"),
		("/blog/folk-technology", "Folk Technology"),
		(COUNTER, "Counter"),
	] {
		host.goto(path).await;
		host.wait_for(heading).await;
	}
	host.close().await;
}

/// The homepage lists its pinned talks and post first, then the newest
/// posts, the pinned post once, the listing capped at seven.
async fn home_lists_its_pins_then_recent_posts(mut host: impl SurfaceHost) {
	host.goto("/").await;
	host.wait_for_in_order(&[
		"Tool Engines",
		"Unifying the Fuller Stack with ECS",
		"Intermediate Representations for Reactive Structures",
		"Person-centered Tech",
		"Standardizing Standard Site Content",
		"HTML was a mistake",
		"Bevy standardizes malleable software",
	])
	.await;
	// a post is counted by its card's description: an in-process surface sets
	// a card's alt text beside its title, and the sidebar lists every title
	host.count_text("Exploring the requirements for tech")
		.await
		.xpect_eq(1);
	host.shows("The Atmosphere is swappable but opaque")
		.await
		.xpect_false();
	host.close().await;
}

/// Pete's page lists his talks and his experience, the picks pinned first,
/// then the rest by when each ended, the ongoing first, each card linking
/// its page.
async fn pete_lists_experience(mut host: impl SurfaceHost) {
	host.goto("/@pete").await;
	host.wait_for_in_order(&[
		"Tool Engines",
		"NAO, humanoids in aged care",
		// its span spelled for a reader
		"2018 to 2019",
		"VR Contractor",
		"Syrinscape, a Dungeons and Dragons audio engine",
		// the ongoing, then the latest ended
		"Beetmash",
		"2023 to present",
		"Dumb Ways to Survive",
	])
	.await;
	host.click_link("Lightyears, an AR installation").await;
	host.wait_for("119,614").await;
	host.close().await;
}

/// The logo designer, opened on the published design.
async fn logo_designer(host: &mut impl SurfaceHost) -> String {
	host.goto(LOGO).await;
	host.wait_for("Open default, upstream").await;
	host.picture(LOGO_PICTURE).await
}

/// A knob changed redraws the picture, the edit unsaved on its row and
/// carried in the address, and discarding it shows the published design again.
async fn a_knob_redraws_the_logo(mut host: impl SurfaceHost) {
	let published = logo_designer(&mut host).await;
	host.click_control_of("Gap", 0).await;
	host.type_text("5").await;
	host.press(Key::Tab).await;
	let changed = host.wait_for_picture(LOGO_PICTURE, &published).await;
	// the row's mark, a terminal leading the row with it too
	host.wait_for("unsaved").await;
	host.wait_for_location("beets.gap=0.155").await;
	host.click_text("Discard").await;
	host.wait_for_absence("unsaved").await;
	host.wait_for_picture(LOGO_PICTURE, &changed)
		.await
		.xpect_eq(published);
	host.close().await;
}

/// A gap comparison clicked gives the open design its gap, the same edit a
/// knob makes, so the picture redraws and the address carries it.
async fn a_gap_comparison_takes_its_gap(mut host: impl SurfaceHost) {
	let published = logo_designer(&mut host).await;
	host.click_text("gap 0.3").await;
	host.wait_for_picture(LOGO_PICTURE, &published).await;
	host.wait_for("unsaved").await;
	host.wait_for_location("beets.gap=0.3").await;
	host.close().await;
}

/// The mark of a design the user saved, alone: the row's label before it
/// is a minted key, long enough to wrap the list's column on a terminal.
const CREATED: &str = "created";

/// An edit saved as a design of the user's is listed as theirs, the
/// published design reopened unchanged and theirs reopened with the edit,
/// then deleted and its delete undone.
async fn a_design_is_saved_reopened_and_deleted(mut host: impl SurfaceHost) {
	let published = logo_designer(&mut host).await;
	host.click_text("Swap primary and secondary").await;
	let swapped = host.wait_for_picture(LOGO_PICTURE, &published).await;
	host.click_text("Save as new").await;
	host.wait_for(CREATED).await;
	host.click_text("Open default").await;
	host.wait_for_picture(LOGO_PICTURE, &swapped)
		.await
		.xpect_eq(published.clone());
	host.click_text(CREATED).await;
	host.wait_for_picture(LOGO_PICTURE, &published)
		.await
		.xpect_eq(swapped);
	host.click_text("Delete").await;
	host.wait_for_absence(CREATED).await;
	host.click_text("Undo").await;
	host.wait_for(CREATED).await;
	host.close().await;
}

/// A design saved as new under the name typed beside the list is listed by
/// that name, the field emptied, and renamed to the next name typed.
async fn a_design_is_named_and_renamed(mut host: impl SurfaceHost) {
	logo_designer(&mut host).await;
	host.click_control_of("Design name", 0).await;
	host.type_text("chunky").await;
	host.click_text("Save as new").await;
	host.wait_for("Open chunky, created").await;
	host.click_control_of("Design name", 0).await;
	host.type_text("chunkier").await;
	host.click_text("Rename").await;
	host.wait_for("Open chunkier, created").await;
	host.wait_for_absence("Open chunky, created").await;
	host.close().await;
}

on_every_surface!(
	the_counter_counts,
	a_knob_redraws_the_logo,
	a_gap_comparison_takes_its_gap,
	a_design_is_saved_reopened_and_deleted,
	a_design_is_named_and_renamed,
	the_pages_render,
	home_lists_its_pins_then_recent_posts,
	pete_lists_experience,
);

/// The terminal's own cases: what only a terminal can show.
mod terminal_only {
	use super::*;

	/// An edit's changes copy to the terminal client's clipboard, over ssh
	/// too, the copy confirmed on the surface: how an anonymous terminal
	/// keeps a design past its session.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn the_changes_copy_to_the_clipboard() {
		let mut host = terminal().await;
		logo_designer(&mut host).await;
		host.click_text("Swap primary and secondary").await;
		host.wait_for("colors.left.palette").await;
		host.click_text("Copy").await;
		host.wait_for(Clipboard::COPIED).await;
		host.close().await;
	}
}

/// The browser's own cases: what only a tab can show.
mod browser_only {
	use super::*;

	/// The counter counts and the header's toggle sets a scheme with no wasm
	/// asked for, both there when its user comes back.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn the_counter_counts_with_no_wasm() {
		let mut host = browser().await;
		host.load(COUNTER).await;
		host.find_text("You have clicked 0 times.").await;
		host.click_text("More").await;
		host.wait_for("You have clicked 1 times.").await;
		host.click("[data-color-scheme-toggle]").await.unwrap();
		host.find("html.light-scheme").await;
		host.load(COUNTER).await;
		host.wait_for("You have clicked 1 times.").await;
		host.find("html.light-scheme").await;
		host.quiesce().await;
		host.requested()
			.into_iter()
			.filter(|url| url.contains(".wasm"))
			.collect::<Vec<_>>()
			.xpect_empty();
		host.close().await;
	}

	/// A link a booted page follows in world loads no document, so the
	/// origin never sees the page: the page's beacon reports it as a view of
	/// its own, referred by the page left. The page it opens reaches no host
	/// the first was not served with, which would load it.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn a_link_followed_in_world_is_a_page_view() {
		let mut host = browser().await;
		// wide enough that the sidebar shows
		host.set_viewport(1280, 800).await.unwrap();
		host.load(COLOR_SCHEMES).await;
		host.painted_clean(COLOR_SCHEMES).await;
		// every beacon the page posts from here, read back as text
		host.evaluate(
			"globalThis.beacons = []; const send = navigator.sendBeacon.bind(navigator); navigator.sendBeacon = (url, body) => { body.text().then(text => beacons.push(text)); return send(url, body); }",
		)
		.await
		.unwrap();
		host.click_link("Counter").await;
		host.wait_for("A reactive counter with no rust").await;
		host.location().await.xpect_eq(COUNTER);
		let views = BrowserHost::poll_work(async || {
			let views = host
				.evaluate(
					"beacons.map(text => JSON.parse(text)).filter(post => post.kind === 'page_view')",
				)
				.await?;
			Ok(match views.as_list()?.len() >= 2 {
				true => core::ops::ControlFlow::Break(views),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap()
		.to_json_string();
		views
			.xpect_contains(r#""path":"/docs/design/color_schemes""#)
			.xpect_contains(r#""path":"/docs/design/counter""#)
			.xpect_contains(r#""referrer":"http"#);
		host.close().await;
	}

	/// The sweep over every page the site serves: only the color schemes page,
	/// the form and the logo designer boot on load, each adopted with nothing
	/// replaced or patched.
	#[beet_core::test(timeout_ms = 900_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn only_the_live_pages_boot_on_load() {
		let paths = terminal().await.page_paths();
		paths.len().xpect_greater_than(20);
		let mut host = browser().await;
		let mut booted = Vec::new();
		for path in &paths {
			host.load(path).await;
			if host.boots_on_load().await {
				host.painted_clean(path).await;
				booted.push(path.clone());
			}
		}
		booted.sort();
		booted.xpect_eq(vec![
			COLOR_SCHEMES.to_string(),
			FORM.to_string(),
			LOGO.to_string(),
		]);
		host.close().await;
	}

	/// The logo designer's first paint is the server's, the published
	/// design listed, opened and drawn before any wasm runs, and the world
	/// booting on it adopts it whole.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn the_logo_designer_paints_before_it_boots() {
		let mut host = browser().await;
		host.load(LOGO).await;
		host.find_text("Open default, upstream").await;
		host.picture(LOGO_PICTURE)
			.await
			.xpect_starts_with("data:image/svg+xml");
		host.painted_clean(LOGO).await;
		host.close().await;
	}

	/// A shared designer url reopens its edit: the server paints the open
	/// design with the url's change laid over it, unsaved, and the booted
	/// tab keeps it in the address.
	///
	/// REGRESSION: the server painted the published design, a row's read
	/// of the url's session landing after the render.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn a_shared_logo_url_reopens_its_edit() {
		let mut host = browser().await;
		host.load(LOGO).await;
		host.find_text("Open default, upstream").await;
		let published = host.picture(LOGO_PICTURE).await;
		let shared = format!("{LOGO}?design=default&beets.gap=0.3");
		// what the server paints, before any wasm: the edit in the changes
		// text and the knob, the row marked unsaved
		let served = host
			.evaluate(&format!("fetch({shared:?}).then(res => res.text())"))
			.await
			.unwrap();
		served
			.as_str()
			.unwrap()
			.xpect_contains("--beets.gap=0.3")
			.xpect_contains("upstream unsaved");
		host.load(&shared).await;
		host.wait_for("unsaved").await;
		host.wait_for_picture(LOGO_PICTURE, &published).await;
		host.painted(&shared).await;
		host.wait_for_location("beets.gap=0.3").await;
		host.close().await;
	}

	/// On a phone the designer stacks its preview over its panel, nothing
	/// spilling past the viewport's edge.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn the_logo_designer_fits_a_phone() {
		let mut host = browser().await;
		host.set_viewport(375, 812).await.unwrap();
		host.load(LOGO).await;
		host.find_text("Open default, upstream").await;
		host.painted(LOGO).await;
		host.xpect_no_horizontal_overflow().await;
		host.close().await;
	}

	/// The tone `variable` the page's root declares, as the tab computes it.
	async fn root_tone(host: &BrowserHost, variable: &str) -> String {
		host.evaluate(&format!(
			"getComputedStyle(document.documentElement).getPropertyValue('{variable}').trim()"
		))
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	/// The computed fill of the header logo's stem, a tone no rule names.
	async fn logo_stem(host: &BrowserHost) -> String {
		host.evaluate(
			"getComputedStyle(document.querySelector('header svg.beet-logo-light [id$=\"-stem\"]')).fill",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	/// A user who set a key on the color schemes page, which asks for no
	/// color library, is answered by the service worker: another page
	/// arrives in their tones, the header logo with it, before any runtime
	/// boots and without reaching the origin.
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn a_returning_users_page_arrives_in_their_tones() {
		let variable =
			ThemeTones::variable(ThemePalette::Secondary, 40).to_string();
		let mut host = browser().await;
		host.load(COLOR_SCHEMES).await;
		host.wait_for("Applies to").await;
		// the page loads no color library
		host.requested()
			.iter()
			.any(|url| url.contains("material-color-utilities"))
			.xpect_false();
		let (published, published_stem) =
			(root_tone(&host, &variable).await, logo_stem(&host).await);
		// the site's secondary key, the user's blue
		host.set_color("#f028a8", "#0000ff").await;
		let changed = BrowserHost::poll_work(async || {
			let tone = root_tone(&host, &variable).await;
			Ok(match tone != published {
				true => core::ops::ControlFlow::Break(tone),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
		host.worker_ready().await;
		host.quiesce().await;
		host.origin_requests();
		host.load("/docs/about").await;
		host.wait_for("About").await;
		root_tone(&host, &variable).await.xpect_eq(changed);
		logo_stem(&host).await.xpect_not_eq(published_stem);
		// no runtime booted, the page holding its loader for an intent
		host.evaluate(&format!("!!globalThis.{}", PreBoot::GLOBAL))
			.await
			.unwrap()
			.as_bool()
			.unwrap()
			.xpect_true();
		host.quiesce().await;
		host.origin_requests()
			.iter()
			.any(|request| request == "/docs/about")
			.xpect_false();
		host.close().await;
	}

	/// A browser whose user changed nothing the server's page leaves out asks
	/// for no worker's runtime, however many pages it opens, their color scheme
	/// among them.
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn an_unmarked_browser_fetches_no_worker_runtime() {
		let mut host = browser().await;
		host.load("/docs/about").await;
		host.worker_ready().await;
		host.click("[data-color-scheme-toggle]").await.unwrap();
		host.find("html.light-scheme").await;
		for path in ["/docs", "/docs/glossary", "/docs/about"] {
			host.load(path).await;
			host.quiesce().await;
		}
		host.is_marked(RecordsMark::NAME).await.xpect_false();
		host.origin_requests()
			.into_iter()
			.filter(|path| path.contains("/beet-sw/") && path.contains(".wasm"))
			.collect::<Vec<_>>()
			.xpect_empty();
		host.close().await;
	}

	/// The computed `display` of the header's nav-links cluster.
	async fn nav_display(host: &BrowserHost) -> String {
		host.evaluate(
			"getComputedStyle(document.querySelector('.app-bar-nav')).display",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	/// The document's `clientWidth`: the viewport minus any scrollbar, the
	/// width every box is measured against.
	async fn client_width(host: &BrowserHost) -> f32 {
		host.evaluate("document.documentElement.clientWidth")
			.await
			.unwrap()
			.as_f64()
			.unwrap() as f32
	}

	/// The `<main>` content column's bounding rect.
	async fn main_rect(host: &BrowserHost) -> Rect {
		host.find("main").await.bounding_rect().await.unwrap()
	}

	/// The page's scrollable height, which opening the drawer must not grow.
	async fn scroll_height(host: &BrowserHost) -> f64 {
		host.evaluate("document.documentElement.scrollHeight")
			.await
			.unwrap()
			.as_f64()
			.unwrap()
	}

	/// The app bar is one height at every width: whether the nav shows, the
	/// drawer's menu button shows, or neither, no child sets its height.
	///
	/// REGRESSION: a nav button taller than the title line grew the bar, so it
	/// jumped as the nav hid at a breakpoint.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs chromedriver"]
	async fn the_app_bar_holds_its_height() {
		let mut host = browser().await;
		let expected = (classes::APP_BAR_HEIGHT_REM * 16.) as f64;
		let nav_breakpoint = classes::APP_BAR_NAV_BREAKPOINT_PX;
		let mut faults = Vec::new();
		for width in [1280, 1000, 700, nav_breakpoint + 1, nav_breakpoint, 375]
		{
			host.set_viewport(width, 800).await.unwrap();
			host.load("/").await;
			let height = host
				.evaluate(
					"document.querySelector('.app-bar').getBoundingClientRect().height",
				)
				.await
				.unwrap()
				.as_f64()
				.unwrap();
			if (height - expected).abs() > 0.5 {
				faults.push(format!(
					"{width}px: the app bar is {height}px, not {expected}px"
				));
			}
			// the nav links stay until a phone's width
			let display = nav_display(&host).await;
			if (display != "none") != (width > nav_breakpoint) {
				faults.push(format!("{width}px: the nav is `{display}`"));
			}
		}
		faults.xpect_empty();
		host.close().await;
	}

	/// On a phone the sidebar is a drawer over the home page's content.
	///
	/// REGRESSION: the opened rail joined the container's flex row instead of
	/// overlaying it, so `<main>` was squeezed to a ~100px sliver beside the
	/// 16rem rail, and the card's unshrinkable button row spilled under the
	/// rail and past the viewport edge.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs chromedriver"]
	async fn the_drawer_overlays_the_content_on_a_phone() {
		let mut host = browser().await;
		// an iphone-ish viewport, well below the collapse breakpoint
		host.set_viewport(375, 812).await.unwrap();
		host.load("/").await;

		// collapsed rail: the content column owns the viewport and the card fits
		let viewport = client_width(&host).await;
		host.xpect_no_horizontal_overflow().await;
		(main_rect(&host).await.width() >= viewport - 1.).xpect_true();
		// the header's nav links hide rather than wrapping onto a second row:
		// below the breakpoint the drawer owns navigation
		nav_display(&host).await.xpect_eq("none");
		let closed_height = scroll_height(&host).await;

		// open the drawer
		host.find("#menu-button").await.click().await.unwrap();
		host.find("#sidebar")
			.await
			.xpect_attr("aria-hidden", "false")
			.await;

		// the open rail overlays the content: `<main>` keeps the full viewport
		// (re-read, since a drawer inflating the page also costs a scrollbar)
		let viewport = client_width(&host).await;
		let main = main_rect(&host).await;
		(main.min.x <= 1.).xpect_true();
		(main.width() >= viewport - 1.).xpect_true();
		// ... with the rail painted over its left edge, not flowed beside it ...
		let sidebar =
			host.find("#sidebar").await.bounding_rect().await.unwrap();
		(sidebar.min.x <= 1.).xpect_true();
		(sidebar.max.x > main.min.x + 100.).xpect_true();
		// ... and nothing spills: the card stays inside the viewport
		host.xpect_no_horizontal_overflow().await;
		let card = host
			.find(".card-filled")
			.await
			.bounding_rect()
			.await
			.unwrap();
		(card.min.x >= -1.).xpect_true();
		(card.max.x <= viewport + 1.).xpect_true();
		// the drawer ends above the footer, a list outgrowing it scrolling
		// within the drawer's own box rather than spilling over the footer
		// or lengthening the page
		host.evaluate(
			"(() => { const sidebar = document.getElementById('sidebar'); \
			 const footer = document.querySelector('footer'); \
			 const fits = sidebar.getBoundingClientRect().bottom \
			 	<= footer.getBoundingClientRect().top + 1; \
			 const overflows = sidebar.scrollHeight > sidebar.clientHeight; \
			 sidebar.scrollTop = 9999; \
			 return fits && (!overflows || sidebar.scrollTop > 0); })()",
		)
		.await
		.unwrap()
		.as_bool()
		.unwrap()
		.xpect_true();
		scroll_height(&host).await.xpect_eq(closed_height);

		// the app bar sits above the drawer, so the toggle stays reachable
		host.find("#menu-button").await.click().await.unwrap();
		host.find("#sidebar")
			.await
			.xpect_attr("aria-hidden", "true")
			.await;

		// crossing back above the breakpoint restores the flowed rail beside
		// the content and the header nav: the drawer is narrow-viewport only
		host.set_viewport(1280, 800).await.unwrap();
		host.find("#sidebar")
			.await
			.xpect_attr("aria-hidden", "false")
			.await;
		(main_rect(&host).await.min.x >= 200.).xpect_true();
		nav_display(&host).await.xpect_eq("flex");
		host.close().await;
	}

	/// The splash page: its player and its video.
	const SPLASH: &str = "/docs/design/splash";
	/// The instants the splash's forms are compared at, in seconds, each a
	/// different picture: a beet grown, two aging, the held fifth, the stem
	/// grown, and early and late in the turn.
	const SPLASH_TIMES: [f64; 6] = [0.5, 1.5, 2.0, 2.5, 3.5, 4.0];
	/// An instant past the splash's last change, in seconds, where it shows
	/// the logo it ends on, its poster.
	const SPLASH_END: f64 = 5.75;
	/// The side each form's picture is compared at, in px.
	const SPLASH_SIZE: u32 = 540;

	/// The splash in its three forms, each its picture at the same instants:
	/// the static form shows the finished logo on arrival and plays to its
	/// end, its animated svg matching the mp4's frames, then a full runtime,
	/// booted as a page asks for one, opens where the static form was and
	/// plays it live, matching the static form, and follows the scheme the
	/// header's toggle sets. The console stays clean throughout.
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver + ffmpeg"]
	async fn the_splash_agrees_in_every_form() {
		let mut host = browser().await;
		host.set_viewport(1280, 1000).await.unwrap();
		host.load(SPLASH).await;
		// the sound loaded, so its duration is known
		host.evaluate(
			"new Promise(done => { const audio = document.querySelector('figure audio');\
			 audio.readyState > 2 ? done() : audio.addEventListener('canplaythrough', done, { once: true }) })",
		)
		.await
		.unwrap();
		let mut strays = Vec::new();
		// its poster, the logo it ends on
		xpect_splash_agrees(
			&mut strays,
			["poster", "mp4"],
			SPLASH_END,
			[
				&splash_picture(&host).await.unwrap(),
				&mp4_frame(SPLASH_END).await,
			],
			Agreement::agrees_as_encoded,
		);
		let mut statics = Vec::new();
		for time in SPLASH_TIMES {
			let shown = splash_at(&host, time).await;
			let framed = mp4_frame(time).await;
			// the mp4 is lossy, smearing every edge
			xpect_splash_agrees(
				&mut strays,
				["static", "mp4"],
				time,
				[&shown, &framed],
				Agreement::agrees_as_encoded,
			);
			statics.push(shown);
		}

		// pressed, it plays to its end and stops there: a click the browser
		// trusts, since a script's own may not start the sound
		host.evaluate(
			"(() => { const audio = document.querySelector('figure audio');\
			 audio.currentTime = 0;\
			 window.splashEnded = new Promise(done => audio.addEventListener('ended', () =>\
			 	requestAnimationFrame(() => requestAnimationFrame(() =>\
			 		done([audio.duration, document.querySelector('figure button').textContent,\
			 			document.querySelector('figure svg').getAnimations({ subtree: true })[0].currentTime / 1000]))),\
			 	{ once: true })); })()",
		)
		.await
		.unwrap();
		host.find("figure button").await.click().await.unwrap();
		let ended = host.evaluate("window.splashEnded").await.unwrap();
		let ended = ended.as_list().unwrap();
		let duration = ended[0].as_f64().unwrap();
		duration.xpect_close_within(5.8, 0.1);
		ended[1].xpect_eq(Value::Str("Play".into()));
		ended[2]
			.as_f64()
			.unwrap()
			.xpect_close_within(duration, 0.05);

		// booted, the runtime plays the declaration live from its baked
		// timeline, the static form's sound and script removed, opening where
		// the static form was left
		let left = 3;
		splash_at(&host, SPLASH_TIMES[left]).await;
		host.evaluate(&format!("{}.boot()", PreBoot::GLOBAL))
			.await
			.unwrap();
		host.painted(SPLASH).await;
		splash_live(&host).await;
		let opened = BrowserHost::poll_work(async || {
			let shown = splash_picture(&host).await?;
			Ok(match shown.agreement(&statics[left])?.agrees_as_shapes() {
				true => core::ops::ControlFlow::Break(shown),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
		xpect_splash_agrees(
			&mut strays,
			["opened", "static"],
			SPLASH_TIMES[left],
			[&opened, &statics[left]],
			Agreement::agrees_as_shapes,
		);
		for (time, shown) in SPLASH_TIMES.into_iter().zip(&statics) {
			let live = splash_at(&host, time).await;
			xpect_splash_agrees(
				&mut strays,
				["live", "static"],
				time,
				[&live, shown],
				Agreement::agrees_as_shapes,
			);
		}
		strays.xpect_empty();

		// the live picture follows the scheme the toggle sets, light then dark
		let stem = "getComputedStyle(document.querySelector('figure svg').querySelectorAll('path')[3]).fill";
		host.click("[data-color-scheme-toggle]").await.unwrap();
		host.find("html.light-scheme").await;
		let light = host.evaluate(stem).await.unwrap().to_string();
		host.click("[data-color-scheme-toggle]").await.unwrap();
		BrowserHost::poll_work(async || {
			let dark = host.evaluate(stem).await?.to_string();
			Ok(match dark != light {
				true => core::ops::ControlFlow::Break(()),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
		host.close().await;
	}

	/// The logo designer booted, its splash playable.
	async fn designer_splash() -> BrowserHost {
		let mut host = browser().await;
		host.set_viewport(1280, 1000).await.unwrap();
		host.load(LOGO).await;
		host.painted(LOGO).await;
		splash_live(&host).await;
		host
	}

	/// A knob changed on the designer moves its splash's shapes with the
	/// logo, whose published design it is discarded back to.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn a_knob_moves_the_designers_splash() {
		let mut host = designer_splash().await;
		let shapes = async |host: &BrowserHost| {
			host.evaluate(
				"[...document.querySelectorAll('figure svg path')].map(path => path.getAttribute('d')).join()",
			)
			.await
			.unwrap()
			.to_string()
		};
		let changed_from = async |host: &BrowserHost, before: &str| {
			BrowserHost::poll_work(async || {
				let now = shapes(host).await;
				Ok(match now != before {
					true => core::ops::ControlFlow::Break(now),
					false => core::ops::ControlFlow::Continue(()),
				})
			})
			.await
			.unwrap()
		};
		let published = shapes(&host).await;
		published.xref().xpect_contains("M");
		host.click_control_of("Gap", 0).await;
		host.type_text("5").await;
		host.press(Key::Tab).await;
		let changed = changed_from(&host, &published).await;
		host.wait_for_location("beets.gap=0.155").await;
		host.click_text("Discard").await;
		changed_from(&host, &changed).await.xpect_eq(published);
		host.close().await;
	}

	/// The designer's splash sought to a time shows the frame the splash
	/// page's static form does then, the published design open on both.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn the_designers_splash_scrubs() {
		let mut host = browser().await;
		host.set_viewport(1280, 1000).await.unwrap();
		host.load(SPLASH).await;
		let mut statics = Vec::new();
		for time in SPLASH_TIMES {
			statics.push(splash_at(&host, time).await);
		}
		host.close().await;
		let host = designer_splash().await;
		// room for its picture at the size compared at
		host.evaluate(
			"document.querySelector('.designer-panel').style.display = 'none';\
			 document.querySelector('.logo-splash').style.maxWidth = 'none';\
			 Object.assign(document.querySelector('.designer-stage').style, { position: 'static', maxHeight: 'none' })",
		)
		.await
		.unwrap();
		let mut strays = Vec::new();
		for (time, shown) in SPLASH_TIMES.into_iter().zip(&statics) {
			let live = splash_at(&host, time).await;
			xpect_splash_agrees(
				&mut strays,
				["designer", "static"],
				time,
				[&live, shown],
				Agreement::agrees_as_shapes,
			);
		}
		strays.xpect_empty();
		host.close().await;
	}

	/// The designer's splash stays in view as its knobs are scrolled to, and
	/// played it runs to its end and pauses there.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn the_designers_splash_plays_to_its_end() {
		let host = designer_splash().await;
		// the button's word, and how far the slider is through its range
		let state = async || {
			let state = host
				.evaluate(
					"(() => { const seek = document.querySelector('figure input[type=range]');\
					 return [document.querySelector('figure button').textContent, seek.valueAsNumber, Number(seek.max)]; })()",
				)
				.await?;
			let state = state.as_list()?;
			Ok::<_, BevyError>((
				state[0].as_str()?.to_string(),
				state[1].as_f64()?,
				state[2].as_f64()?,
			))
		};
		// a laptop's window, scrolled to the knobs
		host.set_viewport(1280, 900).await.unwrap();
		host.evaluate(
			"scrollTo({ top: 600, behavior: 'instant' }), document.querySelector('figure button').getBoundingClientRect().bottom < innerHeight",
		)
		.await
		.unwrap()
		.xpect_eq(Value::Bool(true));
		host.find("figure button").await.click().await.unwrap();
		// part way through, then at its end
		for (word, ended) in [("Pause", false), ("Play", true)] {
			BrowserHost::poll_work(async || {
				let (shown, at, end) = state().await?;
				let reached = match ended {
					true => (end - at).abs() < 0.05,
					false => at > 0. && at < end,
				};
				Ok(match shown == word && reached {
					true => core::ops::ControlFlow::Break(()),
					false => core::ops::ControlFlow::Continue(()),
				})
			})
			.await
			.unwrap();
		}
		host.close().await;
	}

	/// Waits for the page's splash to be playable live, its static form
	/// removed where it had one and its slider reaching the timeline's end.
	async fn splash_live(host: &BrowserHost) {
		BrowserHost::poll_work(async || {
			let live = host
				.evaluate(
					"document.querySelector('figure audio') === null\
					 && Number(document.querySelector('figure input[type=range]').max) > 0",
				)
				.await?
				.as_bool()?;
			Ok(match live {
				true => core::ops::ControlFlow::Break(()),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
	}

	/// The splash page's picture as the tab draws it at [`SPLASH_SIZE`]
	/// square.
	async fn splash_picture(host: &BrowserHost) -> Result<Raster> {
		Raster::from_png(&splash_png(host).await?)
	}

	/// [`splash_picture`] as the png the tab screenshots.
	async fn splash_png(
		host: &BrowserHost,
	) -> Result<beet::exports::bytes::Bytes> {
		// a sheet of its own, so a patch of the svg's style keeps its size
		host.evaluate(&format!(
			"(() => {{ if (!document.getElementById('splash-size')) {{\
			 const sheet = document.createElement('style'); sheet.id = 'splash-size';\
			 sheet.textContent = 'figure svg {{ display: block; width: {SPLASH_SIZE}px !important; height: {SPLASH_SIZE}px !important; }}';\
			 document.head.append(sheet); }}\
			 return new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))); }})()"
		))
		.await?;
		host.find("figure svg").await.screenshot().await
	}

	/// The splash page's picture seeked to `time` seconds by its slider,
	/// paused, as [`splash_picture`] draws it: once it has changed from the
	/// picture before the seek and two frames in a row agree, so neither a
	/// seek still landing nor a patch still painting is taken for it. Each
	/// instant asked shows a different picture.
	async fn splash_at(host: &BrowserHost, time: f64) -> Raster {
		let picture = async || splash_png(host).await;
		let before = picture().await.unwrap();
		host.evaluate(&format!(
			"(() => {{ const seek = document.querySelector('figure input[type=range]');\
			 seek.value = {time}; seek.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
		))
		.await
		.unwrap();
		let mut last = None::<beet::exports::bytes::Bytes>;
		let shown = BrowserHost::poll_work(async || {
			let shown = picture().await?;
			let settled = shown != before && last.as_ref() == Some(&shown);
			last = Some(shown.clone());
			Ok(match settled {
				true => core::ops::ControlFlow::Break(shown),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
		Raster::from_png(&shown).unwrap()
	}

	/// The derived mp4's frame at `time` seconds, its picture cropped from
	/// the 16:9 frame it is centered in and scaled to [`SPLASH_SIZE`].
	async fn mp4_frame(time: f64) -> Raster {
		let mp4 =
			AbsPath::workspace_root().join("site/assets/splash/splash.mp4");
		let png = ChildProcess::new("ffmpeg")
			.with_args([
				"-v".to_string(),
				"error".into(),
				"-ss".into(),
				time.to_string(),
				"-i".into(),
				mp4.to_string(),
				"-frames:v".into(),
				"1".into(),
				"-vf".into(),
				format!("crop=ih:ih,scale={SPLASH_SIZE}:{SPLASH_SIZE}"),
				"-f".into(),
				"image2pipe".into(),
				"-vcodec".into(),
				"png".into(),
				"-".into(),
			])
			.run_async()
			.await
			.unwrap()
			.stdout;
		Raster::from_png(&png).unwrap()
	}

	/// Records in `strays` where `pictures`, two forms of the splash at
	/// `time` named by `forms`, fail to agree by `agrees`, leaving both in
	/// `target/webdriver-fixtures/` to be looked at.
	fn xpect_splash_agrees(
		strays: &mut Vec<String>,
		[form, against]: [&str; 2],
		time: f64,
		[shown, expected]: [&Raster; 2],
		agrees: fn(&Agreement) -> bool,
	) {
		let agreement = shown.agreement(expected).unwrap();
		if agrees(&agreement) {
			return;
		}
		let fixtures =
			AbsPath::workspace_root().join("target/webdriver-fixtures");
		fs_ext::create_dir_all(&fixtures).unwrap();
		for (name, raster) in [(form, shown), (against, expected)] {
			fs_ext::write(
				fixtures
					.join(format!("splash-{form}-{against}-{time}-{name}.png")),
				raster.to_png().unwrap(),
			)
			.unwrap();
		}
		strays.push(format!(
			"{form} against {against} at {time}s: {agreement:?}"
		));
	}
}

/// What a stranger reads of the site's own collections.
mod lexicons {
	use super::*;

	/// The logo's fields as the site compiles them, from its designer's
	/// document and the part it names.
	async fn logo() -> CollectionDecl {
		let files = [
			(
				ENTRY,
				r#"<Package name="site" version="0.1.0"/>
<Collection name="org.beet.site.logo" fields="design/Logo.bsx"/>"#,
			),
			("design/Logo.bsx", include_str!("../site/design/Logo.bsx")),
			(
				"design/LogoPart.bsx",
				include_str!("../site/design/LogoPart.bsx"),
			),
			("scripts/logo.js", include_str!("../site/scripts/logo.js")),
		];
		let source = BlobStore::temp();
		for (path, text) in files {
			source
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		let mut world =
			(AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
				.into_world();
		let pds = PackageLoader::local_pds(&source);
		let compiled =
			PackageCompiler::new(DocParsers::of(&mut world), pds.clone())
				.compile(&source, &FwdPath::new(ENTRY).unwrap())
				.await
				.unwrap();
		let record = compiled.package_record;
		pds.scoped(record.uri.scope().clone())
			.unwrap()
			.get_record(&PackageRecord::COLLECTION, record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.xmap(EntityBodyRecord::try_from)
			.unwrap()
			.get::<Collections>()
			.unwrap()
			.get(&Nsid::parse("org.beet.site.logo").unwrap())
			.unwrap()
			.clone()
	}

	/// The published lexicon says all of the design a lexicon can, its groups
	/// and the part it names each a def, and reads back as the same fields:
	/// published again it is the same lexicon.
	#[beet_core::test]
	async fn publishes_the_logo_whole() {
		let decl = logo().await;
		let publish = |decl: &CollectionDecl| {
			let mut set = LexiconSet::default();
			decl.insert_lexicon(&mut set).unwrap();
			set.get(decl.name.as_str()).unwrap().clone()
		};
		let doc = publish(&decl);
		let mut json = Value::from_serde(&doc).unwrap();
		json.sort_maps();
		json.to_json_pretty().xpect_snapshot();

		let fields = decl.fields.clone().unwrap();
		let read = doc.record_schema().unwrap();
		read.changes_from(&fields).xpect_empty();
		fields.changes_from(&read).xpect_empty();
		read.default_value().xpect_eq(fields.default_value());
		publish(&CollectionDecl {
			fields: Some(read),
			..decl
		})
		.xpect_eq(doc);
	}
}

/// What the entry declares for its deploy, read from its source, since the
/// lean binary the box runs never builds the deploy machinery a load would
/// show.
mod deploy {
	use super::*;

	/// Every element of the site's entry, each with whether a `bx:cfg`
	/// ancestor (or itself) guards it.
	fn entry_elements() -> Vec<(BsxElement, bool)> {
		fn walk(
			nodes: &[BsxNode],
			under_cfg: bool,
			out: &mut Vec<(BsxElement, bool)>,
		) {
			for node in nodes {
				let BsxNode::Element(element) = node else {
					continue;
				};
				let under_cfg = under_cfg || attr(element, "bx:cfg").is_some();
				out.push((element.clone(), under_cfg));
				walk(&element.children, under_cfg, out);
			}
		}
		let source = fs_ext::read_to_string(
			WsPath::new(format!("{ENTRY_DIR}/{ENTRY}"))
				.unwrap()
				.into_abs(),
		)
		.unwrap();
		let nodes =
			BsxNode::parse_document(&source, &BsxParseConfig::bsx()).unwrap();
		let mut out = Vec::new();
		walk(&nodes, false, &mut out);
		out
	}

	/// The string value of `element`'s attribute `key`.
	fn attr(element: &BsxElement, key: &str) -> Option<String> {
		element
			.attributes
			.iter()
			.find(|attr| attr.key == key)
			.and_then(|attr| match &attr.value {
				AttrValue::Str(value) => Some(value.clone()),
				_ => None,
			})
	}

	/// The declarations the served site reaches (its package tables, the
	/// buckets, its ssh host key and runtime key) are declared OUTSIDE every
	/// `bx:cfg`-excluded branch of the entry, so the lean binary still binds
	/// them, as does the Worker, which links no deploy machinery.
	///
	/// REGRESSION: the entry carried its `bx:cfg` on the `<Stack>` itself,
	/// excluding the analytics store along with the deploy verbs. The served
	/// binary bound its analytics to a placeholder nothing built, the store
	/// never attached, and every analytics event on prod was dropped with
	/// nothing but a boot-time log line to show for it.
	#[beet_core::test]
	fn the_stores_survive_the_lean_binary() {
		let elements = entry_elements();
		let guarded = |matches: &dyn Fn(&BsxElement) -> bool| {
			elements
				.iter()
				.find(|(element, _)| matches(element))
				.unwrap()
				.1
		};
		guarded(&|element| element.tag == "DurableObjectStore").xpect_false();
		guarded(&|element| attr(element, "path").as_deref() == Some("_tables"))
			.xpect_false();
		for name in [
			"tables",
			"package",
			"archive",
			"ssh_host_key",
			"runtime_key",
		] {
			guarded(&|element| {
				attr(element, "bx:ref").as_deref() == Some(name)
			})
			.xpect_false();
		}
	}

	/// Every host of a compute, the box's or the Worker's, by the compute,
	/// its authority and its stage.
	fn hosts() -> Vec<(String, String, String)> {
		entry_elements()
			.into_iter()
			.filter(|(element, _)| {
				["LightsailBlock", "CloudflareWorkerBlock"]
					.contains(&element.tag.as_str())
			})
			.flat_map(|(compute, _)| {
				compute
					.children
					.iter()
					.filter_map(|node| match node {
						BsxNode::Element(host)
							if host.tag.as_str() == "DnsRecord" =>
						{
							Some((
								compute.tag.clone(),
								attr(host, "authority").unwrap(),
								attr(host, "stage").unwrap(),
							))
						}
						_ => None,
					})
					.collect::<Vec<_>>()
			})
			.collect()
	}

	/// The authorities `compute` publishes at `stage`.
	fn published(compute: &str, stage: &str) -> Vec<String> {
		hosts()
			.into_iter()
			.filter(|host| host.0 == compute && host.2 == stage)
			.map(|host| host.1)
			.collect()
	}

	/// Every host names the one stage that publishes it, so a `dev` deploy
	/// never touches the apex: the Worker answers the web names, the box
	/// the ssh ones.
	#[beet_core::test]
	fn each_stage_claims_its_own_names() {
		published("CloudflareWorkerBlock", "prod")
			.xpect_eq(vec!["beet.org", "www.beet.org"]);
		published("CloudflareWorkerBlock", "dev")
			.xpect_eq(vec!["dev.beet.org"]);
		published("LightsailBlock", "prod").xpect_eq(vec!["app.beet.org"]);
		published("LightsailBlock", "dev").xpect_eq(vec!["app.dev.beet.org"]);
		hosts().len().xpect_eq(5);
		// dev names nothing of prod's
		hosts()
			.iter()
			.filter(|host| host.2 == "dev")
			.all(|host| host.1.ends_with("dev.beet.org"))
			.xpect_true();
	}
}
