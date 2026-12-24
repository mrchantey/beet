//! Binds an agent's capability routes to the socket clients that serve them.
//!
//! The agent is a socket **server**. Each client that connects is asked its role
//! via a `whoami` request the server originates, and that role's capability routes
//! are rebound to forward over the connection ([`ExchangeSocket::action`]) instead of
//! handling locally. Throwaway glue for the perceive-act demo: the role -> paths
//! table ([`capability_routes`]) is hardcoded and deletable.
use crate::beet::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
// the socket surface (`Socket`, `ExchangeSocket`, `ExchangeSocket::action`, `SocketReady`,
// `ChannelSocketServer`) is a module in the net prelude, not a glob.
use crate::perceive_act_core::PerceiveActCorePlugin;
use beet_net::sockets::*;
use beet_router::prelude::*;

/// Marker on the agent's socket-server host. Each connection it accepts is asked for
/// its role via `whoami`, and that role's capability routes are bound to forward over
/// the connection.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct CapabilityServer;

/// Marker inserted on an agent route once it is bound to a connection (for observability/tests).
///
/// The client-side handshake types ([`WhoAmI`], [`ClientRole`]) live in
/// `perceive_act_core`, shared with the wasm head.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
pub struct CapabilityBound;

/// The hardcoded role -> capability-path table wiring the perceive-act demo. Pure
/// glue: delete it (and the socket machinery around it) once roles are declared in
/// markup.
fn capability_routes(role: &str) -> &'static [&'static str] {
	match role {
		"head" => &["take-photo", "speak-text", "show-image"],
		"body" => &["drive"],
		_ => &[],
	}
}

/// Bind a freshly-accepted connection to its role's capabilities.
///
/// [`SocketReady`] fires on every wired [`Socket`], including a client the agent's
/// [`ChannelSocketServer`] adopts as a child; only those children (parent is a
/// [`CapabilityServer`]) are bound, off the observer on the connection's own thread.
fn bind_on_connection_ready(
	ev: On<SocketReady>,
	parents: Query<&ChildOf>,
	servers: Query<(), With<CapabilityServer>>,
	mut commands: AsyncCommands,
) {
	let connection = ev.target();
	// only the agent server's own accepted connections, not other ready sockets.
	let Some(server) = parents
		.get(connection)
		.map(ChildOf::parent)
		.ok()
		.filter(|parent| servers.contains(*parent))
	else {
		return;
	};
	commands
		.entity(connection)
		.queue_async_local(async move |connection| {
			if let Err(err) = bind_connection(connection, server).await {
				warn!("failed to bind capability connection: {err}");
			}
		});
}

/// Handshake a connection and rebind its role's routes to forward over it.
async fn bind_connection(connection: AsyncEntity, server: Entity) -> Result {
	// enable the duplex exchange so the server can originate `whoami` and the bound
	// routes can forward over this connection. `json` (not `postcard`) so the demo
	// needs no extra feature over `thread`, and frames stay debuggable.
	connection.insert(ExchangeSocket::json()).await?;
	// originate `whoami` to the freshly-connected client and read its role.
	let response = connection
		.call_detached(
			ExchangeSocket::action(connection.id()),
			Request::get("whoami")
				.with_header::<header::Accept>(MediaType::Json),
		)
		.await?;
	let body = response.into_result().await?.body.into_string().await?;
	// the client serves `whoami` as a string; strip any json quoting.
	let role = body.trim().trim_matches('"').to_string();
	// resolve the agent's route entities for this role and forward them over the socket.
	// the thread (a `RunThread` start) starts in parallel; the first capability call
	// is preceded by a model round-trip, so this fast local handshake wins the race, and
	// `take-photo` falls back to its local handler if a photo is somehow needed first.
	let targets = connection
		.world()
		.with({
			let role = role.clone();
			move |world| capability_route_entities(world, server, &role)
		})
		.await;
	// a bound head/body dropping should return the scene to rest (eg halt the
	// robot's hardware, close its connection), so a known-role connection resets on
	// disconnect: its `SocketClosed` triggers a global `ResetScene`. An unknown-role
	// connection binds nothing, so it never resets the scene.
	if !targets.is_empty() {
		connection.insert(ResetOnDisconnect).await?;
	}
	info!(
		"perceive-act: bound a `{role}` connection to {:?}",
		capability_routes(&role)
	);
	let connection_id = connection.id();
	for target in targets {
		connection
			.world()
			.entity(target)
			.with(move |mut entity| {
				// a route provider serves its `Request -> Response` pair through an
				// `ActionOverload` adapting its typed canonical action (eg
				// `TakePhoto`'s `() -> MediaBytes`), so rebinding swaps that
				// adapter for the socket forward rather than touching the
				// canonical slot: route dispatch resolves the overload, and the
				// local handler returns when the scene resets on disconnect.
				entity.insert((
					ActionOverload::new(ExchangeSocket::action(connection_id)),
					CapabilityBound,
				));
			})
			.await?;
	}
	Ok(())
}

/// The agent route entities matching `role`'s capabilities, found in the server
/// root's [`RouteTree`]. Scoped to the server's own namespace via
/// [`RouteQuery::resolve_tree`], so a separate root's identically-named routes
/// are never touched.
fn capability_route_entities(
	world: &mut World,
	server: Entity,
	role: &str,
) -> Vec<Entity> {
	world.with_state::<RouteQuery, _>(|route_query| {
		let Ok((_, tree)) = route_query.resolve_tree(server) else {
			return Vec::new();
		};
		capability_routes(role)
			.iter()
			.filter_map(|path| {
				tree.find(&Request::get(*path).path().clone())
					.map(|node| node.entity)
			})
			.collect()
	})
}

/// Registers the capability-binding types and the connection-ready observer.
pub struct CapabilityBindingPlugin;

impl Plugin for CapabilityBindingPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<PerceiveActCorePlugin>()
			.register_type::<CapabilityServer>()
			.register_type::<CapabilityBound>()
			.add_observer(bind_on_connection_ready);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	// the shared client handshake types + the head capability the test forwards, all
	// re-exported from `perceive_act` (the wire types now live in `perceive_act_core`).
	use crate::perceive_act::ClientRole;
	use crate::perceive_act::DisplayedImage;
	use crate::perceive_act::ShowImage;
	use crate::perceive_act::ShowImageInput;
	use crate::perceive_act::WhoAmI;

	/// The whole core: the agent (a socket server) accepts a mock head client,
	/// originates `whoami`, binds `show-image` to the connection, and a
	/// `show-image` call on the agent forwards over the socket to the head, which
	/// serves it and records the [`DisplayedImage`].
	#[beet_core::test]
	async fn binds_role_and_forwards_call() {
		let mut app = App::new();
		// `ThreadPlugin` pulls `RouterPlugin` (route trees) + `AsyncPlugin` + `NetPlugin`.
		app.add_plugins((MinimalPlugins, ThreadPlugin::default()))
			.add_plugins(CapabilityBindingPlugin);

		let (server, client) = ChannelSocketServer::new();
		// the agent root: its `show-image` child joins the root's route tree.
		let agent = app.world_mut().spawn(Router).id();
		// the socket server child; accepted connections spawn as its children, so
		// the capability binding rides with it.
		let socket_server = app
			.world_mut()
			.spawn((CapabilityServer, server, ChildOf(agent)))
			.id();
		// track the `show-image` route entity so the test can await its binding.
		let agent_image = app
			.world_mut()
			.spawn((route::new("show-image", ShowImage), ChildOf(agent)))
			.id();
		app.world_mut().flush();
		// boot the agent's socket server through the fan-out (parks on its keep-alive).
		app.world_mut().entity_mut(socket_server).run_async_local(
			|server| async move {
				server.call::<Request, Response>(Request::get("/")).await?;
				Ok(())
			},
		);

		// the mock head client: a SEPARATE root, so its identically-named routes live
		// in their own route tree (proving per-root isolation).
		let head_socket = client.connect().await.unwrap();
		let head = app
			.world_mut()
			.spawn((
				head_socket,
				ExchangeSocket::json(),
				Router,
				ClientRole(SmolStr::new("head")),
			))
			.id();
		app.world_mut()
			.spawn((route::new("whoami", WhoAmI), ChildOf(head)));
		// track the head's `show-image` route entity to assert the forwarded call.
		let head_image = app
			.world_mut()
			.spawn((route::new("show-image", ShowImage), ChildOf(head)))
			.id();
		app.world_mut().flush();

		// drive until the agent's `show-image` route is bound to the connection.
		app_ext::update_until(&mut app, |world| {
			world.get::<CapabilityBound>(agent_image).is_some()
		})
		.await
		.xpect_true();

		// call `show-image` on the agent; it forwards over the socket to the head.
		app.world_mut()
			.entity_mut(agent)
			.run_async_local(|agent| async move {
				agent
					.call_detached(
						Router::action(),
						Request::get("show-image").with_json_body(
							&ShowImageInput {
								src: "/img/anger.png".into(),
							},
						)?,
					)
					.await?;
				Ok(())
			});

		// drive until the mock head has recorded the forwarded image.
		app_ext::update_until(&mut app, |world| {
			world.get::<DisplayedImage>(head_image).is_some()
		})
		.await
		.xpect_true();

		app.world_mut()
			.get::<DisplayedImage>(head_image)
			.cloned()
			.xpect_eq(Some(DisplayedImage("/img/anger.png".into())));
	}
}
