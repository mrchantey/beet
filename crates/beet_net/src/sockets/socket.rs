#[cfg(feature = "std")]
use crate::prelude::OutboundHosts;
use crate::prelude::PeerTrust;
use beet_core::prelude::Url;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bytes::Bytes;
use core::pin::Pin;
use futures_core::Stream;

/// A cross-platform WebSocket that implements Stream of inbound [`Message`]
/// and provides methods to send messages and close the connection.
#[derive(BundleEffect)]
pub struct Socket {
	pub(crate) reader: MaybeSendCell<Pin<Box<dyn SocketReader>>>,
	pub(crate) writer: MaybeSendCell<Box<dyn SocketWriter>>,
}

impl core::fmt::Debug for Socket {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("Socket").finish_non_exhaustive()
	}
}
/// Triggered on a [`Socket`] entity after it has been connected
/// and hooked up.
#[derive(EntityTargetEvent)]
pub struct SocketReady;

/// Triggered on a [`Socket`] entity when its connection ends, gracefully or
/// not: the reader stream finished (peer close) or yielded an error (transport
/// drop). Fired after the socket's tasks are torn down, so a reconnector (eg
/// [`PersistentSocket`](super::PersistentSocket)) can insert a fresh [`Socket`]
/// on the same entity.
#[derive(EntityTargetEvent)]
pub struct SocketClosed;

/// The entity-lifetime writer feed: the `MessageSend` observer pushes into the
/// current connection's writer channel through this swappable sender, so a
/// replacement [`Socket`] (eg a reconnect) swaps the feed rather than re-wiring
/// the observer. See [`Socket::effect`].
#[derive(Component)]
pub(crate) struct WriterFeed(
	Arc<Mutex<super::writer_channel::Sender<Message>>>,
);

/// Signals this entity's connection end into a channel, alongside the
/// [`SocketClosed`] trigger: insert it (eg a reconnector parking on the
/// receiver) and the reader task sends `()` when its connection ends. A direct
/// channel rather than an observer, so a teardown-time signal is never lost to
/// trigger-dispatch ordering.
#[derive(Clone, Component)]
pub struct SocketClosedNotify(pub super::writer_channel::Sender<()>);

/// Global event: an HTTP backend upgraded a connection to a WebSocket and
/// spawned [`Self::socket`] as an orphan [`Socket`] entity.
///
/// The same-port upgrade seam (`mini_http_server`/`hyper_server`) fires this so
/// the socket layer (eg `client_io`) can adopt the connection, eg re-parent it
/// onto a channel, without the backend knowing about that layer.
#[derive(Debug, Clone, Event)]
pub struct OnWebSocketUpgrade {
	/// The freshly-spawned, fully-wired [`Socket`] entity.
	pub socket: Entity,
}

/// A response's [`Extensions`](crate::prelude::Extensions) saying who takes
/// the socket its upgrade makes, for a route that speaks to that connection
/// alone: it is handed the [`Socket`] itself, never an entity announced by
/// [`OnWebSocketUpgrade`], so each send waits for the last and a slow reader
/// holds up nobody else and fills no queue.
///
/// Its future runs on one thread, and the connection ends with it.
#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
#[derive(Clone)]
pub struct SocketAdopter {
	adopt: Arc<dyn Send + Sync + Fn(Socket) -> SocketAdopterFuture>,
	max_message: Option<usize>,
}

/// What a [`SocketAdopter`] runs, on one thread.
#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
type SocketAdopterFuture = Pin<Box<dyn Future<Output = Result>>>;

#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
impl SocketAdopter {
	/// Hand the socket to `adopt`.
	pub fn new<Fut>(
		adopt: impl 'static + Send + Sync + Fn(Socket) -> Fut,
	) -> Self
	where
		Fut: 'static + Future<Output = Result>,
	{
		Self {
			adopt: Arc::new(move |socket| Box::pin(adopt(socket))),
			max_message: None,
		}
	}

	/// Take no message longer than `bytes`, one ending the connection before
	/// it is held whole: what a route reading a stranger's messages declares.
	/// The bound is the websocket implementation's own, 64 MiB, unless given.
	pub fn with_max_message(mut self, bytes: usize) -> Self {
		self.max_message = Some(bytes);
		self
	}

	/// The most bytes a message to it may be, `None` for the implementation's
	/// own bound.
	pub(crate) fn max_message(&self) -> Option<usize> { self.max_message }
}

impl Socket {
	/// Hand a connection a server upgraded to its `adopter`, else to
	/// whoever hears [`OnWebSocketUpgrade`].
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	pub(crate) async fn land_upgraded(
		self,
		world: &AsyncWorld,
		adopter: Option<SocketAdopter>,
	) -> Result {
		match adopter {
			Some(adopter) => (adopter.adopt)(self).await,
			None => {
				world
					.with(move |world: &mut World| {
						let socket = world.spawn(self).id();
						world.trigger(OnWebSocketUpgrade { socket });
					})
					.await;
				OK
			}
		}
	}
}
impl Socket {
	fn effect(self, entity: &mut EntityWorldMut) {
		let (mut send, mut recv) = self.split();
		// Feed the writer task over a channel, `writer_channel` being the agnostic
		// no_std + alloc mpsc: an observer cannot await a send, so it pushes the
		// message and the one task holding the writer sends each in turn.
		let (message_send, message_recv) =
			super::writer_channel::Sender::<Message>::unbounded();
		// The `MessageSend` observer lives as long as the entity and pushes into
		// the CURRENT connection's channel through the swappable [`WriterFeed`]:
		// a replacement socket (eg a reconnect) swaps the sender rather than
		// re-wiring the observer (despawning a triggered observer mid-flush is
		// unsound in bevy), and the swapped-out sender's drop ends the previous
		// writer task.
		match entity.get::<WriterFeed>() {
			Some(feed) => *feed.0.lock().unwrap() = message_send,
			None => {
				let feed = Arc::new(Mutex::new(message_send));
				let read_feed = feed.clone();
				let target = entity.id();
				entity.world_scope(move |world| {
					// watching the socket alone (no `ChildOf`) is what despawns the
					// observer with it: bevy despawns an observer once every entity it
					// watches is gone, and parenting it too would queue a second despawn
					// onto the already-gone observer. It must go with the socket: it
					// holds a clone of the writer channel's sender, so a leaked observer
					// would keep the channel open forever and the writer task would never
					// end, leaving a despawned socket's connection open (a browser
					// watching a torn-down server would never see the close).
					world.spawn(
						Observer::new(move |ev: On<MessageSend>| -> Result {
							read_feed
								.lock()
								.unwrap()
								.send(ev.event().clone().take());
							Ok(())
						})
						.with_entity(target),
					);
				});
				entity.insert(WriterFeed(feed));
			}
		}
		entity
			// writer task: owns `send` and drains the channel. This task and the
			// reader's run on whichever thread inserted the socket, which need not be
			// the one that made it: the driver inserts for a worker too busy to.
			.run_async_local(async move |_| {
				// waiting on something to say, and below on the peer, is idle, so
				// a settle never waits on a connection left open
				while let Some(message) =
					AsyncSpawner::idle(message_recv.recv()).await
				{
					// a close message ends the connection: close the sink (flushing the
					// close frame and shutting the write half) and stop the writer, the
					// clean handshake a teardown broadcasts ahead of its despawn. A bare
					// despawn cancels this task instead, dropping the sink and with it the
					// connection, without the frame.
					if let Message::Close(frame) = message {
						send.close(frame).await.ok();
						break;
					}
					// socket send errors are non-fatal
					send.send(message).await.unwrap_or_else(|err| {
						error!("{:?}", err);
					})
				}
			})
			// reader task: owns `recv`
			.run_async_local(async move |entity| {
				while let Some(message) = AsyncSpawner::idle(recv.next()).await
				{
					match message {
						Ok(msg) => {
							entity.trigger_target(MessageRecv(msg)).await.ok();
						}
						Err(err) => {
							// socket receive errors break connection but are non-fatal
							error!("{:?}", err);
							break;
						}
					}
				}
				// the connection is over: give listeners a synthetic close (an
				// exchange drains its in-flight requests on it), announce the
				// closure, and signal any [`SocketClosedNotify`] channel (eg
				// `PersistentSocket`'s redial loop).
				entity
					.trigger_target(MessageRecv(Message::Close(None)))
					.await
					.ok();
				entity.trigger_target(SocketClosed).await.ok();
				entity
					.get(|notify: &SocketClosedNotify| notify.clone())
					.await
					.ok()
					.map(|notify| notify.0.send(()));
			})
			.trigger_target(SocketReady);
	}

	/// Connects to a WebSocket server at the given [`Url`], eg
	/// `ws://127.0.0.1:8338` (strings convert via `Url::coerce`), through the
	/// socket transport ([`Socket::try_install_default_client`]).
	///
	/// Returns a connected [`Socket`] that can be used to send and receive
	/// messages. A `wss://` peer must hold a certificate a public root vouches
	/// for: [`Self::connect_with_trust`] pins a LAN peer's key instead.
	pub async fn connect(url: impl Into<Url>) -> Result<Socket> {
		Self::connect_with_trust(url, PeerTrust::PublicRoots).await
	}

	/// [`Self::connect`], accepting the certificates `trust` names from a
	/// `wss://` peer. A plain `ws://` connection carries no certificate, so
	/// ignores it.
	pub async fn connect_with_trust(
		url: impl Into<Url>,
		trust: PeerTrust,
	) -> Result<Socket> {
		let url = url.into();
		#[cfg(feature = "std")]
		OutboundHosts::admit(&url)?;
		Self::try_install_default_client()?(url, trust).await
	}
	/// Returns an [`OnSpawn`] callback that connects to the URL and inserts the socket.
	pub fn insert_on_connect(url: impl Into<Url>) -> OnSpawn {
		Self::insert_on_connect_with_trust(url, PeerTrust::PublicRoots)
	}

	/// [`Self::insert_on_connect`], connecting with [`Self::connect_with_trust`].
	pub fn insert_on_connect_with_trust(
		url: impl Into<Url>,
		trust: PeerTrust,
	) -> OnSpawn {
		let url = url.into();
		OnSpawn::new_async_local(async move |entity| -> Result {
			let socket = Socket::connect_with_trust(url, trust).await?;
			entity.insert(socket).await?;
			Ok(())
		})
	}

	/// Create a [`Socket`] from a message stream reader and a writer.
	///
	/// The seam a downstream transport uses to build a `Socket` from its own
	/// channel ends after installing [`Socket::set_client`] (the esp WiFi backend
	/// does exactly this); the built-in tungstenite/web-sys backends use it too.
	pub fn new(reader: impl SocketReader, writer: impl SocketWriter) -> Self {
		Self {
			reader: MaybeSendCell::new(Box::pin(reader)),
			writer: MaybeSendCell::new(Box::new(writer)),
		}
	}

	/// Send a message to the peer.
	pub async fn send(&mut self, msg: Message) -> Result<()> {
		self.writer.get().send_boxed(msg).await
	}

	/// Gracefully close the connection with an optional close frame.
	/// For convenience this does not take the socket, but it should
	/// not be used afterward.
	pub async fn close(&mut self, close: Option<CloseFrame>) -> Result<()> {
		self.writer.get().close_boxed(close).await
	}

	/// Split this socket into read and write halves.
	///
	/// - The read half implements `Stream<Item = Result<Message>>`.
	/// - The write half provides `send` and `close` methods.
	pub fn split(self) -> (SocketWrite, SocketRead) {
		let read = SocketRead {
			reader: self.reader,
		};
		let write = SocketWrite {
			writer: self.writer,
		};
		(write, read)
	}
}

/// A WebSocket connect transport, mirroring `HttpSendFn`: whichever was
/// installed with [`Socket::set_client`], else, on first use, the one this
/// build's features select ([`Socket::try_install_default_client`]), so a
/// bare-metal adapter (an esp WiFi crate, …) plugs in its own transport
/// without living in `beet_net`. Owns the [`Url`] so the returned future
/// carries it; `url.host()`/`url.port_or_default()` split the authority. A
/// transport honors the [`PeerTrust`] for a `wss://` url, refusing one it
/// cannot check rather than trusting the peer.
pub type SocketConnectFn = fn(
	url: Url,
	trust: PeerTrust,
) -> MaybeSendBoxedFuture<'static, Result<Socket>>;

static SOCKET_CLIENT: BackendSlot<SocketConnectFn> =
	BackendSlot::new("WebSocket transport");

impl Socket {
	/// Install the WebSocket transport [`Socket::connect`] uses, whatever
	/// client features are enabled, mirroring [`Request::set_http_client`].
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first connect installed the
	/// default.
	pub fn set_client(client: SocketConnectFn) -> Result {
		SOCKET_CLIENT.install(client)
	}

	/// The installed WebSocket transport, else the one this build selects,
	/// installed now: the browser's on wasm, else `tungstenite`.
	///
	/// ## Errors
	///
	/// Errors when none is installed and no client backend is compiled in.
	pub fn try_install_default_client() -> Result<SocketConnectFn> {
		SOCKET_CLIENT
			.get_or_install(|| {
				cfg_if! {
					if #[cfg(target_arch = "wasm32")] {
						let connect: SocketConnectFn = |url, trust| {
							Box::pin(async move {
								super::impl_web_sys::connect_wasm(&url, &trust)
									.await
							})
						};
						connect.xok()
					} else if #[cfg(feature = "tungstenite")] {
						let connect: SocketConnectFn = |url, trust| {
							Box::pin(async move {
								super::impl_tungstenite::connect_tungstenite(
									&url, &trust,
								)
								.await
							})
						};
						connect.xok()
					} else {
						bevybail!(
							"this build has no client backend (the tungstenite \
							 feature, or wasm): enable one, or install one with \
							 `Socket::set_client`"
						)
					}
				}
			})
			.copied()
	}
}

impl Stream for Socket {
	type Item = Result<Message>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut core::task::Context<'_>,
	) -> core::task::Poll<Option<Self::Item>> {
		self.reader.get().as_mut().poll_next(cx)
	}
}

/// Trait for WebSocket message streams.
///
/// Implemented automatically for any type that is `'static + MaybeSend` and
/// implements `Stream<Item = Result<Message>>`.
pub trait SocketReader:
	'static + MaybeSend + Stream<Item = Result<Message>>
{
}
impl<T> SocketReader for T where
	T: 'static + MaybeSend + Stream<Item = Result<Message>>
{
}

/// Read half returned by `Socket::split()`.
pub struct SocketRead {
	pub(crate) reader: MaybeSendCell<Pin<Box<dyn SocketReader>>>,
}

impl Stream for SocketRead {
	type Item = Result<Message>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut core::task::Context<'_>,
	) -> core::task::Poll<Option<Self::Item>> {
		self.reader.get().as_mut().poll_next(cx)
	}
}

/// Platform-agnostic writer trait for WebSocket sinks.
///
/// Platform-specific implementations live in their respective modules and are
/// boxed into `Socket`.
pub trait SocketWriter: 'static + MaybeSend {
	/// Send a message to the socket peer.
	fn send_boxed(&mut self, msg: Message) -> SendBoxedFuture<Result<()>>;
	/// Close the socket with an optional close frame.
	fn close_boxed(
		&mut self,
		close: Option<CloseFrame>,
	) -> SendBoxedFuture<Result<()>>;
}

/// Write half returned by `Socket::split()`.
pub struct SocketWrite {
	pub(crate) writer: MaybeSendCell<Box<dyn SocketWriter>>,
}

impl SocketWrite {
	/// Send a message to the peer.
	pub async fn send(&mut self, msg: Message) -> Result<()> {
		self.writer.get().send_boxed(msg).await
	}

	/// Gracefully close the connection with an optional close frame.
	pub async fn close(&mut self, close: Option<CloseFrame>) -> Result<()> {
		self.writer.get().close_boxed(close).await
	}
}
/// A WebSocket message.
///
/// Mirrors common WS message types across platforms (e.g. web-sys and tungstenite)
/// without leaking platform details into your code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
	/// A UTF-8 text message.
	Text(String),
	/// A binary message.
	Binary(Bytes),
	/// A ping frame with an optional payload.
	Ping(Bytes),
	/// A pong frame with an optional payload.
	Pong(Bytes),
	/// A close frame with an optional code and reason.
	Close(Option<CloseFrame>),
}

/// A message to be sent by this [`Socket`] writer.
#[derive(Debug, Clone, Deref, PartialEq, Eq, EntityTargetEvent)]
#[event(auto_propagate)]
pub struct MessageSend(pub Message);
impl MessageSend {
	/// Consumes self and returns the inner [`Message`].
	pub fn take(self) -> Message { self.0 }
	/// Returns a reference to the inner [`Message`].
	pub fn inner(&self) -> &Message { &self.0 }
}

/// A message received by this [`Socket`] reader.
#[derive(Debug, Clone, Deref, PartialEq, Eq, EntityTargetEvent)]
#[event(auto_propagate)]
pub struct MessageRecv(pub Message);
impl MessageRecv {
	/// Consumes self and returns the inner [`Message`].
	pub fn take(self) -> Message { self.0 }
	/// Returns a reference to the inner [`Message`].
	pub fn inner(&self) -> &Message { &self.0 }
}

impl Message {
	/// Create a text message.
	pub fn text(text: impl Into<String>) -> Self { Message::Text(text.into()) }

	/// Create a binary message.
	pub fn binary(bytes: impl Into<Bytes>) -> Self {
		Message::Binary(bytes.into())
	}

	/// Create a ping message.
	pub fn ping(bytes: impl Into<Bytes>) -> Self { Message::Ping(bytes.into()) }

	/// Create a pong message.
	pub fn pong(bytes: impl Into<Bytes>) -> Self { Message::Pong(bytes.into()) }

	/// Create a close message.
	pub fn close(code: u16, reason: impl Into<String>) -> Self {
		Message::Close(Some(CloseFrame {
			code,
			reason: reason.into(),
		}))
	}
}

impl From<&str> for Message {
	fn from(value: &str) -> Self { Message::Text(value.to_owned()) }
}
impl From<String> for Message {
	fn from(value: String) -> Self { Message::Text(value) }
}
impl From<Vec<u8>> for Message {
	fn from(value: Vec<u8>) -> Self { Message::Binary(Bytes::from(value)) }
}
impl From<Bytes> for Message {
	fn from(value: Bytes) -> Self { Message::Binary(value) }
}

/// A close frame describing why a socket was closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseFrame {
	/// Close code as per RFC6455.
	pub code: u16,
	/// Human-readable reason.
	pub reason: String,
}

#[cfg(test)]
#[cfg(any(feature = "tungstenite", target_arch = "wasm32"))]
mod tests {
	use super::*;
	use futures_lite::stream;

	#[derive(Default, Clone, Copy)]
	struct DummyWriter {
		pub sent: Store<Vec<Message>>,
		pub closed: Store<Option<CloseFrame>>,
	}

	impl SocketWriter for DummyWriter {
		fn send_boxed(&mut self, msg: Message) -> SendBoxedFuture<Result<()>> {
			self.sent.push(msg);
			Box::pin(async { Ok(()) })
		}
		fn close_boxed(
			&mut self,
			close: Option<CloseFrame>,
		) -> SendBoxedFuture<Result<()>> {
			self.closed.set(close);
			Box::pin(async { Ok(()) })
		}
	}

	#[beet_core::test]
	async fn message_conversions() {
		Message::from("hello")
			.xmap(|m| matches!(m, Message::Text(s) if s == "hello"))
			.xpect_true();

		Message::from(Bytes::from_static(b"\x01\x02"))
			.xmap(
				|m| matches!(m, Message::Binary(b) if b.as_ref() == b"\x01\x02"),
			)
			.xpect_true();

		Message::binary(vec![1, 2, 3])
			.xmap(|m| matches!(m, Message::Binary(b) if b.as_ref() == [1,2,3]))
			.xpect_true();
	}

	#[beet_core::test]
	async fn socket_stream_empty() {
		let reader = stream::empty::<Result<Message>>();
		let mut socket = Socket::new(reader, DummyWriter::default());

		let next = socket.next().await;
		next.is_none().xpect_true();
	}

	#[beet_core::test]
	async fn sending_records_messages() {
		let reader = stream::empty::<Result<Message>>();
		let writer = DummyWriter::default();
		let mut socket = Socket::new(reader, writer);

		socket.send(Message::text("hi")).await.unwrap();
		socket.send(Message::binary(vec![9, 8, 7])).await.unwrap();

		writer.sent.len().xpect_eq(2usize);
		matches!(writer.sent.get_index(0).unwrap(), Message::Text(_))
			.xpect_true();
		matches!(writer.sent.get_index(1).unwrap(), Message::Binary(_))
			.xpect_true();
	}

	#[beet_core::test]
	async fn closing_records_reason() {
		let reader = stream::empty::<Result<Message>>();
		let writer = DummyWriter::default();
		let mut socket = Socket::new(reader, writer);

		let frame = CloseFrame {
			code: 1000,
			reason: "normal".into(),
		};
		socket.close(Some(frame.clone())).await.unwrap();

		writer.closed.get().unwrap().xpect_eq(frame);
	}

	#[beet_core::test]
	async fn split_send_and_read() {
		let reader = stream::iter(vec![
			Ok(Message::text("a")),
			Ok(Message::binary(vec![1u8, 2, 3])),
		]);

		let writer = DummyWriter::default();
		let socket = Socket::new(reader, writer);

		let (mut write, mut read) = socket.split();

		// send
		write.send(Message::text("hi")).await.unwrap();

		// read stream items
		let m1 = read.next().await.unwrap().unwrap();
		let m2 = read.next().await.unwrap().unwrap();
		matches!(m1, Message::Text(_)).xpect_true();
		matches!(m2, Message::Binary(_)).xpect_true();

		// sent recorded
		writer.sent.len().xpect_eq(1usize);
	}

	#[beet_core::test]
	async fn split_close() {
		let reader = stream::empty::<Result<Message>>();
		let writer = DummyWriter::default();
		let socket = Socket::new(reader, writer);

		let (mut send, _recv) = socket.split();

		let frame = CloseFrame {
			code: 1000,
			reason: "bye".into(),
		};
		send.close(Some(frame.clone())).await.unwrap();
		writer.closed.get().unwrap().xpect_eq(frame);
	}

	/// Despawning a socket despawns its `MessageSend` writer observer exactly
	/// once, through the watched-entity link alone: a parent link too would
	/// queue a second despawn onto the gone observer (bevy's `despawn` command
	/// warns on a missing entity), and no observer may outlive the socket, since
	/// it holds the writer channel open.
	#[beet_core::test]
	async fn despawn_takes_the_writer_observer() {
		let mut world = (MinimalPlugins, AsyncPlugin).into_world();
		let reader = stream::empty::<Result<Message>>();
		let socket = world
			.spawn(Socket::new(reader, DummyWriter::default()))
			.flush();
		world
			.with_state::<Query<(), With<Observer>>, _>(|query| {
				query.iter().count()
			})
			.xpect_eq(1);
		world.entity(socket).contains::<Children>().xpect_false();
		world.entity_mut(socket).despawn();
		world.flush();
		world
			.with_state::<Query<(), With<Observer>>, _>(|query| {
				query.iter().count()
			})
			.xpect_eq(0);
	}

	/// A worker makes the socket and asks for it to be inserted, and is then
	/// too busy to poll the ask, so the world's own thread inserts it and runs
	/// its tasks: the socket sends and hears there.
	#[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn outlives_a_worker_too_busy_to_insert_it() {
		let mut world = (MinimalPlugins, AsyncPlugin).into_world();
		let heard = Store::<Vec<Message>>::default();
		let entity = world
			.spawn_empty()
			.observe_any(move |ev: On<MessageRecv>| {
				heard.push(ev.event().clone().take());
			})
			.id();
		let writer = DummyWriter::default();
		let asker = world.resource::<AsyncWorld>().entity(entity);
		// asked on a thread of its own, which never polls the ask again
		let _ask = std::thread::spawn(move || {
			let reader = stream::iter(vec![Ok(Message::text("from the peer"))]);
			let socket = Socket::new(reader, writer);
			let mut ask = Box::pin(async move { asker.insert(socket).await });
			async_ext::block_on(futures_lite::future::poll_once(&mut ask))
				.xpect_none();
			ask
		})
		.join()
		.unwrap();
		world.update_local();
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.entity_mut(entity)
			.trigger_target(MessageSend(Message::text("to the peer")));
		AsyncRunner::settle_async_tasks(&mut world).await;

		heard.get().xpect_eq(vec![
			Message::text("from the peer"),
			Message::Close(None),
		]);
		writer
			.sent
			.get()
			.xpect_eq(vec![Message::text("to the peer")]);
	}

	#[beet_core::test]
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	async fn echo_endpoint() {
		use crate::sockets::echo_socket_server::EchoSocketServer;

		let server = EchoSocketServer::new().await;
		let mut socket =
			Socket::connect(&server.url().to_string()).await.unwrap();

		let payload = "beet-ws-integration-test";
		socket.send(Message::text(payload)).await.unwrap();

		while let Some(item) = socket.next().await {
			match item {
				Ok(Message::Text(text)) if text == payload => {
					break;
				}
				Ok(_) => continue,
				Err(err) => {
					panic!("error from socket stream: {:?}", err);
				}
			}
		}

		socket.close(None).await.unwrap();
	}
}
