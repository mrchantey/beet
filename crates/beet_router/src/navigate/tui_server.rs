//! The live-TUI server entry: boots a navigable terminal surface on a router
//! entity.

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A live-TUI server adding a facet to its entity's [`RunningSet`] with its
/// router as a child: the facet whose `--server` selects `"tui"` boots the
/// navigable terminal surface. The interactive sibling of the one-shot [`CliServer`].
///
/// A long-running server: it never resolves the parked call, so the entity's
/// [`Running<Response>`](beet_action::prelude::Running) parks the process up. The
/// facet wires the live host: a [`StdioTerminal`] paired with a [`PageHost::bundle`]
/// buffer, plus an in-world [`Navigator`] pointed at this router, started at the
/// request path (`-- docs/design/form`, default home `/`). The surface is the
/// session's own layer ([`SessionTheme`]): `--color-scheme=light|dark` and the
/// keys `--theme.<key>=<color>` seed its theme, worn on every page it shows
/// and by no other session, the scope's [`Theme`] left as it is. The surface then runs
/// persistently, repainting reactively as navigation and input change the page;
/// the `CharcellTuiPlugin` loop drives it and Ctrl+c exits. On the shutdown
/// signal it despawns that host, so the terminal does not outlive the run.
///
/// Reusable: any runtime gets a live TUI by adding the live plugins
/// ([`CharcellTuiPlugin`], [`NavigatorPlugin`], [`PageHostPlugin`]) and spreading
/// this on its server root, then booting it.
#[derive(Component, Reflect)]
#[reflect(Default, Component)]
#[component(on_add = hook_ext::component_hook(TuiServer::add_facet))]
pub struct TuiServer {
	/// Whether a bare `beet` (no `--server`) boots this server. `true` by default,
	/// so an entry declaring a single [`TuiServer`] needs no flag; clear it on a
	/// server that should boot only when `--server=tui` names it explicitly.
	pub default_boot: bool,
}

impl Default for TuiServer {
	fn default() -> Self { Self { default_boot: true } }
}

impl TuiServer {
	/// This server's [`RunningSet`] facet: spawn the live host, hold it open until
	/// the shutdown signal, then despawn it.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		// selection is read once here, when the server is declared, so the facet
		// decides without a world access.
		let default_boot = self.default_boot;
		move |entity: &mut EntityCommands| {
			RunningSet::<Request, Response>::add(
				entity,
				"tui",
				move |request: &Request| {
					ServerFilter::selects(request.params(), "tui", default_boot)
				},
				|entity, request, shutdown| {
					// the future owns what it needs, so nothing borrows the input
					// past this call; a start request is argv-shaped and carries no
					// body, so cloning the parts is the whole copy.
					let parts = request.request_parts().clone();
					Box::pin(serve_tui(entity, parts, shutdown))
				},
			);
		}
	}
}

/// Boot the live terminal surface, hold it open, and despawn it once the shutdown
/// signal resolves, so its terminal and navigator do not leak past a reload, an
/// interrupt or a despawn.
///
/// The host id is a local rather than a slot on the server: one future owns the
/// whole lifecycle, so a teardown driven by the server's own despawn still takes
/// the terminal with it.
async fn serve_tui(
	entity: AsyncEntity,
	parts: RequestParts,
	shutdown: OnceValueRx<()>,
) -> Result {
	// the opening route is recorded on the server (the shared mechanism the SSH
	// server also reads), resolved against this server's own url space.
	entity
		.insert(OpeningRoute::resolve(&entity, &parts).await?)
		.await?;
	let Some(host) = start_tui(entity.clone(), parts).await? else {
		return Ok(());
	};
	shutdown.wait().await;
	entity
		.world()
		.with(move |world: &mut World| {
			// a despawned server takes its host child with it (and cancels this
			// facet before it gets here); an interrupt or reload keeps the server
			// and drops the host alone.
			world.try_despawn(host).ok();
		})
		.await;
	Ok(())
}

/// Wire the live host on `entity`'s router and return it, or [`None`] if the
/// server was despawned before it could boot.
async fn start_tui(
	entity: AsyncEntity,
	parts: RequestParts,
) -> Result<Option<Entity>> {
	// a briefly-spawned server (eg during serialization) has no business booting
	if !entity.is_alive().await {
		return Ok(None);
	}
	// navigation resolves routes against a `RouteTree`, which lives on the url
	// space's own `Router` rather than on the server that hosts it, so address
	// the router itself (the same hop `exchange_child` makes).
	let router = entity
		.world()
		.run_system_cached_with::<_, Result<Entity>, _, _>(
			find_router,
			entity.id(),
		)
		.await??;
	// the opening route is recorded on the server (the shared mechanism); read it
	// back here. The server is route-agnostic; a downstream plugin (eg
	// `CardStackPlugin`) may patch a more specific opening route after boot.
	let home = entity.get(|route: &OpeningRoute| route.0.clone()).await?;
	// what whoever is at the terminal saves is kept on their device
	#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
	TerminalDevice::open(entity.world()).await;
	// whoever is at the terminal is signed in before their first page, which
	// their home's theme is worn by
	#[cfg(all(
		feature = "atproto",
		feature = "native",
		feature = "vault",
		not(target_arch = "wasm32")
	))]
	TerminalUser::open(entity.world()).await?;
	// the live host: a stdio terminal paired with the page-host buffer (rendered
	// together by `render_terminal`), a child of the server so it goes with it
	// (as an ssh session's surface goes with its connection). Spawned with a
	// "Loading…" placeholder and *without* the navigator yet, so the first frames
	// paint loading rather than a blank screen. It reads through the router it
	// browses, as the navigator would anchor it, so the loading page already
	// wears the router's theme. It is the session's own layer, which the
	// request's theme seeds and is read back from before the first page.
	let server = entity.id();
	let (host, seed) = entity
		.world()
		.with(move |world: &mut World| -> Result<(Entity, Map)> {
			let seed = SessionTheme::seed(
				parts.params(),
				world.resource::<AppTypeRegistry>(),
			)?;
			let host = world
				.spawn((
					StdioTerminal::default(),
					PageHost::bundle(terminal_ext::size()),
					// whoever is at the process's own terminal runs it
					SurfaceCaller(Caller::Package),
					SessionTheme::layer(),
					ScopeOf(router),
					ChildOf(server),
				))
				.id();
			set_loading_page(world, host);
			(host, seed).xok()
		})
		.await?;
	SessionTheme::open(&entity.world().entity(host), seed).await?;
	// `<RoutesFolder>` discovery runs as an async task a few ticks behind boot, so the
	// opening route is not in the tree the instant the navigator loads it. Settle it
	// first so the home page resolves on the first load rather than flashing a
	// "no route matched /" error; the loading placeholder shows in the meantime.
	TemplatePending::settle(entity.world()).await;
	// now co-locate the in-world navigator on the host: its `on_add` browses this
	// router from `home`, binding the home page over the loading placeholder.
	entity
		.world()
		.with(move |world: &mut World| {
			world
				.entity_mut(host)
				.insert(Navigator::in_world(router, home));
		})
		.await;
	Ok(Some(host))
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A live terminal's routes take the session's theme keys beside its
	/// scheme, so `--help` lists each.
	#[beet_core::test]
	async fn help_lists_the_session_theme() {
		assert_help_lists_theme(TuiServer {
			default_boot: false,
		})
		.await;
	}

	/// An ssh server's sessions take the same keys.
	#[cfg(feature = "ssh")]
	#[beet_core::test]
	async fn ssh_help_lists_the_session_theme() {
		assert_help_lists_theme(SshTuiServer {
			default_boot: false,
			..default()
		})
		.await;
	}

	/// The help of a route `server` serves lists every session key.
	async fn assert_help_lists_theme(server: impl Bundle) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let server = world
			.spawn((server, children![(Router::with_defaults(), children![
				render_action::fixed_func_route("alpha", || {
					rsx! { <p>"Alpha page"</p> }
				})
			])]))
			.flush();
		let router = world.entity(server).get::<Children>().unwrap()[0];
		world
			.entity_mut(router)
			.exchange(
				Request::from_cli_str("alpha --help")
					.with_header::<header::Accept>(vec![MediaType::Markdown]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("theme.primary")
			.xpect_contains("theme.neutral-light")
			.xpect_contains("color-scheme");
	}
}
