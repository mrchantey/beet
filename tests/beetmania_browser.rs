//! The browser half of the no-code `examples/beetmania` example: the counter
//! counts by the thin runtime its package ships, with no wasm asked for, and
//! every page holds the loader of the full runtime for an intent, which boots
//! on the same entry the page was rendered by and adopts it as it stands.
//!
//! The site is served exactly as `beet --entry=examples/beetmania` serves it
//! (the entry resolved through its own fs package store, built through the plain
//! one-shot path, its declared `<HttpServer>` booting), the harness reading the
//! url off the listener the entry binds.
//!
//! Needs the wasm runtime and a browser on PATH:
//!
//! ```sh
//! just test-beetmania-browser   # builds beet-ui.wasm and beet-sw.wasm, then runs this
//! ```
beet::test_main!();

#[path = "beetmania/mod.rs"]
mod beetmania;
use beetmania::build_site;

use beet::net::prelude::webdriver::NewSessionOptions;
use beet::prelude::*;

/// The example's directory, the entry's source directory.
const ENTRY_DIR: &str = "examples/beetmania";

/// Serve the on-disk example the way the binary does, on an OS-assigned port.
async fn serve_site() -> BrowserHost {
	BrowserHost::serve(ExampleStore::disk(ENTRY_DIR), "main.bsx", "serve").await
}

/// Every page the example's router serves, by url path: read off its route
/// tree, so a post's `slug` (rather than its numbered filename) is the url.
async fn routes() -> Vec<String> {
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	let root = build_site(&mut world).await;
	let router = world
		.run_system_cached_with::<_, Result<Entity>, _, _>(find_router, root)
		.unwrap()
		.unwrap();
	let mut routes = RouteTree::of(&world, router)
		.unwrap()
		.flatten_nodes()
		.into_iter()
		.filter(|node| node.is_page_route)
		.map(|node| {
			format!("/{}", node.path.to_string().trim_start_matches('/'))
		})
		.collect::<Vec<_>>();
	routes.sort();
	routes
}

/// The counter counts with no wasm asked for, the page's bindings and scripts
/// being all a thin runtime shows and answers, and a full runtime booted on it
/// after reads the count.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_counter_counts_in_the_browser() {
	let mut host = serve_site().await;
	host.load("/counter").await;
	host.find_text("Beets eaten today: 0").await;
	host.click_text("Ate one").await;
	host.find_text("Beets eaten today: 1").await;
	host.click_text("Ate one").await;
	host.find_text("Beets eaten today: 2").await;
	host.click_text("Put one back").await;
	host.find_text("Beets eaten today: 1").await;
	host.quiesce().await;
	host.requested()
		.iter()
		.any(|url| url.contains(".wasm"))
		.xpect_false();
	host.boot().await.xpect_true();
	host.painted_clean("/counter").await;
	host.click_text("Ate one").await;
	host.find_text("Beets eaten today: 2").await;
	host.close().await;
}

/// A pinned scheme reaches the browser chrome: whatever the OS prefers, the
/// pinned scheme's `theme-color` matches and the other never does, through
/// the boot.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn a_pinned_scheme_tints_the_browser() {
	let mut host = serve_site().await;
	host.load("/counter?color-scheme=dark").await;
	// the light tint, then the dark
	let tinted = async |host: &BrowserHost| {
		host.evaluate(
			"[...document.querySelectorAll('meta[name=\"theme-color\"]')]\
			 .map((meta) => meta.media).join(', ')",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq("not all, all");
	};
	tinted(&host).await;
	// the world opens at the page's own url, its query included
	host.boot().await.xpect_true();
	host.painted("/counter?color-scheme=dark").await;
	tinted(&host).await;
	host.close().await;
}

/// A click on the header's scheme toggle is its user changing their mind,
/// so it gives up the page's `?color-scheme` pin: the scheme it sets shows
/// as the world the click boots answers it, the address loses the pin, and the
/// next page wears the scheme set with no pin at all and with nothing asked of
/// the service worker.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_toggle_gives_up_a_pinned_scheme() {
	let mut host = serve_site().await;
	host.load("/counter?color-scheme=dark").await;
	host.find("html.dark-scheme").await;
	// auto, its user having set none, to light
	host.click("[data-color-scheme-toggle]").await.unwrap();
	host.painted("/counter?color-scheme=dark").await;
	host.find("html.light-scheme").await;
	host.find("html:not(.dark-scheme)").await;
	host.evaluate("location.search")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
		.xnot()
		.xpect_contains("color-scheme");
	host.is_marked(RecordsMark::NAME).await.xpect_false();
	host.load("/counter").await;
	host.find("html.light-scheme").await;
	host.find(r#"[data-color-scheme-toggle="light"]"#).await;
	host.close().await;
}

/// The scheme toggle of a page of prose is a script's to answer: a click
/// shows the scheme after the one set and asks for no wasm and no worker's
/// page, the browser's chrome with it, the next page arrives in it before it
/// paints, and another tab follows.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_toggle_boots_nothing() {
	const TOGGLE: &str = "[data-color-scheme-toggle]";
	let mut host = serve_site().await;
	host.load("/").await;
	host.find("html:not(.light-scheme, .dark-scheme)").await;
	host.evaluate(
		"(() => { const frame = document.createElement('iframe'); \
		 frame.src = '/counter'; document.body.append(frame); return true; })()",
	)
	.await
	.unwrap();
	for (scheme, tints) in [("light", "all, not all"), ("dark", "not all, all")]
	{
		host.click(TOGGLE).await.unwrap();
		host.find(&format!("html.{scheme}-scheme")).await;
		host.find(&format!(r#"[title="Color scheme: {scheme}"]"#))
			.await;
		host.evaluate(
			"[...document.querySelectorAll('meta[name=\"theme-color\"]')]\
			 .map((meta) => meta.media).join(', ')",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq(tints);
		BrowserHost::poll_work(async || {
			let shown = host
				.evaluate(&format!(
					"!!document.querySelector('iframe').contentDocument\
					 ?.querySelector('html.{scheme}-scheme')"
				))
				.await?;
			Ok(match shown == Value::Bool(true) {
				true => core::ops::ControlFlow::Break(()),
				false => core::ops::ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
	}
	host.quiesce().await;
	// the class is the head's to set, before a body is parsed
	host.load("/counter").await;
	host.find("html.dark-scheme").await;
	host.click(TOGGLE).await.unwrap();
	host.find("html:not(.light-scheme, .dark-scheme)").await;
	host.quiesce().await;
	host.origin_requests()
		.into_iter()
		.filter(|path| path.contains(".wasm"))
		.collect::<Vec<_>>()
		.xpect_empty();
	host.is_marked(RecordsMark::NAME).await.xpect_false();
	host.close().await;
}

/// With scripts disabled a page wears the scheme its system prefers, its code
/// blocks included.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn without_scripts_a_page_follows_the_system() {
	// how light the page and the first words of its code are drawn
	let lightness = async |preferred: u8| {
		let mut host = BrowserHost::serve_with(
			ExampleStore::disk(ENTRY_DIR),
			"main.bsx",
			"serve",
			NewSessionOptions::default().with_extra_args(vec![format!(
				"--blink-settings=scriptEnabled=false,\
				 preferredColorScheme={preferred}"
			)]),
		)
		.await;
		host.load("/about/styling").await;
		host.find("pre span").await;
		let drawn = host
			.evaluate(
				"(() => { \
				 const light = (el, property) => getComputedStyle(el)[property]\
				 .match(/[\\d.]+/g).slice(0, 3).reduce((sum, part) => sum + Number(part), 0); \
				 return [light(document.body, 'backgroundColor'), \
				 light(document.querySelector('pre'), 'color')].join(); })()",
			)
			.await
			.unwrap();
		host.close().await;
		drawn
			.as_str()
			.unwrap()
			.split(',')
			.map(|part| part.parse::<f64>().unwrap())
			.collect::<Vec<_>>()
	};
	// the browser's own names, dark then light
	let (dark, light) = (lightness(0).await, lightness(1).await);
	(dark[0] < light[0]).xpect_true();
	(dark[1] > light[1]).xpect_true();
}

/// No route of the site boots anything on load, each holding its loader, from
/// the one layout. The page a user may have written on is adopted with nothing
/// replaced or patched, and the served chrome keeps working through the boot
/// (the sidebar's menu button binds its own script to the served node, which
/// adoption keeps).
#[beet_core::test(timeout_ms = 600_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn every_route_adopts_untouched() {
	let mut host = serve_site().await;
	let routes = routes().await;
	routes.len().xpect_greater_than(3);
	for route in &routes {
		host.load(route).await;
		host.boots_on_load().await.xpect_false();
	}
	// the served menu button's own script survives the boot: a click still
	// flips the rail
	host.load("/counter").await;
	host.boot().await.xpect_true();
	host.painted_clean("/counter").await;
	let rail = host.find("#sidebar").await;
	let hidden = rail.get_attribute("aria-hidden").await.unwrap();
	host.click("#menu-button").await.unwrap();
	let flipped = match hidden.as_deref() {
		Some("true") => "false",
		_ => "true",
	};
	rail.xpect_attr("aria-hidden", flipped).await;
	host.close().await;
}

/// A tab keeps the policy of the page it loaded, so a booted tab follows a
/// link in place while that policy covers the next page, and has the browser
/// load one reaching further: a post shows avatars from a host the counter
/// never needs.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn a_link_reaching_further_loads_its_page() {
	const AVATARS: &str = "https://cdn.bsky.app";
	// a mark on the tab's document, gone once another is loaded
	const MARKED: &str = "globalThis.followedInPlace === true";
	let mut host = serve_site().await;
	host.load("/counter").await;
	host.boot().await.xpect_true();
	host.painted("/counter").await;
	host.evaluate("globalThis.followedInPlace = true")
		.await
		.unwrap();

	follow(&host, "/recipes").await;
	host.console_until("dom host landed /recipes").await;
	until(&host, "location.pathname === '/recipes'").await;
	until(&host, MARKED).await;
	policy(&host).await.xnot().xpect_contains(AVATARS);

	follow(&host, "/blog").await;
	until(
		&host,
		&format!("location.pathname === '/blog' && !({MARKED})"),
	)
	.await;
	host.find_text("The Beetmania Almanac").await;
	policy(&host).await.xpect_contains(AVATARS);
	host.close().await;
}

/// Click the page's link to `path`.
async fn follow(host: &BrowserHost, path: &str) {
	host.evaluate(&format!(
		"(() => {{ const link = document.querySelector('a[href=\"{path}\"]'); \
		 link?.click(); return !!link; }})()"
	))
	.await
	.unwrap()
	.xpect_eq(Value::Bool(true));
}

/// Wait until the script `expr` holds, one asked between two documents asked
/// again.
async fn until(host: &BrowserHost, expr: &str) {
	BrowserHost::poll_work(async || {
		Ok(match host.evaluate(expr).await {
			Ok(Value::Bool(true)) => core::ops::ControlFlow::Break(()),
			_ => core::ops::ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap_or_else(|err| panic!("never held: {expr}: {err}"));
}

/// The policy the site answers the tab's page with.
async fn policy(host: &BrowserHost) -> String {
	host.evaluate(
		"fetch(location.pathname, { headers: { accept: 'text/html' } })\
		 .then((page) => page.headers.get('content-security-policy') ?? '')",
	)
	.await
	.unwrap()
	.as_str()
	.unwrap()
	.to_string()
}
