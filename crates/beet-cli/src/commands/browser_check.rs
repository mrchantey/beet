//! What the committed browser boot checks share: a page carrying the loader
//! `<Wasm>` renders, served with the runtime under test from the package it
//! is built into and the workspace's examples on an ephemeral `HttpServer`,
//! and a uniquely-ported headless chromium whose console the check reads.

use beet::prelude::webdriver::*;
use beet::prelude::*;

/// A browser runtime a check boots: its name, the example package the
/// `just build-wasm-*` recipes build it into and that package's entry, and
/// the recipe.
pub(crate) struct CheckRuntime {
	package: &'static str,
	entry: &'static str,
	name: &'static str,
	recipe: &'static str,
}

impl CheckRuntime {
	/// The floor, in the wasm example.
	pub const MIN: Self =
		Self::new("examples/wasm", "main.bsx", "beet-min", "build-wasm-min");
	/// The editor middle, in the ui example.
	pub const UI: Self = Self::new(
		"examples/ui",
		"scene_editor.bsx",
		"beet-ui",
		"build-wasm-ui",
	);
	/// The service worker, in the ui example.
	pub const SW: Self = Self::new(
		"examples/ui",
		"scene_editor.bsx",
		"beet-sw",
		"build-wasm-sw",
	);
	/// The render middle, in the wasm example.
	pub const RENDER: Self = Self::new(
		"examples/wasm",
		"main.bsx",
		"beet-render",
		"build-wasm-render",
	);

	const fn new(
		package: &'static str,
		entry: &'static str,
		name: &'static str,
		recipe: &'static str,
	) -> Self {
		Self {
			package,
			entry,
			name,
			recipe,
		}
	}

	/// Fail unless it is built into its package, naming the recipe.
	pub fn require(&self) {
		let path = Runtime::folder_of(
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

	/// Its package, compiled from the example as its publisher compiles it,
	/// the build among its files, and linked as a launch links it.
	pub async fn linked(&self) -> Result<LinkedPackage> {
		let example = BlobStore::new(FsStore::new(AbsPath::new_workspace_rel(
			self.package,
		)?));
		let world = RouterPlugin.into_world();
		// two checks booting runtimes of one example compile it at once
		let (pds, _) = PackageLoader::shared_pds(&example).await?;
		let compiler =
			PackageCompiler::new(DocParsers::of(&world).clone(), pds)
				.with_registration(Some(
					crate_registration!().with_skip_prefix(),
				));
		let report = compiler
			.compile_current(&example, &FwdPath::new(self.entry)?)
			.await?;
		LinkedPackage::open(
			compiler.loader(
				report.package.name.as_str(),
				BlobCache::new(BlobStore::temp()),
			)?,
			&report.package.name,
			&PackageVariant::Branch(report.branch),
		)
		.await
	}

	/// The loader a page booting this runtime with `launch` carries, as
	/// `<Wasm>` renders it, each file named by the cid `linked` holds.
	pub fn loader(
		&self,
		linked: &LinkedPackage,
		launch: BootstrapConfig,
	) -> Result<Snippet> {
		let name = RuntimeName::parse(self.name)?;
		let file = |file: &'static str| {
			linked
				.package()
				.files()
				.blob(
					&Runtime::folder_of(&name, Platform::Browser)
						.join(&FwdPath::from_canonical(file)),
				)
				.map(|blob| blob.cid.clone())
		};
		PageRuntime {
			wasm: file(Platform::WASM),
			js: file(Platform::JS),
			entry: linked.package().entry().clone(),
			name,
		}
		.loader(&launch, "", None)?
		.into_snippet(BootPolicy::Immediate)
		.xok()
	}
}

/// A page a check opens, and the scripts beet wrote into it.
#[derive(Clone)]
pub(crate) struct CheckPage {
	html: String,
	scripts: VouchedScripts,
}

/// A whole document around `body`, rendered through the router's templates so
/// the loader contract under test is the one a served page uses. The page's
/// world holds the service worker [`serve_wasm_page`] serves, so a
/// `<ServiceWorkerScript/>` in `body` registers it.
pub(crate) fn wasm_page(body: impl Bundle) -> Result<CheckPage> {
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
	CheckPage {
		html: format!(
			"<!doctype html>\n<html><head><meta charset=\"utf-8\"/></head><body>{body}</body></html>"
		),
		scripts: world.get::<VouchedScripts>(root).cloned().unwrap_or_default(),
	}
	.xok()
}

/// The service worker the served origin runs: the scene editor example, read
/// through its `/examples/ui` mount, booting [`CheckRuntime::SW`].
fn service_worker() -> ServiceWorker {
	ServiceWorker {
		runtime: RuntimeName::parse(CheckRuntime::SW.name).unwrap(),
		package: Some(Url::coerce("/examples/ui")),
		entry: Some("scene_editor.bsx".into()),
		// checked as a visitor who wrote nothing
		offline: true,
	}
}

/// Serve `page` at `/`, the runtimes `linked`, the package a runtime is
/// built into, serves at `/runtime`, read from its records, and the
/// workspace's `examples/` on a pre-bound port-0 `HttpServer` in a background
/// `App` (its own thread, mirroring `run_wasm_browser`'s server shape),
/// returning the bound port.
/// The page is the root route, so a launch booting a `DomServer` lands where
/// the served entry's own page would; the server is not the process's
/// canonical one, so several checks serve at once in one test binary without
/// reading each other's port.
pub(crate) async fn serve_wasm_page(
	page: CheckPage,
	linked: LinkedPackage,
) -> Result<u16> {
	let workspace = FsStore::new(AbsPath::new_workspace_rel("")?);
	let (mut server, on_spawn) =
		HttpServer::bind_loopback(HttpServer::start_mini_on);
	server.canonical = false;
	let port = server.port.expect("a test server is pre-bound");
	std::thread::spawn(move || {
		let mut app = App::new();
		// RouterPlugin pulls ServerPlugin itself
		app.add_plugins((MinimalPlugins, AsyncPlugin, RouterPlugin));
		app.world_mut()
			.spawn((server, on_spawn, workspace, children![(
				Router::default(),
				// the package whose runtimes are served
				linked,
				children![
					route::new(
						"/",
						exchange_ext::handler(move |_| {
							let mut response = Response::ok_body(
								page.html.clone(),
								MediaType::Html,
							);
							response
								.parts
								.extensions
								.insert(page.scripts.clone());
							response
						})
					),
					ServeRuntimes { cache: default() }.into_snippet_bundle(),
					route::new(
						"examples",
						AssetsFolder {
							src: fwd_path!("examples"),
							cache: default(),
						}
						.into_snippet_bundle()
					),
					service_worker(),
				],
			)]));
		app.run();
	});
	// the pre-bound listener accepts once its server thread is up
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
