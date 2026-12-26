//! [`HolderConnection`], what carries a holder's messages both ways.
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use std::sync::Arc;

/// A connection between a holder and a runtime, or whoever shows a session
/// for one, a JSON value a line, bytes `{"$bytes": "<base64>"}` as every
/// [`AtprotoValue`]'s are.
///
/// It is two channels of lines, so whatever carries text both ways carries it:
/// a unix socket, a websocket's messages, or [a pair](Self::pair) in one
/// process. What carries it holds the other end, reads no line before the last
/// is taken, and hangs up once this end's writer is gone and all it sent is
/// written.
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
pub struct HolderReader(Receiver<String>);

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
		match self.next_line().await {
			Some(line) => AtprotoValue::parse_json(&line)?
				.into_serde::<T>()?
				.xsome()
				.xok(),
			None => None.xok(),
		}
	}
}

/// The half of a [`HolderConnection`] written, which hangs up as it drops.
pub struct HolderWriter(Sender<String>);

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
		self.send_line(AtprotoValue::from_serde(value)?.to_json_string())
			.await
	}
}

/// Opens a [`HolderConnection`] to one holder, as often as it is asked to: one
/// connection asks one thing.
#[derive(Clone)]
pub struct HolderDial(Arc<DialFn>);

/// Dials a holder for the world asking.
type DialFn = dyn 'static
	+ Send
	+ Sync
	+ Fn(AsyncWorld) -> SendBoxedFuture<Result<HolderConnection>>;

impl HolderDial {
	/// Opens each by `dial`, handed the world asking.
	pub fn new<Fut>(
		dial: impl 'static + Send + Sync + Fn(AsyncWorld) -> Fut,
	) -> Self
	where
		Fut: 'static + Send + Future<Output = Result<HolderConnection>>,
	{
		Self(Arc::new(move |world| Box::pin(dial(world))))
	}

	/// Opens one.
	///
	/// ## Errors
	/// Errors where no holder answers.
	pub async fn dial(&self, world: &AsyncWorld) -> Result<HolderConnection> {
		(self.0)(world.clone()).await
	}
}
