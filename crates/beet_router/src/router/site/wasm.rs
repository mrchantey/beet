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
use beet_action::prelude::*;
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
/// loads through (the site's `{ServePackage}`, so `/package`; an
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
/// A page whose package ships a thin runtime
/// ([`Platform::ThinWebRuntime`]) leaves a [`ThinPage`] here in place of its
/// scripts. What the page holds is known only once it is rendered, so the
/// renderer writes them, with the page's [`PageTable`], at the end of its
/// head.
///
/// A world sending its store changes ([`StoreChangesServed`]) has the page's
/// runtime watch its store too, through that channel
/// ([`ClientIoWatch`](crate::prelude::ClientIoWatch)), so an edit on the
/// server reloads what changed in the tab with no page reload. A page its
/// package's source launch serves tells its runtime so
/// ([`PageRuntimeQuery::commits_files`]), which then commits its author's
/// files through that launch.
///
/// A page a policy bounds ([`AllowedHostsPolicy`]) tells its runtime which
/// hosts it was served with, since a tab holding edits its server lacks would
/// work out others ([`BootstrapConfig::page_policy`]).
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
	/// the mount a `{ServeBlobs}` publishes (`/package`), or another origin's.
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
	policies: PagePolicyQuery,
) -> Result<impl Bundle> {
	let named = runtime.is_some() || entry.is_some();
	let page_mount = page.mount();
	// every address the page carries is one its reader's browser asks for
	let mounted = |url: &str| match &page_mount {
		Some(mount) => mount.rebased(url),
		None => url.into(),
	};
	let boot = page.boot(runtime.as_ref())?;
	let loader = match &boot.runtime {
		Some(runtime) => {
			let package =
				package.map(|url| Url::coerce(mounted(&url.to_string())));
			let server = server.as_deref().map(ServerFilter::new);
			let watch = store_changes.served();
			let source_origin = page.commits_files();
			let url_mount =
				page_mount.as_ref().map(|mount| mount.as_str().into());
			let page_policy = policies
				.get(page.context()?.route())?
				.map(|policy| policy.to_launch());
			let launch = match (page.repo(), &package) {
				// served from records: the tab boots the same release by
				// record, through the repo the page's mount publishes
				(Some(repo), Some(url)) if !named => BootstrapConfig {
					server,
					watch,
					source_origin,
					url_mount,
					page_policy,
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
					url_mount,
					page_policy,
					..BootstrapConfig::get().served_launch()
				},
			};
			runtime
				.loader(&launch, &route, page_mount.as_ref())?
				.xsome()
		}
		None => None,
	};
	cfg_if! {
		if #[cfg(feature = "json")] {
			if let Some(src) = &boot.thin {
				return Snippet::from_bundle(ThinPage {
					src: mounted(src),
					need: boot.need,
					placed: boot.placed,
					loader,
					store: page.user_store()?,
					upstream: page.upstream()?,
					sandbox: mounted(&page.sandbox()?),
				})
				.xok();
			}
		}
	}
	match loader {
		Some(loader) => loader.into_snippet(boot.need.boot()),
		None => Snippet::from_bundle(()),
	}
	.xok()
}

/// What a page boots, as [`PageRuntimeQuery`] resolves it.
#[derive(Debug, Clone)]
pub struct PageBoot {
	/// What its documents need, a [`BootPolicy`] placed for it standing for a
	/// full runtime's part.
	pub need: RuntimeNeed,
	/// Whether its policy was placed.
	pub placed: bool,
	/// The full runtime it boots, `None` where it needs none, or where a thin
	/// one may serve all of it and its package ships no other.
	pub runtime: Option<PageRuntime>,
	/// The address of its package's thin runtime
	/// ([`Platform::ThinWebRuntime`]), `None` where it ships none or the page
	/// needs none.
	pub thin: Option<SmolStr>,
}

/// A page's full runtime: the entry's browser runtime with the cids its record
/// holds for its files.
#[derive(Debug, Clone)]
pub struct PageRuntime {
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
	/// Where the `file` of the runtime `name` for `platform` is served, naming
	/// the build whose cid is given, so a browser keeps each for good.
	fn file_url(
		name: &RuntimeName,
		platform: Platform,
		file: &str,
		cid: Option<&Cid>,
	) -> SmolStr {
		let path = format!("/{}/{file}", Runtime::folder_of(name, platform));
		match cid {
			Some(cid) => format!("{path}?build={cid}"),
			None => path,
		}
		.into()
	}

	/// The scripts booting this runtime with `launch`, `route` leading its
	/// argv, each of its files named below `mount`: the bootstrap
	/// where the page names a launch, and the module.
	pub fn loader(
		&self,
		launch: &BootstrapConfig,
		route: &str,
		mount: Option<&UrlMount>,
	) -> Result<PageLoader> {
		let url = |file: &str, cid: &Option<Cid>| {
			let url = Self::file_url(
				&self.name,
				Platform::Browser,
				file,
				cid.as_ref(),
			);
			mount.map(|mount| mount.rebased(&url)).unwrap_or(url)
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
		PageLoader {
			bootstrap,
			module: format!(
				"const mod = await import({js:?});\nawait mod.default({{ module_or_path: {module} }});\nawait mod.start?.();"
			),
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
	upstreams: AncestorQuery<'w, 's, &'static UpstreamRecord>,
	sandboxes: Query<'w, 's, &'static ScriptSandbox>,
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

	/// The path the page's url space is served below, `None` where it is
	/// served where it is asked for.
	pub fn mount(&self) -> Option<UrlMount> {
		UrlMount::of(self.stack.as_ref()?.try_current()?.parts())
	}

	/// Where a tab showing the page keeps its user's records.
	pub fn user_store(&self) -> Result<Option<EntryUserStore>> {
		self.linked
			.get(self.context()?.route())?
			.package()
			.body()
			.try_get::<EntryUserStore>()
	}

	/// The row naming the package the user's records follow, as the first
	/// write of one lays it beside them.
	pub fn upstream(&self) -> Result<Option<Value>> {
		self.upstreams
			.get(self.context()?.route())
			.ok()
			.map(|upstream| upstream.to_record_value())
			.transpose()?
			.map(AtprotoValue::into_wire)
			.xok()
	}

	/// The address the page's router answers the document a script is run in
	/// at.
	pub fn sandbox(&self) -> Result<SmolStr> {
		self.sandboxes
			.get(self.context()?.router())?
			.src
			.clone()
			.xok()
	}

	/// The request the page is rendered for.
	fn context(&self) -> Result<&RequestContext> {
		self.stack
			.as_ref()
			.and_then(|stack| stack.try_current())
			.ok_or_else(|| {
				bevyhow!(
					"`<Wasm>` renders in a page, where the request being \
					 built says which page boots what"
				)
			})
	}

	/// What the page being rendered boots: `named` where the page names the
	/// runtime, else the entry's own.
	///
	/// ## Errors
	/// Errors outside a page's render, where no package is linked above its
	/// route, and where a page boots a runtime its package does not serve.
	pub fn boot(&self, named: Option<&RuntimeName>) -> Result<PageBoot> {
		let cx = self.context()?;
		let linked = self.linked.get(cx.route())?;
		let (need, placed) = match (self.placed.get(cx.content()), named) {
			// a page placing none is what the server rendered, whatever it
			// holds
			(Ok(BootPolicy::Never), _) => (RuntimeNeed::NEVER, true),
			(Ok(placed), None) => {
				let need = RuntimeNeed {
					full: *placed,
					..self.needed(&linked, cx.route())?
				};
				(need, true)
			}
			(Ok(placed), Some(_)) => (RuntimeNeed::full(*placed), true),
			(Err(_), Some(_)) => {
				(RuntimeNeed::full(BootPolicy::Immediate), false)
			}
			(Err(_), None) => (self.needed(&linked, cx.route())?, false),
		};
		let file = |shipper: &LinkedPackage,
		            name: &RuntimeName,
		            platform: Platform,
		            file: &'static str| {
			let path = Runtime::folder_of(name, platform)
				.join(&FwdPath::from_canonical(file));
			shipper
				.package()
				.files()
				.blob(&path)
				.map(|blob| blob.cid.clone())
		};
		let thin = match cfg!(feature = "json") && !need.thin.is_never() {
			true => linked.entry_runtime(Platform::ThinWebRuntime)?,
			false => None,
		}
		.map(|(shipper, runtime)| {
			let (name, platform) = (&runtime.name, runtime.platform);
			let js = file(&shipper, name, platform, Platform::JS);
			PageRuntime::file_url(name, platform, Platform::JS, js.as_ref())
		});
		let need = match (thin.is_some(), placed) {
			(true, _) => need,
			// the policy placed, not the eagerer of it and what is held
			(false, true) => RuntimeNeed::full(need.full),
			(false, false) => need.into_full(),
		};
		if need.is_never() {
			return PageBoot {
				need,
				placed,
				runtime: None,
				thin,
			}
			.xok();
		}
		let shipped = match named {
			Some(name) => linked.runtime(name, Platform::Browser)?,
			None => linked.entry_runtime(Platform::Browser)?,
		};
		let runtime = match shipped {
			Some((shipper, runtime)) => {
				let file = |name: &'static str| {
					file(&shipper, &runtime.name, Platform::Browser, name)
				};
				PageRuntime {
					wasm: file(Platform::WASM),
					js: file(Platform::JS),
					entry: linked.package().entry().clone(),
					name: runtime.name.clone(),
				}
				.xsome()
			}
			// a thin runtime may yet serve all of it
			None if need.full.is_never() => None,
			None => bevybail!(
				"this page boots {}, and the package `{}` serves none: \
				 `<Runtime platform=\"browser\"/>` under its `<Package>`",
				named
					.map(|name| format!("the runtime `{name}`"))
					.unwrap_or_else(|| "a runtime".into()),
				linked.package().package().name
			),
		};
		PageBoot {
			need,
			placed,
			runtime,
			thin,
		}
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

/// Finds the script of a served page that nothing will run: an [`OnEvent`],
/// ie a `<button bx:event:click=".."/>`, in a page whose package ships no
/// runtime for a browser. The page looks right and its button does nothing,
/// so the server says so as it serves it, once for each route. What stands in
/// a `<noscript>` is not for a browser running scripts, so is let be.
#[derive(SystemParam)]
pub(crate) struct UnansweredScript<'w, 's> {
	scripts: Query<'w, 's, (&'static OnEvent, &'static ChildOf)>,
	elements: Query<'w, 's, &'static Element>,
	tree: RenderTreeQuery<'w, 's>,
	linked: LinkedPackageQuery<'w, 's>,
	told: Query<'w, 's, (), With<ToldUnanswered>>,
}

/// Marks a route whose [`UnansweredScript`] was told of.
#[derive(Component)]
struct ToldUnanswered;

impl UnansweredScript<'_, '_> {
	/// Warns of the unanswered script of the page at `root` that `route`
	/// serves at `path`, the first time it is served.
	pub(crate) fn tell(
		world: &mut World,
		route: Entity,
		root: Entity,
		path: &str,
	) {
		let message = world.with_state::<UnansweredScript, _>(|unanswered| {
			unanswered.message(route, root, path)
		});
		if let Some(message) = message {
			warn!("{message}");
			world.entity_mut(route).insert(ToldUnanswered);
		}
	}

	/// What to say of the page at `root`, `None` where its package ships a
	/// runtime, it holds no script, or it was told of.
	fn message(
		&self,
		route: Entity,
		root: Entity,
		path: &str,
	) -> Option<String> {
		if self.scripts.is_empty() || self.told.contains(route) {
			return None;
		}
		let linked = self.linked.get(route).ok()?;
		let ships_runtime = [Platform::Browser, Platform::ThinWebRuntime]
			.into_iter()
			.any(|platform| {
				!matches!(linked.entry_runtime(platform), Ok(None))
			});
		if ships_runtime {
			return None;
		}
		let page = self
			.tree
			.iter_descendants_inclusive(root)
			.collect::<HashSet<_>>();
		self.scripts
			.iter()
			.filter(|(_, parent)| page.contains(&parent.parent()))
			.find(|(_, parent)| {
				!self.tree.iter_ancestors_inclusive(parent.parent()).any(
					|ancestor| {
						self.elements
							.get(ancestor)
							.is_ok_and(|element| element.tag() == "noscript")
					},
				)
			})
			.map(|(script, _)| {
				format!(
					"the page `{path}` runs a script on a `{}`, and in a \
					 browser nothing will run it: `{}` ships no browser \
					 runtime, `<Runtime platform=\"browser\"/>` under its \
					 `<Package>`. A page with none asks the server from a \
					 script file: \
					 https://beet.org/docs/how-to/shared-list",
					script.event,
					linked.package().package().name
				)
			})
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

/// The loader as the pre-boot script holds it.
#[cfg(test)]
const HELD: &str = "LOADER=\"const mod = await import(";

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

	fn runtime() -> PageRuntime {
		PageRuntime {
			name: RuntimeName::parse("beet-min").unwrap(),
			wasm: Some(Cid::raw(b"module")),
			js: Some(Cid::raw(b"glue")),
			entry: fwd_path!("main.bsx"),
		}
	}

	/// The scripts `runtime` boots with `launch` by `boot`, rendered.
	fn loader(
		runtime: &PageRuntime,
		boot: BootPolicy,
		launch: BootstrapConfig,
		route: &str,
	) -> String {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let loader = runtime.loader(&launch, route, None).unwrap();
		let root = world
			.spawn_template(loader.into_snippet(boot))
			.unwrap()
			.id();
		render(&mut world, root)
	}

	// The loader imports the runtime's glue and fetches its module at their
	// place among the runtimes, each named by its cid and the module fetched
	// with the cid's integrity, then optionally awaits `start`. The pre-boot
	// queue precedes it, and a page naming no launch carries no bootstrap.
	#[beet_core::test]
	fn emits_the_module_loader() {
		let html = loader(&runtime(), BootPolicy::Immediate, default(), "");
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
			.xpect_contains(PreBoot::GLOBAL)
			.xnot()
			.xpect_contains(BootstrapConfig::SCRIPT_TYPE);
		let pre_boot = html.find(PreBoot::GLOBAL).unwrap();
		let loader = html.find("<script type=\"module\"").unwrap();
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
		loader(&runtime(), BootPolicy::Intent, launch, "")
			.xpect_contains("INTENT=\"[data-beet-boot]\"")
			.xpect_contains(HELD)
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
		let html = loader(&runtime(), BootPolicy::Immediate, launch, "serve");
		html.as_str().xpect_contains(
			"<script type=\"application/vnd.beet.bootstrap\">serve --entry=scene_editor.bsx --package=http:examples/ui --server=dom</script>",
		);
		let bootstrap = html.find(BootstrapConfig::SCRIPT_TYPE).unwrap();
		let loader = html.find("<script type=\"module\"").unwrap();
		bootstrap.xpect_less_than(loader);
	}

	// A runtime not built when its package compiled is still named by its
	// place, unversioned, and fetched with no integrity to check.
	#[beet_core::test]
	fn an_unbuilt_runtime_names_its_place() {
		let mut runtime = runtime();
		runtime.wasm = None;
		runtime.js = None;
		loader(&runtime, BootPolicy::Immediate, default(), "")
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
	use super::HELD;
	use crate::launch::entry_build;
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

	/// The page at `path` of the entry `main` over `files`, as a browser is
	/// served it.
	async fn served(
		main: &str,
		files: &[(&str, &str)],
		path: &str,
	) -> Response {
		let store = test_package::store(
			&[("main.bsx", main)]
				.into_iter()
				.chain(files.iter().copied())
				.collect::<Vec<_>>(),
		)
		.await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		// the binary's own build, which a runtime's crates are read from
		world.spawn(
			CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
				.with_graph(&[("web", &[] as &[&str]), ("web_ui", &["web"])])
				.with_skip_prefix(),
		);
		let root = test_package::load(&mut world, &store).await;
		get(&mut world, root, path).await
	}

	/// The page at `path` of the entry loaded at `root`.
	async fn get(world: &mut World, root: Entity, path: &str) -> Response {
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		world
			.entity_mut(router)
			.exchange(Request::get(path).with_accept(MediaType::Html))
			.await
	}

	/// The page at `path` of [`MAIN`].
	async fn page(path: &str) -> String {
		served(
			MAIN,
			&[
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
			],
			path,
		)
		.await
		.unwrap_str()
		.await
	}

	/// The loader of a page booting at once, its module in the page.
	const LOADER: &str = "<script type=\"module\">";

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

	/// A button nothing in a browser will press is told of once, wherever
	/// the page holds it, and not where the package ships a runtime.
	#[beet_core::test]
	async fn tells_of_a_button_nothing_answers() {
		const BUTTON: &str =
			r#"<button bx:event:click="target.reset_space()">Reset</button>"#;
		const NO_SCRIPT: &str = r#"<noscript><button bx:event:click="target.reset_space()">Reset</button></noscript>"#;
		for (package, page, is_told) in [
			(r#"<Package name="todos"/>"#, BUTTON, true),
			(r#"<Package name="todos"/>"#, "<p>still</p>", false),
			(r#"<Package name="todos"/>"#, NO_SCRIPT, false),
			(
				r#"<Package name="todos"><Runtime name="ui" platform="browser" features=["web_ui"]/></Package>"#,
				BUTTON,
				false,
			),
		] {
			let main = format!(
				r#"{package}<Router {{Layout(Document("Page.bsx"))}}><RoutesFolder src="routes"/></Router>"#
			);
			let store = test_package::store(&[
				("main.bsx", main.as_str()),
				("Page.bsx", "<html><body><slot/></body></html>"),
				("routes/list.bsx", page),
			])
			.await;
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			world.spawn(
				CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
					.with_graph(&[
						("web", &[] as &[&str]),
						("web_ui", &["web"]),
					])
					.with_skip_prefix(),
			);
			let root = test_package::load(&mut world, &store).await;
			get(&mut world, root, "/list").await.unwrap_str().await;
			world
				.query::<&super::ToldUnanswered>()
				.iter(&world)
				.count()
				.xpect_eq(is_told as usize);
		}
	}

	/// A placed policy is its author's word over what the documents need.
	#[beet_core::test]
	async fn a_placed_policy_wins() {
		page("/placed/counter")
			.await
			.xnot()
			.xpect_contains(PreBoot::GLOBAL);
	}

	/// An entry shipping `runtimes`, its users' records kept in a tab's
	/// `todos`.
	fn thin_main(runtimes: &str) -> String {
		format!(
			r#"<Package name="todos" version="0.1.0">{runtimes}</Package>
<IndexedDbStore bx:cfg="feature:web" db_name="todos" {{(JsonTableStore{{path:".records"}}, UserTableStore)}}/>
<Router {{Layout(Document("Page.bsx"))}}><RoutesFolder src="routes"/></Router>"#
		)
	}

	/// A full runtime for the browser.
	const FULL: &str =
		r#"<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>"#;
	/// A thin one.
	const THIN: &str = r#"<Runtime name="beet-thin" platform="thin-web"/>"#;

	/// The page whose document is `page`, served by an entry shipping
	/// `runtimes`.
	async fn served_page(runtimes: &str, page: &str) -> String {
		served_thin(&thin_main(runtimes), page)
			.await
			.unwrap_str()
			.await
	}

	/// The page whose document is `page`, served by the entry `main`.
	async fn served_thin(main: &str, page: &str) -> Response {
		served(main, &thin_files(page), "/page").await
	}

	/// The files beside an entry whose page is `page`.
	fn thin_files(page: &str) -> [(&'static str, &str); 4] {
		[
			(
				"Page.bsx",
				"<html><head><Wasm/><title>Todos</title></head><body><slot/></body></html>",
			),
			(
				"Name.bsx",
				"<StringField name=\"name\"/><b>{$prop:name}</b>",
			),
			(
				"Shown.bsx",
				"<StringField name=\"name\"/><Show when=$prop:name><template><i>named</i></template></Show>",
			),
			("routes/page.bsx", page),
		]
	}

	/// The table a page carries.
	fn table(page: &str) -> Option<PageTable> {
		page.split_once(&format!(
			"<script type=\"{}\">",
			PageTable::SCRIPT_TYPE
		))
		.and_then(|(_, rest)| rest.split_once("</script>"))
		.map(|(text, _)| PageTable::from_script(text).unwrap())
	}

	/// A table as a snapshot reads best.
	fn shown(table: &PageTable) -> String {
		// the sandbox's address without the digest of what it holds
		let sandbox = table.sandbox.split('?').next().unwrap().into();
		json_ext::to_string_pretty(&PageTable {
			sandbox,
			..table.clone()
		})
		.unwrap()
	}

	/// What a page with both runtimes says of `page`.
	async fn thin_table(page: &str) -> PageTable {
		table(&served_page(&format!("{FULL}{THIN}"), page).await).unwrap()
	}

	/// A counter is a thin runtime's whole: its binding found by its node, its
	/// script as it runs, and the full runtime held for whoever asks.
	#[beet_core::test]
	async fn a_counter_needs_no_full_runtime() {
		let page = served_page(
			&format!("{FULL}{THIN}"),
			r#"<article bx:scope="counter">
	<p>Beets eaten today: {$record:count=0}</p>
	<button bx:event:click="target.with_field('count', count => count + 1)">Ate one</button>
</article>"#,
		)
		.await;
		page.as_str()
			.xpect_contains("Beets eaten today: 0")
			// after everything else in the head, so nothing the table finds by
			// its place is moved
			.xpect_contains("<title>Todos</title><script>")
			.xpect_contains("</script></head>")
			.xpect_contains(HELD)
			.xnot()
			.xpect_contains(LOADER);
		shown(&table(&page).unwrap()).xpect_snapshot();
	}

	/// A page of a package shipping no thin runtime carries no table, and
	/// boots as it did.
	#[beet_core::test]
	async fn no_thin_runtime_no_table() {
		let page = served_page(FULL, "<p>{$record:count=0}</p>").await;
		table(&page).xpect_none();
		page.xpect_contains(LOADER)
			.xpect_contains("</script><title>Todos</title></head>");
	}

	/// Nothing on the page follows a record, so nothing is carried.
	#[beet_core::test]
	async fn a_page_of_prose_carries_nothing() {
		served_page(&format!("{FULL}{THIN}"), "<p>still</p>")
			.await
			.xnot()
			.xpect_contains("<script");
	}

	/// A package shipping a thin runtime alone serves a counter, and refuses a
	/// page it cannot serve rather than leave it dead.
	#[beet_core::test]
	async fn a_thin_runtime_alone() {
		let page = served_page(THIN, "<p>{$record:count=0}</p>").await;
		table(&page).unwrap().bindings.len().xpect_eq(1);
		page.xpect_contains(PreBoot::GLOBAL)
			.xnot()
			.xpect_contains(HELD);
		served_thin(&thin_main(THIN), "<input value=$record:name/>")
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the package `todos` serves none");
	}

	/// A release says all the table does: a build reading its records alone,
	/// compiling nothing, carries what the source served, but for the release
	/// it is followed by.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_release_carries_the_same_table() {
		let page = r#"<p bx:scope="counter">{$record:count=0}</p><button bx:event:click="target.set_field('count', 1)">one</button>"#;
		let main = thin_main(THIN);
		let source = StoreUri::parse("memory://thin-release").unwrap();
		let mut files = vec![("main.bsx", main.as_str())];
		files.extend(thin_files(page));
		// held: a named memory store lives while a handle to it does
		let _source = test_package::published(&source, "todos", &files).await;
		let uri = StoreUri::parse(
			"at://did:web:localhost/todos?pds=memory://thin-release/.beet/pds",
		)
		.unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_resolved(
			&mut world,
			entry_build::resolve_entry(Some(&uri), None, None)
				.await
				.unwrap(),
			Inert,
		)
		.await;
		let released = get(&mut world, root, "/page").await.unwrap_str().await;
		let released = table(&released).unwrap();
		PageTable {
			upstream: released.upstream.clone(),
			..table(&served_page(THIN, page).await).unwrap()
		}
		.xpect_eq(released);
	}

	/// Each way a field shows: an attribute, a class beside the element's
	/// others, two in one text and one passed to another document.
	#[beet_core::test]
	async fn finds_each_place_a_field_shows() {
		thin_table(
			r#"<Entity {Record{value:{user:{name:"Ada"}, tone:"warm", count:1.5}}}>
	<a class=$record:tone bx:token:display=Flex title=$record:user.name>{$record:user.name} ate {$record:count}</a>
	<Instance document="Name.bsx" props={name:$record:user.name}/>
</Entity>"#,
		)
		.await
		.xref()
		.xmap(shown)
		.xpect_snapshot();
	}

	/// What a page holds beside what a thin runtime serves boots a full one
	/// at once, and the table says which field it follows.
	#[beet_core::test]
	async fn a_structural_consumer_needs_a_full_runtime() {
		for page in [
			// read by the same document, and through a prop
			r#"<p>{$record:name="Ada"}</p><Show when=$record:name><template><i>named</i></template></Show>"#,
			r#"<p>{$record:name="Ada"}</p><Instance document="Shown.bsx" props={name:$record:name}/>"#,
			// a control writes what it shows
			r#"<p>{$record:name="Ada"}</p><input value=$record:name/>"#,
		] {
			let page = served_page(&format!("{FULL}{THIN}"), page).await;
			page.as_str().xpect_contains(LOADER);
			let table = table(&page).unwrap();
			table.bindings.len().xpect_eq(1);
			table.subjects[0].full.xpect_eq(vec![SmolStr::from("name")]);
		}
	}

	/// A binding a thin runtime could not serve as a full one does is no part
	/// of the table, and its page boots a full one.
	#[beet_core::test]
	async fn never_serves_what_it_would_get_wrong() {
		for page in [
			// a browser gives the row a body it was not written in
			"<table><tr><td>{$record:count=0}</td></tr></table>",
			// a script has no number for it
			"<p>{$record:count=9007199254740993}</p>",
			// a named record is a row of its own, no patch
			r#"<Entity {Record{id:"org.beet.beetmania.visits"}}><p>{$record:count=0}</p></Entity>"#,
			// one in the user's home is no patch of this package's
			r#"<Entity {Record{id:"org.beet.profile"}}><p>{$record:city="nowhere"}</p></Entity>"#,
			// the session's layer is above the store a script writes
			"<section {Draft}><p>{$record:count=0}</p><button>Save</button></section>",
			"<section {(InMemoryTableStore, SessionTableStore)}><p>{$record:count=0}</p></section>",
			// the page's address holds what the record shows
			"<p {Record{value:{count:0}}} {RecordParams}>{$record:count}</p>",
		] {
			let main = format!(
				r#"{}
<Collection name="org.beet.beetmania.visits"><U32Field name="count"/></Collection>
<Collection name="org.beet.profile" from="home" key="literal:self"/>"#,
				thin_main(&format!("{FULL}{THIN}"))
			);
			let page = served_thin(&main, page).await.unwrap_str().await;
			page.as_str().xpect_contains(LOADER);
			table(&page).xpect_none();
		}
	}

	/// The script of an element narrowed to read is refused its writes in the
	/// words a full runtime uses.
	#[beet_core::test]
	async fn a_narrowed_script_carries_its_refusal() {
		let table = thin_table(
			r#"<p>{$record:count=0}</p><button bx:event:click="target.set_field('count', 1)" {ScriptConfig{write:{exclude:["*"]}}}>one</button>"#,
		)
		.await;
		let reach = table.scripts[0].record.clone().unwrap();
		reach.read.xpect_none();
		reach
			.write
			.unwrap()
			.as_str()
			.xpect_contains("script may not write `org.beet.core#record`");
	}
}
