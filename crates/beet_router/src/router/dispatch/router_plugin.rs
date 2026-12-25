use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;
#[cfg(feature = "std")]
use beet_ui::prelude::*;

/// Plugin that registers route-building observers for actions.
///
/// Automatically constructs a [`RouteTree`] on the root ancestor whenever
/// actions are spawned in an entity hierarchy. The route-building observers are
/// shared across std and no_std; the std build additionally wires the scene /
/// asset / charcell rendering pipeline and the reflect registrations the
/// help/scene routes and `scene`/scripting need (all std-only). Scene
/// routes register as actions (via [`PageRoot`] + [`ActionMeta`]), so there is
/// no separate scene observer.
#[derive(Default)]
pub struct RouterPlugin;

impl Plugin for RouterPlugin {
	fn build(&self, app: &mut App) {
		// stores, secrets, themes and rules resolve by ancestry
		app.install_types::<CorePlugin>();
		// the table wire protocol over a mounted route (`<ServeTables
		// prefix="tables"/>`), the table twin of `ServeBlobs`, gated as its
		// std-only `scene_routes` module is
		// a route run inside its package's tables (`PartitionAction`), and
		// the handler its host runs it with
		#[cfg(feature = "std")]
		app.install_types::<PartitionActionMiddleware>();
		#[cfg(all(feature = "std", feature = "json"))]
		app.install_types::<ServeTables>()
			.register_type::<ServeTablesHandler>()
			.register_type::<RequireRuntimeKey>()
			// a partition moved between table stores and proved moved
			.register_type::<CopyTables>()
			.register_type::<VerifyTables>()
			.register_type::<VerifyStores>()
			.register_type::<ExportTables>();
		// check g's run through a deployed stage's mount
		#[cfg(all(feature = "std", feature = "json", feature = "testing"))]
		app.register_type::<TableConformance>();
		// a package's own records served to its visitors (`<ServeRecords/>`)
		#[cfg(all(feature = "std", feature = "json", feature = "scene"))]
		app.install_types::<ServeRecords>();
		// a site's user signed in to their own account from its pages
		// (`<AtprotoSignInRoutes/>`)
		#[cfg(feature = "atproto")]
		app.install_types::<(AtprotoPlugin, AtprotoSignInRoutes)>()
			.add_observer(AtprotoSignInRoutes::sign_in)
			.add_observer(AtprotoSignInRoutes::offer_account)
			.add_observer(AtprotoSignInRoutes::create_account)
			.add_observer(AtprotoSignInRoutes::sign_out);
		// the pages of a PDS (`<PdsPages/>`)
		#[cfg(feature = "pds_host")]
		app.install_types::<PdsPages>();
		// the signed purge of a Worker's cache (`<PurgeCache path=".."/>`)
		#[cfg(all(feature = "std", feature = "json"))]
		app.install_types::<PurgeCache>()
			.register_type::<PurgeCacheHandler>();
		app.install_types::<(
			ActionPlugin,
			AsyncPlugin,
			// the `RuntimeConfig` a layout binds through
			// `$res:RuntimeConfig.title`: registered and seeded there, so a
			// routerless runtime can author one too.
			BootstrapPlugin,
		)>()
		.add_observer(insert_action_path)
		.add_observer(insert_path_pattern_for_late_path_partial)
		// the eight triggers that dirty a `RouteTree`: a url space root
		// appearing (a root `PathPartial`, so a routeless router still owns
		// a tree), a route joining or leaving the tree (`PathPattern`
		// insert/remove), a route being hidden or unhidden (`RouteHidden`
		// insert/remove), a reader declaring its params (a `RouteParams` or
		// `SubtreeParams` insert, which can land after its route joined
		// the tree, ie a `children!` step spawned behind the route), and a
		// template build settling its slots (`SpawnTemplate`, which
		// reparents routes without touching any of those). Each just wakes
		// `rebuild_dirty_route_trees`, which resolves what actually changed.
		.add_observer(queue_route_tree_rebuild_on_root)
		.add_observer(queue_route_tree_rebuild_on_insert::<PathPattern>)
		.add_observer(queue_route_tree_rebuild_on_remove::<PathPattern>)
		.add_observer(queue_route_tree_rebuild_on_insert::<RouteHidden>)
		.add_observer(queue_route_tree_rebuild_on_remove::<RouteHidden>)
		.add_observer(queue_route_tree_rebuild_on_insert::<RouteParams>)
		.add_observer(queue_route_tree_rebuild_on_insert::<SubtreeParams>)
		.add_observer(rebuild_route_tree_on_build)
		// a build's wakes wait for it to end, so its routes rebuild once
		.init_resource::<DeferredRouteTreeWakes>()
		.add_observer(rebuild_route_trees_on_batch_end)
		// a replaced route outlives the swap while a request holds it
		.add_systems(Update, despawn_idle_retired);
		// documents read as scenes, and a loaded scene's routes settle their
		// parents after the load, on every target that loads scenes (the esp
		// scene server among them).
		#[cfg(feature = "scene")]
		app.install_types::<ScenePlugin>()
			.add_observer(rebuild_route_trees_on_load);
		// `CfgExcluded` (a beet_core component) is reported here, where
		// dispatch lives: an unmet declaration fails any call at or under it
		// naming the missing features.
		#[cfg(feature = "scene")]
		app.add_observer(report_cfg_excluded);

		// no_std-core reflect registrations: these types are shared across std
		// and no_std and reflection works on bare metal, so register them
		// unconditionally to keep scene-loading reflection available on no_std.
		// `register_type` initialises the `AppTypeRegistry` if the `App` has not
		// added one, so this is safe without an explicit registry.
		app.register_type::<InterruptOnRun>()
			.register_type::<InterruptOnEnd>()
			.register_type::<PathPartial>()
			.register_type::<PathPattern>()
			// what `--help` says a route does, for the routes that share a
			// handler and differ by what they carry
			.register_type::<RouteDescription>()
			.register_type::<RequestLogger>()
			.register_type::<NoCacheHeaders>()
			.register_type::<CacheHeaders>()
			.register_type::<CacheHeadersMiddleware>()
			// a page's policy, from the hosts its site declares
			.register_type::<AllowedHostsPolicy>()
			.register_type::<CorsHandler>()
			.register_type::<CorsConfig>()
			// the strict url space, refusing a param its route does not take
			.register_type::<RejectUnknownParams>()
			.register_type::<Router>()
			// what a document mounts wherever it is instanced
			.register_type::<RouteMounts>()
			.register_type::<MountedRoutes>()
			// a child-sequenced route is `<Route path=".." {ExchangeSequence}>` with
			// the steps as direct children (the sequence reads its direct children).
			.register_type::<ExchangeSequence>()
			// the explicit fan-out route (`<Route path="all" {RouteMatrix{..}}>`):
			// the matrix itself, the per-verb child route it spawns, and that
			// child's dispatch action.
			.register_type::<RouteMatrix>()
			.register_type::<RouteMatrixStep>();

		// the server model, on every target: routers and servers go together,
		// so a server spread on a router starts when its entity's start walk
		// reaches it, and an embedded entry declares its own
		// `<HttpServer {CallOnReady}>`
		app.install_types::<ServerPlugin>()
			// every beet_net registration: the store types and the store-path
			// resolution observers (`FolderPath` / `BlobPath` -> scoped
			// `BlobStore` / `Blob`), which `ServeBlobs` resolves by ancestry,
			// the request leaf and the vault declarations
			.install_types::<NetPlugin>();
		// the scripted route marker in the one instantiation `<ScriptRoute>`
		// builds: the whole request in, whatever the script returned out.
		// `Script<Value, Value>` itself is registered upstream by
		// `ActionPlugin`, the sole registered instantiation, so base-name tag
		// resolution stays unambiguous.
		#[cfg(feature = "scripting")]
		app.register_type::<ExchangeScript<
			Value,
			Value,
			ScriptInputMarker,
			ScriptAnswerMarker,
		>>()
		// the markup-friendly `<ScriptRoute path=".." script=".."/>` front-end
		.install_types::<ScriptRoute>()
		// the console-capturing entry action, so a
		// `<script {ExchangeScriptElement}>` entry resolves it. The backend it
		// runs on is `Script`'s compile-time choice, so this rides the
		// backend-agnostic `scripting` feature.
		.register_type::<ExchangeScriptElement>();

		// std-only: the scene/asset/charcell rendering pipeline (help pages,
		// markdown/html scenes → ANSI/text) and the reflect registrations for
		// the help/navigate middleware, which live in the std-only `help` /
		// `navigate` render-media modules. no_std routers dispatch and fall back
		// to plain text without any of this.
		#[cfg(feature = "std")]
		{
			// the global palette and the material rule set every layout, help
			// page and card draws in, installed first so the router's own rules
			// (the card stack's, the page shell's) extend it and win a tie
			app.install_types::<material::MaterialStylePlugin>();
			// a record bound to the query of the page showing it
			// (`{RecordParams}` on the record)
			app.install_types::<RecordParamsPlugin>();
			// every document a route serves parses through the parser
			// registry, and every scene route renders through the render
			// target registry
			app.install_types::<(ParsePlugin, RenderPlugin)>();
			// the Office formats a route serves and writes
			#[cfg(feature = "ooxml")]
			app.install_types::<OoxmlPlugin>();
			// a router a `CardDeck` marks steps as a stack of cards
			app.install_types::<CardStackPlugin>();
			app
				// the scene routes' render params and the media a request resolves
				.register_type::<RenderRoot>()
				.register_type::<MediaIngestPolicy>()
				// template routes render through the charcell layout/paint
				// pipeline; without it the `PostParseTree` schedule has no systems
				// and ANSI output is blank.
				.install_types::<(
					CharcellPlugin,
					// per-request route content is built through the template
					// substrate (`spawn_template`), which needs the template plugins.
					TemplatePlugin,
					RecordPlugin,
					// a page, a layout or an entry instantiating a document
					SceneStorePlugin,
				)>()
				// the re-entrant stack of request-scoped render contexts the
				// layout middleware pushes onto and layout widgets read the top of.
				.init_resource::<RequestContextStack>()
				// a page's build resumed after a load, ie an `<Instance>`,
				// reads its request as the page did
				.install(BuildScope::layer::<RequestContext>())
				.register_type::<HelpHandler>()
				.register_type::<NavigateHandler>()
				// the color scheme a page is themed by, read leniently by
				// `PageClasses` beneath every extractor rendering through it
				.install(PageClasses::declare_scheme_on::<HelpHandler>())
				// the diagnostic pages: the help/not-found route list and the
				// navigation-failure error page, both rendered through the layout.
				.install_types::<(RouteList, NotFoundPage, ErrorPage)>()
				// per-route metadata, bindable via the reserved ref, eg
				// `$entity:PageRoot/DocMeta.title`
				.register_type::<DocMeta>()
				// the no-code render-diagnostics config, patchable from markup
				// like `RuntimeConfig`, eg `<RenderDiagnostics unknown_class="Off"/>`
				.register_type::<RenderDiagnostics>()
				// the no-code site surface: markup-resolved router components
				// (a `Layout` spread) and the by-name
				// route-aware head/sidebar widgets.
				.register_type::<Layout>()
				.register_type::<ServerIsland>()
				.register_type::<ServerIslandsRoute>()
				// the declared icon set `RouteHead` links, deriving its own files,
				// and the social cards it points each page's preview at
				.register_type::<IconSet>()
				.install_types::<SocialCards>()
				// what a `<FolderIndex item=..>` card reads beside its entry's frontmatter
				.register_type::<FolderEntry>()
				.install(PageClasses::declare_scheme_on::<Layout>())
				.install_types::<(
					RouteHead,
					RouteSidebar,
					// the generated listing of documents in folders a content index
					// page places instead of a hand-maintained list, eg
					// `<FolderIndex sort="order desc"/>`
					FolderIndex,
					// a form over a route's inputs, invoking it on submission
					RouteFormPlugin,
					// the opening a layout places above a page's body, the fields
					// of its own `DocMeta` its `FrontmatterBody` names
					FrontmatterHeader,
					YouTubeEmbed,
					// the page shell a layout wraps its pages in, a tool's as it
					// stands (`<Router {Layout(Template("PageShell"))}>`) and a
					// site's under its own chrome
					// (`<PageShell flow=ShellFlow::Document>`)
					PageShell,
					// the machine-readable faces of a site, each an opt-in static
					// route scoped by where it is declared
					Robots,
					Sitemap,
					RssFeed,
					// the island route, declared once at a router's root, and the
					// live region of a page it answers
					ServerIslands,
					// the standard blob-store agent toolset, for agent scenes (eg a
					// thread's `<StoreToolset/>`); the store itself is mounted with a
					// plain `{FsStore{path:..}}`.
					StoreToolset,
				)>();
			// the search index is a json document, so it rides the format's
			// feature
			#[cfg(feature = "json")]
			app.install_types::<SearchIndex>();
			// the runtime's own state at `/status`, html for a person and json
			// for a probe, opted into like any other route
			app.register_type::<Status>();
			// the analytics beacon at `/analytics`, opted into beside the
			// middleware recording page views
			#[cfg(feature = "json")]
			app.register_type::<AnalyticsBeacon>();
			// `<RoutesFolder src=".."/>`: its pages read off the package record's
			// metadata as it lands, and again as its package is linked again
			app.register_type::<RoutesFolder>()
				.register_type::<ScenePage>()
				.add_observer(RoutesFolder::spawn_on_insert)
				.add_observer(RoutesFolder::respawn_on_relink)
				// a reloaded package's pages checked and repainted
				.add_observer(follow_package_reload)
				.add_observer(show_reload_failure)
				.add_observer(clear_reload_failure)
				// the scene editor's route, opened by navigating to its url
				.register_type::<SceneEditorPage>()
				.add_observer(navigate_to_scene_editor);
			// a requirement hoists into the load set the loader checks, and
			// secrets into the package record the launch loads before the
			// entry activates; each resolves in every build, so a binary that
			// never reads secrets (a cloud box's) builds the tag inert
			app.register_type::<RequireCfg>().register_type::<Secrets>();
			// the no-code static-asset mount: `ServeBlobs` owns its mount prefix and
			// inserts its own greedy capture + handler, serving from the nearest
			// self-or-ancestor store, eg `<AssetsFolder src="assets"/>`.
			// Cross-platform, so the wasm Worker resolves a served site's asset routes.
			app.install_types::<(
				Route,
				// the renamed-page redirect (`<Redirect path="post-1"
				// redirect="full-stack-bevy"/>`), an ordinary GET route
				// answering a 301
				Redirect,
			)>()
			// the redirect's target as plain data, read by dispatch
			.register_type::<RedirectTo>()
			// the document-field route (`<FieldRoute path=".." field=".."
			// verb="push"/>`): a typed document action plus the
			// `ExchangeOverload` that markup cannot spread for itself.
			.install_types::<FieldRoute>()
			.register_type::<FieldVerb>()
			// the persistent page route (`<Route path="/" {FixedPage}>`): its
			// declared children are one live tree served by every request.
			.register_type::<FixedPage>()
			// the per-request page route (`<Route path="notes" {PrefabPage}>`):
			// its one `<template>` child cloned for every request.
			.register_type::<PrefabPage>()
			// a document's fields opted in as the inputs of the route
			// rendering it (`<Instance {RequestProps}/>` in that template)
			.install_types::<RequestPropsPlugin>()
			// and the package a page's tab boots, at `/package`
			.install_types::<(ServeBlobs, ServePackage)>()
			.register_type::<ServeBlobsHandler>()
			// each account's home package at `/@<handle>`, a route of the
			// host's (`<ServeHandles/>`)
			.register_type::<ServeHandles>()
			// any document in the store a request names, rendered as it
			// accepts (`<DocumentView/>`, `view docs/plan.docx`)
			.register_type::<DocumentView>()
			// the markup-declared folder mount (`<AssetsFolder src=.. prefix=..>`):
			// `ServeBlobs` scoped to a subfolder of the inherited store.
			.install_types::<(
				AssetsFolder,
				// the browser runtimes a page boots, at `/runtime`
				ServeRuntimes,
				// the browser-wasm page template: the module loader plus the launch
				// a served page boots a wasm `beet` binary with.
				Wasm,
				// a page's registration of the origin's service worker
				ServiceWorkerScript,
			)>()
			.register_type::<ServeRuntimesHandler>()
			// the origin's service worker, among the runtimes
			.register_type::<ServiceWorker>();
			// the channel between a server and its clients
			#[cfg(feature = "client_io")]
			app.install_types::<ClientIoPlugin>();
			// the site widgets' own rules (the page shell's scroll region, the
			// index heading link), extending the global entity's rule set the way
			// the card-stack rules do, so they compose with the material set and
			// override the bare tag rules on a tie.
			app.world_mut()
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules(page_shell_rules())
				.extend_rules(folder_index_rules());
			#[cfg(feature = "pds_host")]
			app.world_mut()
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules(pds_page_rules());
			// the browser's server, declarable beside the others
			// (`<CallOnReady {(HttpServer, TuiServer, DomServer, ..)}>`) on every
			// target so an entry keeps its shape; its facet boots the DOM host
			// when the start walk selects `dom`, in a browser tab only.
			app.register_type::<DomServer>();
			// the live-TUI server, declarable in a router markup spread
			// (`<Router {(TuiServer, ..)}>`); its `on_add` hook boots the
			// terminal surface when the start walk selects `tui`.
			#[cfg(feature = "tui")]
			app.register_type::<TuiServer>().install((
				SubtreeParams::declare_on::<
					TuiServer,
					(BootParams, ServerParams),
				>(),
				PageClasses::declare_scheme_on::<TuiServer>(),
				SessionTheme::declare_on::<TuiServer>(),
			));
			// the multi-tenant SSH-TUI server, likewise declarable in a markup
			// spread. Registered by feature rather than by `SshTuiPlugin` (which
			// adds the per-connection behavior), so an entry naming it resolves in
			// any binary that linked the transport.
			#[cfg(feature = "ssh")]
			app.register_type::<SshTuiServer>().install((
				SubtreeParams::declare_on::<
					SshTuiServer,
					(BootParams, ServerParams),
				>(),
				// each session's request pins its scheme, ie the one its
				// layer sets, on every page it opens
				PageClasses::declare_scheme_on::<SshTuiServer>(),
			));
			// files a script derives from resources, ie the logo svgs
			#[cfg(feature = "scripting")]
			app.register_type::<ScriptDerivation>()
				// the document a page runs scripts in, and where it is served
				.register_type::<ScriptSandbox>()
				.install_types::<ServeScriptSandbox>();
			// a document's picture written as an animated svg
			#[cfg(feature = "vector")]
			app.register_type::<AnimatedSvgDerivation>();
			// a spoken line and its cue, and a short tone, each a wav
			#[cfg(feature = "vector_audio")]
			app.register_type::<SpeechDerivation>()
				.register_type::<ToneDerivation>();
			// a document's sound and its cues, the files a static player plays
			#[cfg(all(feature = "vector_audio", not(target_arch = "wasm32")))]
			app.register_type::<AudioMixDerivation>();
			// a document's timeline exported as an mp4
			#[cfg(all(feature = "vector_video", not(target_arch = "wasm32")))]
			app.register_type::<VideoDerivation>();

			// cross-transport analytics: the request-middleware type is serde/std,
			// registered so `<AnalyticsMiddleware/>` can author it. The storage +
			// persistence observer need the json store surface, and are inert until
			// an `<AnalyticsConfig/>` is spawned, so nothing records until a site
			// opts in with that on-switch.
			app.register_type::<AnalyticsMiddleware>();
			// a site's standard.site declaration, the folder declaration it
			// finds its publications by, its index and the well-known routes
			// it serves
			#[cfg(feature = "dag_cbor")]
			app.install_types::<StandardSite>();
			// an article's comments and the link to reply, registered with
			// the records so a build without `atproto` fails the comments
			// island over to its fallback rather than swapping in nothing
			#[cfg(feature = "dag_cbor")]
			app.install_types::<(StandardSiteComments, StandardSiteReplyLink)>(
			);
			// the publish sequence's steps, which write to a public repo and fetch
			// the live site; the route declaring them is gated on the same
			// feature, so no build loads them inert
			#[cfg(feature = "atproto")]
			app.register_type::<StandardSitePublish>()
				.register_type::<StandardSiteAnnounce>()
				.register_type::<StandardSiteIndexWrite>()
				.register_type::<StandardSiteProbe>();
			// the optional standard site `content` formats, Leaflet today
			#[cfg(feature = "standard_site_extra")]
			app.install((LeafletRenderer, LeafletParser::all()));
			#[cfg(feature = "json")]
			app.add_plugins(analytics_plugin);
			// a site's page-load count: each live terminal recording its own,
			// the control a layout mounts and the count a page shows
			#[cfg(all(feature = "json", feature = "scene"))]
			app.add_observer(record_terminal_load)
				.install_types::<(VisitRecorder, VisitCount)>();
		}
	}
}

/// Observer that listens for new actions and inserts their [`PathPattern`].
/// Any [`PathPartial`] will be collected so long as it is spawned at the same
/// time as the action, even if it comes after it in the tuple. This is because,
/// unlike OnAdd component hooks, observers run after the entire tree is spawned.
///
/// Only actions whose entity directly carries a [`PathPartial`] become routes.
/// Descendants of a route entity (eg sequence steps) are skipped.
fn insert_action_path(
	ev: On<Insert<ActionMeta>>,
	ancestors: Query<&ChildOf>,
	paths: Query<&PathPartial>,
	mut commands: Commands,
) -> Result {
	// only entities that have their own PathPartial become routes; children of a
	// route (eg sequence steps) have no PathPartial themselves, and a url space
	// root (a `Router`) bounds its subtree rather than being a route itself.
	if !paths.get(ev.entity).is_ok_and(|path| !path.is_root) {
		return Ok(());
	}
	commands
		.entity(ev.entity)
		.insert(PathPattern::collect(ev.entity, &ancestors, &paths)?);
	Ok(())
}

/// Observer that catches the scene-load case where [`PathPartial`] is
/// inserted *after* [`ActionMeta`], so [`insert_action_path`] would have
/// short-circuited. Re-runs the path collection here.
fn insert_path_pattern_for_late_path_partial(
	ev: On<Insert<PathPartial>>,
	ancestors: Query<&ChildOf>,
	paths: Query<&PathPartial>,
	actions: Query<(), (With<ActionMeta>, Without<PathPattern>)>,
	mut commands: Commands,
) -> Result {
	// ActionMeta must already be present, PathPattern not yet computed, and a url
	// space root is not itself a route (see `insert_action_path`).
	if !actions.contains(ev.entity)
		|| paths.get(ev.entity).is_ok_and(|path| path.is_root)
	{
		return Ok(());
	}
	commands
		.entity(ev.entity)
		.insert(PathPattern::collect(ev.entity, &ancestors, &paths)?);
	Ok(())
}

/// Observer that wakes [`rebuild_dirty_route_trees`] when a url space root
/// appears, a [`PathPartial::root`] (every `Router`). The root is not itself a
/// route, so no [`PathPattern`] insert ever fires for it; without this wake a
/// router with no routes would never get a tree, and every request into it,
/// `--help` included, would fail dispatch rather than answer not-found.
fn queue_route_tree_rebuild_on_root(
	ev: On<Insert<PathPartial>>,
	paths: Query<&PathPartial>,
	mut commands: Commands,
) {
	if paths.get(ev.entity).is_ok_and(|path| path.is_root) {
		queue_route_tree_rebuild(&mut commands, ev.entity);
	}
}

/// Observer that wakes [`rebuild_dirty_route_trees`] whenever `T` is inserted
/// on any entity: a route joining the tree ([`PathPattern`]), a route being
/// hidden ([`RouteHidden`]) or a reader declaring its params ([`RouteParams`],
/// [`SubtreeParams`]).
///
/// The wake is deferred (queued rather than run inline), so by the time it
/// runs the insert has settled — in particular so a route added via a bundle's
/// `ChildOf` has already landed in its parent's [`Children`], which is not
/// guaranteed yet at the point this observer itself fires.
fn queue_route_tree_rebuild_on_insert<T: Component>(
	ev: On<Insert<T>>,
	mut commands: Commands,
) {
	queue_route_tree_rebuild(&mut commands, ev.entity);
}

/// Observer that wakes [`rebuild_dirty_route_trees`] whenever `T` is removed
/// from any entity, including via despawn: a route leaving the tree
/// ([`PathPattern`]) or a hidden route being unhidden ([`RouteHidden`]).
///
/// `On<Remove<T>>` fires *before* the component actually leaves the entity, so
/// resolving the dirty namespace here (rather than in the woken system, which
/// runs later) would still see `T` present; the wake is deferred for the same
/// reason as the insert half, and the reconciler itself works out what
/// changed via [`RemovedComponents`].
///
/// What it does record is the url space the entity sits in while its
/// ancestry is still whole, for a despawn, after which nothing can find it:
/// see [`RebuildWake::namespace`].
fn queue_route_tree_rebuild_on_remove<T: Component>(
	ev: On<Remove<T>>,
	parents: Query<&ChildOf>,
	partials: Query<&PathPartial>,
	alive: Query<Entity>,
	mut commands: Commands,
) {
	let whole = parents
		.iter_ancestors(ev.entity)
		.all(|ancestor| alive.contains(ancestor));
	let namespace = whole
		.then(|| PathPattern::namespace_root(ev.entity, &parents, &partials));
	queue_route_tree_wake(&mut commands, RebuildWake {
		entity: ev.entity,
		namespace,
	});
}

/// What woke a [`rebuild_dirty_route_trees`]: the entity whose route state
/// changed and, for a removal, the url space it sat in.
#[derive(Debug, Clone, Copy)]
struct RebuildWake {
	/// The entity whose [`PathPattern`], [`RouteHidden`], [`RouteParams`] or
	/// [`SubtreeParams`] changed.
	entity: Entity,
	/// The namespace root the entity sat in when its removal was observed,
	/// read while its ancestry was whole. `None` for an insert, and for a
	/// removal whose parent was already gone (a top-down despawn reaching a
	/// child after its parent), which leaves the namespace unknown.
	namespace: Option<Entity>,
}

/// The wakes an open [`WorldBatch`] deferred, rebuilt together as it ends
/// ([`rebuild_route_trees_on_batch_end`]).
#[derive(Debug, Default, Resource)]
struct DeferredRouteTreeWakes(Vec<RebuildWake>);

/// Queue a wake of [`rebuild_dirty_route_trees`] for `entity`, deferred past
/// whatever structural change triggered it.
///
/// The triggering entity is passed *in* rather than left to be rediscovered by
/// change detection: several routes commonly join one router in a single
/// command flush, and every wake in that flush shares one change tick, so only
/// the first run would see a [`Changed`] filter answer true. Every later
/// route, in particular the last one added, would then be dropped from the
/// tree with nothing left to wake it again.
fn queue_route_tree_rebuild(commands: &mut Commands, entity: Entity) {
	queue_route_tree_wake(commands, RebuildWake {
		entity,
		namespace: None,
	});
}

/// Queue `wake`, which rebuilds at once outside a [`WorldBatch`] and waits for
/// the batch to end inside one.
///
/// Bevy applies each command's own commands before the next, so a wake queued
/// per route still runs once per route: a router of n routes built together
/// rebuilt its whole tree n times. A build is a batch, so its routes rebuild
/// their url space once.
fn queue_route_tree_wake(commands: &mut Commands, wake: RebuildWake) {
	commands.queue(move |world: &mut World| {
		world.resource_mut::<DeferredRouteTreeWakes>().0.push(wake);
		if !WorldBatch::is_open(world) {
			rebuild_deferred_route_trees(world);
		}
	});
}

/// Observer rebuilding the trees an ended [`WorldBatch`] deferred.
fn rebuild_route_trees_on_batch_end(
	_: On<WorldBatchEnd>,
	mut commands: Commands,
) {
	commands.queue(rebuild_deferred_route_trees);
}

/// Run [`rebuild_dirty_route_trees`] once over every deferred wake.
fn rebuild_deferred_route_trees(world: &mut World) {
	let wakes =
		core::mem::take(&mut world.resource_mut::<DeferredRouteTreeWakes>().0);
	if wakes.is_empty() {
		return;
	}
	if let Ok(Err(err)) =
		world.run_system_cached_with(rebuild_dirty_route_trees, wakes)
	{
		world.handle_command_error::<RouteTree>(err);
	}
}

/// Recomputes every dirty [`RouteTree`] namespace: the one grouping walk
/// ([`RouteTreeBuilder::rebuild_subtree`]) that every trigger in this module
/// funnels into, run once per dirty namespace root rather than once per
/// changed entity.
///
/// Each wake names an entity whose [`PathPattern`], [`RouteHidden`],
/// [`RouteParams`] or [`SubtreeParams`] changed, handed over by the waking
/// observer, and a batch hands over every wake it deferred.
/// An insert or a live removal leaves the entity and its ancestry intact, so
/// [`PathPattern::namespace_root`] answers
/// and only that namespace is dirty. A despawn does not: by the time this runs
/// the entity is gone, so the namespace its removal recorded is dirty, and
/// none at all once that namespace went with it, its tree gone too. A
/// removal that recorded none, its parent already gone when it was observed,
/// rebuilds every existing namespace this pass instead. So a subtree torn
/// down leaves first, ie a thread a route built for one request, rebuilds
/// only the url spaces that survive it.
///
/// The [`Changed`] query is the *mutation* half, since a path edited in place
/// fires no insert observer, and is a superset filter only, never the sole
/// source of dirt: several wakes in one flush share one change tick, so every
/// run after the first sees it empty.
fn rebuild_dirty_route_trees(
	wakes: In<Vec<RebuildWake>>,
	changed: Query<Entity, Or<(Changed<PathPattern>, Changed<RouteHidden>)>>,
	all_entities: Query<Entity>,
	mut builder: RouteTreeBuilder,
) -> Result {
	let mut dirty: HashSet<Entity> = HashSet::new();

	for entity in changed.iter() {
		dirty.insert(builder.namespace_of(entity));
	}
	let mut sweep = false;
	for wake in wakes.iter() {
		// `all_entities` (an unfiltered `Query<Entity>`) is the only reliable
		// liveness check, since ancestry-based lookups fail alike for "gone"
		// and for "alive but parentless"/"alive but no `PathPartial`".
		match (all_entities.contains(wake.entity), wake.namespace) {
			(true, _) => {
				dirty.insert(builder.namespace_of(wake.entity));
			}
			// a despawn took the route with it, out of the url space it
			// recorded
			(false, Some(namespace)) => {
				if all_entities.contains(namespace) {
					dirty.insert(namespace);
				}
			}
			// a despawn whose url space is unknown, so sweep every namespace
			(false, None) => sweep = true,
		}
	}
	if sweep {
		dirty.extend(builder.existing_roots());
	}

	// a url space nested in another dirty one rebuilds with it
	let outermost = dirty
		.iter()
		.copied()
		.filter(|root| {
			!dirty.iter().any(|other| {
				other != root && builder.is_at_or_under(*root, *other)
			})
		})
		.collect::<Vec<_>>();
	for root in outermost {
		builder.rebuild_subtree(root)?;
	}
	Ok(())
}

/// Observer that rebuilds the [`RouteTree`] of a built template's url space,
/// because SLOT RESOLUTION reparents content after its routes were registered.
///
/// The `PathPattern` insert wake resolves a route's namespace from its
/// ancestry at the moment the pattern lands, and slot content is built under
/// the template ELEMENT and spliced into its [`SlotTarget`] afterwards. A host
/// template that owns its own `Router` (a `Router` child of the bundle rather
/// than an ancestor in the entry) therefore sees its slotted routes register
/// against whatever namespace held them before the splice, so
/// `<Host><Route path="deploy"/></Host>` built a `deploy` route that dispatch
/// could not reach, while the host's own `validate`/`plan` (declared in the
/// same bundle, so never reparented) resolved fine.
///
/// [`SpawnTemplate`] is the post-build boundary and fires exactly once per
/// root, with slots resolved; [`rebuild_dirty_route_trees`] re-buckets every
/// route under the settled ancestry. The one build it cannot speak for is a
/// deferred one (a document instantiated), whose slots settle at the
/// drain; that path already has its own rebuild through
/// [`rebuild_route_trees_on_load`].
///
/// [`SlotTarget`]: beet_core::prelude::SlotTarget
fn rebuild_route_tree_on_build(ev: On<SpawnTemplate>, mut commands: Commands) {
	queue_route_tree_rebuild(&mut commands, ev.entity);
}

/// Observer that rebuilds [`RouteTree`] roots after a [`LoadTemplateSerde`],
/// where reflect-driven [`ChildOf`] inserts settle later than [`PathPattern`]
/// and leave per-leaf trees on the wrong ancestors — invisible to
/// [`rebuild_dirty_route_trees`], which watches component changes, not
/// reparenting.
///
/// The load trigger fires synchronously once the hierarchy is whole, so each
/// affected namespace is recomputed exactly once, through the same
/// [`RouteTreeBuilder::rebuild_subtree`] walk, before any async serving begins.
#[cfg(feature = "scene")]
fn rebuild_route_trees_on_load(
	ev: On<LoadTemplateSerde>,
	mut builder: RouteTreeBuilder,
) -> Result {
	// collect unique namespace roots so we rebuild each tree at most once. A
	// nested `Router` is its own url space, so the rebuild must land per
	// namespace, not once on the document root.
	let mut roots: Vec<Entity> = ev
		.entities
		.iter()
		.map(|entity| builder.namespace_of(*entity))
		.collect();
	roots.sort();
	roots.dedup();

	for root in roots {
		builder.rebuild_subtree(root)?;
	}
	Ok(())
}

#[cfg(all(test, feature = "std"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	// read by the cases gated on `compile`
	#[allow(unused_imports)]
	use beet_net::prelude::*;
	#[cfg(feature = "scene")]
	use beet_scene::prelude::*;

	/// Every type the router registers is named by a def id of its own, so a
	/// world built from it is a well formed registry.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((AsyncPlugin, RouterPlugin)).unwrap();
	}

	/// REGRESSION: the beet.org box's binary, built without `vault`, warned
	/// `<Secrets>` unregistered on every load of the site entry, which
	/// declares it at its top so a deploy loads the package's document. The
	/// declaration is registered in every build, `vault` adding only its
	/// load.
	#[beet_core::test]
	fn every_build_knows_the_secrets_declaration() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let mut root = world.spawn(Router);
		ParseContext::new(
			&mut root,
			&MediaBytes::new_bsx(r#"<Secrets path="../secrets.toml"/>"#),
		)
		.parse()
		.unwrap();
		let root = root.flush();
		let declared = world
			.query_filtered::<Entity, With<Secrets>>()
			.iter(&world)
			.collect::<Vec<_>>();
		declared.len().xpect_eq(1);
		world
			.entity(declared[0])
			.contains::<Unregistered>()
			.xpect_false();
		world.entity(root).get::<TemplateError>().xpect_none();
	}

	/// REGRESSION: beet.org's entry mounting `<PurgeCache/>` failed its lint
	/// as unregistered, the template having no installer. Each route kept to
	/// a package's own runtimes is authored by its tag.
	#[cfg(feature = "json")]
	#[beet_core::test]
	fn the_signed_routes_are_authorable() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let mut root = world.spawn(Router);
		ParseContext::new(
			&mut root,
			&MediaBytes::new_bsx(
				r#"<ServeTables prefix="_tables"/><PurgeCache path="_cache/purge"/>"#,
			),
		)
		.parse()
		.unwrap();
		let root = root.flush();
		world
			.query_filtered::<(), With<Unregistered>>()
			.iter(&world)
			.count()
			.xpect_eq(0);
		world
			.query_filtered::<(), With<RequireRuntimeKey>>()
			.iter(&world)
			.count()
			.xpect_eq(2);
		world.entity(root).get::<TemplateError>().xpect_none();
	}

	/// Routes built together rebuild their url space once, where each used to
	/// rebuild the whole tree as it landed, quadratic in the routes.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn routes_built_together_rebuild_once() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		RouteTree::count_rebuilds(&mut world);
		let routes = (0..20)
			.map(|index| {
				format!(r#"<Redirect path="page-{index}" redirect="/"/>"#)
			})
			.collect::<String>();
		let body =
			BsxParser::body(&world, &format!("<Router>{routes}</Router>"))
				.unwrap();
		let router = world.spawn_template(body).unwrap().id();
		world.flush();
		RouteTree::rebuilds(&world).xpect_eq(1);
		RouteTree::of(&world, router)
			.unwrap()
			.flatten_nodes()
			.len()
			.xpect_eq(20);
	}

	/// The page routes are authored in markup, as an entry declares them, so
	/// each must be registered: an unregistered tag builds inert and its route
	/// answers `404`.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn registers_the_page_routes() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("guide.md", "# Guide\n"),
			(
				"main.bsx",
				r#"<Router>
					<Route path="guide" {ScenePage{document:"guide.md"}}/>
					<DocumentView/>
				</Router>"#,
			),
		])
		.await;
		for (path, expected) in
			[("guide", "# Guide"), ("view/guide.md", "# Guide")]
		{
			world
				.entity_mut(root)
				.exchange(
					Request::get(path).with_header::<header::Accept>(vec![
						MediaType::Markdown,
					]),
				)
				.await
				.unwrap_str()
				.await
				.xpect_contains(expected);
		}
	}
}
