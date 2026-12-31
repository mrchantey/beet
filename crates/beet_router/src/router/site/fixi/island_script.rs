//! [`IslandScript`]: the browser half of server islands, the vendored fixi
//! library and beet's adapter around it.
use super::IslandControl;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::platform::sync::LazyLock;

/// What a browser runs for a page's beet managed controls
/// ([`IslandControl`]): [fixi](https://github.com/bigskysoftware/fixi), which
/// owns every island request and swap, and beet's adapter, which owns only
/// beet's policy for its own controls (`island_adapter.js`): a request is
/// same origin, accepts html and carries the body beet chooses, never an
/// enclosing form's fields; a response swaps in only when it succeeded, is
/// html and names the island it lands in; anything else keeps what the
/// island shows and says why on the console.
///
/// fixi is vendored unchanged, its version, source, digest and license in
/// `fixi/mod.rs`. The [`ServerIslands`] route serves it from the page's own
/// origin at [`src`](Self::src), immutable, the page's tag naming its integrity so the
/// browser refuses any other bytes.
///
/// A page holding a managed control carries the two tags once, at the end
/// of its body: fixi, deferred, then the [`adapter`](Self::adapter), a file
/// every router answers. A booted tab painting a control on a page that carried
/// none loads the adapter itself (`IslandScript::ensure`, wasm), which then
/// loads fixi and scans the document fixi's own load listener missed.
///
/// The adapter also dispatches one [`PAGE_LOAD`](IslandControl::PAGE_LOAD)
/// as a served document loads, and a booted tab's navigator one per
/// navigation it commits (`IslandScript::dispatch_page_load`, wasm):
/// either is relayed to every control triggered by it, with a fresh token
/// per load in `detail.token`, a control fixi has yet to bind firing once it
/// does.
pub struct IslandScript;

impl IslandScript {
	/// The vendored fixi version.
	pub const VERSION: &'static str = "0.9.4";
	/// Where the vendored bytes came from, unchanged.
	pub const SOURCE: &'static str = "https://raw.githubusercontent.com/bigskysoftware/fixi/refs/tags/0.9.4/fixi.js";
	/// The vendored bytes' subresource integrity, their SHA-256.
	pub const INTEGRITY: &'static str =
		"sha256-rPuE58bCyMrZ37o4bByX4epgBA1bAeTylp7TxOXVh90=";
	/// The vendored library.
	pub const FIXI: &'static str = include_str!("./fixi.js");
	/// The library's segment under [`ServerIsland::PREFIX`], reserved from
	/// island names.
	pub const FILE: &'static str = "fixi.js";
	/// The global the adapter installs under, once per document.
	pub const GLOBAL: &'static str = "beetIslands";

	/// Where a page loads fixi from, versioned so a new version is a new url.
	pub fn src() -> String {
		format!(
			"/{}/{}?v={}",
			ServerIsland::PREFIX,
			Self::FILE,
			Self::VERSION
		)
	}

	/// The adapter, its constants before `island_adapter.js`.
	pub fn adapter() -> BeetFile {
		let body = format!(
			"const GLOBAL={:?};const FIXI_SRC={:?};const FIXI_INTEGRITY={:?};\
			 const HEADER={:?};const PAGE_LOAD={:?};const MANAGED={:?};\
			 const OPTIONAL_TARGET={:?};const TRANSITION={:?};const OPS={:?};\n{}",
			Self::GLOBAL,
			Self::src(),
			Self::INTEGRITY,
			ServerIsland::HEADER,
			IslandControl::PAGE_LOAD,
			IslandControl::MANAGED,
			IslandControl::OPTIONAL_TARGET,
			IslandControl::TRANSITION,
			IslandControl::OPS,
			include_str!("./island_adapter.js"),
		);
		BeetFile::new("island-adapter.js", MediaType::Javascript, body)
	}

	/// The adapter's address.
	pub fn adapter_src() -> SmolStr {
		static SRC: LazyLock<SmolStr> =
			LazyLock::new(|| IslandScript::adapter().src());
		SRC.clone()
	}

	/// The library as the island route answers it, cached for good since
	/// its url names its version.
	pub(crate) fn respond() -> Response {
		Response::ok_body(Self::FIXI, MediaType::Javascript)
			.with_header("cache-control", "public, max-age=31536000, immutable")
	}

	/// The page's two tags, fixi then the adapter.
	pub(crate) fn tags() -> impl Bundle {
		let src = Self::src();
		let integrity = Self::INTEGRITY;
		let adapter = Self::adapter_src();
		rsx! {
			<script src=src integrity=integrity defer data-beet-fixi/>
			<script src=adapter data-beet-islands/>
		}
	}

	/// The adapter's own tag in this document.
	#[cfg(target_arch = "wasm32")]
	const TAG: &'static str = "script[data-beet-islands]";

	/// Whether the adapter has run in this document, whose tag a page painted
	/// since no longer holds.
	#[cfg(target_arch = "wasm32")]
	fn is_installed() -> bool {
		use beet_core::exports::js_sys;
		js_sys::Reflect::has(&js_sys::global(), &Self::GLOBAL.into())
			.unwrap_or_default()
	}

	/// Load the adapter in this document unless it is there or on its way, for
	/// a control a booted tab paints on a page that carried none.
	#[cfg(target_arch = "wasm32")]
	pub fn ensure() {
		if Self::is_installed()
			|| matches!(
				document_ext::document().query_selector(Self::TAG),
				Ok(Some(_))
			) {
			return;
		}
		if let Err(err) = document_ext::add_script_src_to_head(
			&Self::adapter_src(),
		)
		.and_then(|script| script.set_attribute("data-beet-islands", ""))
		{
			warn!("the island script did not install: {err:?}");
		}
	}

	/// Dispatch one [`PAGE_LOAD`](IslandControl::PAGE_LOAD) on the document,
	/// which the adapter relays to the controls it triggers, an adapter still
	/// on its way as it arrives.
	#[cfg(target_arch = "wasm32")]
	pub fn dispatch_page_load() {
		use beet_core::exports::web_sys;
		let document = document_ext::document();
		if !Self::is_installed()
			&& let Ok(Some(script)) = document.query_selector(Self::TAG)
		{
			script.set_attribute("data-page-load", "").ok();
			return;
		}
		match web_sys::Event::new(IslandControl::PAGE_LOAD) {
			Ok(ev) => {
				document.dispatch_event(&ev).ok();
			}
			Err(err) => warn!("no page-load event: {err:?}"),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use base64::Engine;
	use sha2::Digest;

	/// The vendored bytes are the pinned upstream's, unchanged.
	#[beet_core::test]
	fn vendors_the_pinned_bytes() {
		let digest = sha2::Sha256::digest(IslandScript::FIXI.as_bytes());
		format!(
			"sha256-{}",
			base64::engine::general_purpose::STANDARD.encode(digest)
		)
		.xpect_eq(IslandScript::INTEGRITY);
		IslandScript::FIXI.len().xpect_eq(3473);
	}

	/// The adapter is one install per document, from this origin, with the
	/// constants it names.
	#[beet_core::test]
	fn the_adapter_names_its_constants() {
		IslandScript::adapter()
			.body()
			.as_ref()
			.xpect_contains(
				"const FIXI_SRC=\"/_server-islands/fixi.js?v=0.9.4\";",
			)
			.xpect_contains("const HEADER=\"beet-island\";")
			.xpect_contains("const PAGE_LOAD=\"beet:page-load\";")
			.xpect_contains("if (globalThis[GLOBAL]) return;");
	}
}

/// The island script in a real browser over a served fixture: real island
/// pages answered by [`ServerIslands`], and hand written pages of managed
/// controls aimed at fragment routes answering every way a response can go
/// wrong.
///
/// ```sh
/// cargo test -p beet_router --lib --all-features -- --include-ignored --include '*island_script*'
/// ```
#[cfg(all(test, feature = "webdriver", not(target_arch = "wasm32")))]
mod browser_test {
	use super::*;
	use beet_net::prelude::webdriver::*;
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	/// How long a wait for the page polls before it fails.
	const DEADLINE: Duration = Duration::from_secs(10);
	/// How long a case waits before asserting nothing was sent.
	const SETTLE: Duration = Duration::from_millis(600);

	/// A served page holding `body`, ended as the island step ends one.
	fn page(body: &str) -> String {
		format!(
			"<!DOCTYPE html><html><head><title>islands</title></head><body>{body}\
			 <script src=\"{}\" integrity=\"{}\" defer data-beet-fixi></script>\
			 <script src=\"{}\" data-beet-islands></script></body></html>",
			IslandScript::src(),
			IslandScript::INTEGRITY,
			IslandScript::adapter_src()
		)
	}

	/// An island placeholder `name` showing `inner`, `control` requesting
	/// `action`.
	fn island(
		name: &str,
		control: IslandControl,
		action: &str,
		inner: &str,
	) -> String {
		format!(
			"<beet-island name=\"{name}\" {}>{inner}</beet-island>",
			attributes(&control, action)
		)
	}

	/// `control`'s attributes as markup.
	fn attributes(control: &IslandControl, action: &str) -> String {
		control
			.attributes(Some(action))
			.into_iter()
			.map(|(key, value)| match value {
				Value::Null => key.to_string(),
				value => format!("{key}=\"{value}\""),
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// A control requesting on the DOM event `trigger`.
	fn on(trigger: &str) -> IslandControl {
		IslandControl {
			trigger: Some(trigger.into()),
			..default()
		}
	}

	/// The fixture router: each of `pages` at `/raw/<name>`, the fragment
	/// routes logging every request into `log`, `extra` and the island route.
	fn fixture(
		log: &Store<Vec<String>>,
		pages: Vec<(&'static str, String)>,
		extra: impl Bundle,
	) -> impl Bundle {
		let pages = pages
			.into_iter()
			.map(|(name, html)| (name.to_string(), html))
			.collect::<HashMap<_, _>>();
		let log = log.clone();
		(Router, children![
			route::exchange(
				"raw/*page",
				exchange_ext::handler(move |cx| {
					let name =
						cx.input.captures().joined("page").unwrap_or_default();
					match pages.get(&name) {
						Some(html) => {
							Response::ok_body(html.clone(), MediaType::Html)
						}
						None => Response::not_found(),
					}
				})
			),
			route::exchange(
				"frag/*kind",
				exchange_ext::handler_async(move |request| fragment(
					log, request
				))
			),
			extra,
			rsx! { <ServerIslands/> },
		])
	}

	/// A fragment route, `/frag/<kind>?name=<island>&ms=<delay>`, answering
	/// as `kind` says after `ms`, and logging the request.
	async fn fragment(
		log: Store<Vec<String>>,
		mut request: Request,
	) -> Response {
		let kind = request
			.captures()
			.get("kind")
			.and_then(|kind| kind.first().cloned())
			.unwrap_or_default();
		let name = request.get_param("name").unwrap_or_default().to_string();
		let delay = request
			.get_param("ms")
			.and_then(|ms| ms.parse().ok())
			.unwrap_or(0);
		// the query as sent, in the order its params were written, the
		// route's own capture apart from it
		let query = request.query_string().to_string();
		let body = core::mem::take(&mut request.body)
			.into_string()
			.await
			.unwrap_or_default();
		log.push(
			format!("{} {kind}?{query} {body}", request.method())
				.trim()
				.to_string(),
		);
		time_ext::sleep_millis(delay).await;
		let html = |text: String| {
			Response::ok_body(text, MediaType::Html)
				.with_header(ServerIsland::HEADER, &name)
		};
		match kind.as_str() {
			"ok" => html(format!("<b>{name} arrived</b>")),
			"wrong" => Response::ok_body("<b>wrong</b>", MediaType::Html)
				.with_header(ServerIsland::HEADER, "other"),
			"error" => html("<b>boom</b>".into())
				.with_status(StatusCode::INTERNAL_SERVER_ERROR),
			"json" => Response::ok_body("{}", MediaType::Json)
				.with_header(ServerIsland::HEADER, &name),
			"script" => {
				html("<b>scripted</b><script>window.ran = true</script>".into())
			}
			"echo" => html(format!("<pre>{query}|{body}</pre>")),
			_ => Response::not_found(),
		}
	}

	/// Serve `fixture` beside a browser with its console collected.
	async fn serve(
		fixture: impl Bundle,
	) -> (PageHarness, Collector<ConsoleEntry>) {
		let page = PageHarness::serve(RouterPlugin, fixture).await.unwrap();
		let console = page.console().await.unwrap();
		(page, console)
	}

	/// Poll until `expression` is true in the page.
	async fn until(page: &Page, expression: &str) {
		poll_ext::poll_result_async_with(
			async || match page.evaluate(expression).await?.as_bool() {
				Ok(true) => Ok(()),
				_ => bevybail!("never true: {expression}"),
			},
			DEADLINE,
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
		.unwrap();
	}

	/// The inner html of the island `name`.
	async fn inner(page: &Page, name: &str) -> String {
		page.evaluate(&format!(
			"document.querySelector('beet-island[name={name}]').innerHTML"
		))
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	/// Run `script` in the page.
	async fn run(page: &Page, script: &str) {
		page.evaluate(script).await.unwrap();
	}

	/// The console's warnings since the last drain.
	fn warnings(console: &Collector<ConsoleEntry>) -> Vec<String> {
		console
			.drain()
			.into_iter()
			.filter(|entry| entry.is_warning() || entry.is_error())
			.map(|entry| entry.text)
			.collect()
	}

	/// A page's island loads through fixi from the page's own origin as the
	/// document loads, once however often the document is processed again;
	/// an ignored island keeps its fallback and is never requested.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn loads_a_served_island() {
		let builds = Arc::new(AtomicUsize::new(0));
		let counter = builds.clone();
		let island_page =
			render_action::fixed_func_route("island", move || {
				let counter = counter.clone();
				rsx! {
					<html><head/><body><main>
						<ServerIsland
							name="greet"
							content={move || {
								counter.fetch_add(1, Ordering::SeqCst);
								rsx! { <span>"greet live"</span> }
							}}
							fallback={|| rsx! { <em>"greet later"</em> }}
						/>
						<ServerIsland
							name="quiet"
							ignore=true
							content={|| rsx! { <span>"quiet live"</span> }}
							fallback={|| rsx! { <em>"quiet later"</em> }}
						/>
					</main></body></html>
				}
			});
		let (page, console) =
			serve(fixture(&default(), default(), island_page)).await;
		page.goto("/island").await.unwrap();
		until(&page, "document.body.textContent.includes('greet live')").await;
		inner(&page, "greet")
			.await
			.xpect_eq("<span>greet live</span>");
		page.evaluate(
			"document.querySelector('beet-island[name=greet]').hasAttribute('aria-busy')",
		)
		.await
		.unwrap()
		.xpect_eq(Value::Bool(false));
		run(
			&page,
			"document.body.dispatchEvent(new CustomEvent('fx:process', { bubbles: true }))",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		builds.load(Ordering::SeqCst).xpect_eq(1);
		inner(&page, "quiet").await.xpect_eq("<em>quiet later</em>");
		// fixi came from this origin, with the integrity the page named
		page.evaluate(&format!(
			"performance.getEntriesByType('resource').every(entry => entry.name.startsWith(location.origin)) \
			 && performance.getEntriesByType('resource').some(entry => entry.name.endsWith({:?}))",
			IslandScript::src()
		))
		.await
		.unwrap()
		.xpect_eq(Value::Bool(true));
		warnings(&console).xpect_empty();
		page.kill().await.unwrap();
	}

	/// Every managed swap lands inside its island, a refused swap or method
	/// never binds, and a fragment's script never runs.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn swaps_inside_the_island() {
		let log = Store::new_vec();
		let swap = |swap| IslandControl { swap, ..default() };
		let body = [
			island("inner", swap(IslandSwap::InnerHtml), "/frag/ok?name=inner", "<i>fb</i>"),
			island("begin", swap(IslandSwap::AfterBegin), "/frag/ok?name=begin", "<i>fb</i>"),
			island("end", swap(IslandSwap::BeforeEnd), "/frag/ok?name=end", "<i>fb</i>"),
			island("none", swap(IslandSwap::None), "/frag/ok?name=none", "<i>fb</i>"),
			island("script", default(), "/frag/script?name=script", "<i>fb</i>"),
			// hand written, since `IslandControl` cannot author either
			"<beet-island name=\"outer\" data-beet-fx fx-action=\"/frag/ok?name=outer\" \
			 fx-trigger=\"fx:inited\" fx-swap=\"outerHTML\"><i>fb</i></beet-island>"
				.into(),
			"<beet-island name=\"put\" data-beet-fx fx-action=\"/frag/ok?name=put\" \
			 fx-method=\"PUT\" fx-trigger=\"fx:inited\" fx-swap=\"innerHTML\"><i>fb</i></beet-island>"
				.into(),
		]
		.join("");
		let (page, console) =
			serve(fixture(&log, vec![("swaps", self::page(&body))], ())).await;
		page.goto("/raw/swaps").await.unwrap();
		until(&page, "document.body.textContent.includes('scripted')").await;
		until(&page, "document.body.textContent.includes('end arrived')").await;
		time_ext::sleep(SETTLE).await;
		inner(&page, "inner").await.xpect_eq("<b>inner arrived</b>");
		inner(&page, "begin")
			.await
			.xpect_eq("<b>begin arrived</b><i>fb</i>");
		inner(&page, "end")
			.await
			.xpect_eq("<i>fb</i><b>end arrived</b>");
		inner(&page, "none").await.xpect_eq("<i>fb</i>");
		inner(&page, "outer").await.xpect_eq("<i>fb</i>");
		inner(&page, "put").await.xpect_eq("<i>fb</i>");
		page.evaluate("window.ran === undefined")
			.await
			.unwrap()
			.xpect_eq(Value::Bool(true));
		let mut sent = log.get();
		sent.sort();
		sent.xpect_eq(
			["begin", "end", "inner", "none"]
				.map(|name| format!("Get ok?name={name}"))
				.into_iter()
				.chain(["Get script?name=script".to_string()])
				.collect::<Vec<_>>(),
		);
		let warnings = warnings(&console);
		warnings.len().xpect_eq(2);
		warnings
			.join("\n")
			.xpect_contains("fx-swap=\"outerHTML\" escapes its island")
			.xpect_contains("fx-method=\"PUT\" is not GET or POST");
		page.kill().await.unwrap();
	}

	/// A response that is not a successful html fragment naming its island
	/// keeps the fallback, as does a target gone by the time it answers and
	/// a request the network never answers; a control aimed nowhere it may
	/// swap sends nothing. Each says why.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn keeps_the_fallback() {
		let log = Store::new_vec();
		let aimed = |target: &str| IslandControl {
			target: Some(target.into()),
			..default()
		};
		let body = [
			island("wrong", default(), "/frag/wrong?name=wrong", "<i>fb</i>"),
			island("error", default(), "/frag/error?name=error", "<i>fb</i>"),
			island("json", default(), "/frag/json?name=json", "<i>fb</i>"),
			island(
				"missing",
				aimed("#nowhere"),
				"/frag/ok?name=missing",
				"<i>fb</i>",
			),
			island(
				"plain",
				aimed("#plain"),
				"/frag/ok?name=plain",
				"<i>fb</i>",
			),
			island(
				"away",
				default(),
				"http://example.com/frag/ok?name=away",
				"<i>fb</i>",
			),
			island("gone", on("go"), "/frag/ok?name=gone&ms=800", "<i>fb</i>"),
			island("offline", on("go"), "/frag/ok?name=offline", "<i>fb</i>"),
			"<div id=\"plain\">plain</div>".into(),
		]
		.join("");
		let (mut page, console) =
			serve(fixture(&log, vec![("bad", self::page(&body))], ())).await;
		page.goto("/raw/bad").await.unwrap();
		until(&page, "!!window.beetIslands && !!document.__fixi_mo").await;
		time_ext::sleep(SETTLE).await;
		for name in ["wrong", "error", "json", "missing", "plain", "away"] {
			inner(&page, name).await.xpect_eq("<i>fb</i>");
		}
		let mut sent = log.get();
		sent.sort();
		sent.xpect_eq(vec![
			"Get error?name=error".to_string(),
			"Get json?name=json".into(),
			"Get wrong?name=wrong".into(),
		]);
		// the target leaves the document while its answer is on the way
		run(
			&page,
			"window.gone = document.querySelector('beet-island[name=gone]'); \
			 gone.dispatchEvent(new Event('go')); gone.remove()",
		)
		.await;
		until(&page, "!window.gone.hasAttribute('aria-busy')").await;
		page.evaluate("window.gone.innerHTML")
			.await
			.unwrap()
			.xpect_eq(value!("<i>fb</i>"));
		// the network goes away
		page.stop_server().unwrap();
		run(
			&page,
			"document.querySelector('beet-island[name=offline]').dispatchEvent(new Event('go'))",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		inner(&page, "offline").await.xpect_eq("<i>fb</i>");
		warnings(&console)
			.join("\n")
			.xpect_contains("names island \"other\", not \"wrong\"")
			.xpect_contains("status 500")
			.xpect_contains("is application/json, not html")
			.xpect_contains("fx-target=\"#nowhere\" matches nothing")
			.xpect_contains("its target <div> is not a server island")
			.xpect_contains(
				"fx-action=\"http://example.com/frag/ok?name=away\" is another origin",
			)
			.xpect_contains("its island left the document")
			.xpect_contains("/frag/ok?name=offline failed");
		page.kill().await.unwrap();
	}

	/// A managed request carries only the body beet chooses, never an
	/// enclosing form's fields, sends on its own trigger alone, and drops a
	/// second trigger while the first is outstanding; a control whose
	/// trigger changed is rebound through the one rebind path.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn sends_only_what_beet_chooses() {
		let log = Store::new_vec();
		let post = IslandControl {
			method: IslandMethod::Post,
			..on("go")
		};
		let body = [
			"<form><input name=\"secret\" value=\"leak\">".to_string(),
			island("posted", post, "/frag/echo?name=posted", "<i>fb</i>"),
			island("got", on("go"), "/frag/echo?name=got", "<i>fb</i>"),
			"</form>".into(),
			island("slow", on("go"), "/frag/ok?name=slow&ms=400", "<i>fb</i>"),
		]
		.join("");
		let (page, _console) =
			serve(fixture(&log, vec![("sends", self::page(&body))], ())).await;
		page.goto("/raw/sends").await.unwrap();
		until(
			&page,
			"!!document.querySelector('beet-island[name=slow]').__fixi",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		log.get().xpect_empty();
		run(
			&page,
			"for (const name of ['posted', 'got', 'slow', 'slow']) \
			 document.querySelector(`beet-island[name=${name}]`).dispatchEvent(new Event('go'))",
		)
		.await;
		until(&page, "document.body.textContent.includes('slow arrived')")
			.await;
		until(&page, "document.querySelectorAll('pre').length === 2").await;
		let mut sent = log.get();
		sent.sort();
		// each query in the order its `fx-action` wrote it
		sent.xpect_eq(vec![
			"Get echo?name=got".to_string(),
			"Get ok?name=slow&ms=400".into(),
			"Post echo?name=posted {\"ops\":[],\"page\":\"/raw/sends\",\"island\":\"posted\"}".into(),
		]);
		// a control whose trigger changed is rebound once, on its new trigger
		run(
			&page,
			"const slow = document.querySelector('beet-island[name=slow]'); \
			 slow.setAttribute('fx-trigger', 'again'); beetIslands.rebind(slow); \
			 beetIslands.rebind(slow); slow.dispatchEvent(new Event('go'))",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		log.get().len().xpect_eq(3);
		run(
			&page,
			"document.querySelector('beet-island[name=slow]').dispatchEvent(new Event('again'))",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		log.get().len().xpect_eq(4);
		page.kill().await.unwrap();
	}

	/// A served document's load triggers its page-load controls once, each
	/// load with a token of its own, a target it may miss asking for no
	/// fragment; processing the document again sends nothing, a dispatched
	/// page load sends again, a reload is a load, and a page restored from
	/// the back-forward cache is not.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn counts_each_page_load() {
		let log = Store::new_vec();
		let recorder = IslandControl {
			method: IslandMethod::Post,
			target: Some("beet-island[name=count]".into()),
			optional_target: true,
			..on(IslandControl::PAGE_LOAD)
		};
		let recorder = format!(
			"<beet-visit hidden {}></beet-visit>",
			attributes(&recorder, "/frag/echo?name=count")
		);
		let ignored = IslandControl {
			ignore: true,
			..default()
		};
		let home = format!(
			"{}{recorder}<a href=\"/raw/away\">away</a>",
			island(
				"count",
				ignored,
				"/frag/ok?name=count",
				"Every visit counts."
			)
		);
		let (page, _console) = serve(fixture(
			&log,
			vec![("home", self::page(&home)), ("away", self::page(&recorder))],
			(),
		))
		.await;
		page.goto("/raw/home").await.unwrap();
		until(&page, "document.querySelectorAll('pre').length === 1").await;
		run(
			&page,
			"document.body.dispatchEvent(new CustomEvent('fx:process', { bubbles: true }))",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		let first = log.get();
		first.len().xpect_eq(1);
		first[0].as_str().xpect_contains("\"island\":\"count\"");
		// a dispatched load, as a navigator commits one
		run(&page, "document.dispatchEvent(new Event('beet:page-load'))").await;
		until(
			&page,
			&format!("document.querySelector('pre').textContent !== {:?}", ""),
		)
		.await;
		poll_ext::poll_result_async_with(
			async || match log.get().len() {
				2 => Ok(()),
				len => bevybail!("{len} loads"),
			},
			DEADLINE,
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
		.unwrap();
		// a reload is a load
		page.goto("/raw/home").await.unwrap();
		until(&page, "document.querySelectorAll('pre').length === 1").await;
		run(
			&page,
			"addEventListener('pageshow', ev => { if (ev.persisted) window.restored = true })",
		)
		.await;
		// a page with no island to show the count asks for none
		page.goto("/raw/away").await.unwrap();
		poll_ext::poll_result_async_with(
			async || match log.get().len() {
				4 => Ok(()),
				len => bevybail!("{len} loads"),
			},
			DEADLINE,
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
		.unwrap();
		let tokens = log
			.get()
			.iter()
			.map(|entry| {
				let token = entry.split("\"token\":\"").nth(1).unwrap();
				token[..36].to_string()
			})
			.collect::<HashSet<_>>();
		tokens.len().xpect_eq(4);
		log.get()[3].as_str().xnot().xpect_contains("\"island\"");
		// back to a page the cache may restore, which loads nothing
		run(&page, "history.back()").await;
		until(
			&page,
			"location.pathname === '/raw/home' && document.readyState === 'complete'",
		)
		.await;
		time_ext::sleep(SETTLE).await;
		let restored = page
			.evaluate("window.restored === true")
			.await
			.unwrap()
			.as_bool()
			.unwrap();
		log.get().len().xpect_eq(if restored { 4 } else { 5 });
		page.kill().await.unwrap();
	}

	/// An island script installed after the document loaded, as a booted tab
	/// installs one for a control it paints, loads fixi, binds the controls
	/// already there and any inserted later, and is no page load of its own.
	/// Only a control that opts in swaps inside a view transition, one nested
	/// in another keeping its own options.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn installs_after_the_document_loads() {
		let log = Store::new_vec();
		let recorder = IslandControl {
			method: IslandMethod::Post,
			swap: IslandSwap::None,
			..on(IslandControl::PAGE_LOAD)
		};
		let body = format!(
			"<!DOCTYPE html><html><head></head><body>{}<beet-visit hidden {}></beet-visit></body></html>",
			island("early", default(), "/frag/ok?name=early", "<i>fb</i>"),
			attributes(&recorder, "/frag/echo?name=visit")
		);
		let (page, console) =
			serve(fixture(&log, vec![("late", body)], ())).await;
		page.goto("/raw/late").await.unwrap();
		until(&page, "document.readyState === 'complete'").await;
		run(
			&page,
			&format!(
				"window.transitions = 0; \
				 document.startViewTransition = swap => {{ window.transitions++; swap(); \
				 return {{ finished: Promise.resolve() }} }}; \
				 const script = document.createElement('script'); \
				 script.src = {:?}; document.body.append(script)",
				IslandScript::adapter_src()
			),
		)
		.await;
		until(&page, "document.body.textContent.includes('early arrived')")
			.await;
		let late = island("late", default(), "/frag/ok?name=late", "<i>fb</i>");
		let moving = island(
			"moving",
			IslandControl {
				transition: true,
				..default()
			},
			"/frag/ok?name=moving",
			"<i>fb</i>",
		);
		// a control nested in another keeps its own options
		let deep = island(
			"deep",
			IslandControl {
				transition: true,
				..default()
			},
			"/frag/ok?name=deep",
			"<i>fb</i>",
		);
		let shell = island("shell", on("never"), "/frag/ok?name=shell", &deep);
		run(
			&page,
			&format!(
				"document.body.insertAdjacentHTML('beforeend', {:?})",
				late + &moving + &shell
			),
		)
		.await;
		until(
			&page,
			"document.body.textContent.includes('moving arrived')",
		)
		.await;
		until(&page, "document.body.textContent.includes('late arrived')")
			.await;
		until(&page, "document.body.textContent.includes('deep arrived')")
			.await;
		time_ext::sleep(SETTLE).await;
		page.evaluate("window.transitions")
			.await
			.unwrap()
			.xpect_eq(value!(2));
		let mut sent = log.get();
		sent.sort();
		sent.xpect_eq(
			["deep", "early", "late", "moving"]
				.map(|name| format!("Get ok?name={name}"))
				.to_vec(),
		);
		// the navigation that installed it dispatches its own page load
		run(&page, "document.dispatchEvent(new Event('beet:page-load'))").await;
		poll_ext::poll_result_async_with(
			async || match log.get().len() {
				5 => Ok(()),
				len => bevybail!("{len} requests"),
			},
			DEADLINE,
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
		.unwrap();
		warnings(&console).xpect_empty();
		page.kill().await.unwrap();
	}
}
