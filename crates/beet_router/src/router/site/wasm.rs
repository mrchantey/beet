//! `<Wasm>`: the browser-wasm page template, the serve-side half of beet's
//! browser support.
//!
//! A page built natively and served to the browser is a launch description:
//! the SSR is the first paint, and `<Wasm src package entry server>` is the
//! bootstrap of the browser process, emitting the `<script type="module">`
//! that boots the wasm `beet` binary beside a
//! `<script type="application/vnd.beet.bootstrap">` carrying the launch's argv.
//! The booted binary appends that argv to its location's own
//! (`js_runtime::args`), so `BootstrapConfig::get()` and the entry's start
//! request read `--entry`/`--package`/`--server` through the one channel every
//! target uses, and the browser resolves its entry through the same launch
//! path as the terminal and the server.
//!
//! Before either, a classic inline script ([`PreBoot`]) does what must
//! happen before the first paint: it queues the clicks and submits the world
//! will replay once it has adopted the page, hides the body for a returning
//! editor, and, on a page booting on intent, injects the loader when someone
//! reaches for edit mode.
//!
//! A plain synchronous template, so it renders inside a route's content (where
//! only registered templates resolve, not the build-time BSX tag seam).
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// Emits the loader that boots a wasm `beet` binary in the browser, and the
/// launch it boots with.
///
/// The loader is a `<script type="module">` importing the wasm-bindgen glue,
/// calling `init({ module_or_path })`, then awaiting an exported async `start`
/// *if the module has one* (the beet binary's wasm entry, shared with the deno
/// runner; a long-running program's future never resolves, which a browser tab
/// is fine with). `start` is optional so this stays a general wasm loader: a
/// module that boots from its `main` and needs no entry call mounts here
/// unchanged. A static `import { start }` would instead fail module resolution
/// outright, since a missing named export is a link error, not a runtime one.
///
/// The launch is the [`BootstrapConfig`] the props describe, rendered through
/// [`BootstrapConfig::to_script`] into a bootstrap script the binary reads
/// ([`BootstrapConfig::SCRIPT_TYPE`]): `package` names the http store the entry
/// loads through (the site's `<ServeBlobs prefix="package"/>`, so `/package`; an
/// absolute url reads another origin), `entry` the entry document within it,
/// and `server` which of the entry's declared servers boot (`dom` paints the
/// page; none boots the entry headless). `route` names the command serving
/// the page when the entry is its own CLI (`serve` under a `<CliServer>`
/// root): the process dispatches it, opening at the page's own url rather
/// than dispatching that. A page naming no launch mounts a module that boots
/// on its own.
///
/// `js` defaults to `src` with its `.wasm` extension swapped for `.js` (the
/// wasm-bindgen pair `build-wasm` emits), so a page need only name the `.wasm`.
///
/// `boot` is the page's [`BootPolicy`]: `immediate` (the default) puts the
/// loader in the page, `intent` holds it until the first click or toggle of
/// an element marked `data-beet-boot` ([`PreBoot::INTENT`], which the scene
/// editor's disclosure carries), so a static page costs nothing until someone
/// reaches for edit mode; a returning editor, whose fork the served page does
/// not show, boots at once either way. The pre-boot script precedes the
/// loader so it is in place before anything can be clicked. Belongs in the
/// head, before the body parses.
///
/// A world sending its store changes ([`StoreChangesServed`]) has the page's
/// runtime watch its store too, through that channel
/// ([`ClientIoWatch`](crate::prelude::ClientIoWatch)), so an edit on the
/// server reloads what changed in the tab with no page reload.
///
/// ```bsx
/// <Wasm src="/wasm/beet-ui.wasm" package="/package" entry="scene_editor.bsx" server="dom" boot="intent"/>
/// <Wasm src="/wasm/beet-ui.wasm" package="/package" entry="main.bsx" server="dom" route="serve"/>
/// ```
#[template(system)]
pub fn Wasm(
	/// The wasm runtime url, eg `/wasm/beet-min.wasm`.
	#[prop]
	src: String,
	/// The wasm-bindgen glue url; defaults to `src` with `.wasm` swapped for `.js`.
	#[prop(default)]
	js: String,
	/// The package store the browser process loads its entry through, as a url:
	/// the mount a `<ServeBlobs>` publishes (`/package`), or another origin's.
	#[prop]
	package: Option<Url>,
	/// The entry document within `package`, eg `main.bsx`.
	#[prop]
	entry: Option<SmolStr>,
	/// The `--server` selection the entry boots with, eg `dom`.
	#[prop]
	server: Option<SmolStr>,
	/// The entry's command serving the page, eg `serve`, for an entry whose
	/// root is a `CliServer` dispatcher.
	#[prop(default)]
	route: SmolStr,
	/// When the wasm loads: at once, or on intent.
	#[prop(default)]
	boot: BootPolicy,
	store_changes: StoreChangesServed,
) -> Result<impl Bundle> {
	let js = if js.is_empty() {
		src.strip_suffix(".wasm")
			.map(|stem| format!("{stem}.js"))
			.unwrap_or_else(|| format!("{src}.js"))
	} else {
		js
	};
	let package = package.as_ref().map(StoreUri::http).transpose()?;
	let fork_mark = package.as_ref().map(StoreUri::fork_mark);
	let launch = BootstrapConfig {
		package,
		entry,
		server: server.as_deref().map(ServerFilter::new),
		watch: store_changes.served(),
		..default()
	};
	// the bootstrap only when the page names a launch: a module booting on its
	// own gets no empty script to find
	let bootstrap = (launch != BootstrapConfig::default() || !route.is_empty())
		.then(|| launch.to_script(&route))
		.transpose()?;
	// a dynamic import (not a static one) so a missing `start` is a `undefined`
	// property rather than a module-resolution failure. `default` is the glue's
	// `init`, the wasm-bindgen `--target web` entry; the object form lets the page
	// point at an explicit `.wasm` rather than the glue's default. Module scripts
	// support top-level await, so `start` runs after init resolves.
	let body = format!(
		"const mod = await import({js:?});\nawait mod.default({{ module_or_path: {src:?} }});\nawait mod.start?.();"
	);
	// on intent the pre-boot script holds the loader and injects it; at once
	// the loader is in the page
	let (pre_boot, loader) = match boot {
		BootPolicy::Immediate => {
			(PreBoot::script(fork_mark.as_deref(), None), Some(body))
		}
		BootPolicy::Intent => {
			(PreBoot::script(fork_mark.as_deref(), Some(&body)), None)
		}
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
	use crate::prelude::*;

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

	// `<Wasm src>` emits the module loader, deriving the `.js` glue url from the
	// `.wasm` name, calling the glue's default export (`init`) with an explicit
	// `module_or_path`, then optionally awaiting `start`. The import is dynamic and
	// the `start` call optional, so a module without that export still mounts. A
	// page naming no launch carries no bootstrap script, and no package store no
	// pre-paint bit; the pre-boot queue precedes the loader either way.
	#[beet_core::test]
	fn wasm_emits_module_loader() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn_template(rsx! { <Wasm src="/assets/min.wasm"/> })
			.unwrap()
			.id();
		let html = render(&mut world, root);
		html.as_str()
			.xpect_contains("<script type=\"module\"")
			.xpect_contains("await import(\"/assets/min.js\")")
			.xpect_contains("module_or_path: \"/assets/min.wasm\"")
			.xpect_contains("await mod.start?.();")
			.xpect_contains("globalThis.beetPreBoot=")
			.xnot()
			.xpect_contains(BootstrapConfig::SCRIPT_TYPE)
			.xnot()
			.xpect_contains("localStorage");
		let pre_boot = html.find(PreBoot::GLOBAL).unwrap();
		let loader = html.find("type=\"module\"").unwrap();
		pre_boot.xpect_less_than(loader);
	}

	// `<Wasm package boot="intent">` renders no loader: the pre-boot script holds
	// it, injecting it on a marked click or toggle, or at once for a browser
	// marked as holding a fork of the package store.
	#[beet_core::test]
	fn wasm_boots_on_intent() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn_template(rsx! {
				<Wasm src="/wasm/beet-ui.wasm" package="/package" entry="scene_editor.bsx" server="dom" boot=BootPolicy::Intent/>
			})
			.unwrap()
			.id();
		render(&mut world, root)
			.xpect_contains("localStorage.getItem(\"beet:fork:http:package\")")
			.xpect_contains("[data-beet-boot]")
			.xpect_contains("m.textContent=\"const mod = await import(")
			.xpect_contains("--server=dom")
			.xnot()
			.xpect_contains("<script type=\"module\"");
	}

	// `<Wasm src js>` honors an explicit `js` glue url over the derived default.
	#[beet_core::test]
	fn wasm_honors_explicit_js() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn_template(rsx! { <Wasm src="/a/min.wasm" js="/b/glue.js"/> })
			.unwrap()
			.id();
		render(&mut world, root).xpect_contains("await import(\"/b/glue.js\")");
	}

	// `<Wasm package entry server>` renders the launch as a bootstrap script before
	// the loader: the package store as an origin-relative http store, the entry within
	// it, and the server selection, in the argv the browser appends to its own.
	#[beet_core::test]
	fn wasm_renders_the_bootstrap() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn_template(rsx! {
				<Wasm src="/wasm/beet-ui.wasm" package="/examples/ui" entry="scene_editor.bsx" server="dom"/>
			})
			.unwrap()
			.id();
		let html = render(&mut world, root);
		html.as_str().xpect_contains(
			"<script type=\"application/vnd.beet.bootstrap\">--entry=scene_editor.bsx --package=http:examples/ui --server=dom</script>",
		);
		// the bootstrap precedes the loader, so it is in the document before
		// the module boots
		let bootstrap = html.find(BootstrapConfig::SCRIPT_TYPE).unwrap();
		let loader = html.find("type=\"module\"").unwrap();
		bootstrap.xpect_less_than(loader);
		// an absolute package store keeps its origin
		let root = world
			.spawn_template(rsx! {
				<Wasm src="/wasm/beet-min.wasm" package="https://beet.org/package" entry="hello.bsx"/>
			})
			.unwrap()
			.id();
		render(&mut world, root).xpect_contains(
			"--entry=hello.bsx --package=https://beet.org/package<",
		);
	}

	// `<Wasm route>` leads the launch with the command serving the page, so
	// an entry that is its own CLI dispatches it in the browser too.
	#[beet_core::test]
	fn wasm_leads_with_the_route() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn_template(rsx! {
				<Wasm src="/wasm/beet-ui.wasm" package="/package" entry="main.bsx" server="dom" route="serve"/>
			})
			.unwrap()
			.id();
		render(&mut world, root).xpect_contains(
			">serve --entry=main.bsx --package=http:package --server=dom</script>",
		);
	}

	/// A watched world boots its page's runtime watching only where the
	/// channel exists: without a `ClientIoRoute` the runtime would retry a
	/// socket nothing serves.
	#[cfg(feature = "client_io")]
	#[beet_core::test]
	fn watches_only_over_a_served_channel() {
		let boots_watching = |route: bool| {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let dir = TempDir::new_ws().unwrap();
			world.spawn(beet_net::prelude::WatchDir {
				dir: dir.path().clone(),
				base: beet_net::prelude::BlobStore::temp(),
			});
			if route {
				world.spawn(ClientIoRoute);
			}
			let root = world
				.spawn_template(rsx! {
					<Wasm src="/wasm/beet-ui.wasm" package="/package" entry="main.bsx"/>
				})
				.unwrap()
				.id();
			render(&mut world, root).contains("--watch")
		};
		boots_watching(false).xpect_false();
		boots_watching(true).xpect_true();
	}
}
