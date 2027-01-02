//! Page hosts: the surfaces a [`LivePage`] is bound to, its tree painted into
//! a persistent buffer and re-rendered on navigation.
//!
//! The one-shot CLI path serializes a route's template tree to a string and
//! despawns it. A live surface instead keeps the rendered tree alive and paints
//! it into a persistent buffer each frame (via [`RealtimeParsePlugin`]), a
//! terminal's cells ([`DoubleBuffer`]) or a window's pixels (`PixelBuffer`),
//! re-rendering when the surface's bound page changes. The injected
//! difference is exactly the buffer target plus the persistent lifecycle, not a
//! forked render path: the page tree is still built through the template
//! substrate, and the one layout still walks it (here by reference, via a
//! [`Portal`] slot under the buffer host).

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// A live-render host (a "surface"): the [`Portal`] slot that transcludes the
/// page currently bound to this surface, plus whatever paints it.
///
/// A painted surface is [`PageHost::bundle`], the slot under the buffer its
/// page is painted into, a terminal's cells or a window's pixels; the browser's
/// [`DomHost`](crate::prelude::DomHost) is the slot alone, the document being
/// its paint target. A [`Navigator`] co-located on the host calls
/// `bind_surface_page` to point the slot at a built page; navigating rebinds
/// the slot and repaints. Each surface is independent, so many can coexist
/// (one per SSH session) and show different pages at once.
#[derive(Debug, Default, Clone, Component)]
pub struct PageHost;

/// The slot entity (a descendant of the host) whose [`Portal`] transcludes the
/// surface's bound page. Kept distinct from the host so the host's buffer renders
/// the slot, and the slot's reference can be retargeted without touching the buffer.
#[derive(Debug, Default, Clone, Component)]
pub struct PageSlot;

impl PageHost {
	/// A live-render host: `buffer`, the cells or pixels its surface is painted
	/// in, whose content is a viewport-filling `auto` scroll container holding
	/// the [`Portal`] slot that transcludes the surface's bound page. Its
	/// [`Pointer`] is what the surface's input moves.
	///
	/// The scroll container is the page's scrollport (like the browser's scrollable
	/// `<main>`): a page taller or wider than the viewport gets a scrollbar, a short
	/// one does not. `bind_surface_page` points the inner slot at the bound page.
	pub fn bundle(buffer: impl Component) -> impl Bundle {
		(PageHost, buffer, Pointer::default(), children![(
			Element::new("div"),
			page_viewport_style(),
			// the slot carries no `Portal` until a page is bound: absence is the
			// unresolved state, so `bind_surface_page` installs the reference.
			children![PageSlot],
		)])
	}

	/// A surface onto `router` opening at `url`, painted in `buffer`: a
	/// [`Self::bundle`] host with an in-world [`Navigator`] co-located on it,
	/// what `TuiServer` and `SshTuiServer` give each terminal, less the
	/// terminal, which nothing needs while nothing reads input. Its pages are
	/// built for it as live ([`LiveSurface`]), and despawning it is its client
	/// leaving, its page reclaimed with it. [`Self::bound_page`] waits for its
	/// first page.
	pub fn open(
		router: Entity,
		url: impl Into<Url>,
		buffer: impl Component,
	) -> impl Bundle {
		(Self::bundle(buffer), Navigator::in_world(router, url))
	}

	/// As [`Self::open`], painting nothing: its pages are built as live and
	/// nobody here sees them, ie the page a browser tab shows, held where its
	/// thread runs.
	pub fn open_unpainted(router: Entity, url: impl Into<Url>) -> impl Bundle {
		(PageHost, Navigator::in_world(router, url), children![
			PageSlot
		])
	}

	/// The page bound to `host`, waiting until its navigator binds one, ie
	/// the first page of a surface [opened](Self::open). A page that failed
	/// to load is answered too, the error page in its place carrying the
	/// [`NavigationError`].
	///
	/// ## Errors
	///
	/// Errors when `host` despawns before a page is bound.
	pub async fn bound_page(host: &AsyncEntity) -> Result<Entity> {
		loop {
			let bound = host
				.with(|entity| {
					entity.get::<SurfaceRefs>().map(SurfaceRefs::page)
				})
				.await?;
			if let Some(page) = bound {
				return page.xok();
			}
			async_ext::yield_now().await;
		}
	}
}
/// The viewport-filling `overflow: auto` scroll container style for the page slot.
fn page_viewport_style() -> impl Bundle {
	inline_class![
		(style::properties::OverflowXProp, style::Overflow::Auto),
		(style::properties::OverflowYProp, style::Overflow::Auto),
		(style::properties::Width, style::Length::ViewportWidth(100.)),
		(
			style::properties::Height,
			style::Length::ViewportHeight(100.)
		),
	]
}

/// Marks an `App` that paints live navigator pages into [`PageHost::bundle`]
/// surfaces.
///
/// Pairs with the plugin painting the surface's buffer ([`CharcellPlugin`],
/// `PixelPlugin`), [`RealtimeParsePlugin`] (the repaint loop) and
/// [`NavigatorPlugin`] (which navigates). The page-to-surface binding is direct (a
/// [`Navigator`] calls `bind_surface_page` on its co-located host), so there is
/// no per-frame sync system; what this plugin owns is the other end of that
/// binding, the page lifecycle: a page outlives each render but never its surface.
///
/// In a browser it also paints and listens: the DOM sink's incremental pass,
/// the [`DomHost`] mount that first paints a settled page after it, the
/// input path delivering the document's events to the painted entities, and
/// the page load each committed navigation announces to the island script.
#[derive(Default)]
pub struct PageHostPlugin;

impl Plugin for PageHostPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(despawn_page_with_surface)
			.add_observer(mark_page_load)
			.add_observer(wear_url_theme);
		#[cfg(target_arch = "wasm32")]
		app.install_types::<(DomRenderPlugin, DomInputPlugin)>()
			.add_systems(
				PostUpdate,
				(
					mount_dom_hosts.before(DomInputReadySet),
					dispatch_page_loads,
				)
					.chain()
					.after(DomRenderSet),
			)
			.add_systems(Update, (listen_tab_history, follow_tab_history))
			.add_observer(install_island_script);
	}
}

/// Observer: a despawned surface takes its bound page with it.
///
/// A page is a *root* entity linked to its surface by [`SurfaceRef`], not a
/// child of it, so no structural cleanup reclaims it: a closing SSH session
/// despawns its connection (the surface) and would otherwise leave the whole page
/// tree, layout chrome and all, alive for the life of the process — one per client
/// that ever connected. Reclaims exactly what a navigation swap does, so a shared
/// [`FixedPage`] route (no ephemerals) outlives the surfaces viewing it.
fn despawn_page_with_surface(
	ev: On<Despawn<SurfaceRefs>>,
	surfaces: Query<&SurfaceRefs>,
	mut commands: Commands,
) {
	let Ok(page) = surfaces.get(ev.entity).map(SurfaceRefs::page) else {
		return;
	};
	commands.queue(move |world: &mut World| {
		despawn_page_ephemerals(world, page, None);
	});
}

/// What an in-world navigation to a url resolves to.
pub(crate) enum LiveNavigation {
	/// A living page to bind to the navigator's surface.
	Page(SurfacePage),
	/// The `Location` a redirect sends the navigator on to, as authored, so
	/// a relative one resolves against the url that redirected.
	Redirect(Url),
}

/// Resolve `request` against the router's [`RouteTree`] into what a
/// navigator shows, as a browser would for the same url:
/// - A scene route builds into a living page: [`LivePage::prepare_route`],
///   the same route build, layout middleware and `--root` cascade a
///   request's [`LivePage::respond`] runs, its tree bound to a surface via
///   [`bind_surface_page`] instead of rendered and released, its server
///   islands resolved as `islands` asks: placeholders for a browser tab,
///   which adopts the served html, inline for a terminal.
/// - A url the router serves nothing at, or a draft in production, builds
///   the [`NotFoundPage`] an http miss renders, live so its chrome stays
///   interactive.
/// - Any other route ([`Redirect`], a feed, the analytics beacon) answers
///   through the router as a request would: a redirect is followed, any
///   other body parsed as a network fetch is ([`parse_page`]).
/// - An address typed on a command line, misspelt in a strict url space, is
///   refused ([`Router::refuse_typed`]), its surface showing why.
pub(crate) async fn build_live_page(
	router: &AsyncEntity,
	request: Request,
	islands: IslandScope,
) -> Result<LiveNavigation> {
	Router::refuse_typed(router, &request).await?;
	let node =
		LivePage::find_served_route(router, request.path().clone()).await?;
	let page = match node {
		Some(node) if node.is_scene() => {
			LivePage::prepare_route_with(router, node, request, islands).await?
		}
		None => {
			let parts = request.parts().clone();
			let page = NotFoundNotice::spawn_page(router, &parts).await?;
			LivePage::prepare_with(
				page,
				router,
				parts,
				request.extensions.clone(),
				IslandScope::Inline,
			)
			.await?
		}
		Some(_) => {
			let response = router.exchange(request).await;
			if let Some(location) = response.redirect_location()? {
				return LiveNavigation::Redirect(location).xok();
			}
			let bytes = response.into_media_bytes().await?;
			return router
				.world()
				.with(move |world| parse_page(world, bytes))
				.await?
				.xmap(SurfacePage::from)
				.xmap(LiveNavigation::Page)
				.xok();
		}
	};
	page.into_surface().xmap(LiveNavigation::Page).xok()
}

/// Parse fetched [`MediaBytes`] (markdown/html) into a living entity tree on a
/// fresh entity, returning its root.
///
/// The remote/HTTP counterpart of [`build_live_page`]: a network fetch yields
/// bytes that must become a tree, so they parse through the same template
/// substrate the route build uses (via [`DocParsers`]). The tree is marked for
/// cleanup on the next page swap.
pub(crate) fn parse_page(
	world: &mut World,
	bytes: MediaBytes,
) -> Result<Entity> {
	let mut entity = world.spawn_empty();
	ParseContext::new(&mut entity, &bytes).parse()?;
	let page = entity.id();
	// the parsed tree is this page's own; clean it up when the page is replaced.
	world
		.entity_mut(page)
		.insert(DespawnAfterRender(vec![page]));
	Ok(page)
}

/// Bind `page` to `host` (a [`PageHost`] surface), cleaning up the page it
/// replaces.
///
/// The host's [`PageSlot`] [`Portal`] is re-pointed at the entity the page
/// shows (the page itself, or the part a `--root` chose) *before* the despawn,
/// so nothing references the outgoing tree when it is removed. The outgoing
/// page is the host's current [`SurfaceRefs`] (the one-to-one back-link
/// `SurfaceRef(host)` maintains); its [`DespawnAfterRender`] ephemerals (a
/// per-request or parsed tree) are then despawned so pages do not accumulate,
/// while a fixed route (empty set) survives.
///
/// Scoped to one surface, so binding a page on one SSH session never disturbs
/// another session's page.
pub(crate) fn bind_surface_page(
	world: &mut World,
	host: Entity,
	page: impl Into<SurfacePage>,
) {
	let SurfacePage { page, shown } = page.into();
	let Some(slot) = page_slot_of(world, host) else {
		// a host that went away while its page was building (a client
		// disconnecting mid-navigation) is not a misconfiguration; either way the
		// page has no surface to paint into, so reclaim it rather than leak it.
		if world.get_entity(host).is_ok() {
			error!("page host {host} has no PageSlot child");
		}
		despawn_page_ephemerals(world, page, None);
		return;
	};
	// the page currently bound to this surface, to clean up after the swap.
	let outgoing = world
		.entity(host)
		.get::<SurfaceRefs>()
		.map(|surface| surface.page());

	// back-link the page to its surface (one-to-one, so the outgoing page's link is
	// dropped), then re-point the slot at what it shows.
	world.entity_mut(page).insert(SurfaceRef(host));
	LiveSurface::link(world, host, page);
	world.entity_mut(slot).insert(Portal::new(shown));

	// despawn the outgoing page's ephemerals now that nothing references them,
	// keeping the incoming page (a fixed route rebinding to itself).
	if let Some(outgoing) = outgoing.filter(|outgoing| *outgoing != page) {
		despawn_page_ephemerals(world, outgoing, Some(page));
	}
}

/// Despawn `page`'s [`DespawnAfterRender`] entities — its per-request tree and the
/// layout chrome wrapping it — skipping `keep`.
///
/// The one rule for reclaiming a page that will not be shown, whether replaced by
/// a navigation, torn down with its surface, or built for a surface that has
/// already gone: ownership is what the page recorded to clean up, never tree
/// membership, so a shared fixed route (an empty set) and any fragment slotted
/// into the page survive.
pub(crate) fn despawn_page_ephemerals(
	world: &mut World,
	page: Entity,
	keep: Option<Entity>,
) {
	let stale = world
		.get_entity(page)
		.ok()
		.and_then(|entity| entity.get::<DespawnAfterRender>())
		.map(|despawn| despawn.0.clone())
		.unwrap_or_default();
	for entity in stale.into_iter().filter(|entity| Some(*entity) != keep) {
		if let Ok(entity) = world.get_entity_mut(entity) {
			entity.despawn();
		}
	}
}

impl PageHost {
	/// The [`PageHost`] surface a navigator drives: the nearest self-or-ancestor
	/// host, walking `ChildOf`.
	///
	/// A navigator is co-located on (or nested under) its host, so which surface
	/// it drives is structural rather than a nullable field. `None` only for a
	/// navigator with no host (a misconfiguration the caller logs).
	pub fn of(world: &World, entity: Entity) -> Option<Entity> {
		let mut current = entity;
		loop {
			let entity_ref = world.get_entity(current).ok()?;
			if entity_ref.contains::<PageHost>() {
				return Some(current);
			}
			match entity_ref.get::<ChildOf>() {
				Some(child_of) => current = child_of.parent(),
				None => return None,
			}
		}
	}
}

/// The [`PageSlot`] descendant of `host` (a grandchild as [`PageHost::bundle`]
/// spawns it), or `None` for a host with no slot — a despawned one included.
fn page_slot_of(world: &World, host: Entity) -> Option<Entity> {
	let mut stack = vec![host];
	while let Some(entity) = stack.pop() {
		let Ok(entity) = world.get_entity(entity) else {
			continue;
		};
		if entity.contains::<PageSlot>() {
			return Some(entity.id());
		}
		if let Some(children) = entity.get::<Children>() {
			stack.extend(children.iter());
		}
	}
	None
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::scene_routes::prefab_fixtures::*;
	use bevy::math::UVec2;

	/// The live-TUI render stack minus the terminal host: charcell pipeline,
	/// per-frame repaint, and the document chain.
	fn live_app() -> App {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
		));
		app
	}

	/// Build a page tree bound to `host`'s surface, returning its root entity.
	///
	/// Built through the template substrate (`spawn_template` + `Snippet`) so a
	/// page of `#[template]` widgets resolves its slots/lifecycle, exactly as the
	/// route constructors build per-request content.
	fn spawn_page(app: &mut App, host: Entity, bundle: impl Bundle) -> Entity {
		let page = app
			.world_mut()
			.spawn_template(Snippet::from_bundle(bundle))
			.unwrap()
			.id();
		bind_surface_page(app.world_mut(), host, page);
		page
	}

	/// The host buffer's painted frame as plain text after one frame.
	fn frame(app: &mut App, host: Entity) -> String {
		// one frame: the post-parse pipeline paints the host buffer through the
		// Portal slot bound by `bind_surface_page`.
		app.update();
		app.world()
			.get::<DoubleBuffer>(host)
			.unwrap()
			.current_buffer()
			.render_plain()
	}

	/// The bound page renders into the persistent buffer, and binding a second page
	/// re-renders it (the previous page is dropped).
	#[beet_core::test]
	fn renders_and_re_renders_active_page() {
		let mut app = live_app();
		let host = app
			.world_mut()
			.spawn(PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))))
			.id();

		// initial page: Alpha
		spawn_page(&mut app, host, rsx! { <p>"Alpha page"</p> });
		frame(&mut app, host).xpect_contains("Alpha page");

		// rebind: a new page takes the surface; the slot re-points and repaints,
		// the previous page is unbound (and despawned if ephemeral).
		spawn_page(&mut app, host, rsx! { <p>"Beta page"</p> });
		let out = frame(&mut app, host);
		out.as_str().xpect_contains("Beta page");
		out.xnot().xpect_contains("Alpha page");
	}

	/// The full live-navigation stack: a router + an in-world navigator + a page
	/// host. [`RouterPlugin`] brings the charcell/template/async plugins;
	/// [`NavigatorPlugin`] brings link handling and history shortcuts.
	fn nav_app() -> App {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
			NavigatorPlugin,
		));
		app
	}

	/// Queue an in-world navigation to `path` on the navigator entity.
	fn navigate(app: &mut App, nav: Entity, path: &str) {
		let url = Url::coerce(path);
		app.world_mut()
			.entity_mut(nav)
			.run_async_local(move |entity| Navigator::navigate_to(entity, url));
	}

	/// Drive the `App` until the host frame contains `needle`, returning the frame.
	///
	/// Yields to the host between frames rather than spinning: a bridged
	/// request skipped by `tick_bridge_executor`'s depth cap (which a loaded
	/// suite reaches routinely) is requeued for a *later* frame, so a tight
	/// synchronous loop would re-poll at the same depth forever and never see
	/// the page land.
	async fn drive_until(app: &mut App, host: Entity, needle: &str) -> String {
		drive_while(app, 200, |app| !frame(app, host).contains(needle)).await;
		let frame = frame(app, host);
		if frame.contains(needle) {
			return frame;
		}
		panic!("host frame never contained '{needle}'");
	}

	/// Drive `app` for at most `frames`, yielding to the host between each and
	/// stopping as soon as `keep_going` answers false. The one place the test
	/// drive loop lives, for the same yielding reason as [`drive_until`].
	async fn drive_while(
		app: &mut App,
		frames: usize,
		mut keep_going: impl FnMut(&mut App) -> bool,
	) {
		for _ in 0..frames {
			if !keep_going(app) {
				return;
			}
			time_ext::sleep_millis(0).await;
		}
	}

	/// An in-world navigation lands the resolved route as the current page and
	/// paints it; navigating again repaints with the new route, not the old.
	#[beet_core::test]
	async fn navigates_live_pages_in_world() {
		let mut app = nav_app();
		let router = app
			.world_mut()
			.spawn((Router, children![
				render_action::fixed_func_route(
					"alpha",
					|| rsx! { <p>"Alpha page"</p> }
				),
				render_action::fixed_func_route(
					"beta",
					|| rsx! { <p>"Beta page"</p> }
				),
			]))
			.flush();
		// the navigator is co-located on its page host (one surface)
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "alpha"),
			))
			.id();
		// home is `alpha`, so the on_add navigation paints the alpha route
		drive_until(&mut app, host, "Alpha page").await;

		// navigate to beta: the page swaps and repaints, alpha is gone
		navigate(&mut app, host, "beta");
		drive_until(&mut app, host, "Beta page")
			.await
			.xnot()
			.xpect_contains("Alpha page");
	}

	/// A page reads the `:root` of the router it was served by, so a theme
	/// on the router colors a host spawned outside it, as the live terminal's
	/// is under its server.
	///
	/// REGRESSION: an inherited token walked past the host to the root of its
	/// server, whose `:root` is the global theme's, so a router's went unread.
	#[beet_core::test]
	async fn a_page_reads_its_routers_theme() {
		let mut app = nav_app();
		let router = app
			.world_mut()
			.spawn((
				Router,
				Theme {
					color: Color::srgb_u8(0x9c, 0x1f, 0x4a),
					..default()
				},
				children![render_action::fixed_func_route(
					"alpha",
					|| rsx! { <p>"Alpha page"</p> }
				)],
			))
			.flush();
		// the server the live terminal's host is a child of
		let server = app.world_mut().spawn_empty().id();
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "alpha"),
				ChildOf(server),
			))
			.id();
		drive_until(&mut app, host, "Alpha page").await;
		let world = app.world_mut();
		let paragraph = world
			.query::<(Entity, &Element)>()
			.iter(world)
			.find(|(_, element)| element.tag() == "p")
			.unwrap()
			.0;
		// the `:root` tones, a scheme's own riding its class
		let tone = |world: &World, scope: Entity| {
			ThemeTones::of(world, scope)
				.unwrap()
				.resolve(ColorScheme::Light, material::colors::Primary)
				.unwrap()
		};
		let themed = tone(world, router);
		(themed != tone(world, world.global().id())).xpect_true();
		world
			.with_state::<RuleSetQuery, _>(|rules| {
				rules.resolve(
					paragraph,
					material::colors::Primary,
					&mut CascadeMemo::default(),
				)
			})
			.xpect_eq(Some(themed));
	}

	/// An opened surface answers its first page once bound, and one despawned
	/// before a page binds answers an error rather than waiting forever.
	#[beet_core::test]
	async fn an_opened_surface_waits_for_its_page() {
		let mut app = nav_app();
		let router = app
			.world_mut()
			.spawn((Router, children![render_action::fixed_func_route(
				"alpha",
				|| rsx! { <p>"Alpha page"</p> }
			)]))
			.flush();
		let open = |app: &mut App| {
			app.world_mut()
				.spawn(PageHost::open(
					router,
					"alpha",
					DoubleBuffer::new(UVec2::new(40, 8)),
				))
				.id()
		};
		let host = open(&mut app);
		let page = app
			.world_mut()
			.entity_mut(host)
			.run_async_local_then(async |host| {
				PageHost::bound_page(&host).await
			})
			.await
			.unwrap();
		app.world()
			.get::<SurfaceRefs>(host)
			.unwrap()
			.page()
			.xpect_eq(page);
		frame(&mut app, host).xpect_contains("Alpha page");

		let gone = open(&mut app);
		app.world_mut()
			.run_async_local_then(async move |world| {
				let host = world.entity(gone);
				host.clone().despawn().await.unwrap();
				PageHost::bound_page(&host).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("despawned");
	}

	/// A browser tab's navigator resolves its page's server islands as the
	/// placeholders the served html carries, since the tab adopts that html:
	/// the wrapper foreign, so the document's swap survives the adoption, and
	/// a managed control whose fixi action is the island's address, the
	/// content never built.
	// the wasm runner (deno) has no document for the host to paint
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_browser_surface_resolves_island_placeholders() {
		let mut app = nav_app();
		let router = app
			.world_mut()
			.spawn((Router, children![
				render_action::fixed_func_route("blog/post", || rsx! {
					<ServerIsland
						name="visits"
						content={|| rsx! { <span>"post visits"</span> }}
						fallback={|| rsx! { <em>"counting"</em> }}
					/>
				}),
				rsx! { <ServerIslands/> },
			]))
			.flush();
		let tab = app
			.world_mut()
			.spawn((
				DomHost::bundle(),
				Navigator::in_world(router, "blog/post"),
			))
			.id();
		drive_while(&mut app, 200, |app| {
			app.update();
			!app.world().entity(tab).contains::<SurfaceRefs>()
		})
		.await;
		let wrapper = app
			.world_mut()
			.query_filtered::<Entity, (With<IslandControl>, With<ForeignChildren>)>(
			)
			.single(app.world())
			.unwrap();
		ElementWorldMut::new(app.world_mut().entity_mut(wrapper))
			.attribute("fx-action")
			.map(|value| value.to_string())
			.xpect_eq(Some("/_server-islands/blog/post/visits".to_string()));
		app.world_mut()
			.query::<&Value>()
			.iter(app.world())
			.any(|value| value.to_string() == "post visits")
			.xpect_false();
	}

	/// A router whose pages cross-link, for the link-click navigation tests.
	fn linked_router(app: &mut App) -> Entity {
		app.world_mut()
			.spawn((Router, children![
				render_action::fixed_func_route("alpha", || {
					rsx! { <a href="/beta">"to beta"</a> }
				}),
				render_action::fixed_func_route("beta", || {
					rsx! { <p>"Beta page"</p> }
				}),
			]))
			.flush()
	}

	/// A tab wears the theme of the url it shows, gone once it navigates in
	/// the world to one setting none.
	// a tab listens to its document, which only a browser's wasm has
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_tab_wears_its_urls_theme() {
		let mut app = nav_app();
		let router = linked_router(&mut app);
		let tab = app
			.world_mut()
			.spawn((DomHost::bundle(), Navigator::in_world(router, "beta")))
			.id();
		let is_themed =
			|app: &mut App| app.world().entity(tab).contains::<UserTheme>();
		for (path, themed) in
			[("alpha?theme.primary=%23ff0000", true), ("beta", false)]
		{
			navigate(&mut app, tab, path);
			drive_while(&mut app, 200, |app| {
				app.update();
				is_themed(app) != themed
			})
			.await;
			is_themed(&mut app).xpect_eq(themed);
		}
	}

	/// The first `tag` element within `host`'s currently bound page.
	fn element_in(app: &mut App, host: Entity, tag: &str) -> Entity {
		let page = app
			.world()
			.get::<SurfaceRefs>(host)
			.expect("host has a bound page")
			.page();
		let descendants = std::iter::successors(Some(vec![page]), |level| {
			let next = level
				.iter()
				.filter_map(|entity| app.world().get::<Children>(*entity))
				.flat_map(|children| children.iter())
				.collect::<Vec<_>>();
			(!next.is_empty()).then_some(next)
		})
		.flatten();
		descendants
			.filter(|entity| {
				app.world()
					.get::<Element>(*entity)
					.is_some_and(|element| element.tag() == tag)
			})
			.next()
			.unwrap_or_else(|| panic!("page has no <{tag}> element"))
	}

	/// Clicking an internal link navigates the clicked link's own surface, even when
	/// many surfaces coexist: the regression for `on_link_click` resolving the
	/// navigator from the link's surface rather than assuming a single global one
	/// (the prior `navigators.single()` returned `Err` with 2+ sessions, so no
	/// session navigated). One host clicks through to beta; the other stays on alpha.
	#[beet_core::test]
	async fn link_click_navigates_only_its_surface() {
		let mut app = nav_app();
		let router = linked_router(&mut app);
		let first = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "alpha"),
			))
			.id();
		let second = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "alpha"),
			))
			.id();
		drive_until(&mut app, first, "to beta").await;
		drive_until(&mut app, second, "to beta").await;

		// click the first host's link (as the hit-test would on a real click).
		let link = element_in(&mut app, first, "a");
		app.world_mut()
			.entity_mut(link)
			.trigger(PointerUp::new(link));
		drive_until(&mut app, first, "Beta page").await;

		// the second host never navigated: still on alpha, never beta.
		frame(&mut app, second)
			.xpect_contains("to beta")
			.xnot()
			.xpect_contains("Beta page");
	}

	/// A document layout that transcludes the route content into its `<main>` slot
	/// by reference (a [`Portal`]), the shape every live page has once wrapped in
	/// [`Layout`]. The chrome carries no link of its own.
	#[template]
	fn SlotLayout() -> impl Bundle {
		rsx! { <body><main><slot/></main></body> }
	}

	/// The first `<a>` element anywhere in the world (these tests spawn one link).
	/// Unlike [`link_in`] it does not walk `Children`, so it finds a link inside
	/// Portal-transcluded content that no `ChildOf` path reaches.
	fn any_link(app: &mut App) -> Entity {
		app.world_mut()
			.query::<(Entity, &Element)>()
			.iter(app.world())
			.find(|(_, element)| element.tag() == "a")
			.map(|(entity, _)| entity)
			.expect("a link element exists")
	}

	/// Clicking a link inside Portal-transcluded layout content navigates. The
	/// route content is layouted into the slot *by reference*, so the link has no
	/// `ChildOf` path to the page root's [`SurfaceRef`]; resolving the navigator
	/// must cross the transclusion. Regression for the markdown-link bug — every
	/// in-page link sat in such content, so a click resolved no surface and did
	/// nothing, while the sidebar (a real `ChildOf` descendant of the page root)
	/// worked.
	#[beet_core::test]
	async fn link_in_layouted_content_navigates() {
		let mut app = nav_app();
		app.install_types::<SlotLayout>();
		let router = app
			.world_mut()
			.spawn((Router, Layout::of::<SlotLayout>(), children![
				render_action::fixed_func_route("alpha", || {
					rsx! { <p>"go "<a href="/beta">"to beta"</a>" now"</p> }
				}),
				render_action::fixed_func_route("beta", || {
					rsx! { <p>"Beta page"</p> }
				}),
			]))
			.flush();
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "alpha"),
			))
			.id();
		drive_until(&mut app, host, "to beta").await;

		// click the transcluded link (as the hit-test would, via PointerUp on it).
		let link = any_link(&mut app);
		app.world_mut()
			.entity_mut(link)
			.trigger(PointerUp::new(link));
		drive_until(&mut app, host, "Beta page").await;
	}

	/// Whether `host`'s page slot has been bound to a page.
	fn slot_bound(app: &App, host: Entity) -> bool {
		page_slot_of(app.world(), host)
			.and_then(|slot| app.world().entity(slot).get::<Portal>())
			.is_some()
	}

	/// The default navigator's `about:blank` home renders an empty page in-place
	/// without a network fetch (regression: it used to HTTP-fetch `about:blank`,
	/// fail to parse, and panic the async task).
	#[beet_core::test]
	async fn default_home_renders_blank() {
		let mut app = nav_app();
		// the navigator is co-located on its page host
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::default(),
			))
			.id();
		// drive the async on_add navigation until the surface slot is bound
		drive_while(&mut app, 200, |app| {
			frame(app, host);
			!slot_bound(app, host)
		})
		.await;
		slot_bound(&app, host).xpect_true();
	}

	/// Two surfaces render independently: each navigator binds only its own host's
	/// slot, so two sessions show different pages at once (the multi-tenant
	/// invariant the SSH TUI server relies on).
	#[beet_core::test]
	async fn two_surfaces_render_independently() {
		let mut app = nav_app();
		let router = app
			.world_mut()
			.spawn((Router, children![
				render_action::fixed_func_route("alpha", || {
					rsx! { <p>"Alpha page"</p> }
				}),
				render_action::fixed_func_route("beta", || {
					rsx! { <p>"Beta page"</p> }
				}),
			]))
			.flush();
		// each surface's navigator is co-located on its own host
		let host_a = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "alpha"),
			))
			.id();
		let host_b = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, "beta"),
			))
			.id();

		// drive until both surfaces have painted their own route
		drive_while(&mut app, 400, |app| {
			!(frame(app, host_a).contains("Alpha page")
				&& frame(app, host_b).contains("Beta page"))
		})
		.await;
		frame(&mut app, host_a)
			.xpect_contains("Alpha page")
			.xnot()
			.xpect_contains("Beta page");
		frame(&mut app, host_b)
			.xpect_contains("Beta page")
			.xnot()
			.xpect_contains("Alpha page");
	}

	/// A router serving `markup`, the prefab page fixtures registered.
	fn prefab_router(app: &mut App, markup: &str) -> Entity {
		let world = app.world_mut();
		register_fixtures(world);
		let router = world.spawn(Router).flush();
		spawn_markup(world, router, markup);
		router
	}

	/// A navigator spawned on its own host, opening `path` on `router`.
	fn spawn_surface(app: &mut App, router: Entity, path: &str) -> Entity {
		app.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, path),
			))
			.id()
	}

	const NOTES: &str = r#"<Route path="notes" {PrefabPage}>
		<template>
			<input name="draft" type="text"/>
			<p {Probe}>"each surface types into its own"</p>
		</template>
	</Route>"#;

	/// A page a navigator builds knows its surface, the host it will bind to.
	#[beet_core::test]
	async fn a_navigated_build_knows_its_surface() {
		let mut app = nav_app();
		let router = prefab_router(&mut app, NOTES);
		let host = spawn_surface(&mut app, router, "notes");
		drive_until(&mut app, host, "each surface").await;
		app.world()
			.resource::<SeenSurfaces>()
			.0
			.clone()
			.xpect_eq(vec![Some(host)]);
	}

	/// Two surfaces on one `PrefabPage` each hold their own `<input>`, its
	/// value and its focus, where a `FixedPage` shares one.
	#[beet_core::test]
	async fn each_surface_holds_its_own_input() {
		let mut app = nav_app();
		let router = prefab_router(&mut app, NOTES);
		let hosts = [(); 2].map(|_| spawn_surface(&mut app, router, "notes"));
		for host in hosts {
			drive_until(&mut app, host, "each surface").await;
		}
		let inputs = hosts.map(|host| element_in(&mut app, host, "input"));
		(inputs[0] == inputs[1]).xpect_false();
		for input in inputs {
			app.world_mut().entity_mut(input).insert(Focus);
		}
		app.world_mut()
			.entity_mut(inputs[0])
			.insert(Value::str("typed"));
		app.update();
		for input in inputs {
			app.world().entity(input).contains::<Focus>().xpect_true();
		}
		app.world()
			.get::<Value>(inputs[1])
			.is_some_and(|value| value == &Value::str("typed"))
			.xpect_false();
	}

	/// A page built again for a change to its package keeps what its user was
	/// typing and where, which a navigation to it does not.
	#[beet_core::test]
	async fn a_reload_keeps_what_is_typed() {
		let mut app = nav_app();
		let router = prefab_router(&mut app, NOTES);
		let host = spawn_surface(&mut app, router, "notes");
		drive_until(&mut app, host, "each surface").await;
		let typed_in = element_in(&mut app, host, "input");
		app.world_mut().entity_mut(typed_in).insert((
			Value::str("half a th"),
			TypedIn,
			Focus,
		));
		let text_of = |app: &App, input: Entity| {
			app.world().get::<Value>(input).map(Value::to_string)
		};

		app.world_mut()
			.entity_mut(host)
			.run_async_local(Navigator::reload);
		drive_while(&mut app, 200, |app| {
			app.update();
			app.world().get_entity(typed_in).is_ok()
		})
		.await;
		let reloaded = element_in(&mut app, host, "input");
		(reloaded == typed_in).xpect_false();
		text_of(&app, reloaded).xpect_eq(Some("half a th".to_string()));
		app.world()
			.entity(reloaded)
			.contains::<Focus>()
			.xpect_true();

		navigate(&mut app, host, "notes");
		drive_while(&mut app, 200, |app| {
			app.update();
			app.world().get_entity(reloaded).is_ok()
		})
		.await;
		app.update();
		let visited = element_in(&mut app, host, "input");
		text_of(&app, visited)
			.unwrap_or_default()
			.xpect_eq(String::new());
	}

	/// A host despawning while its page builds leaves no page behind.
	#[beet_core::test]
	async fn a_host_gone_mid_build_leaves_no_page() {
		let mut app = nav_app();
		let router = prefab_router(
			&mut app,
			r#"<Route path="slow" {PrefabPage}>
				<template><p {(Probe, Delayed)}>"waiting"</p></template>
			</Route>"#,
		);
		let host = spawn_surface(&mut app, router, "slow");
		// the clone has run and its parked task is in flight
		drive_while(&mut app, 2000, |app| {
			app.update();
			app.world().resource::<SeenSurfaces>().0.is_empty()
		})
		.await;
		app.world().resource::<SeenSurfaces>().0.len().xpect_eq(1);
		app.world_mut().entity_mut(host).despawn();
		let remaining = |app: &mut App| {
			app.world_mut()
				.query::<&PageRoot>()
				.iter(app.world())
				.count() + app
				.world_mut()
				.query::<&Delayed>()
				.iter(app.world())
				.count()
		};
		drive_while(&mut app, 2000, |app| {
			app.update();
			remaining(app) > 0
		})
		.await;
		remaining(&mut app).xpect_eq(0);
	}

	/// The `MediaBytes` → living tree primitive: parsed markdown becomes a page
	/// that the host paints.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn parse_primitive_paints() {
		let mut app = live_app();
		let host = app
			.world_mut()
			.spawn(PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))))
			.id();
		let bytes = MediaBytes::new_markdown("# Hello");
		let page = parse_page(app.world_mut(), bytes).unwrap();
		bind_surface_page(app.world_mut(), host, page);
		frame(&mut app, host).xpect_contains("Hello");
	}
}
