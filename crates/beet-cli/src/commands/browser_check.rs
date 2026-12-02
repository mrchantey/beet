//! What the committed browser boot checks share: a page generated through the
//! real `<Wasm>` template, served with the workspace's wasm build outputs and
//! examples on an ephemeral `HttpServer`, and a uniquely-ported headless
//! chromium whose console the check reads.

use beet::prelude::webdriver::*;
use beet::prelude::*;

/// Where the `just build-wasm-*` recipes write the runtimes under test,
/// workspace-relative.
const WASM_DIR: FwdPath = fwd_path!("target/wasm");

/// A whole document around `body`, rendered through the router's templates so
/// the loader contract under test is the one a served page uses. The page's
/// world holds the service worker route [`serve_wasm_page`] serves, so a
/// `<ServiceWorkerScript/>` in `body` registers it.
pub(crate) fn wasm_page(body: impl Bundle) -> Result<String> {
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	world.spawn(worker_route());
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

/// Serve `page` at `/`, the wasm build outputs ([`WASM_DIR`]) at `/wasm` and
/// the workspace's `examples/` on a pre-bound port-0 `HttpServer` in a
/// background app (its own thread, mirroring `run_wasm_browser`'s server
/// shape), returning the bound port.
/// The page is the root route, so a launch booting a `DomServer` lands where
/// the served entry's own page would; the server is not the process's
/// canonical one, so several checks serve at once in one test binary without
/// reading each other's port.
/// The service worker the served origin runs: the scene editor example, read
/// through its `/examples/ui` mount, built at `target/wasm/beet-sw.wasm`.
pub(crate) fn worker_route() -> ServiceWorkerRoute {
	ServiceWorkerRoute {
		src: format!("{WASM_DIR}/beet-sw.wasm").into(),
		package: Some(Url::coerce("/examples/ui")),
		entry: Some("scene_editor.bsx".into()),
	}
}

pub(crate) async fn serve_wasm_page(page: String) -> Result<u16> {
	let workspace = FsStore::new(AbsPath::new_workspace_rel("")?);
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
					// the runtime and the entry's package store, from the ancestor
					// workspace store
					AssetsDir {
						src: WASM_DIR,
						prefix: "wasm".into(),
						cache: default(),
					}
					.into_snippet_bundle(),
					AssetsDir {
						src: fwd_path!("examples"),
						prefix: default(),
						cache: default(),
					}
					.into_snippet_bundle(),
					worker_route(),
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

/// Fail unless the wasm runtime `name` is built into [`WASM_DIR`], naming
/// the recipe that builds it.
pub(crate) fn require_runtime(name: &str, recipe: &str) {
	let path = format!("{WASM_DIR}/{name}");
	if !AbsPath::new_workspace_rel(&path)
		.and_then(fs_ext::exists)
		.unwrap_or_default()
	{
		panic!("missing wasm runtime `{path}`, run `{recipe}`");
	}
}
