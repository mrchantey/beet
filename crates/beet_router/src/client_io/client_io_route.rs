//! [`ClientIoRoute`]: a server's channel joined over its main port.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::*;

/// The `/__client_io` route: a [`WebSocketUpgrade`] handler joining the
/// [`ClientIo`] channel, which a router declares where it serves a page that
/// listens ([`ClientIoScript`]) or a runtime that watches its store through
/// it ([`ClientIoWatch`]). Its path is its own rather than its scene's, since
/// those clients hold the same [`ClientIo::PATH`].
///
/// ```bsx
/// <ClientIoRoute/>
/// ```
#[action]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
// the upgrade handshake must never be cached
#[require(
	CacheHeaders = CacheHeaders::no_store(),
	PathPartial = PathPartial::new(ClientIo::PATH)
)]
pub fn ClientIoRoute(cx: ActionContext<Request>) -> Response {
	WebSocketUpgrade::from_request(&cx).into()
}

/// Observer: adopt a [`Socket`] the backend upgraded (through
/// [`ClientIoRoute`]) into the [`ClientIo`] channel, spawning the channel for
/// the first client, beside the entry so a client outlives an entry reloading
/// under it, and despawning the socket on [`SocketClosed`] so a dropped
/// client leaves no dead socket in the registry.
pub(crate) fn adopt_client_io_socket(
	ev: On<OnWebSocketUpgrade>,
	channels: Query<Entity, With<ClientIo>>,
	mut commands: Commands,
) {
	let socket = ev.event().socket;
	let channel = channels
		.iter()
		.next()
		.unwrap_or_else(|| commands.spawn(ClientIo).id());
	commands
		.entity(socket)
		.insert(ChildOf(channel))
		.observe_any(move |_ev: On<SocketClosed>, mut commands: Commands| {
			commands.entity(socket).try_despawn();
		});
}

#[cfg(test)]
mod test {
	use super::*;
	// explicit: `sockets::Message` must win over bevy's `Message` trait
	use beet_net::sockets::Message;

	/// The first client spawns the channel, the next joins it.
	#[beet_core::test]
	fn adopts_an_upgraded_socket_into_the_channel() {
		let mut world = World::new();
		world.add_observer(adopt_client_io_socket);
		let first = world.spawn_empty().id();
		world.trigger(OnWebSocketUpgrade { socket: first });
		world.flush();
		let channel = world.get::<ChildOf>(first).unwrap().parent();
		world.entity(channel).contains::<ClientIo>().xpect_true();
		let second = world.spawn_empty().id();
		world.trigger(OnWebSocketUpgrade { socket: second });
		world.flush();
		world
			.get::<ChildOf>(second)
			.unwrap()
			.parent()
			.xpect_eq(channel);
	}

	/// A dropped client is despawned rather than left in the channel.
	#[beet_core::test]
	fn despawns_adopted_socket_on_close() {
		let mut world = World::new();
		world.add_observer(adopt_client_io_socket);
		let socket = world.spawn_empty().id();
		world.trigger(OnWebSocketUpgrade { socket });
		world.flush();
		let channel = world.get::<ChildOf>(socket).unwrap().parent();
		world.entity_mut(socket).trigger_target(SocketClosed);
		world.flush();
		world.get_entity(socket).is_err().xpect_true();
		world.entity(channel).get::<Children>().xpect_none();
	}

	/// End to end over the main HTTP port: a client upgrades at
	/// `/__client_io`, is adopted, and receives a broadcast.
	#[beet_core::test]
	async fn broadcasts_over_the_upgraded_main_port() {
		// the mini server's pre-bound test listener, on a bare router so the
		// `Server` orchestrator does not also bind the port
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let port = server.port.unwrap();
		let message = ClientIoBroadcast::new(&StoreChange {
			path: fwd_path!("main.bsx"),
			kind: BlobEventKind::Changed,
		})
		.unwrap();
		let expected = Value::from(message.0.clone()).to_json_string();
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((
				WakeRunnerPlugin::minimal(),
				ServerPlugin,
				RouterPlugin,
			));
			app.world_mut()
				.spawn((on_spawn, children![(Router, children![
					ClientIoRoute
				])]));
			// once a client is adopted, broadcast each frame (the client
			// breaks after the first message)
			app.add_systems(
				bevy::app::Update,
				move |channels: Query<(Entity, &Children), With<ClientIo>>,
				      mut commands: Commands| {
					for (channel, _) in channels.iter() {
						commands
							.entity(channel)
							.trigger_target(message.clone());
					}
				},
			);
			app.run();
		});
		time_ext::sleep_millis(200).await;
		let mut client =
			Socket::connect(format!("ws://127.0.0.1:{port}/__client_io"))
				.await
				.unwrap();
		let mut received = None;
		for _ in 0..40 {
			if let Some(Ok(Message::Text(text))) = client.next().await {
				received = Some(text);
				break;
			}
		}
		received.xpect_eq(Some(expected));
		client.close(None).await.ok();
	}
}
