//! `<ServiceWorker>` and `<ServiceWorkerScript>`: a browser's page load
//! answered local first, by a beet runtime in the origin's service worker.
//!
//! A tab's runtime reads its package store through a replica, but a page load is
//! a request the origin answers before any runtime exists. The service worker
//! is the runtime that answers it: the entry, headless, under a server whose
//! transport is the worker's `fetch` event, reading the same replica the tab
//! writes, linking and rendering and never compiling or writing.
//!
//! ```mermaid
//! flowchart TD
//!     nav[a navigation] --> marked{a row only a world shows?}
//!     marked -->|no| network[the preload or the network answers]
//!     network -->|unreachable| world
//!     network --> warm[the world warms behind it]
//!     marked -->|yes| world[the worker's world]
//!     world --> serves{a page its router serves?}
//!     serves -->|yes| render[rendered from the replica]
//!     serves -->|no| passthrough[the network]
//! ```
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::VouchedScript;

/// The origin's service worker: the launch of a browser runtime built for
/// it (`web_sw`, `just build-wasm-sw`) and declared by the package, whose
/// script [`ServeRuntimes`](crate::prelude::ServeRuntimes) serves beside it at
/// `/runtime/<runtime>/browser/worker.js`, sent with
/// `Service-Worker-Allowed: /` so its scope is every page. The script is
/// the launch the worker runs, its build and the marks of the rows only a world
/// shows, its replica's and its user's records', around the script that routes each navigation
/// (`service_worker.js`). It names its build's glue and wasm each by the cid its
/// package record holds, so the script changes with every build and the browser, which
/// checks the script on each navigation, installs the new worker, which
/// claims its pages once active.
///
/// The worker answers only navigations, and only those its world serves as
/// a page ([`FetchWorld::serves`](crate::prelude::FetchWorld::serves)): the package mount, the runtimes, the
/// `ClientIo` socket, a route only the server has (a server island and its
/// script among them) and every request but a read reach the network untouched. A browser holding no such
/// row, in its replica or its user's records, is answered by the network
/// through the navigation preload, so a first visitor never waits on a cold
/// worker nor fetches its runtime. Where the package asks for
/// [`offline`](Self::offline) the worker renders the same page behind that
/// answer, so a page visited serves with the network off, each visitor's
/// browser fetching the runtime to do so. A returning editor's navigation, or that of a user
/// who set what no page's own script shows, waits for the worker's world instead,
/// which renders the page in what they set, and never reaches the origin. The tab stays the one writer and announces each
/// write, and the worker reads its package record again on every navigation
/// it answers.
///
/// A page registers the worker with [`ServiceWorkerScript`]; a page carrying
/// none gets none.
///
/// ```bsx
/// <Package name="ui" version="0.1.0">
/// 	<Runtime name="beet-sw" platform="browser" features=["web_sw"]/>
/// </Package>
/// <Router>
/// 	<ServeRuntimes/>
/// 	<ServiceWorker runtime="beet-sw" package="/package" entry="main.bsx"/>
/// </Router>
/// ```
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
pub struct ServiceWorker {
	/// The browser runtime the worker boots, declared by the package.
	pub runtime: RuntimeName,
	/// The package store the worker reads, as a url: the mount a
	/// `{ServeBlobs}` publishes (`/package`).
	pub package: Option<Url>,
	/// The entry document within `package`, eg `main.bsx`.
	pub entry: Option<SmolStr>,
	/// Whether a page anyone visited is to serve offline, at the cost of the
	/// runtime's download for each visitor. A browser holding a row only a world
	/// shows is answered by the worker either way.
	#[reflect(default)]
	pub offline: bool,
}

impl ServiceWorker {
	/// The script's name in its runtime's folder.
	pub const SCRIPT: &'static str = "worker.js";

	/// The script's path, in its runtime's folder and as a url path.
	pub fn script_path(&self) -> FwdPath { self.file(Self::SCRIPT) }

	/// `file` in the runtime's folder.
	fn file(&self, file: &'static str) -> FwdPath {
		Runtime::folder_of(&self.runtime, Platform::Browser)
			.join(&FwdPath::from_canonical(file))
	}

	/// Answer the script, naming its build's glue and wasm by the cids `files`,
	/// its package's, hold for them, the worker booting the release `repo` holds where
	/// the server booted from records. Never cached, since the browser checks
	/// it on every navigation. A package holding no build answers a `404`
	/// naming the verb that builds one.
	pub(crate) async fn respond(
		&self,
		files: &FileIndex,
		repo: Option<&PackageRepo>,
	) -> Result<Response> {
		let build = |file: &'static str| {
			let path = self.file(file);
			files
				.blob(&path)
				.map(|blob| format!("/{path}?build={}", blob.cid))
				.ok_or_else(|| {
					HttpError::new(
						StatusCode::NOT_FOUND,
						format!(
							"no service worker build at `{path}`: `beet \
							 build-runtimes` builds it, then compile again"
						),
					)
				})
		};
		let (glue, wasm) = (build(Platform::JS)?, build(Platform::WASM)?);
		Response::ok_body(
			self.script(BootstrapConfig::get(), repo, &glue, &wasm)?,
			MediaType::Javascript,
		)
		// the browser checks the script itself on every navigation
		.with_header("cache-control", "no-cache")
		// served under `/runtime`, scoped to every page
		.with_header("service-worker-allowed", "/")
		.xok()
	}

	/// The keys the rows only a world shows are marked under in
	/// [`StoreReplica::MARK_DB`], each also the `BroadcastChannel` a write is
	/// announced on: its replica's, where the worker reads one, and its user's
	/// records' ([`RecordsMark`]), so a user who set what no page's own script
	/// shows is answered in it as an editor is in their edits.
	fn marks(&self) -> Result<Vec<SmolStr>> {
		self.package
			.as_ref()
			.map(StoreUri::http)
			.transpose()?
			.map(|package| SmolStr::from(package.replica_mark()))
			.into_iter()
			.chain([SmolStr::new(RecordsMark::NAME)])
			.collect::<Vec<_>>()
			.xok()
	}

	/// The worker's script: its build's `glue` imported and its launch, in
	/// `server`'s stage, its `wasm` and its marks set, each a url, and
	/// [`IndexedDbProtocol::script`], before `service_worker.js`. A `server`
	/// booted from records launches the worker on the release `repo` holds,
	/// by record through `package`, as a page's `<Wasm>` boots its tab, since
	/// the worker has no compiler for the entry's source.
	fn script(
		&self,
		server: &BootstrapConfig,
		repo: Option<&PackageRepo>,
		glue: &str,
		wasm: &str,
	) -> Result<String> {
		let launch = match (repo, &self.package) {
			(Some(repo), Some(url)) => repo.launch_at(url, server)?,
			_ => BootstrapConfig {
				package: self
					.package
					.as_ref()
					.map(StoreUri::http)
					.transpose()?,
				entry: self.entry.clone(),
				..server.served_launch()
			},
		}
		.to_script("")?;
		let marks = self
			.marks()?
			.iter()
			.map(|mark| format!("{mark:?}"))
			.collect::<Vec<_>>()
			.join(",");
		format!(
			"import init, {{ respond }} from {glue:?};\n\
			 globalThis.{global} = {launch:?};\n\
			 const WASM = {wasm:?};\n\
			 const OFFLINE = {offline};\n\
			 const MARKS = [{marks}];\n\
			 const MARK_DB = {mark_db:?};\n\
			 const MARK_STORE = {mark_store:?};\n\
			 const RESET = {reset:?};\n\
			 {indexed_db}\n\
			 {body}",
			global = BootstrapConfig::GLOBAL,
			offline = self.offline,
			mark_db = StoreReplica::MARK_DB,
			mark_store = StoreReplica::MARK_STORE,
			reset = WebChannel::RESET,
			indexed_db = IndexedDbProtocol::script(),
			body = include_str!("./service_worker.js"),
		)
		.xok()
	}
}

/// Registers the origin's service worker from a page's head, where the
/// entry declares one ([`ServiceWorker`]): scoped to every page, and only
/// in a secure context (`localhost` and https), an insecure origin
/// registering nothing and loading as a plain page does.
///
/// The page also hears its replica's changes, so the first edit turns the
/// navigation preload off even while the worker is stopped (a broadcast
/// wakes no worker), and a returning editor's next navigation never reaches
/// the origin; a reset or a push of the last edit turns it back on.
///
/// ```bsx
/// <head><ServiceWorkerScript/></head>
/// ```
#[template(system)]
pub fn ServiceWorkerScript(workers: Query<&ServiceWorker>) -> Result<Snippet> {
	let Some(worker) = workers.iter().next() else {
		return Snippet::from_bundle(()).xok();
	};
	let register = format!(
		"navigator.serviceWorker.register({:?},{{type:\"module\",scope:\"/\"}}).catch(e=>console.warn(\"beet service worker:\",e));",
		format!("/{}", worker.script_path())
	);
	// a write under any mark turns the preload off at once, a cold worker
	// hearing nothing; a reset is the worker's to weigh, reading every
	// mark again, since another may still hold writes
	let hear = worker
		.marks()?
		.iter()
		.map(|mark| format!(
			"new BroadcastChannel({mark:?}).onmessage=e=>e.data!=={:?}&&navigator.serviceWorker.ready.then(r=>r.navigationPreload?.disable());",
			WebChannel::RESET
		))
		.collect::<String>();
	let body = format!(
		"if(isSecureContext&&\"serviceWorker\"in navigator){{{register}{hear}}}"
	);
	rsx! { <script {VouchedScript::new(&body)}>{body}</script> }
		.any_snippet()
		.xok()
}

// every case serves a compiled runtime
#[cfg(all(test, feature = "compile"))]
mod test {
	use super::*;
	use crate::router::site::serve_runtimes::test::served_runtimes;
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

	/// The script imports its build's glue and boots its wasm, each named by
	/// the cid its package record holds for it, with the launch and the marks of the edited state the
	/// worker reads, never cached and scoped to every page; the files it
	/// names are cached for good.
	#[beet_core::test]
	async fn serves_the_script_beside_its_runtime() {
		let (mut world, router, _) = served_runtimes(&[
			("runtime/beet-sw/browser/main.wasm", "wasm bytes"),
			("runtime/beet-sw/browser/main.js", "export default 1"),
		])
		.await;
		let glue = Cid::raw(b"export default 1");
		let digest = Cid::raw(b"wasm bytes");
		let response = world
			.entity_mut(router)
			.exchange(Request::get("/runtime/beet-sw/browser/worker.js"))
			.await;
		response.headers.get_raw("cache-control").unwrap()[0]
			.as_str()
			.xpect_eq("no-cache");
		response.headers.get_raw("service-worker-allowed").unwrap()[0]
			.as_str()
			.xpect_eq("/");
		response
			.unwrap_str()
			.await
			.xpect_contains(&format!(
				"import init, {{ respond }} from \"/runtime/beet-sw/browser/main.js?build={glue}\""
			))
			.xpect_contains(&format!(
				"const WASM = \"/runtime/beet-sw/browser/main.wasm?build={digest}\""
			))
			.xpect_contains(
				"globalThis.beetBootstrap = \"--entry=main.bsx --package=http:package\"",
			)
			.xpect_contains(
				"const MARKS = [\"beet:replica:http:package\",\"beet-replica:beet:records\"]",
			)
			.xpect_contains("const OFFLINE = false")
			.xpect_contains("const MARK_DB = \"beet-replica\"")
			.xpect_contains("const RESET = \"reset\"")
			.xpect_contains("self.addEventListener(\"fetch\"");
		let wasm = world
			.entity_mut(router)
			.exchange(Request::get(format!(
				"/runtime/beet-sw/browser/main.wasm?build={digest}"
			)))
			.await;
		wasm.headers.get_raw("cache-control").unwrap()[0]
			.as_str()
			.xpect_contains("immutable");
		wasm.unwrap_str().await.xpect_eq("wasm bytes");
	}

	/// REGRESSION: the worker booted in the default stage whatever served it,
	/// so a production page it rendered for a user who set a theme listed the
	/// unlisted docs in its sidebar.
	#[beet_core::test]
	fn the_worker_boots_in_its_servers_stage() {
		ServiceWorker {
			runtime: RuntimeName::parse("beet-sw").unwrap(),
			package: None,
			entry: Some("main.bsx".into()),
			offline: false,
		}
		.script(
			&BootstrapConfig {
				stage: StageName::PROD,
				..default()
			},
			None,
			"/main.js",
			"/main.wasm",
		)
		.unwrap()
		.xpect_contains(
			"globalThis.beetBootstrap = \"--entry=main.bsx --stage=prod\"",
		);
	}

	/// REGRESSION: a server booted from records launched its worker on the
	/// entry's source, which the worker cannot compile, so every navigation
	/// of a user who had edited anything answered `503`. It boots the
	/// release by record instead, pinned and in the server's stage, as the
	/// tab does.
	#[beet_core::test]
	fn the_worker_boots_its_servers_release() {
		let cid = Cid::new(Cid::DAG_CBOR, b"release");
		let repo = PackageRepo::new(
			PackageUri::parse(
				"at://did:web:localhost/beet-site@0.0.12?pds=memory://repo",
			)
			.unwrap(),
			Some(cid.clone()),
		)
		.unwrap();
		ServiceWorker {
			runtime: RuntimeName::parse("beet-sw").unwrap(),
			package: Some(Url::coerce("/package")),
			entry: Some("main.bsx".into()),
			offline: false,
		}
		.script(
			&BootstrapConfig {
				stage: StageName::PROD,
				..default()
			},
			Some(&repo),
			"/main.js",
			"/main.wasm",
		)
		.unwrap()
		.xpect_contains(&format!(
			"globalThis.beetBootstrap = \"--package=at://did:web:localhost/beet-site@0.0.12?pds=http:package --package-cid={cid} --stage=prod\""
		))
		.xnot()
		.xpect_contains("main.bsx");
	}

	/// A package holding no build answers the script with a `404`.
	#[beet_core::test]
	async fn refuses_the_script_without_a_build() {
		let (mut world, router, _) = served_runtimes(&[]).await;
		world
			.entity_mut(router)
			.exchange(Request::get("/runtime/beet-sw/browser/worker.js"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A page registers the worker only where its entry serves one, scoped
	/// to every page and only in a secure context, and turns the preload
	/// off on its replica's first write.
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
		let (mut world, _, _) = served_runtimes(&[]).await;
		let root = world
			.spawn_template(rsx! { <ServiceWorkerScript/> })
			.unwrap()
			.id();
		render(&mut world, root)
			.xpect_contains("isSecureContext")
			.xpect_contains(
				"navigator.serviceWorker.register(\"/runtime/beet-sw/browser/worker.js\",{type:\"module\",scope:\"/\"})",
			)
			.xpect_contains(
				"new BroadcastChannel(\"beet:replica:http:package\").onmessage",
			)
			.xpect_contains("navigationPreload?.disable()");
	}
}
