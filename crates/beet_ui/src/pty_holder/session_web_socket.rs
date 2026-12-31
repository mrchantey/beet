//! A [`PtySessionConnection`] over a websocket, its caller proved first, and
//! again for as long as it is open.
use super::session_connection::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::Message;
use beet_net::sockets::*;
use futures_lite::StreamExt;
use futures_lite::future::or;
use std::sync::Arc;

/// The first message of a websocket carrying a [`PtySessionConnection`], who
/// opens it, answered before anything of a session is said. It is no part of
/// the url, which is logged and kept.
///
/// A browser hides why an upgrade was refused, so one is told here instead.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct SocketProof {
	/// What proves an account, a token its PDS signed for this very method, or
	/// `None` for whoever the connection itself is known to be.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub token: Option<String>,
}

/// What whoever is dialed says of a [`SocketProof`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProofAnswer {
	/// The connection's lines follow.
	Admitted {
		/// How often this end says that it is here, in milliseconds.
		pulse: u64,
	},
	/// It may not, for this reason, and would be told so again.
	Refused(String),
	/// It cannot be told now, for this reason, ie the caller's PDS out of
	/// reach.
	Unavailable(String),
}

impl SocketProof {
	/// How long either end waits for the other's part of it.
	const WAIT: Duration = Duration::from_secs(15);
	/// The most bytes a message of a websocket carrying a session may be, on
	/// whoever's side takes it from a stranger: a [`WrittenBytes`](super::WrittenBytes)
	/// of [`MOST`](super::WrittenBytes::MOST) as JSON, and room to spare.
	pub const MAX_MESSAGE: usize = 64 * 1024;

	/// Takes the proof `socket` opens with, answering it with what `admit`
	/// says of it, `None` where it is not admitted or never comes, ie from a tab
	/// that closed or had nothing to prove itself by. One admitted
	/// is told every `pulse` that this end is here.
	///
	/// What `admit` errors with is a refusal where it
	/// [is one](HttpError::is_refusal), and else a failure to try again after.
	pub async fn accept<T>(
		mut socket: Socket,
		pulse: Duration,
		admit: impl AsyncFnOnce(Self) -> Result<T>,
	) -> Result<Option<(ProvedSocket, T)>> {
		let Some(proof) = Self::next::<Self>(&mut socket).await? else {
			return None.xok();
		};
		let (answer, admitted) = match admit(proof).await {
			Ok(admitted) => (
				ProofAnswer::Admitted {
					pulse: pulse.as_millis() as u64,
				},
				Some(admitted),
			),
			Err(err) if HttpError::is_refusal(&err) => {
				(ProofAnswer::Refused(err.to_string().trim().into()), None)
			}
			Err(err) => {
				warn!("who asks for a PTY session cannot be told: {err}");
				// a failure of this runtime's own is no stranger's to read
				let told = HttpError::from_opaque(err).to_string();
				(ProofAnswer::Unavailable(told.trim().into()), None)
			}
		};
		let answer = Message::Text(json_lines_ext::to_line(&answer)?);
		if let Err(err) = socket.send(answer).await {
			debug!(
				"whoever asks for a PTY session left before its answer: {err}"
			);
			return None.xok();
		}
		match admitted {
			Some(admitted) => {
				let end = SocketEnd::Accepted(None);
				Some((ProvedSocket { socket, pulse, end }, admitted)).xok()
			}
			None => {
				socket.close(None).await.ok();
				None.xok()
			}
		}
	}

	/// Opens with this, the answer `None` where the other end went without
	/// one.
	async fn offer(self, socket: &mut Socket) -> Result<Option<ProofAnswer>> {
		socket
			.send(Message::Text(json_lines_ext::to_line(&self)?))
			.await?;
		Self::next(socket).await
	}

	/// The next message as a `T`, `None` where none comes in time or the other
	/// end is gone, whether or not it said so.
	async fn next<T: serde::de::DeserializeOwned>(
		socket: &mut Socket,
	) -> Result<Option<T>> {
		let next = async {
			while let Some(message) = socket.next().await {
				let message = match message {
					Ok(message) => message,
					Err(err) => {
						debug!("a websocket ended before its proof: {err}");
						break;
					}
				};
				match message {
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

/// A websocket whose [`SocketProof`] was admitted, to carry a
/// [`PtySessionConnection`].
pub struct ProvedSocket {
	socket: Socket,
	/// How often the end that accepted it says that it is here.
	pulse: Duration,
	end: SocketEnd,
}

/// Which end of a websocket carries, the accepting one's clock being the one
/// kept: a browser slows a hidden tab's.
enum SocketEnd {
	/// The runtime dialed, asking for the proof again where who dialed was
	/// known by one.
	Accepted(Option<ProofRenewal>),
	/// Whoever dialed it, ie a browser's tab, which proves who it is again by
	/// what this answers.
	Dialed(Box<dyn Fn() -> LocalBoxedFuture<'static, Result<SocketProof>>>),
}

/// How a proof is asked for again.
struct ProofRenewal {
	/// The longest one holds.
	bound: Duration,
	check: Box<dyn Fn(SocketProof) -> LocalBoxedFuture<'static, Result>>,
}

impl ProvedSocket {
	/// Asks whoever dialed to prove who they are again, `check` erroring where
	/// they no longer do, and is cut `bound` after they last did.
	pub fn with_renewal<Fut>(
		mut self,
		bound: Duration,
		check: impl 'static + Fn(SocketProof) -> Fut,
	) -> Self
	where
		Fut: 'static + Future<Output = Result>,
	{
		self.end = SocketEnd::Accepted(Some(ProofRenewal {
			bound,
			check: Box::new(move |proof| Box::pin(check(proof))),
		}));
		self
	}
}

impl ProofRenewal {
	/// Resolves once whoever dialed is known to be who they were no longer:
	/// asked halfway to the bound, and once more where that failed.
	async fn run_out(
		&self,
		out: &Sender<Outgoing>,
		proofs: &Receiver<SocketProof>,
	) {
		'proved: loop {
			time_ext::sleep(self.bound / 2).await;
			for _ in 0..2 {
				// one sent before it was asked for says nothing of now
				while proofs.try_recv().is_ok() {}
				out.try_send(Outgoing::Word(SocketWord::Prove)).ok();
				let is_proved = async {
					let Ok(proof) = proofs.recv().await else {
						return false;
					};
					match (self.check)(proof).await {
						Ok(()) => true,
						Err(err) if HttpError::is_refusal(&err) => {
							debug!("a tab's proof holds no longer: {err}");
							false
						}
						Err(err) => {
							debug!("a tab's proof cannot be checked: {err}");
							core::future::pending().await
						}
					}
				};
				match async_ext::timeout(self.bound / 4, is_proved).await {
					Ok(true) => continue 'proved,
					Ok(false) => return,
					Err(_) => {}
				}
			}
			return;
		}
	}
}

/// The most lines sent and not said to be taken yet, so whoever reads slowly,
/// ie a hidden tab, is sent no more than it takes.
const WINDOW: usize = 8;

/// What the two ends say of the websocket itself, a [`Message::Binary`] of
/// JSON each, every [`Message::Text`] being a line of the connection.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SocketWord {
	/// This end is here, said by the accepting one and said back.
	Here,
	/// A line was taken, so one more may be sent.
	Taken,
	/// Prove who you are again.
	Prove,
	/// What that is answered with.
	Proof(SocketProof),
}

/// What is sent over the websocket.
enum Outgoing {
	/// A line of the connection.
	Line(String),
	Word(SocketWord),
	/// Everything before it is sent, and nothing follows.
	Close,
}

impl Outgoing {
	/// It as a message, `None` where nothing follows.
	fn into_message(self) -> Result<Option<Message>> {
		match self {
			Self::Line(line) => Some(Message::Text(line)),
			Self::Word(word) => {
				Some(Message::Binary(json_ext::to_vec(&word)?.into()))
			}
			Self::Close => None,
		}
		.xok()
	}
}

impl PtySessionConnection {
	/// How long the other end is given to be told that this one hangs up.
	const CLOSE: Duration = Duration::from_secs(5);

	/// Passes lines between this and `socket` until either end is gone, says
	/// nothing for three and a half pulses, a network often going without a
	/// word, or is no longer who it was admitted as.
	///
	/// Its future stays on the thread the socket was made on.
	pub async fn carry_socket(self, socket: ProvedSocket) {
		let Self { read, write } = self;
		let ProvedSocket { socket, pulse, end } = socket;
		let (mut sink, mut stream) = socket.split();
		let (out, outgoing) = async_channel::unbounded::<Outgoing>();
		let (credit, credits) = async_channel::bounded::<()>(WINDOW);
		for _ in 0..WINDOW {
			credit.try_send(()).ok();
		}
		// as many as the other end may have sent untaken
		let (incoming, arrived) = async_channel::bounded::<String>(WINDOW);
		// one each, what comes meanwhile being the same again
		let (prove, asked) = async_channel::bounded::<()>(1);
		let (proof, proofs) = async_channel::bounded::<SocketProof>(1);
		let heard = core::cell::Cell::new(Instant::now());

		let reading = async {
			while let Some(Ok(message)) = stream.next().await {
				heard.set(Instant::now());
				let word = match message {
					Message::Text(line) => {
						if incoming.try_send(line).is_err() {
							// more than it was let send
							break;
						}
						continue;
					}
					Message::Binary(word) => {
						json_ext::from_slice::<SocketWord>(&word).ok()
					}
					Message::Ping(_) | Message::Pong(_) => continue,
					Message::Close(_) => break,
				};
				match (word, &end) {
					(Some(SocketWord::Here), SocketEnd::Dialed(_)) => {
						out.try_send(Outgoing::Word(SocketWord::Here)).ok();
					}
					(Some(SocketWord::Here), _) => {}
					(Some(SocketWord::Taken), _) => {
						credit.try_send(()).ok();
					}
					(Some(SocketWord::Prove), _) => {
						prove.try_send(()).ok();
					}
					(Some(SocketWord::Proof(proved)), _) => {
						proof.try_send(proved).ok();
					}
					(None, _) => break,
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
				out.try_send(Outgoing::Word(SocketWord::Taken)).ok();
			}
		};
		let writing = Self::queue_lines(&read.0, &credits, &out);
		let sending = async {
			while let Ok(next) = outgoing.recv().await {
				match next.into_message() {
					Ok(Some(message)) => {
						if sink.send(message).await.is_err() {
							break;
						}
					}
					Ok(None) => return,
					Err(err) => {
						error!("a websocket's word was not written: {err}")
					}
				}
			}
			// the other end is gone, which is for what reads it to say
			core::future::pending::<()>().await
		};
		// the accepting end's part, and what the dialed one answers to it
		let standing = async {
			match &end {
				SocketEnd::Accepted(renewal) => {
					let pulsing = async {
						loop {
							time_ext::sleep(pulse).await;
							out.try_send(Outgoing::Word(SocketWord::Here)).ok();
						}
					};
					match renewal {
						Some(renewal) => {
							or(renewal.run_out(&out, &proofs), pulsing).await
						}
						None => pulsing.await,
					}
				}
				SocketEnd::Dialed(prove) => {
					while asked.recv().await.is_ok() {
						match prove().await {
							Ok(proof) => {
								let word = SocketWord::Proof(proof);
								out.try_send(Outgoing::Word(word)).ok();
							}
							// asked again, and cut off where it never can
							Err(err) => debug!("there is no proof now: {err}"),
						}
					}
				}
			}
		};
		let silence = async {
			while let Some(left) =
				(pulse * 7 / 2).checked_sub(heard.get().elapsed())
			{
				time_ext::sleep(left).await;
			}
		};
		AsyncSpawner::idle(or(
			or(reading, sending),
			or(or(taking, writing), or(standing, silence)),
		))
		.await;
		// whoever reads it here is told at once, the other end when it can be
		drop((read, write));
		async_ext::timeout(Self::CLOSE, sink.close(None)).await.ok();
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

/// How one attempt to reach the other end went.
enum Attempt {
	Admitted(ProvedSocket),
	/// It is the end of dialing.
	Refused(BevyError),
	/// Nobody was reached, or could say, for the reason told where there was
	/// one.
	Delayed(Option<String>),
}

impl PtySessionDial {
	/// Dials whatever answers at the websocket `url`, saying who it is by what
	/// `prove` answers once it is reached and whenever it is asked again,
	/// dialed again for as long as it is not: only a
	/// [refusal](HttpError::is_refusal) ends it, of either end's.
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
		let delay = DialDelay::default();
		Self::new({
			let delay = delay.clone();
			move |world| {
				let (url, prove) = (url.clone(), prove.clone());
				let delay = delay.clone();
				let (reached, reaching) = async_channel::bounded(1);
				async move {
					// a socket stays on the thread it was made on
					world
						.run_async_local(async move |world| {
							Self::redial(world, url, prove, delay, reached)
								.await
						})
						.await;
					match AsyncSpawner::idle(reaching.recv()).await {
						Ok(reached) => reached.map(Some),
						// the runtime is stopping
						Err(_) => None.xok(),
					}
				}
			}
		})
		.with_redials(delay)
	}

	/// Tries until one is reached, handing `reached` its connection and
	/// carrying it, or the refusal.
	async fn redial<Fut>(
		world: AsyncWorld,
		url: Url,
		prove: Arc<impl 'static + Fn(AsyncWorld) -> Fut>,
		delay: DialDelay,
		reached: Sender<Result<PtySessionConnection>>,
	) where
		Fut: 'static + Future<Output = Result<SocketProof>>,
	{
		let mut redials = PersistentSocket::default_backoff()
			.into_iter()
			.filter_map(|frame| frame.next_attempt);
		loop {
			match Self::reach(&world, &url, &prove).await {
				Attempt::Admitted(socket) => {
					delay.set(None);
					let (connection, carrier) = PtySessionConnection::pair();
					if reached.try_send(Ok(connection)).is_ok() {
						carrier.carry_socket(socket).await;
					}
					return;
				}
				Attempt::Refused(err) => {
					delay.set(None);
					reached.try_send(Err(err)).ok();
					return;
				}
				Attempt::Delayed(reason) => {
					debug!("no PTY session is reached: {reason:?}");
					delay.set(reason);
				}
			}
			let wait = redials.next().unwrap_or(Self::REDIAL);
			AsyncSpawner::idle(time_ext::sleep(wait)).await;
			if reached.is_closed() {
				// whoever dialed is gone
				return;
			}
		}
	}

	/// Tries once.
	async fn reach<Fut>(
		world: &AsyncWorld,
		url: &Url,
		prove: &Arc<impl 'static + Fn(AsyncWorld) -> Fut>,
	) -> Attempt
	where
		Fut: 'static + Future<Output = Result<SocketProof>>,
	{
		// a network gone without a word answers no handshake either
		let opened =
			async_ext::timeout(SocketProof::WAIT, Socket::connect(url.clone()));
		let mut socket = match opened.await {
			Ok(Ok(socket)) => socket,
			Ok(Err(err)) => return Attempt::Delayed(err.to_string().xsome()),
			Err(_) => return Attempt::Delayed(None),
		};
		// asked for only once the network is there to ask over
		let proof = match prove(world.clone()).await {
			Ok(proof) => proof,
			Err(err) if HttpError::is_refusal(&err) => {
				return Attempt::Refused(err);
			}
			Err(err) => return Attempt::Delayed(err.to_string().xsome()),
		};
		match proof.offer(&mut socket).await {
			Ok(Some(ProofAnswer::Admitted { pulse })) => {
				let (world, prove) = (world.clone(), prove.clone());
				Attempt::Admitted(ProvedSocket {
					socket,
					pulse: Duration::from_millis(pulse.max(1)),
					end: SocketEnd::Dialed(Box::new(move || {
						Box::pin(prove(world.clone()))
					})),
				})
			}
			Ok(Some(ProofAnswer::Refused(reason))) => {
				Attempt::Refused(bevyhow!("{reason}"))
			}
			Ok(Some(ProofAnswer::Unavailable(reason))) => {
				Attempt::Delayed(Some(reason))
			}
			// cut before it was answered
			Ok(None) | Err(_) => Attempt::Delayed(None),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use futures_lite::stream;

	/// The writing half of a websocket, whose other end is gone or not.
	struct TestWriter {
		is_gone: bool,
	}

	impl SocketWriter for TestWriter {
		fn send_boxed(&mut self, _: Message) -> SendBoxedFuture<Result<()>> {
			let is_gone = self.is_gone;
			Box::pin(async move {
				match is_gone {
					true => bevybail!("connection reset"),
					false => OK,
				}
			})
		}
		fn close_boxed(
			&mut self,
			_: Option<CloseFrame>,
		) -> SendBoxedFuture<Result<()>> {
			Box::pin(async { OK })
		}
	}

	/// Whether whoever sends `messages` is admitted.
	async fn is_admitted(
		messages: Vec<Result<Message>>,
		is_gone: bool,
	) -> bool {
		let socket =
			Socket::new(stream::iter(messages), TestWriter { is_gone });
		SocketProof::accept(socket, Duration::from_secs(1), async |_| OK)
			.await
			.unwrap()
			.is_some()
	}

	/// Whoever hangs up without a word, before its proof or its answer, is one
	/// not admitted and no fault of the runtime's.
	#[beet_core::test]
	async fn who_hangs_up_is_no_fault() {
		let proof = || Message::Text("{}".into()).xok();
		is_admitted(vec![proof()], false).await.xpect_true();
		is_admitted(vec![proof()], true).await.xpect_false();
		is_admitted(vec![bevyhow!("connection reset").xerr()], false)
			.await
			.xpect_false();
		is_admitted(vec![], false).await.xpect_false();
	}
}
