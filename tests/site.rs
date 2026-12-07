//! The acceptance suite for beet.org, the `site/` package, every shared case
//! run on both surfaces: booted into an in-process terminal over the site's
//! own directory, and served as the binary serves it to a real tab, where a
//! page needing a live world boots the site's declared runtime on the same
//! entry and adopts the served page untouched.
//!
//! The counter is the site's one live page: its buttons run event scripts in
//! QuickJS, the engine the terminal runs them in too, and the count they
//! write repaints in place. Every other page ships no loader, which the
//! browser's sweep over every page the site serves proves, its console and
//! responses free of errors throughout. The site is served as the binary
//! serves it, its package tables the local stand-in its
//! `<DynamoTableBlock/>` binds, so a page's visit records as it does there.
//!
//! Every case compiles the one `site/` directory, so the recipes run them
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
/// The site's one live page.
const COUNTER: &str = "/docs/design/counter";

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

on_every_surface!(the_counter_counts, the_pages_render);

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
		let views = poll_ext::poll_async(async || {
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

	/// The sweep over every page the site serves: only the counter ships a
	/// loader, adopted with nothing replaced or patched, every other page
	/// none at all, and no page that boots hosts a server island, whose
	/// content a booted world would build in the tab.
	#[beet_core::test(timeout_ms = 900_000)]
	#[ignore = "smoketest: needs `just build-wasm-site` + chromedriver"]
	async fn only_the_live_page_ships_a_loader() {
		let paths = terminal().await.page_paths();
		paths.len().xpect_greater_than(20);
		let mut host = browser().await;
		let mut booted = Vec::new();
		for path in &paths {
			host.load(path).await;
			let boots = host
				.evaluate_value(&format!("!!globalThis.{}", PreBoot::GLOBAL))
				.await
				.unwrap()
				.as_bool()
				.unwrap();
			if boots {
				host.painted_clean(path).await;
				host.count_tag("beet-island").await.xpect_eq(0);
				booted.push(path.clone());
			}
		}
		booted.xpect_eq(vec![COUNTER.to_string()]);
		host.close().await;
	}
}
