//! Live reload round-tripped through a real browser: a [`PageHarness`] serves a
//! watched on-disk site shaped like `site/` (a `main.bsx` entry themed by a `Theme`,
//! a `templates/` folder holding the layout document and the `<Rule>` styles,
//! a `routes/` folder of markdown), the browser opens it, the test edits the files,
//! and the page's [`ClientIoScript`] reloads into the edited content with no
//! navigation from the test, hearing the store change over `/__client_io`.
//!
//! Every edit takes the one path a `beet --watch` launch runs
//! ([`entry_build::load_launch`]): the package compiles again and every use
//! of what changed reloads. A page and the per-request `Layout.bsx` are the
//! next request's, `Styles.bsx` reloads its use under the entry, and an edit
//! to the entry's `Theme` reloads the entry itself, its server closing and
//! rebinding. A page whose runtime has booted in the tab is never reloaded:
//! the runtime hears the change on its own channel, compiles the package
//! again in the tab and repaints in place.
//!
//! Run: chromedriver + chromium on PATH, then
//! ```sh
//! just test-live-reload-browser   # builds beet-ui.wasm, then runs this
//! ```
beet::test_main!();

use beet::net::prelude::webdriver::*;
use beet::prelude::*;

/// The entry document, the site's `main.bsx` in miniature: the server owns the
/// boot, the router wraps every route in the `templates/Layout.bsx` document
/// and serves the `/__client_io` channel the page joins, and the entry
/// instantiates `templates/Styles.bsx`.
fn main_bsx(port: u16, primary: &str) -> String {
	format!(
		r#"<CallOnReady {{HttpServer{{port:{port}, canonical:false}}}}>
<Router {{(Layout(Document("templates/Layout.bsx")), Theme{{color:"{primary}", primary:"{primary}"}})}}>
	<RuntimeConfig title="Live"/>
	<Instance document="templates/Styles.bsx"/>
	<ClientIoRoute/>
	<RoutesFolder src="routes"/>
</Router>
</CallOnReady>"#
	)
}

/// The document layout wrapping every route: the page shell (which injects
/// the channel script) around the page body, with a marked footer.
fn layout_bsx(footer: &str) -> String {
	format!(
		r#"<PageShell flow=ShellFlow::Document><main><slot/></main><footer><p>{footer}</p></footer></PageShell>"#
	)
}

/// The site's named rules: the `.probe` swatch's literal fill.
fn styles_bsx(probe_fill: &str) -> String {
	format!(r#"<Rule class="probe" background-color="{probe_fill}"/>"#)
}

/// The home page: a swatch the styles paint, and a line of body text.
fn index_md(body: &str) -> String {
	format!("# Home\n\n<div class=\"probe\">swatch</div>\n\n{body}")
}

/// The entry booting itself in the tab: it publishes its package at
/// `/package` and the wasm runtime at `/runtime`, and the shell's `<Wasm/>`
/// boots the same entry under `--server=dom` at once, the policy its router
/// places. Each page load records
/// a visit, so a case sees which loads the tab announces.
fn runtime_bsx(port: u16) -> String {
	format!(
		r#"<Package name="site" version="0.1.0">
	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
</Package>
<CallOnReady {{(HttpServer{{port:{port}, canonical:false}}, DomServer)}}>
<InMemoryTableStore {{PackageTableStore}}/>
<Collection name="org.beet.visits" owner="package" key="literal:self" read="anyone"><CounterField name="count" increment="anyone"/></Collection>
<Router {{(Layout(Document("templates/Shell.bsx")), BootPolicy::Immediate)}}>
	<Route path="package" {{ServePackage}}/>
	<ServeRuntimes/>
	<ClientIoRoute/>
	<ServerIslands/>
	<ServeRecords/>
	<RoutesFolder src="routes"/>
</Router>
</CallOnReady>"#
	)
}

/// The runtime fixture's document shell, recording each page load.
const SHELL_BSX: &str = r#"<PageShell>
	<Wasm package="/package" server="dom" slot="head"/>
	<slot/>
	<VisitRecorder/>
</PageShell>"#;

/// How many page-load records this document has sent.
async fn records_sent(page: &Page) -> usize {
	page.evaluate(
		"performance.getEntriesByType('resource').filter((entry) => entry.name.includes('/xrpc/org.beet.records.changeRecord?')).length",
	)
	.await
	.unwrap()
	.as_i64()
	.unwrap() as usize
}

/// The wasm runtime the runtime fixture's page boots, built by
/// `just build-wasm-ui`.
const RUNTIME_FILES: &[&str] = &["main.wasm", "main.js"];

/// A site fixture in a fresh system temp dir, outside the workspace, whose
/// `.gitignore` would leave a fixture under `target/` out of its package.
///
/// The entry declares a fixed port rather than `port=0`: an edit to the
/// entry reloads it and its server rebinds, and the browser's origin must
/// survive that.
struct SiteFixture {
	dir: TempDir,
	port: u16,
}

impl SiteFixture {
	fn new() -> Self {
		let fixture = Self {
			dir: TempDir::new().unwrap(),
			port: HttpServer::free_port().unwrap(),
		};
		fixture.write("main.bsx", main_bsx(fixture.port, "#006c4f"));
		fixture.write("templates/Layout.bsx", layout_bsx("footer one"));
		fixture.write("templates/Styles.bsx", styles_bsx("#ff0000"));
		fixture.write("routes/index.md", index_md("first paint"));
		fixture
	}

	/// A site whose page boots its own entry in the tab, the runtime copied
	/// in from the build output.
	fn runtime() -> Self {
		let fixture = Self {
			dir: TempDir::new().unwrap(),
			port: HttpServer::free_port().unwrap(),
		};
		fixture.write("main.bsx", runtime_bsx(fixture.port));
		fixture.write("templates/Shell.bsx", SHELL_BSX.to_string());
		fixture.write("routes/index.md", index_md("first paint"));
		let dir = "runtime/beet-ui/browser";
		let built = fs_ext::workspace_root().join("examples/ui").join(dir);
		for file in RUNTIME_FILES {
			fs_ext::copy(built.join(file), fixture.dir.join(dir).join(file))
				.unwrap_or_else(|err| {
					panic!("no `{file}`, run `just build-wasm-ui`: {err}")
				});
		}
		fixture
	}

	/// Write (or overwrite) a site file, the edit under test.
	fn write(&self, rel: &str, content: String) {
		fs_ext::write(self.dir.join(rel), content).unwrap();
	}

	/// Serve the fixture exactly as `beet --entry=<dir> --watch` does: the
	/// entry resolves through its own fs package store and loads through the
	/// launch path watching its directory, so its declared `<HttpServer>`
	/// boots on [`Self::port`] and an edit to the entry rebinds it.
	async fn serve(&self) -> PageHarness {
		let dir = self.dir.to_string();
		let page = PageHarness::serve_app(move |app| {
			app.add_plugins(RouterPlugin);
			app.world_mut().run_async_local(async move |world| {
				let resolved =
					entry_build::resolve_entry_path(None, None, &dir).await?;
				entry_build::load_launch(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					true,
					&[],
				)
				.await
				.map(|_| ())
			});
		})
		.await
		.unwrap();
		// pin the scheme so the theme's tones resolve the same on every host
		page.goto("/?color-scheme=light").await.unwrap();
		page
	}
}

/// The computed background of the `.probe` swatch, eg `rgb(255, 0, 0)`. Errs
/// mid-reload, when there is no document to ask.
async fn probe_fill(page: &Page) -> Result<String> {
	page.evaluate(
		"getComputedStyle(document.querySelector('.probe')).backgroundColor",
	)
	.await?
	.as_str()?
	.to_string()
	.xok()
}

/// Poll `read` until it yields a value other than `previous`, returning it:
/// the reload lands asynchronously (the browser reloads itself), so a value is
/// read until it moves.
async fn until_changed(
	previous: &str,
	read: impl AsyncFn() -> Result<String>,
) -> String {
	poll_ext::poll_async_with(
		async || {
			// a read mid-reload errors (the document torn down) or reads blank
			// (the new document painted before its sheet): keep polling
			match read().await {
				Ok(value) if !value.is_empty() && value != previous => {
					ControlFlow::Break(value)
				}
				_ => ControlFlow::Continue(()),
			}
			.xok()
		},
		Duration::from_secs(20),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap()
}

/// Wait until the tab's runtime follows the site's edits, which it marks the
/// page with once its channel is open.
async fn follows_edits(page: &PageHarness) {
	poll_ext::poll_async_with(
		async || {
			Ok(
				match page
					.evaluate(&format!(
						"document.documentElement.hasAttribute('{}')",
						ClientIoWatch::RUNTIME_ATTRIBUTE
					))
					.await?
					.as_bool()?
				{
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				},
			)
		},
		Duration::from_secs(60),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap();
}

/// A markdown route edit: the fs watcher's `BlobEvent` compiles the package
/// again, the store change reaches the browser over `/__client_io`, and the
/// page reloads itself into the edited body.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest"]
async fn reloads_on_route_edit() {
	let site = SiteFixture::new();
	let page = site.serve().await;
	page.find_text("first paint").await;

	site.write("routes/index.md", index_md("second paint"));
	// the auto-waiting locator polls until the reloaded document paints it
	page.find_text("second paint").await;
	page.find("main")
		.await
		.xpect_not_contains_text("first paint")
		.await;

	page.kill().await.unwrap();
}

/// What is typed in a page with no runtime in it, and where, outlives the
/// reload of an edit to another page, a password left out of it.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest"]
async fn a_reload_keeps_what_is_typed() {
	let site = SiteFixture::new();
	let form = |text: &str| {
		format!(
			"<form><input name=\"title\" value=\"served\"><input name=\"pass\" type=\"password\"><textarea name=\"note\"></textarea></form>\n\n{text}"
		)
	};
	site.write("routes/index.md", form("first paint"));
	let page = site.serve().await;
	page.find_text("first paint").await;
	page.evaluate(
		"(() => { const { title, pass, note } = document.forms[0]; title.value = 'typed'; pass.value = 'secret'; note.value = 'half a th'; note.focus(); note.setSelectionRange(4, 6); window.before = true; })()",
	)
	.await
	.unwrap();
	let left = async || {
		page.evaluate(
			"(() => { const { title, pass, note } = document.forms[0]; return window.before ? '' : [title.value, pass.value, note.value, document.activeElement.name, note.selectionStart, note.selectionEnd].join('|'); })()",
		)
		.await?
		.as_str()?
		.to_string()
		.xok()
	};

	site.write("routes/other.md", "# Other".to_string());
	until_changed("", left)
		.await
		.xpect_eq("typed||half a th|note|4|6");
	// and once more, the text being typed still and not the page's own
	page.evaluate("window.before = true").await.unwrap();
	site.write("routes/index.md", form("second paint"));
	until_changed("", left)
		.await
		.xpect_eq("typed||half a th|note|4|6");

	page.kill().await.unwrap();
}

/// A per-request layout edit (the `Layout.bsx` document): the reloaded page
/// renders through the edited layout.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest"]
async fn reloads_on_layout_edit() {
	let site = SiteFixture::new();
	let page = site.serve().await;
	page.find_text("footer one").await;

	site.write("templates/Layout.bsx", layout_bsx("footer two"));
	page.find_text("footer two").await;

	page.kill().await.unwrap();
}

/// A `<Rule>` color edit in `Styles.bsx` reaches the browser: the entry's use
/// of it reloads, and the swatch paints the new fill with no stale copy of the
/// old rule winning the cascade.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest"]
async fn reloads_on_style_rule_edit() {
	let site = SiteFixture::new();
	let page = site.serve().await;
	probe_fill(&page).await.unwrap().xpect_eq("rgb(255, 0, 0)");

	site.write("templates/Styles.bsx", styles_bsx("#0000ff"));
	until_changed("rgb(255, 0, 0)", async || probe_fill(&page).await)
		.await
		.xpect_eq("rgb(0, 0, 255)");
	// and again, so the second rebuild is as clean as the first
	site.write("templates/Styles.bsx", styles_bsx("#00ff00"));
	until_changed("rgb(0, 0, 255)", async || probe_fill(&page).await)
		.await
		.xpect_eq("rgb(0, 255, 0)");

	page.kill().await.unwrap();
}

/// A `Theme` edit in the entry document reloads the entry itself: the
/// rebuilt scene re-derives the palette tones and the reloaded page's root
/// tone variables agree with the freshly served stylesheet.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest"]
async fn reloads_on_theme_edit() {
	let site = SiteFixture::new();
	let page = site.serve().await;
	let variable = ThemeTones::variable(ThemePalette::Primary, 40);
	let tone = async || {
		page.evaluate(&format!(
			"getComputedStyle(document.documentElement).getPropertyValue('{variable}').trim()",
		))
		.await?
		.as_str()?
		.to_string()
		.xok()
	};
	let before = tone().await.unwrap();
	before.is_empty().xpect_false();

	site.write("main.bsx", main_bsx(site.port, "#1a4fff"));
	let after = until_changed(&before, tone).await;
	// the browser's tone is the one the rebuilt server now bakes
	Request::get(page.route_url("/?color-scheme=light"))
		.send()
		.await
		.unwrap()
		.text()
		.await
		.unwrap()
		.xpect_contains(&format!("{variable}: {after};"));

	page.kill().await.unwrap();
}

/// A runtime booted in the tab follows an edit in place: the store change
/// reaches its own channel, the package compiles again in the tab and the
/// page repaints with no page load, so what the tab held survives it and the
/// load the document recorded is not recorded again.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-ui`"]
async fn a_runtime_follows_an_edit_in_place() {
	let site = SiteFixture::runtime();
	let page = site.serve().await;
	page.find_text("first paint").await;
	follows_edits(&page).await;
	page.evaluate("window.kept = true").await.unwrap();
	BrowserHost::poll_work(async || {
		Ok(match records_sent(&page).await {
			0 => ControlFlow::Continue(()),
			_ => ControlFlow::Break(()),
		})
	})
	.await
	.unwrap();
	records_sent(&page).await.xpect_eq(1);

	site.write("routes/index.md", index_md("second paint"));
	// the package compiles again in the tab first, seconds on a loaded host
	poll_ext::poll_async_with(
		async || {
			Ok(match page.try_find_text("second paint").await {
				Ok(_) => ControlFlow::Break(()),
				Err(_) => ControlFlow::Continue(()),
			})
		},
		Duration::from_secs(30),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap();
	page.evaluate("window.kept === true")
		.await
		.unwrap()
		.as_bool()
		.unwrap()
		.xpect_true();
	// a page load is announced after the repaint settles, so a mistaken one
	// would have been sent by now
	time_ext::sleep(Duration::from_secs(2)).await;
	records_sent(&page).await.xpect_eq(1);

	page.kill().await.unwrap();
}

/// What is typed in a page a runtime builds outlives an edit of that page, which
/// the runtime paints with no page load.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-ui`"]
async fn a_runtime_keeps_what_is_typed() {
	let site = SiteFixture::runtime();
	let form = |text: &str| {
		format!("<form><textarea name=\"note\"></textarea></form>\n\n{text}")
	};
	site.write("routes/index.md", form("first paint"));
	let page = site.serve().await;
	page.find_text("first paint").await;
	follows_edits(&page).await;
	page.evaluate("window.kept = true").await.unwrap();
	BrowserHost::poll_work(async || {
		Ok(match records_sent(&page).await {
			0 => ControlFlow::Continue(()),
			_ => ControlFlow::Break(()),
		})
	})
	.await
	.unwrap();
	page.evaluate(
		"(() => { const note = document.querySelector('textarea'); note.focus(); note.value = 'half a th'; note.dispatchEvent(new Event('input', { bubbles: true })); })()",
	)
	.await
	.unwrap();

	site.write("routes/index.md", form("second paint"));
	until(
		&page,
		"document.body.textContent.includes('second paint') && window.kept === true",
	)
	.await;
	until(
		&page,
		"document.querySelector('textarea').value === 'half a th' && document.activeElement.name === 'note'",
	)
	.await;

	page.kill().await.unwrap();
}

/// An edit reaching past the policy its page was loaded with has the browser
/// load the page again, a policy being the document's for as long as it shows:
/// the new one names the host and blocks nothing the page asks of it. An edit
/// that policy covers repaints in place.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-ui`"]
async fn an_edit_reaching_further_loads_its_page() {
	const HOST: &str = "https://a.example";
	let page_bsx = |body: &str, src: &str| {
		format!(r#"<main><p>{body}</p><img src="{src}"/></main>"#)
	};
	let site = SiteFixture::runtime();
	site.write(
		"main.bsx",
		runtime_bsx(site.port).replace(
			"BootPolicy::Immediate)",
			r#"BootPolicy::Immediate, AllowedHostsPolicy, AllowedHosts{hosts:["a.example"]})"#,
		),
	);
	fs_ext::remove(site.dir.join("routes/index.md")).unwrap();
	site.write("routes/index.bsx", page_bsx("first paint", "/own.png"));
	let page = site.serve().await;
	let policy = async || {
		Request::get(page.route_url("/"))
			.with_header::<header::Accept>(vec![MediaType::Html])
			.send()
			.await
			.unwrap()
			.headers
			.get::<header::ContentSecurityPolicy>()
			.unwrap()
			.unwrap()
			.to_string()
	};
	// what the document is refused, and a mark gone once another is loaded
	let watch = "globalThis.kept = true; globalThis.refused = []; \
	 document.addEventListener('securitypolicyviolation', (ev) => refused.push(ev.blockedURI)); true";
	page.find_text("first paint").await;
	follows_edits(&page).await;
	page.evaluate(watch).await.unwrap();
	policy().await.xnot().xpect_contains(HOST);

	site.write("routes/index.bsx", page_bsx("second paint", "/own.png"));
	until(&page, "document.body.innerText.includes('second paint')").await;
	until(&page, "globalThis.kept === true").await;

	site.write(
		"routes/index.bsx",
		page_bsx("third paint", &format!("{HOST}/new.png")),
	);
	until(
		&page,
		"globalThis.kept === undefined && document.body.innerText.includes('third paint')",
	)
	.await;
	policy().await.xpect_contains(HOST);
	// the policy the tab holds, asked of the tab itself
	page.evaluate(watch).await.unwrap();
	page.evaluate(&format!(
		"new Promise((done) => {{ const img = new Image(); \
		 img.onload = img.onerror = () => done(refused.length); \
		 img.src = '{HOST}/again.png'; document.body.append(img); }})"
	))
	.await
	.unwrap()
	.as_i64()
	.unwrap()
	.xpect_eq(0);

	page.kill().await.unwrap();
}

/// Wait until the script `expr` holds, one asked between two documents asked
/// again.
async fn until(page: &Page, expr: &str) {
	BrowserHost::poll_work(async || {
		Ok(match page.evaluate(expr).await {
			Ok(Value::Bool(true)) => ControlFlow::Break(()),
			_ => ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap_or_else(|err| panic!("never held: {expr}: {err}"));
}
