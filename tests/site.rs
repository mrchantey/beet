//! The acceptance suite for beet.org, the `site/` package, every shared case
//! run on both surfaces: booted into an in-process terminal over the site's
//! own folder, and served as the binary serves it to a real tab, where a
//! page needing a live world boots the site's declared runtime on the same
//! entry and adopts the served page untouched.
//!
//! The counter is the site's live page: its buttons run event scripts in
//! QuickJS, the engine the terminal runs them in too, and the count they
//! write repaints in place. The color schemes page boots too, its inspector
//! editing the user's theme, and every other page boots only on intent, the
//! header's scheme toggle clicked, which the browser's sweep over every page
//! the site serves proves, its console and responses free of errors
//! throughout. A user who set a theme is answered by the site's service
//! worker, each page arriving in their tones before any runtime boots. The
//! site is served as the binary serves it, its package tables the
//! `PartitionHost` its `<DurableObjectStore/>` resolves to locally, so a
//! page's visit records as it does there.
//! The tab also drives the site's own chrome: the app bar at every width and
//! the sidebar's drawer on a phone. Beside them the entry's deploy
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

/// The site's directory, the entry's source directory.
const ENTRY_DIR: &str = "site";
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// The command serving the site's pages.
const SERVE: &str = "serve";
/// The site's live page.
const COUNTER: &str = "/docs/design/counter";
/// The page editing the user's theme, the inspector aimed at the site's.
const COLOR_SCHEMES: &str = "/docs/design/color_schemes";

/// The site booted into a terminal tall enough that no case scrolls.
async fn terminal() -> TuiHost {
	TuiHost::boot(
		BlobStore::new(ExampleStore::disk(ENTRY_DIR)),
		ENTRY,
		UVec2::new(120, 120),
	)
	.await
}

/// The site served and a tab opened on nothing yet, with the deploy blocks
/// the binary registers, so its package tables bind.
async fn browser() -> BrowserHost {
	BrowserHost::serve_with_plugins(
		ExampleStore::disk(ENTRY_DIR),
		ENTRY,
		SERVE,
		InfraPlugin,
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
	// a card's alt text repeats its title on a terminal, so the pinned post
	// is counted by its description
	host.count_text("Exploring the requirements")
		.await
		.xpect_eq(1);
	host.shows("ATProto isn't malleable yet")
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
		"VR for HP and Devika",
		"Syrinscape, a Dungeons and Dragons audio engine",
		// the ongoing, the latest started first
		"Beetmash",
		"2023 to present",
		"Open source",
	])
	.await;
	host.click_link("Lightyears, an AR installation").await;
	host.wait_for("119,614").await;
	host.close().await;
}

on_every_surface!(
	the_counter_counts,
	the_pages_render,
	home_lists_its_pins_then_recent_posts,
	pete_lists_experience,
);

/// The browser's own cases: what only a tab can show.
mod browser_only {
	use super::*;

	/// The live page's first paint is the server's, the count there before
	/// any wasm runs, and the world booting on it adopts it whole.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn the_counter_paints_before_it_boots() {
		let mut host = browser().await;
		host.load(COUNTER).await;
		host.find_text("You have clicked 0 times.").await;
		host.painted_clean(COUNTER).await;
		host.close().await;
	}

	/// A link the booted counter follows in world loads no document, so the
	/// origin never sees the page: the page's beacon reports it as a view of
	/// its own, referred by the counter.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn a_link_followed_in_world_is_a_page_view() {
		let mut host = browser().await;
		// wide enough that the header's nav shows
		host.set_viewport(1280, 800).await.unwrap();
		host.load(COUNTER).await;
		host.painted_clean(COUNTER).await;
		// every beacon the page posts from here, read back as text
		host.evaluate(
			"globalThis.beacons = []; const send = navigator.sendBeacon.bind(navigator); navigator.sendBeacon = (url, body) => { body.text().then(text => beacons.push(text)); return send(url, body); }",
		)
		.await
		.unwrap();
		host.click_link("Blog").await;
		host.wait_for("The Full Moon Harvest").await;
		host.location().await.xpect_eq("/blog");
		let views = BrowserHost::poll_work(async || {
			let views = host
				.evaluate_value(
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
			.xpect_contains(r#""path":"/docs/design/counter""#)
			.xpect_contains(r#""path":"/blog""#)
			.xpect_contains(r#""referrer":"http"#);
		host.close().await;
	}

	/// The sweep over every page the site serves: only the counter and the
	/// color schemes page boot on load, each adopted with nothing replaced
	/// or patched, every other page holding its loader until an intent, and
	/// no page that boots hosts a server island, whose content a booted
	/// world would build in the tab.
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
				host.count_tag("beet-island").await.xpect_eq(0);
				booted.push(path.clone());
			}
		}
		booted.sort();
		booted.xpect_eq(vec![COLOR_SCHEMES.to_string(), COUNTER.to_string()]);
		host.close().await;
	}

	/// The tone `variable` the page's root declares, as the tab computes it.
	async fn root_tone(host: &BrowserHost, variable: &str) -> String {
		host.evaluate_value(&format!(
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
		host.evaluate_value(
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
		// the page loads no color library, though its runtime reads the
		// package's copy as a file
		host.requested()
			.iter()
			.any(|url| {
				url.contains("material-color-utilities")
					&& !url.contains("/package/")
			})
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
		host.evaluate_value(&format!("!!globalThis.{}", PreBoot::GLOBAL))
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

	/// The computed `display` of the header's nav-links cluster.
	async fn nav_display(host: &BrowserHost) -> String {
		host.evaluate_value(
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
		host.evaluate_value("document.documentElement.clientWidth")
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
		host.evaluate_value("document.documentElement.scrollHeight")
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
				.evaluate_value(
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
		host.evaluate_value(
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
		guarded(&|element| element.tag == "ServeTables").xpect_false();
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
	/// the host's tag, its authority and its stage.
	fn hosts() -> Vec<(String, String, String, String)> {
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
							if ["DnsRecord", "CaddyHost"]
								.contains(&host.tag.as_str()) =>
						{
							Some((
								compute.tag.clone(),
								host.tag.clone(),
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

	/// The authorities `compute` publishes at `stage` as `tag`.
	fn published(compute: &str, tag: &str, stage: &str) -> Vec<String> {
		hosts()
			.into_iter()
			.filter(|host| {
				host.0 == compute && host.1 == tag && host.3 == stage
			})
			.map(|host| host.2)
			.collect()
	}

	/// Every host names the one stage that publishes it, so a `dev` deploy
	/// never touches the apex: the Worker answers the web names, the box
	/// the ssh ones, and keeps the apexes in its Caddyfile alone, for a
	/// rollback.
	#[beet_core::test]
	fn each_stage_claims_its_own_names() {
		published("CloudflareWorkerBlock", "DnsRecord", "prod")
			.xpect_eq(vec!["beet.org", "www.beet.org"]);
		published("CloudflareWorkerBlock", "DnsRecord", "dev")
			.xpect_eq(vec!["dev.beet.org"]);
		published("LightsailBlock", "DnsRecord", "prod")
			.xpect_eq(vec!["app.beet.org"]);
		published("LightsailBlock", "DnsRecord", "dev")
			.xpect_eq(vec!["app.dev.beet.org"]);
		published("LightsailBlock", "CaddyHost", "prod")
			.xpect_eq(vec!["beet.org"]);
		published("LightsailBlock", "CaddyHost", "dev")
			.xpect_eq(vec!["dev.beet.org"]);
		hosts().len().xpect_eq(7);
		// dev names nothing of prod's
		hosts()
			.iter()
			.filter(|host| host.3 == "dev")
			.all(|host| host.2.ends_with("dev.beet.org"))
			.xpect_true();
	}
}
