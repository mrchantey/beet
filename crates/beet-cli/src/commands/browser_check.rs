//! What the committed browser boot checks share: a page generated through the
//! real `<Wasm>` template, served with the runtime under test and the
//! workspace's examples on an ephemeral `HttpServer`, and a uniquely-ported
//! headless chromium whose console the check reads.

use beet::prelude::webdriver::*;
use beet::prelude::*;

/// A browser runtime a check boots: its name, the example package the
/// `just build-wasm-*` recipes build it into, and the recipe.
pub(crate) struct CheckRuntime {
	package: &'static str,
	name: &'static str,
	recipe: &'static str,
}

impl CheckRuntime {
	/// The floor, in the wasm example.
	pub const MIN: Self =
		Self::new("examples/wasm", "beet-min", "build-wasm-min");
	/// The editor middle, in the ui example.
	pub const UI: Self = Self::new("examples/ui", "beet-ui", "build-wasm-ui");
	/// The service worker, in the ui example.
	pub const SW: Self = Self::new("examples/ui", "beet-sw", "build-wasm-sw");
	/// The render middle, in the wasm example.
	pub const RENDER: Self =
		Self::new("examples/wasm", "beet-render", "build-wasm-render");

	const fn new(
		package: &'static str,
		name: &'static str,
		recipe: &'static str,
	) -> Self {
		Self {
			package,
			name,
			recipe,
		}
	}

	/// Its declaration, as its package's `<Package>` holds it.
	fn declaration(&self) -> Result<Runtime> {
		Runtime {
			name: RuntimeName::parse(self.name)?,
			platform: Platform::Browser,
			crates: default(),
		}
		.xok()
	}

	/// Fail unless it is built into its package, naming the recipe.
	pub fn require(&self) {
		let path = Runtime::dir_of(
			&RuntimeName::parse(self.name).unwrap(),
			Platform::Browser,
		)
		.join(&FwdPath::from_canonical(Platform::WASM));
		let path = format!("{}/{path}", self.package);
		if !AbsPath::new_workspace_rel(&path)
			.and_then(fs_ext::exists)
			.unwrap_or_default()
		{
			panic!(
				"missing browser runtime `{path}`, run `just {}`",
				self.recipe
			);
		}
	}
}

/// A whole document around `body`, rendered through the router's templates so
/// the loader contract under test is the one a served page uses. The page's
/// world holds the service worker [`serve_wasm_page`] serves, so a
/// `<ServiceWorkerScript/>` in `body` registers it.
pub(crate) fn wasm_page(body: impl Bundle) -> Result<String> {
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	world.spawn(service_worker());
	let root = world.spawn_template(Snippet::from_bundle(body))?.id();
	let body = HtmlRenderer::new()
		.render(&mut RenderContext::new(
			&mut world,
			root,
			&RequestParts::default(),
		))?
		.to_string();
	format!(
		"<!doctype html>\n<html><head><meta charset=\"utf-8\"/></head><body>{body}</body></html>"
	)
	.xok()
}

/// The service worker the served origin runs: the scene editor example, read
/// through its `/examples/ui` mount, booting [`CheckRuntime::SW`].
fn service_worker() -> ServiceWorker {
	ServiceWorker {
		runtime: RuntimeName::parse(CheckRuntime::SW.name).unwrap(),
		package: Some(Url::coerce("/examples/ui")),
		entry: Some("scene_editor.bsx".into()),
	}
}

/// Serve `page` at `/`, `runtime` at `/runtime`, declared and read from its
/// package, and
/// the workspace's `examples/` on a pre-bound port-0 `HttpServer` in a
/// background app (its own thread, mirroring `run_wasm_browser`'s server
/// shape), returning the bound port.
/// The page is the root route, so a launch booting a `DomServer` lands where
/// the served entry's own page would; the server is not the process's
/// canonical one, so several checks serve at once in one test binary without
/// reading each other's port.
pub(crate) async fn serve_wasm_page(
	page: String,
	runtime: &CheckRuntime,
) -> Result<u16> {
	let workspace = FsStore::new(AbsPath::new_workspace_rel("")?);
	let declaration = runtime.declaration()?;
	let package = FwdPath::new(runtime.package)?;
	let (mut server, on_spawn) =
		HttpServer::bind_loopback(HttpServer::start_mini_with_tcp);
	server.canonical = false;
	let port = server.port.expect("a test server is pre-bound");
	std::thread::spawn(move || {
		let mut app = App::new();
		// RouterPlugin pulls ServerPlugin itself
		app.add_plugins((MinimalPlugins, AsyncPlugin, RouterPlugin));
		app.world_mut()
			.spawn((server, on_spawn, workspace, children![(
				Router::default(),
				children![
					route::new(
						"/",
						exchange_ext::handler(move |_| {
							Response::ok_body(page.clone(), MediaType::Html)
						})
					),
					// the runtime, from its package within the ancestor
					// workspace store, and the entry's package store
					declaration,
					(
						DirPath(package),
						ServeRuntimes { cache: default() }
							.into_snippet_bundle(),
					),
					AssetsDir {
						src: fwd_path!("examples"),
						prefix: default(),
						cache: default(),
					}
					.into_snippet_bundle(),
					service_worker(),
				],
			)]));
		app.run();
	});
	// the pre-bound listener accepts once its app thread is up
	poll_ext::poll_result_async_with(
		async || {
			std::net::TcpStream::connect(("127.0.0.1", port))
				.map(|_| ())
				.map_err(|err| bevyhow!("port {port} not listening: {err}"))
		},
		Duration::from_secs(30),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await?;
	port.xok()
}

/// Drain the console into `log`, streaming each entry for the person watching.
pub(crate) fn drain(console: &Collector<ConsoleEntry>, log: &mut String) {
	for entry in console.drain() {
		cross_log!("{}", entry.text);
		log.push_str(&entry.text);
		log.push('\n');
	}
}
