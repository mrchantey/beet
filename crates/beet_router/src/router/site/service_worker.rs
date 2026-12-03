//! `<ServiceWorkerRoute>` and `<ServiceWorkerScript>`: a browser's page load
//! answered local first, by a beet runtime in the origin's service worker.
//!
//! A tab's runtime reads its package store through a fork, but a page load is
//! a request the origin answers before any runtime exists. The service worker
//! is the runtime that answers it: the entry, headless, under a server whose
//! transport is the worker's `fetch` event, reading the same fork the tab
//! writes, linking and rendering and never compiling or writing (design item
//! 125, which this module implements).
//!
//! ```mermaid
//! flowchart TD
//!     nav[a navigation] --> edited{this browser's fork edited?}
//!     edited -->|no| network[the preload or the network answers]
//!     network -->|unreachable| world
//!     network --> warm[the world warms behind it]
//!     edited -->|yes| world[the worker's world]
//!     world --> serves{a page its router serves?}
//!     serves -->|yes| render[rendered from the fork]
//!     serves -->|no| passthrough[the network]
//! ```
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The service worker's script, at the origin root so its scope is every
/// page: the launch the worker runs, its build and the edited state of the
/// fork it reads, around the script that routes each navigation
/// (`service_worker.js`).
///
/// The worker's build is a beet binary built for it (`web_sw`,
/// `just build-wasm-sw`), at `src` in the package store with its
/// wasm-bindgen glue beside it; this route serves both, each named by the
/// build's digest, so the script changes with every build and the browser,
/// which checks the script on each navigation, installs the new worker,
/// which claims its pages once active.
///
/// The worker answers only navigations, and only those its world serves as
/// a page ([`FetchWorld::serves`]): the package mount, the wasm and its glue,
/// the `ClientIo` socket, a route only the server has (a server island and
/// its script among them) and every request but a read reach the network
/// untouched. A browser whose fork holds no writes
/// of its own is answered by the network through the navigation preload, so
/// a first visitor never waits on a cold worker, and the worker renders the
/// same page behind it so a page visited serves offline. A returning editor's
/// navigation waits for the worker's world instead, and never reaches the
/// origin. The tab stays the one writer and announces each write, and the
/// worker reads its package record again on every navigation it answers.
///
/// A page registers the worker with [`ServiceWorkerScript`]; a page carrying
/// none gets none.
///
/// ```bsx
/// <ServiceWorkerRoute src="wasm/beet-sw.wasm" package="/package" entry="main.bsx"/>
/// ```
#[action(route = "beet-sw.js")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ServiceWorkerRoute(
	/// The worker's build in the package store, eg `wasm/beet-sw.wasm`, its
	/// glue beside it with a `.js` extension.
	#[field]
	src: SmolStr,
	/// The package store the worker reads, as a url: the mount a
	/// `<ServeBlobs>` publishes (`/package`).
	#[field]
	package: Option<Url>,
	/// The entry document within `package`, eg `main.bsx`.
	#[field]
	entry: Option<SmolStr>,
	/// Which of the worker's files: `glue` or `wasm` for its build, none for
	/// the script.
	#[param]
	part: Option<SmolStr>,
	/// The build's digest the script names its files by, so a new build is
	/// a new url and never a cached one.
	#[param]
	build: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let _ = build;
	let caller = cx.id();
	let store = cx
		.world()
		.with_state::<AncestorQuery<&BlobStore>, _>(move |stores| {
			stores.get(caller).cloned()
		})
		.await
		.map_err(|_| bevyhow!("`ServiceWorkerRoute` has no store above it"))?;
	let wasm = FwdPath::new(src.as_str())?;
	let glue = wasm.clone().with_extension("js");
	let immutable = "public, max-age=31536000, immutable";
	match part.as_deref() {
		Some("glue") => {
			Response::ok_body(store.get(&glue).await?, MediaType::Javascript)
				.with_header("cache-control", immutable)
		}
		Some("wasm") => {
			Response::ok_body(store.get(&wasm).await?, MediaType::Wasm)
				.with_header("cache-control", immutable)
		}
		Some(other) => {
			return Err(HttpError::bad_request(format!(
				"`part={other}` names no part of the service worker, \
				 `glue` or `wasm`"
			))
			.into());
		}
		None => {
			let digest = store
				.stat(&wasm)
				.await?
				.and_then(|stat| stat.md5)
				.ok_or_else(|| {
					HttpError::new(
						StatusCode::NOT_FOUND,
						format!(
							"no service worker build at `{wasm}`, run `just \
							 build-wasm-sw`"
						),
					)
				})?;
			Response::ok_body(
				ServiceWorkerRoute::script(package.as_ref(), entry, &digest)?,
				MediaType::Javascript,
			)
			// the browser checks the script itself on every navigation
			.with_header("cache-control", "no-cache")
		}
	}
	.xok()
}

impl ServiceWorkerRoute {
	/// Where the script is served, the origin root, so the worker's scope
	/// is every page.
	pub const PATH: &'static str = "/beet-sw.js";

	/// The worker's script: its build's glue imported and its launch, its
	/// wasm and its fork's edited state set, before `service_worker.js`.
	fn script(
		package: Option<&Url>,
		entry: Option<SmolStr>,
		digest: &str,
	) -> Result<String> {
		let package = package.map(StoreUri::http).transpose()?;
		let mark = package.as_ref().map(StoreUri::fork_mark);
		let launch = BootstrapConfig {
			package,
			entry,
			..default()
		}
		.to_script("")?;
		let path = Self::PATH;
		let glue = format!("{path}?part=glue&build={digest}");
		let wasm = format!("{path}?part=wasm&build={digest}");
		let mark = match mark {
			Some(mark) => format!("{mark:?}"),
			None => "null".into(),
		};
		format!(
			"import init, {{ respond }} from {glue:?};\n\
			 globalThis.{global} = {launch:?};\n\
			 const WASM = {wasm:?};\n\
			 const MARK = {mark};\n\
			 const MARK_DB = {mark_db:?};\n\
			 const MARK_STORE = {mark_store:?};\n\
			 {body}",
			global = BootstrapConfig::GLOBAL,
			mark_db = StoreFork::MARK_DB,
			mark_store = StoreFork::MARK_STORE,
			body = include_str!("./service_worker.js"),
		)
		.xok()
	}
}

/// Registers the origin's service worker from a page's head, where the
/// entry serves one ([`ServiceWorkerRoute`]): scoped to every page, and only
/// in a secure context (`localhost` and https), an insecure origin
/// registering nothing and loading as a plain page does.
///
/// The page also hears its fork's writes, so the first write turns the
/// navigation preload off even while the worker is stopped (a broadcast
/// wakes no worker), and a returning editor's next navigation never reaches
/// the origin.
///
/// ```bsx
/// <head><ServiceWorkerScript/></head>
/// ```
#[template(system)]
pub fn ServiceWorkerScript(
	routes: Query<&ServiceWorkerRoute>,
) -> Result<Snippet> {
	let Some(route) = routes.iter().next() else {
		return Snippet::from_bundle(()).xok();
	};
	let register = format!(
		"navigator.serviceWorker.register({:?},{{type:\"module\",scope:\"/\"}}).catch(e=>console.warn(\"beet service worker:\",e));",
		ServiceWorkerRoute::PATH
	);
	let hear = match route.package.as_ref().map(StoreUri::http).transpose()? {
		Some(package) => format!(
			"new BroadcastChannel({:?}).onmessage=()=>navigator.serviceWorker.ready.then(r=>r.navigationPreload?.disable());",
			package.fork_mark()
		),
		None => String::new(),
	};
	let body = format!(
		"if(isSecureContext&&\"serviceWorker\"in navigator){{{register}{hear}}}"
	);
	rsx! { <script>{body}</script> }.any_snippet().xok()
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;
	use beet_ui::prelude::*;

	/// `rsx` rendered as html.
	fn render(world: &mut World, root: Entity) -> String {
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// A router serving a worker build from a store holding `files`.
	async fn served(files: &[(&str, &[u8])]) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = BlobStore::temp();
		for (path, bytes) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), bytes.to_vec())
				.await
				.unwrap();
		}
		let router = world
			.spawn((Router, store, children![ServiceWorkerRoute {
				src: "wasm/beet-sw.wasm".into(),
				package: Some(Url::coerce("/package")),
				entry: Some("main.bsx".into()),
			}]))
			.id();
		(world, router)
	}

	/// The script imports its build's glue and boots its wasm, each named by
	/// the build's digest, with the launch and the fork's edited state the
	/// worker reads, and is never cached; its parts are, being named by the
	/// digest.
	#[beet_core::test]
	async fn serves_the_script_and_its_build() {
		let (mut world, router) = served(&[
			("wasm/beet-sw.wasm", b"wasm bytes"),
			("wasm/beet-sw.js", b"export default 1"),
		])
		.await;
		let digest = BlobStat::of(b"wasm bytes").md5.unwrap();
		let response = world
			.entity_mut(router)
			.exchange(Request::get("/beet-sw.js"))
			.await;
		response.headers.get_raw("cache-control").unwrap()[0]
			.as_str()
			.xpect_eq("no-cache");
		response
			.unwrap_str()
			.await
			.xpect_contains(&format!(
				"import init, {{ respond }} from \"/beet-sw.js?part=glue&build={digest}\""
			))
			.xpect_contains(&format!(
				"const WASM = \"/beet-sw.js?part=wasm&build={digest}\""
			))
			.xpect_contains(
				"globalThis.beetBootstrap = \"--entry=main.bsx --package=http:package\"",
			)
			.xpect_contains("const MARK = \"beet:fork:http:package\"")
			.xpect_contains("const MARK_DB = \"beet-fork\"")
			.xpect_contains("self.addEventListener(\"fetch\"");
		world
			.entity_mut(router)
			.exchange_str(Request::get(format!(
				"/beet-sw.js?part=glue&build={digest}"
			)))
			.await
			.xpect_eq("export default 1");
		let wasm = world
			.entity_mut(router)
			.exchange(Request::get(format!(
				"/beet-sw.js?part=wasm&build={digest}"
			)))
			.await;
		wasm.headers.get_raw("cache-control").unwrap()[0]
			.as_str()
			.xpect_contains("immutable");
		wasm.unwrap_str().await.xpect_eq("wasm bytes");
	}

	/// A store holding no build answers the script with a `404` naming the
	/// recipe that builds it.
	#[beet_core::test]
	async fn names_the_recipe_without_a_build() {
		let (mut world, router) = served(&[]).await;
		let response = world
			.entity_mut(router)
			.exchange(Request::get("/beet-sw.js"))
			.await;
		response.status().xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A page registers the worker only where its entry serves one, scoped
	/// to every page and only in a secure context, and turns the preload
	/// off on its fork's first write.
	#[beet_core::test]
	async fn registers_only_a_served_worker() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn_template(rsx! { <ServiceWorkerScript/> })
			.unwrap()
			.id();
		render(&mut world, root)
			.xnot()
			.xpect_contains("serviceWorker");
		let (mut world, _) = served(&[]).await;
		let root = world
			.spawn_template(rsx! { <ServiceWorkerScript/> })
			.unwrap()
			.id();
		render(&mut world, root)
			.xpect_contains("isSecureContext")
			.xpect_contains(
				"navigator.serviceWorker.register(\"/beet-sw.js\",{type:\"module\",scope:\"/\"})",
			)
			.xpect_contains(
				"new BroadcastChannel(\"beet:fork:http:package\").onmessage",
			)
			.xpect_contains("navigationPreload?.disable()");
	}
}
