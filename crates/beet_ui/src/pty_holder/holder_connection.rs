//! [`HolderConnection`], what carries a holder's messages both ways.
use super::holder_messages::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;

/// A connection between a holder and a runtime, or whoever shows a session
/// for one, a JSON value a line ([`json_lines_ext`]).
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
pub struct HolderConnection {
	/// What the other end says.
	pub read: HolderReader,
	/// What this one does.
	pub write: HolderWriter,
}

impl HolderConnection {
	/// The two ends of one connection, what either writes the other reads.
	pub fn pair() -> (Self, Self) {
		// one line waits at a time, so a reader's pace is its writer's
		let (left_write, right_read) = async_channel::bounded(1);
		let (right_write, left_read) = async_channel::bounded(1);
		(
			Self {
				read: HolderReader(left_read),
				write: HolderWriter(left_write),
			},
			Self {
				read: HolderReader(right_read),
				write: HolderWriter(right_write),
			},
		)
	}
}

/// The half of a [`HolderConnection`] read.
pub struct HolderReader(pub(super) Receiver<String>);

impl HolderReader {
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

/// The half of a [`HolderConnection`] written, which hangs up as it drops.
pub struct HolderWriter(pub(super) Sender<String>);

impl HolderWriter {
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

/// Opens a [`HolderConnection`] to one holder, as often as it is asked to: one
/// connection asks one thing.
#[derive(Clone)]
pub struct HolderDial {
	open: Arc<DialFn>,
	redials: bool,
}

/// Dials a holder for the world asking.
type DialFn = dyn 'static
	+ Send
	+ Sync
	+ Fn(AsyncWorld) -> SendBoxedFuture<Result<Option<HolderConnection>>>;

impl HolderDial {
	/// How long a holder reached is given to say what it is.
	pub const ANSWER: Duration = Duration::from_secs(5);
	/// How long after a connection that told nothing the next is opened.
	pub(super) const REDIAL: Duration = Duration::from_millis(250);

	/// Opens each by `dial`, handed the world asking, `None` where there is no
	/// holder.
	///
	/// A replica whose holder is not there, or cannot be reached, says its
	/// session is lost, so a way that may be out for a while is waited for by
	/// `dial`.
	pub fn new<Fut>(
		dial: impl 'static + Send + Sync + Fn(AsyncWorld) -> Fut,
	) -> Self
	where
		Fut: 'static + Send + Future<Output = Result<Option<HolderConnection>>>,
	{
		Self {
			open: Arc::new(move |world| Box::pin(dial(world))),
			redials: false,
		}
	}

	/// Whatever hangs up without a word is dialed again, and only what `dial`
	/// errors with is the end of a replica: over a network, which goes without
	/// anything having ended.
	pub fn with_redials(mut self) -> Self {
		self.redials = true;
		self
	}

	/// Whether a connection cut is a network's doing, see
	/// [`with_redials`](Self::with_redials).
	pub(super) fn redials(&self) -> bool { self.redials }

	/// Opens one, `None` where there is no holder.
	///
	/// ## Errors
	/// Errors where there may be one and it cannot be reached.
	pub async fn dial(
		&self,
		world: &AsyncWorld,
	) -> Result<Option<HolderConnection>> {
		(self.open)(world.clone()).await
	}

	/// Opens one whose holder has said what it is, whatever its version.
	///
	/// ## Errors
	/// Errors as [`dial`](Self::dial) does, and where it says nothing.
	pub async fn greet(
		&self,
		world: &AsyncWorld,
	) -> Result<Option<(HolderGreeting, HolderConnection)>> {
		let Some(mut lines) = self.dial(world).await? else {
			return None.xok();
		};
		let Ok(greeting) = async_ext::timeout(
			Self::ANSWER,
			lines.read.next::<HolderGreeting>(),
		)
		.await
		else {
			if self.redials {
				return None.xok();
			}
			bevybail!("the PTY sessions' holder does not answer");
		};
		// one hanging up without a word is stopping
		greeting?.map(|greeting| (greeting, lines)).xok()
	}

	/// Opens one and asks `ask` of its holder, `None` where there is none or
	/// it is stopping.
	///
	/// ## Errors
	/// Errors as [`greet`](Self::greet) does, and where the holder is of
	/// another version, naming its sessions.
	pub async fn ask(
		&self,
		world: &AsyncWorld,
		ask: &HolderAsk,
	) -> Result<Option<HolderConnection>> {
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
