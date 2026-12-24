//! `<ServeScriptSandbox>`: the document a page runs its scripts in, served
//! under a policy of its own.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The document's path, reserved as the server islands' is.
const PATH: &str = "_script-sandbox";

/// Serves the document a page frames to run a script, for a runtime with no
/// script engine compiled in ([`ScriptSandbox`], which also names the walls it
/// stands on). Declared once at a router's root.
///
/// A package declares it where its pages carry a `Content-Security-Policy`
/// forbidding `eval` or inline script: without it a page frames the same
/// document inline, which such a policy stops from starting. With it a page
/// needs only to let its own origin be framed (`frame-src 'self'`).
///
/// The address names a hash of the document and its policy, so the response is
/// cached for good.
///
/// ```bsx
/// <Router>
/// 	<ServeScriptSandbox/>
/// </Router>
/// ```
#[template]
pub fn ServeScriptSandbox() -> Result<impl Bundle> {
	let document = SandboxDocument::default();
	let policy = document.policy()?;
	let document = document.html();
	// the policy is cached with the document, so a change to either moves it
	let version =
		digest_ext::stable_id(format!("{policy}{document}").as_bytes());
	let src = format!("/{PATH}?v={version}");
	(
		route::exchange(
			PATH,
			exchange_ext::handler(move |_| {
				let mut response = Response::ok_body(document, MediaType::Html)
					.with_header(
						"cache-control",
						"public, max-age=31536000, immutable",
					);
				response
					.parts
					.headers
					.set::<header::ContentSecurityPolicy>(policy);
				response
			}),
		),
		HttpMethod::Get,
		ScriptSandbox::new(src),
	)
		.xok()
}

#[cfg(test)]
mod test {
	use super::*;

	/// The route answers the sandbox's document under its policy, at the address
	/// its own entity names for a page to frame.
	#[beet_core::test]
	async fn serves_the_document_under_its_policy() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((Router::with_defaults(), children![rsx! {
				<ServeScriptSandbox/>
			}]))
			.flush();
		let sandbox = world
			.query::<&ScriptSandbox>()
			.single(&world)
			.unwrap()
			.clone();
		let response = world
			.entity_mut(root)
			.exchange(Request::get(sandbox.src.as_str()))
			.await;
		response
			.headers
			.get::<header::ContentSecurityPolicy>()
			.unwrap()
			.unwrap()
			.xpect_eq(SandboxDocument::default().policy().unwrap());
		response
			.text()
			.await
			.unwrap()
			.xpect_eq(SandboxDocument::default().html());
	}
}

/// The served document in a real browser, a page framing it as a runtime does
/// and a server counting what arrives.
///
/// ```sh
/// cargo test -p beet_router --lib --all-features -- --include-ignored --include '*serve_script_sandbox*'
/// ```
#[cfg(all(test, feature = "webdriver", not(target_arch = "wasm32")))]
mod browser_test {
	use super::*;
	use beet_net::prelude::webdriver::*;

	/// The page's half of the sandbox: frame `src` or `srcdoc`, hand it a request
	/// for `source`, and answer the first event it posts, else `null` once `ms`
	/// pass. The frame stays, as `window.frame`.
	const HOST: &str = r#"
	window.run = ({ src, srcdoc, source, ms }) => new Promise((done) => {
		const frame = window.frame = document.createElement("iframe");
		frame.sandbox = "allow-scripts";
		if (src) frame.src = src; else frame.srcdoc = srcdoc;
		addEventListener("message", (event) => {
			if (event.source !== frame.contentWindow) return;
			if (event.data === "beet:ready") {
				frame.contentWindow.postMessage(
					JSON.stringify({ source, console: true }),
					"*",
				);
			} else done(JSON.parse(event.data));
		});
		setTimeout(() => done(null), ms);
		document.body.append(frame);
	})"#;

	/// The sandbox's document over a worker keeping every host global, so what
	/// stops a request is the policy and never a name gone missing.
	fn open_document() -> SandboxDocument {
		let open =
			SandboxDocument::worker().replace("!KEEP.has(name)", "false");
		open.as_str().xnot().xpect_eq(SandboxDocument::worker());
		SandboxDocument::new(&open)
	}

	/// Every way a worker has of making a request this server can count, by
	/// name, each a statement over `url`.
	const REQUESTS: &[(&str, &str)] = &[
		("fetch", "await fetch(url)"),
		("no-cors", "await fetch(url, { mode: 'no-cors' })"),
		(
			"keepalive",
			"await fetch(url, { mode: 'no-cors', keepalive: true })",
		),
		(
			"xhr",
			"const xhr = new XMLHttpRequest(); xhr.open('GET', url); xhr.send()",
		),
		("event-source", "new EventSource(url)"),
		("web-socket", "new WebSocket(url.replace('http', 'ws'))"),
		("import-scripts", "importScripts(url)"),
		("import", "await import(url)"),
		(
			"nested",
			"new Worker(URL.createObjectURL(new Blob([`fetch('${url}')`])))",
		),
	];

	/// How long a page waits for a sandbox before it gives up on it.
	const DEADLINE_MS: u64 = 3_000;

	/// A page at `/host` whose own policy forbids inline script and `eval`, the
	/// sandbox served beside it, one over an open worker at `/walled` under its
	/// policy and at `/open` with none, and every request beneath `/canary`
	/// counted in `log`.
	async fn serve(log: &Store<Vec<String>>) -> PageHarness {
		let log = log.clone();
		let page = PageHarness::serve(
			RouterPlugin,
			(Router, children![
				route::exchange(
					"host",
					exchange_ext::handler(|_| {
						let mut response = Response::ok_body(
							"<!doctype html><body></body>",
							MediaType::Html,
						);
						response
							.parts
							.headers
							.set::<header::ContentSecurityPolicy>(
								"default-src 'self'".to_string(),
							);
						response
					})
				),
				route::exchange(
					"open",
					exchange_ext::handler(|_| {
						Response::ok_body(
							open_document().html(),
							MediaType::Html,
						)
					})
				),
				route::exchange(
					"walled",
					exchange_ext::handler(|_| {
						let document = open_document();
						let mut response = Response::ok_body(
							document.html(),
							MediaType::Html,
						);
						response
							.parts
							.headers
							.set::<header::ContentSecurityPolicy>(
								document.policy().unwrap(),
							);
						response
					})
				),
				route::exchange(
					"canary/*name",
					exchange_ext::handler(move |cx| {
						log.push(
							cx.input
								.captures()
								.joined("name")
								.unwrap_or_default(),
						);
						Response::ok_body("", MediaType::Javascript)
					})
				),
				rsx! { <ServeScriptSandbox/> },
			]),
		)
		.await
		.unwrap();
		page.goto("/host").await.unwrap();
		page.evaluate(HOST).await.unwrap();
		page
	}

	/// The address of the served document, as its route's own entity names it.
	fn sandbox_src() -> String {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world
			.spawn_template(rsx! { <ServeScriptSandbox/> })
			.unwrap();
		world
			.query::<&ScriptSandbox>()
			.single(&world)
			.unwrap()
			.src
			.to_string()
	}

	/// The first event `source` posts from a sandbox `document` (`src` or
	/// `srcdoc`), `null` where it posts none.
	async fn run(page: &Page, document: (&str, &str), source: &str) -> Value {
		let mut options = value!({
			"source": source,
			"ms": DEADLINE_MS,
		});
		options
			.as_map_mut()
			.unwrap()
			.insert(document.0, Value::Str(document.1.into()));
		page.evaluate(&format!(
			"run({})",
			json_ext::to_string(&options).unwrap()
		))
		.await
		.unwrap()
	}

	/// The event of a script answering `value`.
	fn answered(value: Value) -> Value {
		value!({ "event": "output", "value": value })
	}

	/// Under a page forbidding `eval` and inline script the served document runs a
	/// program, its policy its own, where the same document inline, taking the
	/// page's as well, never starts.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn runs_under_a_page_forbidding_eval() {
		let page = serve(&default()).await;
		let program = "typeof fetch";
		run(&page, ("src", &sandbox_src()), program)
			.await
			.xpect_eq(answered(value!("undefined")));
		let inline = SandboxDocument::default().inline_html().unwrap();
		run(&page, ("srcdoc", &inline), program)
			.await
			.xpect_eq(Value::Null);
		page.kill().await.unwrap();
	}

	/// Opened by its own address the document is no page of the site's: its
	/// origin is opaque and the site's storage refuses it.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn has_no_origin_at_the_top_level() {
		let page = serve(&default()).await;
		let storage = "(() => { try { localStorage.setItem('key', 'val'); \
			 return origin } catch (err) { return origin + ' ' + err.name } })()";
		page.evaluate(storage)
			.await
			.unwrap()
			.xpect_eq(Value::Str(page.url().into()));
		page.goto(&sandbox_src()).await.unwrap();
		page.evaluate(storage)
			.await
			.unwrap()
			.xpect_eq(value!("null SecurityError"));
		page.kill().await.unwrap();
	}

	/// Every request a worker can make reaches the server from the same document
	/// with no policy, and none does from the one served.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn no_request_leaves_the_sandbox() {
		let log = Store::<Vec<String>>::default();
		let page = serve(&log).await;
		let origin = page.url();
		for realm in ["open", "walled"] {
			let program = REQUESTS
				.iter()
				.map(|(name, attempt)| {
					format!(
						"(async () => {{ const url = \
						 '{origin}/canary/{realm}/{name}'; {attempt} }})()\
						 .catch(() => {{}});"
					)
				})
				.collect::<String>();
			run(
				&page,
				("src", &format!("/{realm}")),
				&format!(
					"(async () => {{ {program} \
					 await new Promise((done) => setTimeout(done, 1000)); \
					 return 'tried' }})()"
				),
			)
			.await
			.xpect_eq(answered(value!("tried")));
		}
		log.get()
			.into_iter()
			.collect::<HashSet<_>>()
			.into_iter()
			.collect::<Vec<_>>()
			.xmap(|mut reached| {
				reached.sort();
				reached
			})
			.xpect_eq({
				let mut every = REQUESTS
					.iter()
					.map(|(name, _)| format!("open/{name}"))
					.collect::<Vec<_>>();
				every.sort();
				every
			});
		page.kill().await.unwrap();
	}

	/// Removing the frame ends a worker that never yields, within the two seconds
	/// or so Chromium lets a busy one run on.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: chromedriver"]
	async fn a_removed_frame_ends_its_worker() {
		let log = Store::<Vec<String>>::default();
		let page = serve(&log).await;
		// a request that waits for its answer, over and over, so the worker holds
		// its thread and the server hears it
		let beat = format!(
			"(() => {{ console.log('beating'); while (true) {{ const xhr = new XMLHttpRequest(); \
			 xhr.open('GET', '{}/canary/beat', false); \
			 try {{ xhr.send() }} catch {{}} }} }})()",
			page.url()
		);
		run(&page, ("src", "/open"), &beat)
			.await
			.get("line")
			.unwrap()
			.xpect_eq(value!("beating"));
		time_ext::sleep_millis(300).await;
		log.get().len().xpect_greater_than(1);
		page.evaluate("window.frame.remove()").await.unwrap();
		time_ext::sleep_millis(3_000).await;
		let beats = log.get().len();
		time_ext::sleep_millis(500).await;
		log.get().len().xpect_eq(beats);
		page.kill().await.unwrap();
	}
}
