//! [`ClientIoRoute`]: a server's channel joined over its main port.

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
use beet_net::sockets::*;

/// The `/__client_io` route: a websocket upgrade joining the [`ClientIo`]
/// channel, which a router declares where it serves a page that listens
/// ([`ClientIoScript`]), a runtime that watches its store through it
/// ([`ClientIoWatch`]), or a page showing what others change, which joins only
/// where its entry declares this. Its path is its own rather than its scene's,
/// since those clients hold the same [`ClientIo::PATH`].
///
/// In a Worker, which holds no socket between requests, the client joins the
/// object keeping its package's own tables instead
/// ([`DurableObjectStore`]), whose changes are all it hears.
///
/// A page of another origin is refused before the upgrade ([`SameOrigin`]),
/// since a browser opens a socket to any site for any page.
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
pub async fn ClientIoRoute(cx: ActionContext<Request>) -> Result<Response> {
	SameOrigin::check(cx.parts())?;
	ClientIo::join(cx).await
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
impl ClientIo {
	/// Answer the upgrade, its socket a client of the channel.
	async fn join(cx: ActionContext<Request>) -> Result<Response> {
		let world = cx.caller.world().clone();
		let client = ClientIoClient {
			request: cx.parts().clone(),
			is_from_this_machine: SameOrigin::is_from_this_machine(&cx),
			#[cfg(feature = "json")]
			caller: PageCaller::of(cx.parts(), &cx.extensions),
			route: cx.caller.id(),
		};
		let mut response = WebSocketUpgrade::from_request(&cx).into_response();
		response
			.extensions
			.insert(SocketAdopter::new(move |socket| {
				let (world, client) = (world.clone(), client.clone());
				async move {
					world
						.with(move |world: &mut World| {
							ClientIo::adopt(world, (client, socket));
						})
						.await
						.xok()
				}
			}));
		response.xok()
	}

	/// Join `socket` to the channel as a client, spawning the channel for the
	/// first, beside the entry so a client outlives an entry reloading under
	/// it, and tell it its name there ([`JoinedChanges`]). A client leaves the
	/// channel as its connection closes.
	fn adopt(world: &mut World, socket: impl Bundle) -> Entity {
		let channel = world
			.query_filtered::<Entity, With<Self>>()
			.iter(world)
			.next()
			.unwrap_or_else(|| world.spawn(Self).id());
		let heard = ClientHears::default();
		let joined = heard.joined();
		let client = world.spawn((socket, heard, ChildOf(channel))).id();
		world.entity_mut(client).observe_any(
			move |_ev: On<SocketClosed>, mut commands: Commands| {
				commands.entity(client).try_despawn();
			},
		);
		match ClientIoSend::new(&joined) {
			Ok(joined) => {
				world.entity_mut(client).trigger_target(joined);
			}
			Err(err) => world.handle_command_error::<Self>(err),
		}
		client
	}
}

#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
impl ClientIo {
	/// Answer the upgrade with the object keeping the tables of the route's
	/// package, a request asking for none refused.
	///
	/// ## Errors
	/// Errors where the package designates no [`DurableObjectStore`].
	async fn join(cx: ActionContext<Request>) -> Result<Response> {
		// the edge keeps `connection` to itself, a hop's header
		let is_upgrade = cx
			.headers()
			.first_raw("upgrade")
			.is_some_and(|asked| asked.eq_ignore_ascii_case("websocket"));
		if !is_upgrade {
			return Response::from_status(StatusCode::BAD_REQUEST).xok();
		}
		let store = cx
			.caller
			.with_state::<(PackageTableStoreQuery, Query<&DurableObjectStore>), _>(
				|route, (tables, stores)| {
					tables
						.declaration(route)
						.and_then(|tables| stores.get(tables)?.clone().xok())
				},
			)
			.await?
			.map_err(|_| {
				HttpError::new(
					StatusCode::NOT_IMPLEMENTED,
					"in a Worker a client joins the object keeping its \
					 package's own tables, and this package designates none: \
					 declare a `<DurableObjectStore {PackageTableStore}/>`",
				)
			})?;
		let read_by_anyone =
			CollectionChanges::read_by_anyone(&cx.caller).await?;
		store.join_changes(read_by_anyone).await
	}
}

#[cfg(not(any(
	all(feature = "http", not(target_arch = "wasm32")),
	all(target_arch = "wasm32", feature = "cloudflare")
)))]
impl ClientIo {
	/// Refused, this build serving no websocket.
	async fn join(_cx: ActionContext<Request>) -> Result<Response> {
		HttpError::new(
			StatusCode::NOT_IMPLEMENTED,
			"this runtime serves no websocket to join its channel over",
		)
		.xmap(BevyError::from)
		.xmap(Err)
	}
}

#[cfg(all(test, feature = "http", not(target_arch = "wasm32")))]
mod test {
	use super::*;
	// explicit: `sockets::Message` must win over bevy's `Message` trait
	use beet_net::sockets::Message;

	/// The first client spawns the channel, the next joins it, and one whose
	/// connection closes leaves it.
	#[beet_core::test]
	fn clients_join_and_leave_the_channel() {
		let mut world = World::new();
		let first = ClientIo::adopt(&mut world, ());
		let channel = world.get::<ChildOf>(first).unwrap().parent();
		world.entity(channel).contains::<ClientIo>().xpect_true();
		let second = ClientIo::adopt(&mut world, ());
		world
			.get::<ChildOf>(second)
			.unwrap()
			.parent()
			.xpect_eq(channel);
		world.entity_mut(first).trigger_target(SocketClosed);
		world.flush();
		world.get_entity(first).is_err().xpect_true();
		world
			.get::<Children>(channel)
			.unwrap()
			.to_vec()
			.xpect_eq(vec![second]);
	}

	/// An upgrade from another origin's page is refused, one from its own or
	/// from no browser is not.
	#[beet_core::test]
	async fn refuses_a_foreign_page() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world.spawn((Router, children![ClientIoRoute])).id();
		for (origin, status) in [
			(Some("https://elsewhere.example"), StatusCode::FORBIDDEN),
			(
				Some("http://rainbow-cat:7337"),
				StatusCode::SWITCHING_PROTOCOLS,
			),
			(None, StatusCode::SWITCHING_PROTOCOLS),
		] {
			let mut request = Request::get(ClientIo::PATH)
				.with_header_raw("host", "rainbow-cat:7337")
				.with_header_raw("connection", "Upgrade")
				.with_header_raw("upgrade", "websocket")
				.with_header_raw("sec-websocket-version", "13")
				.with_header_raw(
					"sec-websocket-key",
					"dGhlIHNhbXBsZSBub25jZQ==",
				);
			if let Some(origin) = origin {
				request = request.with_header_raw("origin", origin);
			}
			world
				.entity_mut(router)
				.exchange(request)
				.await
				.status()
				.xpect_eq(status);
		}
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
		let message = ClientIoSend::new(&StoreChange {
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
			// its name comes first, as it joins
			if let Some(Ok(Message::Text(text))) = client.next().await
				&& !text.contains(&JoinedChanges::DEF.to_string())
			{
				received = Some(text);
				break;
			}
		}
		received.xpect_eq(Some(expected));
		client.close(None).await.ok();
	}
}
