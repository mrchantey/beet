//! The channel and its messages, see the [module docs](super).

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::*;
use beet_ui::prelude::*;
// explicit: `sockets::Message` must win over bevy's `Message` trait in the
// preludes
use beet_net::sockets::Message;

/// The [`ClientIo`] channel, see the [module docs](super): its messages
/// sent and received, a store change as an event and a store watched through
/// it, and with `http` the route a client joins over, which also sends it
/// every change to the package store, and the page script.
#[derive(Default)]
pub struct ClientIoPlugin;

impl Plugin for ClientIoPlugin {
	fn build(&self, app: &mut App) {
		app.install(ClientIoEvent::<StoreChange>::default())
			.add_observer(send_client_io_messages)
			.add_observer(receive_client_io_messages)
			.add_observer(feed_watched_stores);
		#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
		app.init_resource::<UnsentStoreChanges>()
			.add_observer(adopt_client_io_socket)
			.add_observer(broadcast_store_changes)
			.add_systems(
				Update,
				send_store_changes.run_if(|unsent: Res<UnsentStoreChanges>| {
					!unsent.0.is_empty()
				}),
			)
			.register_type::<ClientIoRoute>()
			.install_types::<ClientIoScript>();
	}
}

/// A server's channel to its clients: each client connected over
/// [`ClientIo::PATH`] is a child [`Socket`], so the channel's children are
/// its live client registry. [`ClientIoBroadcast`] on it messages every
/// client, and a message a client sends is received here.
///
/// Spawned by the first client to connect, beside the entry rather than under
/// it, so a client outlives an entry reloading under it.
#[derive(Debug, Default, Clone, Component)]
pub struct ClientIo;

/// A runtime's connection to a server's [`ClientIo`] channel, kept open
/// through a [`PersistentSocket`] that redials a restarted server.
/// [`ClientIoBroadcast`] on it messages the server, and a message the server
/// sends is received here.
#[derive(Debug, Default, Clone, Component)]
pub struct ClientIoConnection;

/// A message to the other side of a channel, a `$type` tagged value: on a
/// [`ClientIo`] to every connected client, on a [`ClientIoConnection`] to its
/// server.
///
/// Every message is parsed where it arrives through [`LexiconParsers`] onto a
/// fresh entity under the socket it arrived on, so dispatch needs nothing of
/// its own: a scene body message (`org.beet.scene#body`) loads that scene
/// there, and an event registered as a [`ClientIoEvent`] triggers on the
/// channel. A def nothing registered is ignored with a `debug!`.
#[derive(Debug, Clone, EntityTargetEvent)]
pub struct ClientIoBroadcast(pub OpenUnion);

impl ClientIoBroadcast {
	/// `value` as the member of its def.
	///
	/// ## Errors
	/// Errors when `value` does not serialize to an object.
	pub fn new<T: LexiconDef + Serialize>(value: &T) -> Result<Self> {
		OpenUnion::from_serde(T::NSID, value)?.xmap(Self).xok()
	}
}

impl ClientIo {
	/// The main-port path a client upgrades on to join the channel.
	pub const PATH: &'static str = "__client_io";

	/// The url a runtime joins the channel of the server at `origin` through,
	/// its scheme the websocket one matching the origin's.
	pub fn url(origin: &Url) -> Url {
		let scheme = match origin.scheme() {
			Scheme::Https | Scheme::Wss => Scheme::Wss,
			_ => Scheme::Ws,
		};
		origin
			.clone()
			.with_scheme(scheme)
			.with_rooted(true)
			.with_path(vec![Self::PATH.into()])
	}

	/// A connection to the channel at `url`, ie [`ClientIo::url`].
	pub fn connect(url: Url) -> impl Bundle {
		(ClientIoConnection, PersistentSocket::new(url))
	}

	/// `message` as the text frame it travels in, its json.
	fn encode(message: &OpenUnion) -> Result<Message> {
		Message::text(Value::from(message.clone()).to_json_string()).xok()
	}

	/// The message a text frame carries.
	fn decode(text: &str) -> Result<OpenUnion> {
		OpenUnion::try_from(Value::parse_json(text)?)
	}
}

/// Observer: send a [`ClientIoBroadcast`] to every client of a
/// [`ClientIo`], or the server of a [`ClientIoConnection`].
pub(crate) fn send_client_io_messages(
	ev: On<ClientIoBroadcast>,
	children: Query<&Children, With<ClientIo>>,
	connections: Query<(), With<ClientIoConnection>>,
	mut commands: Commands,
) -> Result {
	let target = ev.target();
	let message = ClientIo::encode(&ev.event().0)?;
	let sockets = match connections.contains(target) {
		true => vec![target],
		false => children
			.get(target)
			.into_iter()
			.flat_map(|children| children.iter())
			.collect(),
	};
	for socket in sockets {
		commands
			.entity(socket)
			.trigger_target(MessageSend(message.clone()));
	}
	Ok(())
}

/// Observer: parse a text frame arriving on a client of a [`ClientIo`] or on
/// a [`ClientIoConnection`] onto a fresh entity under the socket it arrived
/// on, through [`LexiconParsers`]; an entity the parse left holding nothing,
/// or a def nothing registered, is despawned.
pub(crate) fn receive_client_io_messages(
	ev: On<MessageRecv>,
	parents: Query<&ChildOf>,
	channels: Query<(), With<ClientIo>>,
	connections: Query<(), With<ClientIoConnection>>,
	mut commands: Commands,
) -> Result {
	let socket = ev.original_target();
	// once per message, not once per entity it propagates through
	if ev.target() != socket {
		return Ok(());
	}
	let joined = connections.contains(socket)
		|| parents
			.get(socket)
			.is_ok_and(|parent| channels.contains(parent.parent()));
	let Message::Text(text) = ev.event().inner() else {
		return Ok(());
	};
	if !joined {
		return Ok(());
	}
	let message = ClientIo::decode(text)?;
	commands.queue(move |world: &mut World| -> Result {
		let Ok(socket) = world.get_entity(socket).map(|entity| entity.id())
		else {
			return Ok(());
		};
		let mut entity = world.spawn(ChildOf(socket));
		LexiconParsers::parse(&mut entity, &message, None)?;
		// an event, or a def ignored, leaves nothing to keep
		if entity.contains::<UnknownLexicon>()
			|| entity.archetype().components().len() <= 1
		{
			entity.despawn();
		}
		Ok(())
	});
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_net::sockets::*;
	// explicit: `sockets::Message` must win over bevy's `Message` trait
	use beet_net::sockets::Message;
	use beet_scene::prelude::*;

	/// A world sending and receiving over channels, its sockets stood in for.
	fn world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// A child of `parent` recording every frame sent through it.
	fn socket(
		world: &mut World,
		parent: Entity,
	) -> (Entity, Store<Vec<Message>>) {
		let sent = Store::<Vec<Message>>::default();
		let captor = sent.clone();
		let socket = world
			.spawn(ChildOf(parent))
			.observe_any(move |ev: On<MessageSend>| {
				captor.push(ev.event().inner().clone());
			})
			.id();
		(socket, sent)
	}

	/// The `$type` tagged json a message travels in.
	fn frame(message: &ClientIoBroadcast) -> Message {
		Message::text(Value::from(message.0.clone()).to_json_string())
	}

	fn change() -> ClientIoBroadcast {
		ClientIoBroadcast::new(&StoreChange {
			path: fwd_path!("routes/index.md"),
			kind: BlobEventKind::Changed,
		})
		.unwrap()
	}

	/// A server broadcasts to every client, and nobody outside the channel.
	#[beet_core::test]
	fn broadcasts_to_every_client() {
		let mut world = world();
		let channel = world.spawn(ClientIo).id();
		let (_, one) = socket(&mut world, channel);
		let (_, two) = socket(&mut world, channel);
		let other = world.spawn_empty().id();
		let (_, stranger) = socket(&mut world, other);
		world.entity_mut(channel).trigger_target(change());
		world.flush();
		one.get().xpect_eq(vec![frame(&change())]);
		two.get().xpect_eq(vec![frame(&change())]);
		stranger.get().xpect_empty();
	}

	/// A message arriving as an event's def triggers that event on the
	/// channel, natively, and leaves nothing behind.
	#[beet_core::test]
	fn an_event_message_triggers_its_event() {
		let mut world = world();
		let received = Store::<Vec<FwdPath>>::default();
		let captor = received.clone();
		let connection = world
			.spawn(ClientIoConnection)
			.observe_any(move |ev: On<StoreChange>| {
				captor.push(ev.event().path.clone());
			})
			.id();
		world
			.entity_mut(connection)
			.trigger_target(MessageRecv(frame(&change())));
		world.flush();
		received.get().xpect_eq(vec![fwd_path!("routes/index.md")]);
		world
			.entity(connection)
			.contains::<Children>()
			.xpect_false();
	}

	/// A def nothing registered is ignored, and a frame outside any channel
	/// is nobody's.
	#[beet_core::test]
	fn an_unregistered_def_is_ignored() {
		let mut world = world();
		let channel = world.spawn(ClientIo).id();
		let (client, _) = socket(&mut world, channel);
		let unknown =
			OpenUnion::new(nsid!("com.example.ping"), value!({})).unwrap();
		world
			.entity_mut(client)
			.trigger_target(MessageRecv(frame(&ClientIoBroadcast(unknown))));
		world.flush();
		world.entity(client).contains::<Children>().xpect_false();
	}

	/// A scene body sent as a message loads that scene where it arrives.
	#[beet_core::test]
	fn a_scene_body_message_loads_its_scene() {
		let mut world = world();
		let connection = world.spawn(ClientIoConnection).id();
		let body = BsxParser::body(&world, "<h1>hello</h1>").unwrap();
		let message = ClientIoBroadcast(
			OpenUnion::new(SceneBody::NSID, body.to_value().unwrap()).unwrap(),
		);
		world
			.entity_mut(connection)
			.trigger_target(MessageRecv(frame(&message)));
		world.flush();
		let loaded = world.get::<Children>(connection).unwrap()[0];
		world
			.get::<Element>(loaded)
			.map(|element| element.tag().to_string())
			.xpect_eq(Some("h1".to_string()));
	}

	/// The url a runtime joins a server's channel through.
	#[beet_core::test]
	fn joins_through_the_websocket_scheme() {
		ClientIo::url(&Url::parse("https://beetmania.beet.org/docs").unwrap())
			.to_string()
			.xpect_eq("wss://beetmania.beet.org/__client_io");
		ClientIo::url(&Url::parse("http://127.0.0.1:8337").unwrap())
			.to_string()
			.xpect_eq("ws://127.0.0.1:8337/__client_io");
	}
}
