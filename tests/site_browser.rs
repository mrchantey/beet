//! The browser half of the deploy skill's client verification (check `b`),
//! the in-house replacement for the retired playwright `verify_client.js`:
//! drive the live site through the webdriver, fail on any client error, and
//! prove the counter page's first paint and its click round trip through the
//! runtime it boots, the logo designer's controls, the palette editor's
//! stored key (the inspector aimed at the site's theme), the header logo
//! following the page's tone variables, the home
//! page's visit count, in-page navigability, stage-specific visibility of the
//! unlisted docs, asset store topology and the desktop and mobile layouts.
//!
//! The counter and the color schemes page boot the site's runtime on load;
//! `tests/site.rs` holds the in-process suite proving their adoption and that
//! every other page boots only on intent.
//!
//! Three collectors gate the whole run, attached before the first navigation
//! so nothing slips past: console errors (which include uncaught exceptions,
//! the `crypto.randomUUID` production-miss lesson), 4xx/5xx responses (a
//! failed favicon raises no console error), and the request log.
//!
//! `BEET_BASE_URL` selects the server. Set `BEET_STAGE` to the server's stage
//! so the test checks the right navigation visibility.
//!
//! ```sh
//! cargo run -p beet-cli -- --entry=site --stage=prod --service-access=local serve --server=http
//! BEET_STAGE=prod BEET_BASE_URL=http://localhost:8337 cargo test --test site_browser \
//!   --features router,json,testing,webdriver -- --include-ignored
//! ```
beet::test_main!();

use beet::net::prelude::webdriver::*;
use beet::prelude::*;
use core::time::Duration;

#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest"]
async fn verifies_client() {
	let Ok(base) = env_ext::var("BEET_BASE_URL") else {
		warn!("BEET_BASE_URL unset, skipping the site browser verification");
		return;
	};
	let base = base.trim_end_matches('/').to_string();
	// fixed ports above the per-test smoketest ranges
	let mut page = Browser::new_with(
		Client::default()
			.with_driver_port(8394)
			.with_websocket_port(8395),
	)
	.await
	.unwrap();
	let console = page.console().await.unwrap();
	let responses = page.responses().await.unwrap();
	// desktop viewport: the headless default (800x600) collapses the
	// sidebar into a drawer, hiding every nav link from hit-testing
	page.set_viewport(1280, 800).await.unwrap();

	// the counter page's first paint: the `$record:count=0` init reaches the
	// served html, and the buttons it declares are there to be found
	page.navigate(&format!("{base}/docs/design/counter"))
		.await
		.unwrap();
	cross_log!("stage: counter page loaded");
	// the sentence, since the locator is an exact innerText match
	page.find_text("You have clicked 0 times.").await;
	page.find_text("Less").await;
	until_booted(&mut page).await;
	cross_log!("stage: counter booted");
	// the round trip: a click runs the button's script, the count
	// repainting in place
	page.find_text("More").await.click().await.unwrap();
	page.find_text("You have clicked 1 times.").await;
	page.find_text("More").await.click().await.unwrap();
	page.find_text("You have clicked 2 times.").await;
	page.find_text("Less").await.click().await.unwrap();
	page.find_text("You have clicked 1 times.").await;

	cross_log!("stage: counter done");
	verify_logo_designer(&mut page, &base).await;
	cross_log!("stage: logo designer done");
	verify_palette_editor(&mut page, &base).await;
	cross_log!("stage: palette editor done");
	verify_inline_logo(&mut page, &base).await;
	cross_log!("stage: inline logo done");
	verify_visit_count(&mut page, &base).await;

	// in-page navigability: the site's own links reach the blog and a post
	// (proves navigation, not just direct loads)
	cross_log!("stage: visit count done");
	// `Page::click` re-queries on staleness: the client-side router
	// re-renders the page, invalidating held node references
	page.navigate(&format!("{base}{TALK}")).await.unwrap();
	verify_presentation_videos(&mut page).await;
	page.navigate(&base).await.unwrap();
	page.click("a[href='/blog']").await.unwrap();
	page.xpect_url(&format!("{base}/blog")).await;
	page.click("a[href='/blog/bevys-five-and-beets-alive']")
		.await
		.unwrap();
	page.xpect_url(&format!("{base}/blog/bevys-five-and-beets-alive"))
		.await;

	// Unlisted docs are browsable in preview only, and never indexed.
	cross_log!("stage: in-page nav done");
	page.navigate(&base).await.unwrap();
	let visible_docs = page
		.evaluate_value(
			r#"[...document.querySelectorAll("a[href^='/docs']")]
				.filter(link => link.getClientRects().length > 0).length"#,
		)
		.await
		.unwrap()
		.as_u64()
		.unwrap();
	(visible_docs == 0).xpect_eq(BootstrapConfig::get().is_prod());
	page.evaluate_value(
		r#"fetch('/sitemap.xml').then(res => res.text()).then(text => text.includes('/docs'))"#,
	)
	.await
	.unwrap()
	.as_bool()
	.unwrap()
	.xpect_false();
	page.navigate(&format!("{base}/docs")).await.unwrap();
	page.evaluate_value(
		r#"document.querySelector('meta[name=robots]')?.content ?? null"#,
	)
	.await
	.unwrap()
	.as_str()
	.unwrap()
	.xpect_eq("noindex");

	// the beacon runs on content pages, where the client error class
	// was originally reported
	cross_log!("stage: unlisted docs done");
	for path in ["/blog", "/blog/bevys-five-and-beets-alive"] {
		page.navigate(&format!("{base}{path}")).await.unwrap();
		page.find("body").await;
	}

	// asset sweep on a page that carries an image: every `/assets/`
	// reference fetches 200 through the page itself (a private bucket
	// handing out public urls turns each into a redirect to a 403)
	cross_log!("stage: blog pages done");
	page.navigate(&format!("{base}/blog/folk-technology"))
		.await
		.unwrap();
	let statuses = page
		.evaluate_value(
			r#"Promise.all(
				[...document.querySelectorAll('img[src],script[src],source[src],link[href]')]
					.map(el => el.src || el.href)
					.filter(url => url.includes('/assets/'))
					.map(async url => `${(await fetch(url)).status} ${url}`)
			)"#,
		)
		.await
		.unwrap();
	statuses
		.as_list()
		.unwrap()
		.iter()
		.filter(|entry| !entry.as_str().unwrap_or_default().starts_with("200 "))
		.collect::<Vec<_>>()
		.xpect_empty();

	cross_log!("stage: asset sweep done");

	// desktop layout: every table stays inside the page's measure column, a
	// table page's sidebar rail is exactly as wide as a prose page's, ie no
	// content widens the row around it, and every color swatch grows to hold
	// its wrapped label in the same type as its siblings. 1280 is inside the
	// rail's shrink range, 1920 past the column's measure cap.
	let mut layout_faults = Vec::new();
	for width in [1280, 1920] {
		page.set_viewport(width, 800).await.unwrap();
		page.navigate(&format!("{base}/docs/design/color_schemes"))
			.await
			.unwrap();
		page.find("main h1").await;
		let swatch_faults = page
			.evaluate_value(
				r#"(() => {
					const swatches = [...document.querySelectorAll('.color-box')];
					const size = swatch => getComputedStyle(swatch).fontSize;
					const expected = size(swatches[0]);
					return swatches.flatMap(swatch => {
						const label = swatch.textContent.trim();
						const faults = [];
						if (swatch.scrollHeight > swatch.clientHeight + 1)
							faults.push(`${label} overflows its box`);
						if (size(swatch) !== expected)
							faults.push(`${label} is ${size(swatch)}, not ${expected}`);
						return faults;
					});
				})()"#,
			)
			.await
			.unwrap();
		layout_faults.extend(
			swatch_faults
				.as_list()
				.unwrap()
				.iter()
				.filter_map(|fault| fault.as_str().ok())
				.map(|fault| format!("{width}px color swatch {fault}")),
		);
		let prose =
			DesktopLayout::measure(&mut page, &base, "/docs/about").await;
		for path in ["/docs/design/table", "/docs/crates", "/docs/secrets"] {
			let layout = DesktopLayout::measure(&mut page, &base, path).await;
			if layout.sidebar != prose.sidebar {
				layout_faults.push(format!(
					"{width}px {path}: sidebar {} != prose sidebar {}",
					layout.sidebar, prose.sidebar
				));
			}
			layout_faults.extend(
				layout
					.escapes
					.into_iter()
					.map(|escape| format!("{width}px {path}: {escape}")),
			);
		}
	}
	layout_faults.xpect_empty();

	// mobile layout: no horizontal overflow at phone widths (the matcher
	// prints the offending elements on failure), and the opened sidebar
	// drawer overlays the content rather than squeezing it into overflow
	cross_log!("stage: desktop layout done");
	for width in [375, 320] {
		page.set_viewport(width, 812).await.unwrap();
		for path in [
			"/",
			"/blog",
			"/blog/bevys-five-and-beets-alive",
			TALK,
			"/docs/design/logo",
			"/docs/design/inputs",
		] {
			page.navigate(&format!("{base}{path}")).await.unwrap();
			page.find("body").await;
			page.xpect_no_horizontal_overflow().await;
			if path == TALK {
				verify_presentation_videos(&mut page).await;
			}
			// open the drawer: still no overflow with the rail overlaid
			page.find("#menu-button").await.click().await.unwrap();
			page.find("#sidebar")
				.await
				.xpect_attr("aria-hidden", "false")
				.await;
			page.xpect_no_horizontal_overflow().await;
		}
	}

	// let straggler beacons and responses land before judging
	cross_log!("stage: viewports done");
	time_ext::sleep(Duration::from_millis(500)).await;
	console
		.drain()
		.into_iter()
		.filter(|entry| entry.is_error())
		.map(|entry| entry.text)
		.collect::<Vec<_>>()
		.xpect_empty();
	responses
		.drain()
		.into_iter()
		.filter(|response| response.is_error())
		.map(|response| format!("{} {}", response.status, response.url))
		.collect::<Vec<_>>()
		.xpect_empty();

	page.kill().await.unwrap();
}

/// The home page's visit count: the served html carries its fallback and
/// the page stays edge-cacheable, the count its own load committed replaces
/// the fallback in a line of the same height, a reload shows a strictly
/// greater one, and a record is never stored.
async fn verify_visit_count(page: &mut Browser, base: &str) {
	let island = "document.querySelector('beet-island[name=visits]')";
	// the count the current load committed, once it has replaced the fallback
	let read = async |page: &mut Browser| -> u64 {
		page.find("beet-island[name=visits]")
			.await
			.xpect_contains_text("and counting")
			.await;
		// the count's own element, since the island leads with its styles
		page.find("beet-island[name=visits] span")
			.await
			.text_content()
			.await
			.unwrap()
			.unwrap_or_default()
			.trim()
			.split(' ')
			.next()
			.unwrap()
			.parse()
			.unwrap()
	};
	page.navigate(base).await.unwrap();
	let first = read(page).await;
	page.navigate(base).await.unwrap();
	let second = read(page).await;
	(second > first).xpect_true();
	// the fallback and the count are one line of the same type
	page.evaluate_value(&format!(
		"(() => {{
			const shown = {island}.querySelector('p');
			const fallback = document.createElement('p');
			fallback.className = shown.className;
			fallback.textContent = 'Every visit counts.';
			shown.after(fallback);
			const height = (el) => el.getBoundingClientRect().height;
			const same = height(fallback) === height(shown);
			fallback.remove();
			return same;
		}})()"
	))
	.await
	.unwrap()
	.as_bool()
	.unwrap()
	.xpect_true();
	let headers = page
		.evaluate_value(
			r#"Promise.all([
				fetch('/', { cache: 'no-store' }).then(async res => [res.headers.get('cache-control'), await res.text()]),
				fetch('/xrpc/org.beet.records.changeRecord?collection=org.beet.visits&rkey=self', {
					method: 'POST',
					cache: 'no-store',
					headers: { 'content-type': 'application/json' },
					body: JSON.stringify({
						ops: [{ verb: 'increment', field: 'count', by: 1 }],
						page: '/',
						token: crypto.randomUUID(),
					}),
				}).then(res => [String(res.status), res.headers.get('cache-control')]),
			])"#,
		)
		.await
		.unwrap()
		.to_json_string();
	headers
		.xpect_contains("s-maxage")
		.xpect_contains("Every visit counts.")
		.xpect_contains(r#"["200","no-cache, no-store, must-revalidate"]"#);
}

/// A talk, whose page opens with its video.
const TALK: &str = "/presentations/tool-engines";

/// Each video in the page's `main` is a centered 16:9 block, as wide as its
/// column up to 30rem.
async fn verify_presentation_videos(page: &mut Browser) {
	page.evaluate_value(
		r#"(() => {
			const frames = [...document.querySelectorAll('main iframe[src]')];
			const cap = 30 * parseFloat(getComputedStyle(document.documentElement).fontSize);
			if (!frames.length) return ['no presentation videos'];
			return frames.flatMap(frame => {
				const parent = frame.parentElement;
				const style = getComputedStyle(parent);
				const left = parent.getBoundingClientRect().left + parent.clientLeft + parseFloat(style.paddingLeft);
				const width = parent.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
				const box = frame.getBoundingClientRect();
				const faults = [];
				if (Math.abs(box.width - Math.min(width, cap)) > 1)
					faults.push(`${frame.src}: ${box.width}px wide in a ${width}px column`);
				if (Math.abs(box.left + box.width / 2 - (left + width / 2)) > 1)
					faults.push(`${frame.src}: not centered`);
				if (Math.abs(box.height - box.width * 9 / 16) > 1)
					faults.push(`${frame.src}: ${box.width}×${box.height} is not 16:9`);
				return faults;
			});
		})()"#,
	)
	.await
	.unwrap()
	.as_list()
	.unwrap()
	.xpect_empty();
}

/// The logo designer builds its controls from the page's prototypes, lays
/// each knob out as one row, and redraws when a knob or its value changes.
async fn verify_logo_designer(page: &mut Page, base: &str) {
	page.navigate(&format!("{base}/docs/design/logo"))
		.await
		.unwrap();
	page.find("#logo-knob-gap").await;
	page.evaluate_value(
		r#"(async () => {
			const faults = [];
			// a redraw lands once the theme tones resolve
			const settle = () => new Promise(resolve => setTimeout(resolve, 100));
			const preview = () => document.querySelector('#logo-preview').innerHTML;
			const range = document.querySelector('#logo-knob-gap');
			const value = range.parentElement.querySelector('input[type=number]');
			// a prototype's own marker never reaches a clone
			if (document.querySelectorAll('#logo-controls [data-prototype]').length)
				faults.push('a clone kept its data-prototype');
			// label, range and value share one row
			const row = [range.labels[0], range, value].map(el => el.getBoundingClientRect());
			if (row.some(rect => rect.bottom < row[1].top || rect.top > row[1].bottom))
				faults.push('the gap knob is not one row');
			// dragging the range redraws and moves the value
			const before = preview();
			range.value = 0.3;
			range.dispatchEvent(new Event('input'));
			await settle();
			if (preview() === before) faults.push('the range did not redraw');
			if (value.value !== '0.3') faults.push(`the value reads ${value.value}`);
			// typing the value moves the range
			value.value = 0.1;
			value.dispatchEvent(new Event('input'));
			await settle();
			if (range.value !== '0.1') faults.push(`the range reads ${range.value}`);
			// an edit that is not an object is flagged, not loaded
			const changed = document.querySelector('#logo-changed');
			changed.value = '[';
			changed.dispatchEvent(new Event('input'));
			if (document.querySelector('#logo-changed-error').hidden)
				faults.push('invalid json was not flagged');
			changed.dispatchEvent(new Event('blur'));
			return faults;
		})()"#,
	)
	.await
	.unwrap()
	.as_list()
	.unwrap()
	.iter()
	.filter_map(|fault| fault.as_str().ok().map(str::to_string))
	.collect::<Vec<_>>()
	.xpect_empty();
}

/// Wait until the page's runtime has booted: the world takes the pre-boot
/// queue once it has adopted the page, a 15 MB module on a cold cache.
async fn until_booted(page: &mut Page) {
	poll_ext::poll_async_with(
		async || {
			Ok(
				match page
					.evaluate_value(&format!("!globalThis.{}", PreBoot::GLOBAL))
					.await?
					.as_bool()?
				{
					true => core::ops::ControlFlow::Break(()),
					false => core::ops::ControlFlow::Continue(()),
				},
			)
		},
		Duration::from_secs(120),
		Duration::from_millis(250),
	)
	.await
	.unwrap();
}

/// The palette editor, the inspector aimed at the site's theme: a changed
/// key recolors the page through the tone variables it moves, and the header
/// logo with it, whose fills are in-between tones no rule names; the change
/// survives a reload, and the reset of the whole restores the server's
/// tones, leaving the browser as found.
async fn verify_palette_editor(page: &mut Page, base: &str) {
	let url = format!("{base}/docs/design/color_schemes");
	// the page's secondary tone, once `changed` says it moved from `from`
	let variable = ThemeTones::variable(ThemePalette::Secondary, 40);
	let tone = format!(
		r#"const tone = () => getComputedStyle(document.documentElement)
		.getPropertyValue('{variable}').trim();
	const until = async (changed) => {{
		for (let i = 0; i < 100 && !changed(tone()); i++)
			await new Promise(resolve => setTimeout(resolve, 100));
		return tone();
	}};"#
	);
	page.navigate(&url).await.unwrap();
	// the inspector, whose `Applies to` label holds its select's options too,
	// so no exact text match finds it
	page.find(".scene-inspector").await;
	until_booted(page).await;
	let server = page
		.evaluate_value(&format!(
			r#"(async () => {{
				{tone}
				const logo = () => getComputedStyle(
					document.querySelector('header svg.beet-logo-light [id$="-stem"]')
				).fill;
				const server = tone();
				const logoBefore = logo();
				const input = [...document.querySelectorAll('input[type=color]')]
					.find(input => input.value === '#f028a8');
				input.value = '#0000ff';
				input.dispatchEvent(new Event('input', {{ bubbles: true }}));
				input.dispatchEvent(new Event('change', {{ bubbles: true }}));
				const changed = await until(now => now !== server);
				return [server, changed, logoBefore, logo()];
			}})()"#
		))
		.await
		.unwrap();
	let server = server.as_list().unwrap();
	let (original, changed) = (
		server[0].as_str().unwrap().to_string(),
		server[1].as_str().unwrap().to_string(),
	);
	original.is_empty().xpect_false();
	changed.xref().xpect_not_eq(original.clone());
	// the logo's secondary fill follows the changed key
	server[3]
		.as_str()
		.unwrap()
		.xpect_not_eq(server[2].as_str().unwrap());
	// stored, so the reloaded page paints the user's tone
	page.navigate(&url).await.unwrap();
	page.find(".scene-inspector").await;
	page.evaluate_value(&format!(
		r#"(async () => {{
			{tone}
			return await until(now => now === {changed:?});
		}})()"#
	))
	.await
	.unwrap()
	.as_str()
	.unwrap()
	.xpect_eq(changed.as_str());
	// the reset restores the server's tones, leaving the browser as found
	until_booted(page).await;
	page.evaluate_value(&format!(
		r#"(async () => {{
			{tone}
			[...document.querySelectorAll('button')]
				.find(button => button.innerText.trim() === 'Reset all')
				.click();
			return await until(now => now === {original:?});
		}})()"#
	))
	.await
	.unwrap()
	.as_str()
	.unwrap()
	.xpect_eq(original.as_str());
}

/// The header logo is drawn inline: in the server's theme its fills show
/// the published file's literal colors, the tones the page declares for it
/// being the server's own, a tone variable declared on `:root` recolors it,
/// and its ids are unique on the page.
async fn verify_inline_logo(page: &mut Page, base: &str) {
	page.navigate(&format!("{base}/?color-scheme=light"))
		.await
		.unwrap();
	page.find("header svg.beet-logo-light").await;
	page.evaluate_value(
		r#"(async () => {
			const faults = [];
			const left = () => document.querySelector('header svg.beet-logo-light [id$="-beet-left"]');
			const fill = () => getComputedStyle(left()).fill;
			// the published file's literal fill, as the browser computes a hex
			const published = await fetch('/assets/logo/logo-light.svg').then(res => res.text());
			const hex = published.match(/id="beet-left"[^>]*fill="(#[0-9A-Fa-f]{6})"/)[1];
			const probe = document.createElement('div');
			probe.style.color = hex;
			document.body.append(probe);
			const literal = getComputedStyle(probe).color;
			probe.remove();
			if (fill() !== literal) faults.push(`unset fill ${fill()} is not the published ${literal}`);
			// the variable the fill names, declared on the root
			const variable = left().getAttribute('style').match(/var\((--org-beet-ui-themeTones-[a-z_]+-\d+),/)[1];
			document.documentElement.style.setProperty(variable, 'rgb(255, 0, 0)');
			if (fill() !== 'rgb(255, 0, 0)') faults.push(`declared ${variable} left the fill ${fill()}`);
			document.documentElement.style.removeProperty(variable);
			// every id on the page is unique, both schemes' logos included
			const ids = [...document.querySelectorAll('[id]')].map(el => el.id);
			const repeated = ids.filter((id, i) => ids.indexOf(id) !== i);
			if (repeated.length) faults.push(`repeated ids: ${repeated.join(', ')}`);
			return faults;
		})()"#,
	)
	.await
	.unwrap()
	.as_list()
	.unwrap()
	.iter()
	.filter_map(|fault| fault.as_str().ok().map(str::to_string))
	.collect::<Vec<_>>()
	.xpect_empty();
}

/// The desktop layout facts a page is judged by.
struct DesktopLayout {
	/// The sidebar rail's width in px.
	sidebar: f64,
	/// Each table whose visible box (its scroll wrapper) escapes the page's
	/// measure column, the extent of its `h1`.
	escapes: Vec<String>,
}

impl DesktopLayout {
	/// Navigate to `path` and measure its layout.
	async fn measure(page: &mut Page, base: &str, path: &str) -> Self {
		page.navigate(&format!("{base}{path}")).await.unwrap();
		page.find("main h1").await;
		let layout = page
			.evaluate_value(
				r#"(() => {
					const column = document.querySelector('main h1').getBoundingClientRect();
					return {
						sidebar: document.querySelector('#sidebar').getBoundingClientRect().width,
						escapes: [...document.querySelectorAll('main table')]
							.map(table => (table.closest('.table-scroll') ?? table).getBoundingClientRect())
							.filter(rect => rect.left < column.left - 0.5 || rect.right > column.right + 0.5)
							.map(rect => `table ${rect.left}..${rect.right} escapes column ${column.left}..${column.right}`),
					};
				})()"#,
			)
			.await
			.unwrap();
		Self {
			sidebar: layout["sidebar"].as_f64().unwrap(),
			escapes: layout["escapes"]
				.as_list()
				.unwrap()
				.iter()
				.map(|escape| escape.as_str().unwrap().to_string())
				.collect(),
		}
	}
}
