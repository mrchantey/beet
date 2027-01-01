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
/// it, each collection of the package's own read again as somebody changes it,
/// the route a client joins over, and with `http` every change to the package
/// store sent to it, and the page script.
#[derive(Default)]
pub struct ClientIoPlugin;

impl Plugin for ClientIoPlugin {
	fn build(&self, app: &mut App) {
		app.init_resource::<ClientIoEvents>()
			.install(ClientIoEvent::<StoreChange>::from_server())
			.install(ClientIoEvent::<CollectionChange>::from_server())
			.install(ClientIoEvent::<JoinedChanges>::from_server())
			.register_type::<ClientIoRoute>()
			.add_observer(send_client_io_messages)
			.add_observer(receive_client_io_messages)
			.add_observer(feed_watched_stores);
		#[cfg(feature = "scene")]
		app.add_observer(CollectionChanges::join_as_shown)
			.add_observer(CollectionChanges::read_as_joined)
			.add_observer(CollectionChanges::send);
		#[cfg(feature = "atproto")]
		app.add_observer(CollectionChanges::join_afresh);
		#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
		app.init_resource::<UnsentStoreChanges>()
			.add_observer(broadcast_store_changes)
			.add_systems(
				Update,
				send_store_changes.run_if(|unsent: Res<UnsentStoreChanges>| {
					!unsent.0.is_empty()
				}),
			)
			.install_types::<ClientIoScript>();
	}
}

/// A server's channel to its clients: each client connected over
/// [`ClientIo::PATH`] is a child [`Socket`], so the channel's children are
/// its live client registry. [`ClientIoSend`] on it messages every
/// client, on a child that client alone, and a message a client sends is received here.
///
/// Spawned by the first client to connect, beside the entry rather than under
/// it, so a client outlives an entry reloading under it.
#[derive(Debug, Default, Clone, Component)]
pub struct ClientIo;

/// A runtime's connection to a server's [`ClientIo`] channel, kept open
/// through a [`PersistentSocket`] that redials a restarted server.
/// [`ClientIoSend`] on it messages the server, and a message the server
/// sends is received here.
#[derive(Debug, Default, Clone, Component)]
pub struct ClientIoConnection;

/// Who a client of a [`ClientIo`] is, beside its socket: the request that
/// opened it, its cookies among its headers, and the route it opened. What a
/// client asks is judged by this, since its messages prove nothing.
#[derive(Debug, Clone, Component)]
pub struct ClientIoClient {
	/// The upgrade request, as the server read it.
	pub request: RequestParts,
	/// Whether whoever is at this machine opened it
	/// ([`SameOrigin::is_from_this_machine`]), which its headers cannot prove.
	pub is_from_this_machine: bool,
	/// Who the request was made by, as the route's middleware proved it
	/// ([`PageCaller::of`]).
	#[cfg(feature = "json")]
	pub caller: PageCaller,
	/// The route joined through.
	pub route: Entity,
}

/// A message to the other side of a channel, a `$type` tagged value, its
/// target saying who hears it: a [`ClientIo`] every connected client, one of
/// its clients that client alone, and a [`ClientIoConnection`] its server.
/// Any other target is an error.
///
/// A message is parsed where it arrives through [`LexiconParsers`] onto a
/// fresh entity under the socket it arrived on, so dispatch needs nothing of
/// its own: a scene body message (`org.beet.scene#body`) loads that scene
/// there, and an event registered as a [`ClientIoEvent`] triggers on that
/// socket. A def nothing registered is ignored with a `debug!`, and so is all
/// a client sends but the events registered as a client's.
#[derive(Debug, Clone, EntityTargetEvent)]
pub struct ClientIoSend(pub OpenUnion);

impl ClientIoSend {
	/// `value` as the member of its def.
	///
	/// ## Errors
	/// Errors when `value` does not serialize to an object.
	pub fn new<T: LexiconDef + Serialize>(value: &T) -> Result<Self> {
		OpenUnion::from_serde(T::DEF, value)?.xmap(Self).xok()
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

/// Which end of a channel a socket is.
#[derive(SystemParam)]
pub(crate) struct ClientIoSockets<'w, 's> {
	channels: Query<'w, 's, Option<&'static Children>, With<ClientIo>>,
	connections: Query<'w, 's, (), With<ClientIoConnection>>,
	parents: Query<'w, 's, &'static ChildOf>,
}

impl ClientIoSockets<'_, '_> {
	/// Who the socket hears from, `None` for one of no channel.
	fn sender(&self, socket: Entity) -> Option<ClientIoSender> {
		if self.connections.contains(socket) {
			return Some(ClientIoSender::Server);
		}
		self.parents
			.get(socket)
			.is_ok_and(|parent| self.channels.contains(parent.parent()))
			.then_some(ClientIoSender::Client)
	}
}

/// Observer: send a [`ClientIoSend`] to whom its target says.
pub(crate) fn send_client_io_messages(
	ev: On<ClientIoSend>,
	sockets: ClientIoSockets,
	mut commands: Commands,
) -> Result {
	let target = ev.target();
	let message = ClientIo::encode(&ev.event().0)?;
	let heard = match sockets.channels.get(target) {
		Ok(clients) => clients.map(|all| all.to_vec()).unwrap_or_default(),
		Err(_) if sockets.sender(target).is_some() => vec![target],
		Err(_) => bevybail!(
			"{target} is no `ClientIo`, client of one or \
			 `ClientIoConnection`, so nobody hears its message"
		),
	};
	for socket in heard {
		commands
			.entity(socket)
			.trigger_target(MessageSend(message.clone()));
	}
	Ok(())
}

/// Observer: parse a text frame arriving on a client of a [`ClientIo`] or on
/// a [`ClientIoConnection`] onto a fresh entity under the socket it arrived
/// on, through [`LexiconParsers`]; an entity the parse left holding nothing,
/// or a def nothing registered, is despawned. A client is anyone who
/// connected, so what it sends is read only as the events registered as a
/// client's, and a frame that does not read is its own failure.
pub(crate) fn receive_client_io_messages(
	ev: On<MessageRecv>,
	sockets: ClientIoSockets,
	events: Res<ClientIoEvents>,
	mut commands: Commands,
) -> Result {
	let socket = ev.original_target();
	// once per message, not once per entity it propagates through
	if ev.target() != socket {
		return Ok(());
	}
	let (Some(sender), Message::Text(text)) =
		(sockets.sender(socket), ev.event().inner())
	else {
		return Ok(());
	};
	let message = match (ClientIo::decode(text), sender) {
		(Ok(message), _) => message,
		(Err(err), ClientIoSender::Server) => return Err(err),
		(Err(err), ClientIoSender::Client) => {
			debug!("a client's message was not read: {err}");
			return Ok(());
		}
	};
	if !events.accepts(message.r#type(), sender) {
		debug!("a `{}` is not a {sender:?}'s to send", message.r#type());
		return Ok(());
	}
	commands.queue(move |world: &mut World| -> Result {
		let Ok(socket) = world.get_entity(socket).map(|entity| entity.id())
		else {
			return Ok(());
		};
		let mut entity = world.spawn(ChildOf(socket));
		let parsed = LexiconParsers::parse(&mut entity, &message, None);
		// an event, a def ignored or a failure leaves nothing to keep
		if parsed.is_err()
			|| entity.contains::<UnknownLexicon>()
			|| entity.archetype().components().len() <= 1
		{
			entity.despawn();
		}
		match (parsed, sender) {
			(Err(err), ClientIoSender::Client) => {
				debug!("a client's message was not read: {err}");
				Ok(())
			}
			(parsed, _) => parsed.map(|_| ()),
		}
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
	fn frame(message: &ClientIoSend) -> Message {
		Message::text(Value::from(message.0.clone()).to_json_string())
	}

	fn change() -> ClientIoSend {
		ClientIoSend::new(&StoreChange {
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

	/// What a client asks of its server, its answer told apart from
	/// another's.
	#[derive(
		Debug,
		Clone,
		PartialEq,
		Serialize,
		Deserialize,
		LexiconDef,
		EntityTargetEvent,
	)]
	#[lexicon_def(def = "com.example.ask")]
	struct Ask {
		word: String,
	}

	/// A message to one client reaches it alone, and an entity of no channel is
	/// nobody's to send to.
	#[beet_core::test]
	fn sends_to_one_client() {
		let mut world = world();
		let channel = world.spawn(ClientIo).id();
		let (client, one) = socket(&mut world, channel);
		let (_, two) = socket(&mut world, channel);
		world.entity_mut(client).trigger_target(change());
		world.flush();
		one.get().xpect_eq(vec![frame(&change())]);
		two.get().xpect_empty();
		let stranger = world.spawn_empty().id();
		world
			.run_system_once(move |sockets: ClientIoSockets| {
				(
					sockets.sender(stranger).is_some(),
					sockets.sender(client).is_some(),
				)
			})
			.unwrap()
			.xpect_eq((false, true));
	}

	/// A client's event is heard on the client that sent it, while an event only a server sends, a scene and a frame that does not
	/// read leave nothing.
	#[beet_core::test]
	fn a_client_sends_only_a_clients_events() {
		let mut app = App::new();
		app.add_plugins((AsyncPlugin::default(), RouterPlugin))
			.install(ClientIoEvent::<Ask>::from_client());
		let world = app.world_mut();
		let heard = Store::<Vec<(Entity, String)>>::default();
		let captor = heard.clone();
		let changed = Store::<Vec<Entity>>::default();
		let changes = changed.clone();
		world.add_observer(move |ev: On<StoreChange>| {
			changes.push(ev.target());
		});
		world.add_observer(move |ev: On<Ask>| {
			captor.push((ev.target(), ev.event().word.clone()));
		});
		let channel = world.spawn(ClientIo).id();
		let (_, _) = socket(world, channel);
		let (client, _) = socket(world, channel);
		let ask = ClientIoSend::new(&Ask { word: "hi".into() }).unwrap();
		let body = BsxParser::body(world, "<h1>hello</h1>").unwrap();
		let scene = ClientIoSend(
			OpenUnion::new(SceneBody::DEF, body.to_value().unwrap()).unwrap(),
		);
		for sent in [
			frame(&ask),
			frame(&change()),
			frame(&scene),
			Message::text("not json"),
			Message::text(r#"{"$type":"com.example.ask","word":1}"#),
		] {
			world.entity_mut(client).trigger_target(MessageRecv(sent));
			world.flush();
		}
		heard.get().xpect_eq(vec![(client, "hi".to_string())]);
		changed.get().xpect_empty();
		world.entity(client).contains::<Children>().xpect_false();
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
			OpenUnion::new(def_id!("com.example.ping"), value!({})).unwrap();
		world
			.entity_mut(client)
			.trigger_target(MessageRecv(frame(&ClientIoSend(unknown))));
		world.flush();
		world.entity(client).contains::<Children>().xpect_false();
	}

	/// A scene body sent as a message loads that scene where it arrives.
	#[beet_core::test]
	fn a_scene_body_message_loads_its_scene() {
		let mut world = world();
		let connection = world.spawn(ClientIoConnection).id();
		let body = BsxParser::body(&world, "<h1>hello</h1>").unwrap();
		let message = ClientIoSend(
			OpenUnion::new(SceneBody::DEF, body.to_value().unwrap()).unwrap(),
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
