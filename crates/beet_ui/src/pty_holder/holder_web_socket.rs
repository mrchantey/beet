//! A [`HolderConnection`] over a websocket, its caller proved first.
use super::holder_connection::*;
use super::holder_messages::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::Message;
use beet_net::sockets::*;
use bytes::Bytes;
use futures_lite::StreamExt;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

/// The first message of a websocket carrying a [`HolderConnection`], who opens
/// it, answered by a [`HolderAnswer`] before anything of a session is said. It
/// is no part of the url, which is logged and kept.
///
/// A browser hides why an upgrade was refused, so one is told here instead.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct SocketProof {
	/// What proves an account, a token its PDS signed for this very method, or
	/// `None` for whoever the connection itself is known to be.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
}

impl SocketProof {
	/// How long either end waits for the other's part of it.
	const WAIT: Duration = Duration::from_secs(15);
	/// The most bytes a message of a websocket carrying a session may be, on
	/// whoever's side takes it from a stranger: a [`WrittenBytes`] of
	/// [`MOST`](WrittenBytes::MOST) as JSON, and room to spare.
	pub const MAX_MESSAGE: usize = 64 * 1024;

	/// Takes the proof `socket` opens with, answering it with what `admit`
	/// says of it, `None` where it is refused or never comes.
	pub async fn accept<T>(
		socket: &mut Socket,
		admit: impl AsyncFnOnce(Self) -> Result<T>,
	) -> Result<Option<T>> {
		let Some(proof) = Self::next::<Self>(socket).await? else {
			return None.xok();
		};
		let (answer, admitted): (HolderAnswer<()>, _) = match admit(proof).await
		{
			Ok(admitted) => (Ok(()), Some(admitted)),
			Err(err) => (Err(err.to_string().trim().to_string()), None),
		};
		socket
			.send(Message::Text(json_lines_ext::to_line(&answer)?))
			.await?;
		if admitted.is_none() {
			socket.close(None).await.ok();
		}
		admitted.xok()
	}

	/// Opens with this, answering whether it was admitted, or `None` where the
	/// other end went without saying.
	async fn offer(
		self,
		socket: &mut Socket,
	) -> Result<Option<HolderAnswer<()>>> {
		socket
			.send(Message::Text(json_lines_ext::to_line(&self)?))
			.await?;
		Self::next(socket).await
	}

	/// The next message as a `T`, `None` where none comes in time.
	async fn next<T: serde::de::DeserializeOwned>(
		socket: &mut Socket,
	) -> Result<Option<T>> {
		let next = async {
			while let Some(message) = socket.next().await {
				match message? {
					Message::Text(line) => {
						return json_lines_ext::parse_line(&line).map(Some);
					}
					Message::Ping(_) | Message::Pong(_) => {}
					Message::Binary(_) | Message::Close(_) => break,
				}
			}
			None.xok()
		};
		match async_ext::timeout(Self::WAIT, next).await {
			Ok(next) => next,
			Err(_) => None.xok(),
		}
	}
}

/// Which end of a websocket carries, the accepting one's clock being the one
/// kept: a browser slows a hidden tab's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketEnd {
	/// The runtime dialed.
	Accepted,
	/// Whoever dialed it, ie a browser's tab.
	Dialed,
}

/// The most lines sent and not said to be taken yet, so whoever reads slowly,
/// ie a hidden tab, is sent no more than it takes.
const WINDOW: usize = 8;

/// What is sent over the websocket.
enum Outgoing {
	/// A [`Message::Text`], a line of the connection.
	Line(String),
	/// A [`Message::Binary`] of one byte: how many lines were taken, or `0` to
	/// say no more than that this end is here.
	Taken(u8),
	/// Everything before it is sent, and nothing follows.
	Close,
}

impl HolderConnection {
	/// How often a connection saying nothing is asked whether it is there.
	const PULSE: Duration = Duration::from_secs(10);
	/// How long one that says nothing at all is taken for gone, a network
	/// often going without a word.
	const SILENCE: Duration = Duration::from_secs(35);

	/// Passes lines between this and `socket`, admitted by its
	/// [`SocketProof`], until either end is gone or silent.
	///
	/// Its future stays on the thread `socket` was made on.
	pub async fn carry_socket(self, socket: Socket, end: SocketEnd) {
		let Self { read, write } = self;
		let (mut sink, mut stream) = socket.split();
		let (out, outgoing) = async_channel::unbounded::<Outgoing>();
		let (credit, credits) = async_channel::bounded::<()>(WINDOW);
		for _ in 0..WINDOW {
			credit.try_send(()).ok();
		}
		// as many as the other end may have sent untaken
		let (incoming, arrived) = async_channel::bounded::<String>(WINDOW);
		let heard = Arc::new(AtomicUsize::new(0));

		let reading = async {
			while let Some(Ok(message)) = stream.next().await {
				heard.fetch_add(1, Ordering::Relaxed);
				match message {
					Message::Text(line) => {
						if incoming.try_send(line).is_err() {
							// more than it was let send
							break;
						}
					}
					Message::Binary(taken) => match taken.first() {
						Some(0) if end == SocketEnd::Dialed => {
							out.try_send(Outgoing::Taken(0)).ok();
						}
						Some(taken) => {
							for _ in 0..*taken {
								credit.try_send(()).ok();
							}
						}
						None => {}
					},
					Message::Ping(_) | Message::Pong(_) => {}
					Message::Close(_) => break,
				}
			}
			// what arrived before the end is read all the same
			incoming.close();
			core::future::pending::<()>().await
		};
		let taking = async {
			while let Ok(line) = arrived.recv().await {
				if write.0.send(line).await.is_err() {
					// nothing here reads any more, and may yet write
					core::future::pending::<()>().await;
				}
				out.try_send(Outgoing::Taken(1)).ok();
			}
		};
		let writing = Self::queue_lines(&read.0, &credits, &out);
		let sending = async {
			while let Ok(next) = outgoing.recv().await {
				let sent = match next {
					Outgoing::Line(line) => {
						sink.send(Message::Text(line)).await
					}
					Outgoing::Taken(taken) => {
						sink.send(Message::Binary(Bytes::copy_from_slice(&[
							taken,
						])))
						.await
					}
					Outgoing::Close => return,
				};
				if sent.is_err() {
					break;
				}
			}
			// the other end is gone, which is for what reads it to say
			core::future::pending::<()>().await
		};
		let pulsing = async {
			loop {
				time_ext::sleep(Self::PULSE).await;
				if end == SocketEnd::Accepted {
					out.try_send(Outgoing::Taken(0)).ok();
				}
			}
		};
		let silence = async {
			loop {
				let before = heard.load(Ordering::Relaxed);
				time_ext::sleep(Self::SILENCE).await;
				if heard.load(Ordering::Relaxed) == before {
					return;
				}
			}
		};
		AsyncSpawner::idle(futures_lite::future::or(
			futures_lite::future::or(reading, sending),
			futures_lite::future::or(
				futures_lite::future::or(taking, writing),
				futures_lite::future::or(pulsing, silence),
			),
		))
		.await;
		sink.close(None).await.ok();
	}

	/// Queues each line said here to be sent, once the other end has taken
	/// enough of those before it, and the end of them.
	async fn queue_lines(
		lines: &Receiver<String>,
		credits: &Receiver<()>,
		out: &Sender<Outgoing>,
	) {
		while let Ok(line) = lines.recv().await {
			if credits.recv().await.is_err() {
				break;
			}
			out.try_send(Outgoing::Line(line)).ok();
		}
		out.try_send(Outgoing::Close).ok();
		core::future::pending::<()>().await
	}
}

impl HolderDial {
	/// Dials whatever answers at the websocket `url`, saying who it is by what
	/// `prove` answers once it is reached, dialed again for as long as it is
	/// not: only a refusal ends it.
	///
	/// A token is asked for each time, since one is good for minutes.
	pub fn web_socket<Fut>(
		url: Url,
		prove: impl 'static + Send + Sync + Fn(AsyncWorld) -> Fut,
	) -> Self
	where
		Fut: 'static + MaybeSend + Future<Output = Result<SocketProof>>,
	{
		let prove = Arc::new(prove);
		Self::new(move |world| {
			let (url, prove) = (url.clone(), prove.clone());
			let (reached, reaching) = async_channel::bounded(1);
			async move {
				// a socket stays on the thread it was made on
				world
					.run_async_local(async move |world| {
						let mut redials = PersistentSocket::default_backoff()
							.into_iter()
							.filter_map(|frame| frame.next_attempt);
						loop {
							let attempt = Self::reach(&world, &url, &*prove);
							match attempt.await {
								Ok(Some(socket)) => {
									let (connection, carrier) =
										HolderConnection::pair();
									if reached.try_send(Ok(connection)).is_ok()
									{
										carrier
											.carry_socket(
												socket,
												SocketEnd::Dialed,
											)
											.await;
									}
									return;
								}
								Ok(None) => {}
								Err(err) => {
									reached.try_send(Err(err)).ok();
									return;
								}
							}
							let wait = redials.next().unwrap_or(Self::REDIAL);
							AsyncSpawner::idle(time_ext::sleep(wait)).await;
							if reached.is_closed() {
								// whoever dialed is gone
								return;
							}
						}
					})
					.await;
				match AsyncSpawner::idle(reaching.recv()).await {
					Ok(reached) => reached.map(Some),
					// the runtime is stopping
					Err(_) => None.xok(),
				}
			}
		})
		.with_redials()
	}

	/// One connection to `url` that admitted this end, `None` where there was
	/// none to be had now.
	///
	/// ## Errors
	/// Errors where it was refused, or there is no proof to give.
	async fn reach<Fut>(
		world: &AsyncWorld,
		url: &Url,
		prove: &impl Fn(AsyncWorld) -> Fut,
	) -> Result<Option<Socket>>
	where
		Fut: Future<Output = Result<SocketProof>>,
	{
		let mut socket = match Socket::connect(url.clone()).await {
			Ok(socket) => socket,
			Err(err) => {
				debug!("no PTY session is reached: {err}");
				return None.xok();
			}
		};
		// asked for only once the network is there to ask over
		let proof = prove(world.clone()).await?;
		match proof.offer(&mut socket).await {
			Ok(Some(Ok(()))) => Some(socket).xok(),
			Ok(Some(Err(reason))) => bevybail!("{reason}"),
			// cut before it was answered
			Ok(None) | Err(_) => None.xok(),
		}
	}
}
