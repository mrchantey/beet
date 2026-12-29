//! [`PtySessionConnection`], what carries the messages about PTY sessions both
//! ways.
use super::session_messages::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// A connection between a runtime showing PTY sessions and what holds them for
/// it, a [`PtyHolder`] or the runtime that served a browser's tab, a JSON value
/// a line ([`json_lines_ext`]).
///
/// It is two channels of lines, so whatever carries text both ways carries it:
/// a unix socket, a [websocket](Self::carry_socket)'s messages, or [a pair](Self::pair) in one
/// process. What carries it holds the other end, reads no line before the last
/// is taken, and hangs up once this end's writer is gone and all it sent is
/// written.
///
/// It is no [`Socket`] itself, whose halves stay on one thread and whose writer
/// is not told that the other end hung up, which is how either end here learns
/// that the other is gone.
pub struct PtySessionConnection {
	/// What the other end says.
	pub read: PtySessionReader,
	/// What this one does.
	pub write: PtySessionWriter,
}

impl PtySessionConnection {
	/// The two ends of one connection, what either writes the other reads.
	pub fn pair() -> (Self, Self) {
		// one line waits at a time, so a reader's pace is its writer's
		let (left_write, right_read) = async_channel::bounded(1);
		let (right_write, left_read) = async_channel::bounded(1);
		(
			Self {
				read: PtySessionReader(left_read),
				write: PtySessionWriter(left_write),
			},
			Self {
				read: PtySessionReader(right_read),
				write: PtySessionWriter(right_write),
			},
		)
	}
}

/// The half of a [`PtySessionConnection`] read.
pub struct PtySessionReader(pub(super) Receiver<String>);

impl PtySessionReader {
	/// The next line, its newline included or not, `None` once the other end
	/// has hung up.
	pub async fn next_line(&mut self) -> Option<String> {
		self.0.recv().await.ok()
	}

	/// The next value, `None` once the other end has hung up.
	///
	/// ## Errors
	/// Errors where the line is no `T`.
	pub async fn next<T: serde::de::DeserializeOwned>(
		&mut self,
	) -> Result<Option<T>> {
		self.next_line()
			.await
			.map(|line| json_lines_ext::parse_line(&line))
			.transpose()
	}
}

/// The half of a [`PtySessionConnection`] written, which hangs up as it drops.
pub struct PtySessionWriter(pub(super) Sender<String>);

impl PtySessionWriter {
	/// Sends `line` as it is, waiting for the last to be taken.
	///
	/// ## Errors
	/// Errors where the other end has hung up.
	pub async fn send_line(&mut self, line: String) -> Result {
		self.0
			.send(line)
			.await
			.map_err(|_| bevyhow!("the other end hung up"))
	}

	/// Sends `value`, waiting for the last to be taken.
	///
	/// ## Errors
	/// Errors where the other end has hung up.
	pub async fn send<T: serde::Serialize>(&mut self, value: &T) -> Result {
		self.send_line(json_lines_ext::to_line(value)?).await
	}
}

/// Opens a [`PtySessionConnection`] to one place that holds PTY sessions, as
/// often as it is asked to: one connection asks one thing.
#[derive(Clone)]
pub struct PtySessionDial {
	open: Arc<DialFn>,
	/// Why nobody is reached yet, for one that dials for itself.
	redials: Option<DialDelay>,
}

/// Why a [`PtySessionDial`] dialing again has yet to reach anybody, where it
/// knows.
#[derive(Default, Clone)]
pub(super) struct DialDelay(Arc<Mutex<Option<String>>>);

impl DialDelay {
	pub(super) fn set(&self, reason: Option<String>) {
		*self.0.lock().unwrap_or_else(|err| err.into_inner()) = reason;
	}

	fn get(&self) -> Option<String> {
		self.0.lock().unwrap_or_else(|err| err.into_inner()).clone()
	}
}

/// Dials for the world asking.
type DialFn = dyn 'static
	+ Send
	+ Sync
	+ Fn(AsyncWorld) -> SendBoxedFuture<Result<Option<PtySessionConnection>>>;

impl PtySessionDial {
	/// How long whoever is reached is given to say what they are.
	pub const ANSWER: Duration = Duration::from_secs(5);
	/// How long after a connection that told nothing the next is opened.
	pub(super) const REDIAL: Duration = Duration::from_millis(250);

	/// Opens each by `dial`, handed the world asking, `None` where nothing
	/// holds any.
	///
	/// A replica says its session is lost where what held it is not there, or
	/// cannot be reached, so a way that may be out for a while is waited for by
	/// `dial`.
	pub fn new<Fut>(
		dial: impl 'static + Send + Sync + Fn(AsyncWorld) -> Fut,
	) -> Self
	where
		Fut: 'static
			+ Send
			+ Future<Output = Result<Option<PtySessionConnection>>>,
	{
		Self {
			open: Arc::new(move |world| Box::pin(dial(world))),
			redials: None,
		}
	}

	/// Whatever hangs up without a word is dialed again, and only what `dial`
	/// errors with is the end of a replica: over a network, which goes without
	/// anything having ended. `delay` is why `dial` waits.
	pub(super) fn with_redials(mut self, delay: DialDelay) -> Self {
		self.redials = Some(delay);
		self
	}

	/// Why nobody is reached yet, where that is known.
	pub(super) fn delay(&self) -> Option<String> {
		self.redials.as_ref().and_then(DialDelay::get)
	}

	/// Whether a connection cut is a network's doing, see
	/// [`with_redials`](Self::with_redials).
	pub(super) fn redials(&self) -> bool { self.redials.is_some() }

	/// Opens one, `None` where nothing holds any.
	///
	/// ## Errors
	/// Errors where there may be one and it cannot be reached.
	pub async fn dial(
		&self,
		world: &AsyncWorld,
	) -> Result<Option<PtySessionConnection>> {
		(self.open)(world.clone()).await
	}

	/// Opens one whose other end has said what it is, whatever its version.
	///
	/// ## Errors
	/// Errors as [`dial`](Self::dial) does, and where it says nothing.
	pub async fn greet(
		&self,
		world: &AsyncWorld,
	) -> Result<Option<(PtySessionGreeting, PtySessionConnection)>> {
		let Some(mut lines) = self.dial(world).await? else {
			return None.xok();
		};
		let Ok(greeting) = async_ext::timeout(
			Self::ANSWER,
			lines.read.next::<PtySessionGreeting>(),
		)
		.await
		else {
			if self.redials() {
				return None.xok();
			}
			bevybail!("what holds the PTY sessions does not answer");
		};
		// one hanging up without a word is stopping
		greeting?.map(|greeting| (greeting, lines)).xok()
	}

	/// Opens one and asks `ask` over it, `None` where nothing holds any or
	/// what does is stopping.
	///
	/// ## Errors
	/// Errors as [`greet`](Self::greet) does, and where the other end is of
	/// another version, naming its sessions.
	pub async fn ask(
		&self,
		world: &AsyncWorld,
		ask: &PtySessionAsk,
	) -> Result<Option<PtySessionConnection>> {
		let Some((greeting, mut lines)) = self.greet(world).await? else {
			return None.xok();
		};
		greeting.check(ask.caller())?;
		match lines.write.send(ask).await {
			Ok(()) => Some(lines),
			Err(_) => None,
		}
		.xok()
	}
}
