use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A surface this process paints for whoever runs it, a terminal's, a window's
/// or a screen's: what `TuiServer`, [`WindowServer`] and a downstream's own
/// server boot alike, each giving the surface itself.
///
/// The surface wears its session's own theme ([`SessionTheme`]), seeded by the
/// request, and browses the server's router with an in-world [`Navigator`]
/// from the request's opening route.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// # use beet_router::prelude::*;
/// /// A page on a status display of 40 cells by 8, `--server=status`.
/// #[derive(Default, Component)]
/// #[component(on_add = hook_ext::component_hook(StatusServer::add_facet))]
/// struct StatusServer;
///
/// impl StatusServer {
/// 	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
/// 		|entity: &mut EntityCommands| {
/// 			LocalSurface::add_server(entity, "status", true, |world, server, _| {
/// 				world
/// 					.spawn((
/// 						PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
/// 						ChildOf(server),
/// 					))
/// 					.id()
/// 					.xok()
/// 			});
/// 		}
/// 	}
/// }
/// # use bevy::math::UVec2;
/// # World::new().spawn(StatusServer);
/// ```
pub struct LocalSurface;

impl LocalSurface {
	/// Adds the server `label` to `entity`, a facet of its [`RunningSet`] that
	/// boots the surface `spawn` makes where `--server` names it, or with none
	/// named where it is a `default_boot`. It serves the operator of the
	/// process alone ([`SoleUser`]). `spawn` is given the server's entity, by
	/// whose despawn the surface it answers must go too, and the request it
	/// boots for, whose params are the surface's to read.
	pub fn add_server(
		entity: &mut EntityCommands,
		label: &'static str,
		default_boot: bool,
		spawn: impl 'static
		+ Send
		+ Sync
		+ Clone
		+ Fn(&mut World, Entity, &RequestParts) -> Result<Entity>,
	) {
		OperatorServers::declare(entity, label);
		PageServers::declare(entity, label);
		RunningSet::<Request, Response>::add(
			entity,
			label,
			move |request: &Request| {
				BootParams::selects(request, label, default_boot)
			},
			move |entity, request, shutdown| {
				// the future owns what it needs, so nothing borrows the input
				// past this call; a start request is argv-shaped and carries no
				// body, so cloning the parts is the whole copy.
				let parts = request.request_parts().clone();
				Box::pin(Self::serve(entity, parts, shutdown, spawn.clone()))
			},
		);
	}

	/// Boot the surface `spawn` makes for a server, hold it open, and despawn
	/// it once the shutdown signal resolves, so it does not leak past a
	/// reload or an interrupt. What `spawn` makes goes with a despawned
	/// server by its own relation to it, which cancels this before it gets
	/// there.
	///
	/// The host is a local rather than a slot on the server: one future owns
	/// the whole lifecycle.
	async fn serve(
		server: AsyncEntity,
		parts: RequestParts,
		shutdown: OnceValueRx<()>,
		spawn: impl 'static
		+ Send
		+ FnOnce(&mut World, Entity, &RequestParts) -> Result<Entity>,
	) -> Result {
		// the opening route is recorded on the server (the shared mechanism the
		// SSH server also reads), resolved against this server's own url space.
		server
			.insert(OpeningRoute::resolve(&server, &parts).await?)
			.await?;
		let Some(host) = Self::start(server.clone(), parts, spawn).await?
		else {
			return OK;
		};
		shutdown.wait().await;
		server
			.world()
			.with(move |world: &mut World| {
				world.try_despawn(host).ok();
			})
			.await;
		OK
	}

	/// Wire the live host on `server`'s router and return it, or [`None`] if
	/// the server was despawned before it could boot.
	async fn start(
		server: AsyncEntity,
		parts: RequestParts,
		spawn: impl 'static
		+ Send
		+ FnOnce(&mut World, Entity, &RequestParts) -> Result<Entity>,
	) -> Result<Option<Entity>> {
		// a briefly-spawned server (eg during serialization) has no business booting
		if !server.is_alive().await {
			return Ok(None);
		}
		// navigation resolves routes against a `RouteTree`, which lives on the url
		// space's own `Router` rather than on the server that hosts it, so address
		// the router itself (the same hop `exchange_child` makes).
		let router = server
			.world()
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				server.id(),
			)
			.await??;
		// the opening route is recorded on the server (the shared mechanism); read
		// it back here. The server is route-agnostic; a downstream plugin (eg
		// `CardStackPlugin`) may patch a more specific opening route after boot.
		let home = server.get(|route: &OpeningRoute| route.0.clone()).await?;
		// what whoever is at the surface saves is kept on their device
		#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
		LocalDevice::open(server.world()).await;
		// whoever is at the surface is signed in before their first page, which
		// their home's theme is worn by
		#[cfg(all(
			feature = "atproto",
			feature = "native",
			feature = "vault",
			not(target_arch = "wasm32")
		))]
		LocalUser::open(server.world()).await?;
		// the live host, spawned with a "Loading…" placeholder and *without* the
		// navigator yet, so the first frames paint loading rather than a blank
		// screen. It reads through the router it browses, as the navigator would
		// anchor it, so the loading page already wears the router's theme.
		let server_entity = server.id();
		let is_typed = parts.arrived_by() == ArrivedBy::CommandLine;
		let host = server
			.world()
			.with(move |world: &mut World| -> Result<Entity> {
				let pinned = SessionTheme::seed(
					parts.params(),
					world.resource::<AppTypeRegistry>(),
				)?;
				let host = spawn(world, server_entity, &parts)?;
				world.entity_mut(host).insert((
					// whoever is at the process's own surface runs it
					SurfaceCaller(Caller::Package),
					SessionTheme::surface(pinned),
					ScopeOf(router),
				));
				set_loading_page(world, host);
				host.xok()
			})
			.await?;
		// `<RoutesFolder>` discovery runs as an async task a few ticks behind boot,
		// so the opening route is not in the tree the instant the navigator loads
		// it. Settle it first so the home page resolves on the first load rather
		// than flashing a "no route matched /" error; the loading placeholder shows
		// in the meantime.
		TemplatePending::settle(server.world()).await;
		// what its user set of each theme there now is, read before the first page
		let opened = UserTheme::read(&server.world().entity(host)).await;
		// now co-locate the in-world navigator on the host: its `on_add` browses
		// this router from `home`, binding the home page over the placeholder.
		server
			.world()
			.with(move |world: &mut World| {
				// a window closed before its first page leaves nothing to open,
				// and no error
				let Ok(mut host) = world.get_entity_mut(host) else {
					return OK;
				};
				opened?;
				host.insert(
					Navigator::in_world(router, home).with_typed_home(is_typed),
				);
				OK
			})
			.await?;
		Ok(Some(host))
	}
}
