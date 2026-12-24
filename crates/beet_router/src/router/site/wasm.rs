//! `<Wasm>`: the browser-wasm page template, the serve-side half of beet's
//! browser support.
//!
//! A page built natively and served to the browser is a launch description:
//! the SSR is the first paint, and `<Wasm package entry server>` is the
//! bootstrap of the browser process, emitting the `<script type="module">`
//! that boots the entry's browser runtime beside a
//! `<script type="application/vnd.beet.bootstrap">` carrying the launch's argv.
//! The booted binary appends that argv to its location's own
//! (`js_runtime::args`), so `BootstrapConfig::get()` and the entry's start
//! request read `--entry`/`--package`/`--server` through the one channel every
//! target uses, and the browser resolves its entry through the same launch
//! path as the terminal and the server.
//!
//! Which runtime boots is the package's to say, never the page's: the one its
//! entry runs on in a browser, chosen when the package compiled
//! ([`EntryRuntimes`]). Whether one boots at all is the page's
//! [`BootPolicy`] ([`PageRuntimeQuery`]): a page whose documents need no live
//! world ships no loader.
//!
//! Before either, a classic inline script ([`PreBoot`]) does what must
//! happen before the first paint: it queues the clicks and submits the world
//! will replay once it has adopted the page and, on a page booting on intent,
//! injects the loader when someone reaches for edit mode. A returning
//! editor's page is already theirs when it is served, answered from their
//! fork by the origin's service worker ([`ServiceWorker`]).
//!
//! [`ServiceWorker`]: crate::prelude::ServiceWorker
//!
//! A plain synchronous template, so it renders inside a route's content (where
//! only registered templates resolve, not the build-time BSX tag seam).
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// Emits the loader that boots the entry's browser runtime, and the launch
/// it boots with, where the page needs one.
///
/// The runtime is the one the package's entry runs on in a browser
/// ([`EntryRuntimes`]), its own or a dependency's, served at
/// `/runtime/<name>/browser/` ([`ServeRuntimes`]) and named there by the cid
/// its package record holds for each file, so a new build is a new url and
/// the browser refuses a module whose bytes are not the ones the record names
/// (`fetch`'s `integrity`).
///
/// The loader is a `<script type="module">` importing the wasm-bindgen glue,
/// calling `init({ module_or_path })`, then awaiting an exported async `start`
/// *if the module has one* (the beet binary's wasm entry, shared with the deno
/// runner; a long-running program's future never resolves, which a browser tab
/// is fine with). A static `import { start }` would instead fail module
/// resolution outright, since a missing named export is a link error, not a
/// runtime one.
///
/// The launch is the [`BootstrapConfig`] the props describe, rendered through
/// [`BootstrapConfig::to_script`] into a bootstrap script the binary reads
/// ([`BootstrapConfig::SCRIPT_TYPE`]): `package` names the http store the entry
/// loads through (the site's `<ServePackage/>`, so `/package`; an
/// absolute url reads another origin), `entry` the entry document within it,
/// the package's own entry by default, and `server` which of the entry's
/// declared servers boot (`dom` paints the page; none boots the entry
/// headless). `route` names the command serving the page when the entry is
/// its own CLI (`serve` under a `<CliServer>` root): the process dispatches
/// it, opening at the page's own url rather than dispatching that. A page
/// served by a runtime booted from records ([`PackageRepo`]) boots its own
/// entry on the same release instead, by record and pinned to its cid, the
/// repo read through `package`, so the tab compiles nothing.
///
/// When the loader runs is the page's [`BootPolicy`]: at once puts the loader
/// in the page, on intent holds it until the first click or toggle of an
/// element marked `data-beet-boot` ([`PreBoot::INTENT`], which an
/// `EditButton` carries), and never renders nothing at all. The pre-boot
/// script precedes the loader so it is in place before anything can be
/// clicked. Belongs in the head, before the body parses.
///
/// A world sending its store changes ([`StoreChangesServed`]) has the page's
/// runtime watch its store too, through that channel
/// ([`ClientIoWatch`](crate::prelude::ClientIoWatch)), so an edit on the
/// server reloads what changed in the tab with no page reload. A page its
/// package's source launch serves tells its runtime so
/// ([`PageRuntimeQuery::commits_files`]), which then commits its author's
/// files through that launch.
///
/// ```bsx
/// <Wasm package="/package" server="dom"/>
/// <Wasm package="/package" entry="main.bsx" server="dom" route="serve"/>
/// <Wasm runtime="beet-full" package="/examples/action" entry="malenia.bsx"/>
/// ```
#[template(system)]
pub fn Wasm(
	/// The runtime booting an entry of another package than the one
	/// serving the page, one the serving package ships: a page naming one
	/// boots at once unless it places a [`BootPolicy`]. The entry's own
	/// browser runtime when unwritten.
	#[prop]
	runtime: Option<RuntimeName>,
	/// The package store the browser process loads its entry through, as a url:
	/// the mount a `<ServeBlobs>` publishes (`/package`), or another origin's.
	#[prop]
	package: Option<Url>,
	/// The entry document within `package`, the package's own entry when
	/// unwritten.
	#[prop]
	entry: Option<SmolStr>,
	/// The `--server` selection the entry boots with, eg `dom`.
	#[prop]
	server: Option<SmolStr>,
	/// The entry's command serving the page, eg `serve`, for an entry whose
	/// root is a `CliServer` dispatcher.
	#[prop(default)]
	route: SmolStr,
	store_changes: StoreChangesServed,
	page: PageRuntimeQuery,
) -> Result<impl Bundle> {
	let named = runtime.is_some() || entry.is_some();
	let loader = match page.page_runtime(runtime.as_ref())? {
		Some(runtime) => {
			let server = server.as_deref().map(ServerFilter::new);
			let watch = store_changes.served();
			let source_origin = page.commits_files();
			let launch = match (page.repo(), &package) {
				// served from records: the tab boots the same release by
				// record, through the repo the page's mount publishes
				(Some(repo), Some(url)) if !named => BootstrapConfig {
					server,
					watch,
					source_origin,
					..repo.launch_at(url, BootstrapConfig::get())?
				},
				_ => BootstrapConfig {
					package: package
						.as_ref()
						.map(StoreUri::http)
						.transpose()?,
					entry: entry
						.or_else(|| Some(runtime.entry.as_str().into())),
					server,
					watch,
					source_origin,
					..BootstrapConfig::get().served_launch()
				},
			};
			Some(runtime.loader(&launch, &route)?)
		}
		None => None,
	};
	rsx! { {loader} }.xok()
}

/// What a page boots, as [`PageRuntimeQuery`] resolves it: the policy, and
/// the entry's browser runtime with the cids its record holds for its files.
#[derive(Debug, Clone)]
pub struct PageRuntime {
	/// When it boots, never [`BootPolicy::Never`].
	pub boot: BootPolicy,
	/// The runtime's name.
	pub name: RuntimeName,
	/// Its wasm module's cid, `None` where it was not built when the package
	/// compiled.
	pub wasm: Option<Cid>,
	/// Its glue's cid, as `wasm`.
	pub js: Option<Cid>,
	/// The package's entry document.
	pub entry: FwdPath,
}

impl PageRuntime {
	/// The scripts booting this runtime with `launch`, `route` leading its
	/// argv: the pre-boot queue, the bootstrap where the page names a launch,
	/// and the loader, in the page or held by the pre-boot script.
	pub fn loader(
		&self,
		launch: &BootstrapConfig,
		route: &str,
	) -> Result<Snippet> {
		let folder = Runtime::folder_of(&self.name, Platform::Browser);
		let url = |file: &str, cid: &Option<Cid>| match cid {
			Some(cid) => format!("/{folder}/{file}?build={cid}"),
			None => format!("/{folder}/{file}"),
		};
		let src = url(Platform::WASM, &self.wasm);
		let js = url(Platform::JS, &self.js);
		// the bootstrap only when the page names a launch: a module booting
		// on its own gets no empty script to find
		let bootstrap = (launch != &BootstrapConfig::default()
			|| !route.is_empty())
		.then(|| launch.to_script(route))
		.transpose()?;
		// a dynamic import (not a static one) so a missing `start` is a
		// `undefined` property rather than a module-resolution failure.
		// `default` is the glue's `init`, given the module's response, fetched
		// with the record's integrity so the browser refuses other bytes.
		// Module scripts support top-level await, so `start` runs after init.
		let module = match &self.wasm {
			Some(cid) => {
				format!(
					"fetch({src:?}, {{ integrity: {:?} }})",
					cid.integrity()?
				)
			}
			None => format!("{src:?}"),
		};
		let body = format!(
			"const mod = await import({js:?});\nawait mod.default({{ module_or_path: {module} }});\nawait mod.start?.();"
		);
		// on intent the pre-boot script holds the loader and injects it; at
		// once the loader is in the page
		let (pre_boot, loader) = match self.boot {
			BootPolicy::Intent => (PreBoot::script(Some(&body)), None),
			_ => (PreBoot::script(None), Some(body)),
		};
		rsx! {
			<script>{pre_boot}</script>
			{bootstrap.map(|bootstrap| rsx! {
				<script type=BootstrapConfig::SCRIPT_TYPE>{bootstrap}</script>
			})}
			{loader.map(|body| rsx! {
				<script type="module">{body}</script>
			})}
		}
		.xok()
	}
}

/// What the page being rendered boots, read during its build: its
/// [`BootPolicy`] and the entry's browser runtime.
///
/// The policy is the nearest [`BootPolicy`] placed at or above the page's
/// content or its route, else the eagerest its documents need: the page's
/// own load set ([`LoadSet::need`]), the document a [`ScenePage`] serves or
/// the one its route is written in, and each layout document an ancestor
/// route wraps it in. A page booting a runtime it names, an entry of
/// another package, boots at once unless it places one.
#[derive(SystemParam)]
pub struct PageRuntimeQuery<'w, 's> {
	stack: Option<Res<'w, RequestContextStack>>,
	placed: AncestorQuery<'w, 's, &'static BootPolicy>,
	pages: Query<'w, 's, &'static ScenePage>,
	activations: AncestorQuery<'w, 's, &'static Activation>,
	parents: Query<'w, 's, &'static ChildOf>,
	layouts: Query<'w, 's, &'static Layout>,
	linked: LinkedPackageQuery<'w, 's>,
	repos: AncestorQuery<'w, 's, &'static PackageRepo>,
	#[cfg(feature = "json")]
	commit_routes: Query<'w, 's, (), With<CommitFileRoute>>,
}

impl PageRuntimeQuery<'_, '_> {
	/// Whether the page being rendered is served by its package's source
	/// launch, which commits a file its author writes through its records
	/// route ([`CommitFileRoute`]), so the page's runtime offers the commit
	/// (`--source-origin`).
	pub fn commits_files(&self) -> bool {
		let Some(cx) =
			self.stack.as_ref().and_then(|stack| stack.try_current())
		else {
			return false;
		};
		cfg_if! {
			if #[cfg(feature = "json")] {
				let served = !self.commit_routes.is_empty();
			} else {
				// no records route without json, so no commit through one
				let served = false;
			}
		}
		served
			&& self
				.linked
				.get(cx.route())
				.is_ok_and(|linked| linked.is_source_launch())
	}

	/// The repo the runtime serving the page read its package from, where it
	/// booted from records ([`PackageRepo`]).
	pub fn repo(&self) -> Option<&PackageRepo> {
		let cx = self.stack.as_ref()?.try_current()?;
		self.repos.get(cx.route()).ok()
	}

	/// What the page being rendered boots, `None` for a page booting none:
	/// `named` where the page names the runtime, else the entry's own.
	///
	/// ## Errors
	/// Errors outside a page's render, where no package is linked above its
	/// route, and where a page boots a runtime its package does not serve.
	pub fn page_runtime(
		&self,
		named: Option<&RuntimeName>,
	) -> Result<Option<PageRuntime>> {
		let cx = self
			.stack
			.as_ref()
			.and_then(|stack| stack.try_current())
			.ok_or_else(|| {
				bevyhow!(
					"`<Wasm>` renders in a page, where the request being \
					 built says which page boots what"
				)
			})?;
		let linked = self.linked.get(cx.route())?;
		let boot = match (self.placed.get(cx.content()), named) {
			(Ok(placed), _) => *placed,
			(Err(_), Some(_)) => BootPolicy::Immediate,
			(Err(_), None) => self.needed(&linked, cx.route())?.boot(),
		};
		if boot.is_never() {
			return None.xok();
		}
		let shipped = match named {
			Some(name) => linked.runtime(name, Platform::Browser)?,
			None => linked.entry_runtime(Platform::Browser)?,
		};
		let Some((shipper, runtime)) = shipped else {
			bevybail!(
				"this page boots {}, and the package `{}` serves none: \
				 `<Runtime platform=\"browser\"/>` under its `<Package>`",
				named
					.map(|name| format!("the runtime `{name}`"))
					.unwrap_or_else(|| "a runtime".into()),
				linked.package().package().name
			);
		};
		let file = |name: &'static str| {
			let path = Runtime::folder_of(&runtime.name, Platform::Browser)
				.join(&FwdPath::from_canonical(name));
			shipper
				.package()
				.files()
				.blob(&path)
				.map(|blob| blob.cid.clone())
		};
		PageRuntime {
			boot,
			wasm: file(Platform::WASM),
			js: file(Platform::JS),
			name: runtime.name,
			entry: linked.package().entry().clone(),
		}
		.xsome()
		.xok()
	}

	/// What the documents of the page at `route` need of a runtime.
	fn needed(
		&self,
		linked: &LinkedPackage,
		route: Entity,
	) -> Result<RuntimeNeed> {
		let page = match self.pages.get(route) {
			Ok(page) => page.document.clone(),
			Err(_) => match self.activations.get(route) {
				Ok(activation) => activation.path.clone(),
				Err(_) => linked.package().entry().clone(),
			},
		};
		let mut documents = vec![DocPath::from(page)];
		let mut ancestor = Some(route);
		while let Some(entity) = ancestor {
			if let Ok(Layout(TemplateSource::Document(document))) =
				self.layouts.get(entity)
			{
				documents.push(document.clone());
			}
			ancestor = self.parents.get(entity).ok().map(ChildOf::parent);
		}
		let mut need = RuntimeNeed::NEVER;
		for document in documents {
			let (owner, document) = linked.locate(&document)?;
			let (path, _) = owner.package().scene(&document)?;
			need = need.union(owner.package().load_set(&path)?.need);
		}
		need.xok()
	}
}

/// Whether this world sends its store changes to the pages it serves: a
/// [`ClientIoRoute`](crate::prelude::ClientIoRoute) to join and a watched
/// directory ([`WatchDir`], a `--watch` launch) to change. A binary without
/// the route has no channel, so nothing is served.
#[derive(SystemParam)]
pub struct StoreChangesServed<'w, 's> {
	watched: Query<'w, 's, (), With<WatchDir>>,
	#[cfg(all(
		feature = "client_io",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	routes: Query<'w, 's, (), With<crate::prelude::ClientIoRoute>>,
}

impl StoreChangesServed<'_, '_> {
	/// Whether a page's channel would hear a store change.
	pub fn served(&self) -> bool {
		cfg_if! {
			if #[cfg(all(
				feature = "client_io",
				feature = "http",
				not(target_arch = "wasm32")
			))] {
				!self.routes.is_empty() && !self.watched.is_empty()
			} else {
				let _ = &self.watched;
				false
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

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

	fn runtime(boot: BootPolicy) -> PageRuntime {
		PageRuntime {
			boot,
			name: RuntimeName::parse("beet-min").unwrap(),
			wasm: Some(Cid::raw(b"module")),
			js: Some(Cid::raw(b"glue")),
			entry: fwd_path!("main.bsx"),
		}
	}

	/// The scripts `runtime` boots with `launch`, rendered.
	fn loader(
		runtime: &PageRuntime,
		launch: BootstrapConfig,
		route: &str,
	) -> String {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world.spawn(runtime.loader(&launch, route).unwrap()).id();
		render(&mut world, root)
	}

	// The loader imports the runtime's glue and fetches its module at their
	// place among the runtimes, each named by its cid and the module fetched
	// with the cid's integrity, then optionally awaits `start`. The pre-boot
	// queue precedes it, and a page naming no launch carries no bootstrap.
	#[beet_core::test]
	fn emits_the_module_loader() {
		let runtime = runtime(BootPolicy::Immediate);
		let html = loader(&runtime, default(), "");
		let module = Cid::raw(b"module");
		html.as_str()
			.xpect_contains("<script type=\"module\"")
			.xpect_contains(&format!(
				"await import(\"/runtime/beet-min/browser/main.js?build={}\")",
				Cid::raw(b"glue")
			))
			.xpect_contains(&format!(
				"module_or_path: fetch(\"/runtime/beet-min/browser/main.wasm?build={module}\", {{ integrity: {:?} }})",
				module.integrity().unwrap()
			))
			.xpect_contains("await mod.start?.();")
			.xpect_contains("globalThis.beetPreBoot=")
			.xnot()
			.xpect_contains(BootstrapConfig::SCRIPT_TYPE);
		let pre_boot = html.find(PreBoot::GLOBAL).unwrap();
		let loader = html.find("type=\"module\"").unwrap();
		pre_boot.xpect_less_than(loader);
	}

	// A page booting on intent renders no loader: the pre-boot script holds
	// it, injecting it on a marked click or toggle.
	#[beet_core::test]
	fn boots_on_intent() {
		let launch = BootstrapConfig {
			server: Some(ServerFilter::new("dom")),
			..default()
		};
		loader(&runtime(BootPolicy::Intent), launch, "")
			.xpect_contains("[data-beet-boot]")
			.xpect_contains("m.textContent=\"const mod = await import(")
			.xpect_contains("--server=dom")
			.xnot()
			.xpect_contains("<script type=\"module\"");
	}

	// The launch renders as a bootstrap script before the loader, `route`
	// leading its argv: the package store as an origin-relative http store,
	// the entry within it, and the server selection.
	#[beet_core::test]
	fn renders_the_bootstrap() {
		let launch = BootstrapConfig {
			package: Some(
				StoreUri::http(&Url::coerce("/examples/ui")).unwrap(),
			),
			entry: Some("scene_editor.bsx".into()),
			server: Some(ServerFilter::new("dom")),
			..default()
		};
		let html = loader(&runtime(BootPolicy::Immediate), launch, "serve");
		html.as_str().xpect_contains(
			"<script type=\"application/vnd.beet.bootstrap\">serve --entry=scene_editor.bsx --package=http:examples/ui --server=dom</script>",
		);
		let bootstrap = html.find(BootstrapConfig::SCRIPT_TYPE).unwrap();
		let loader = html.find("type=\"module\"").unwrap();
		bootstrap.xpect_less_than(loader);
	}

	// A runtime not built when its package compiled is still named by its
	// place, unversioned, and fetched with no integrity to check.
	#[beet_core::test]
	fn an_unbuilt_runtime_names_its_place() {
		let mut runtime = runtime(BootPolicy::Immediate);
		runtime.wasm = None;
		runtime.js = None;
		loader(&runtime, default(), "")
			.xpect_contains(
				"await import(\"/runtime/beet-min/browser/main.js\")",
			)
			.xpect_contains(
				"module_or_path: \"/runtime/beet-min/browser/main.wasm\"",
			)
			.xnot()
			.xpect_contains("integrity");
	}

	/// A watched world boots its page's runtime watching only where the
	/// channel exists: without a `ClientIoRoute` the runtime would retry a
	/// socket nothing serves.
	#[cfg(all(
		feature = "client_io",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	fn watches_only_over_a_served_channel() {
		let served = |route: bool| {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let dir = TempDir::new_ws().unwrap();
			world.spawn(beet_net::prelude::WatchDir {
				dir: dir.path().clone(),
				base: beet_net::prelude::BlobStore::temp(),
			});
			if route {
				world.spawn(ClientIoRoute);
			}
			world
				.run_system_once(|changes: StoreChangesServed| changes.served())
				.unwrap()
		};
		served(false).xpect_false();
		served(true).xpect_true();
	}
}

#[cfg(all(test, feature = "compile"))]
mod page_test {
	use crate::launch::entry_build::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// The entry shipping a browser runtime, each of its pages in a layout of
	/// its own.
	const MAIN: &str = r#"<Package name="ui" version="0.1.0">
	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
</Package>
<Router>
	<Route path="plain" {Layout(Document("Plain.bsx"))}><RoutesFolder src="routes"/></Route>
	<Route path="edited" {Layout(Document("Edited.bsx"))}><RoutesFolder src="routes"/></Route>
	<Route path="placed" {(BootPolicy::Never, Layout(Document("Edited.bsx")))}><RoutesFolder src="routes"/></Route>
</Router>"#;

	/// The page at `path` as a browser is served it.
	async fn page(path: &str) -> String {
		let store = test_package::store(&[
			("main.bsx", MAIN),
			(
				"Plain.bsx",
				"<html><head><Wasm/></head><body><slot/></body></html>",
			),
			(
				"Edited.bsx",
				"<html><head><Wasm/></head><body><EditButton/><slot/></body></html>",
			),
			("routes/still.bsx", "<p>still</p>"),
			("routes/counter.bsx", "<p>{$record:count=0}</p>"),
		])
		.await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load(&mut world, &store).await;
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		world
			.entity_mut(router)
			.exchange_str(Request::get(path).with_accept(MediaType::Html))
			.await
	}

	/// The loader of a page booting at once, its module in the page.
	const LOADER: &str = "<script type=\"module\"";

	/// A page boots as soon as the eagerest of its own document and its layout
	/// needs, whichever runtime each could be served by: one runtime shipped
	/// serves both.
	#[beet_core::test]
	async fn boots_as_soon_as_the_page_or_its_layout_needs() {
		page("/plain/still")
			.await
			.xpect_contains("still")
			.xnot()
			.xpect_contains(PreBoot::GLOBAL);
		page("/plain/counter").await.xpect_contains(LOADER);
		page("/edited/still")
			.await
			.xpect_contains(PreBoot::GLOBAL)
			.xnot()
			.xpect_contains(LOADER);
		page("/edited/counter").await.xpect_contains(LOADER);
	}

	/// A placed policy is its author's word over what the documents need.
	#[beet_core::test]
	async fn a_placed_policy_wins() {
		page("/placed/counter")
			.await
			.xnot()
			.xpect_contains(PreBoot::GLOBAL);
	}
}
