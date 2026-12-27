use super::PtyAnswer;
use super::PtyControl;
use super::PtyProcess;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use bytes::Bytes;
use futures_lite::AsyncRead;
use futures_lite::AsyncWrite;
use futures_lite::Stream;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Context;
use std::task::Poll;

/// The far side of a [`PtyProcess`] with no program in it: whoever holds
/// this prints what a program would, and reads what one would be typed and
/// told. How a [`PtySession`](super::PtySession) is proved, and driven, on a
/// target that runs no program.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let (process, script) = ScriptedPty::new();
/// script.print("$ ");
/// script.exit(0);
/// # let _ = process;
/// ```
pub struct ScriptedPty {
	printed: Sender<Bytes>,
	typed: Receiver<Bytes>,
	sizes: Receiver<PtySize>,
	exit: Sender<i32>,
}

impl ScriptedPty {
	/// The code a script told to end exits with, a hangup's.
	const HUNG_UP: i32 = 128 + 1;

	/// A process and the script it follows, exiting once the script says so,
	/// is told to end, or is dropped.
	pub fn new() -> (PtyProcess, Self) {
		let (printed, output) = async_channel::unbounded();
		let (input, typed) = async_channel::unbounded();
		let (resized, sizes) = async_channel::unbounded();
		let (exit, exited) = async_channel::unbounded();
		let process = PtyProcess {
			pid: None,
			output: Box::new(ScriptOutput {
				printed: Box::pin(output),
				left: default(),
			}),
			input: Box::new(ScriptInput(input)),
			control: Arc::new(ScriptControl {
				resized,
				exit: exit.clone(),
				printed: printed.clone(),
			}),
			exit: Box::pin(async move {
				exited.recv().await.unwrap_or(Self::HUNG_UP).xok()
			}),
		};
		(process, Self {
			printed,
			typed,
			sizes,
			exit,
		})
	}

	/// Prints `bytes`.
	pub fn print(&self, bytes: impl Into<Bytes>) {
		self.printed.try_send(bytes.into()).ok();
	}

	/// The next bytes typed, as they were written, `None` once the session
	/// has let go.
	pub async fn typed(&self) -> Option<Bytes> { self.typed.recv().await.ok() }

	/// The next size the terminal is given after its first, `None` once the
	/// session has let go.
	pub async fn resized(&self) -> Option<PtySize> {
		self.sizes.recv().await.ok()
	}

	/// Whether the session ended it, or it exited.
	pub fn is_ended(&self) -> bool { self.printed.is_closed() }

	/// Exits with `code`, having printed all it will.
	pub fn exit(&self, code: i32) {
		self.printed.close();
		self.exit.try_send(code).ok();
	}
}

struct ScriptControl {
	resized: Sender<PtySize>,
	exit: Sender<i32>,
	printed: Sender<Bytes>,
}

impl PtyControl for ScriptControl {
	fn resize(&self, size: PtySize, answer: PtyAnswer) -> Result {
		self.resized.try_send(size).ok();
		answer.tell(Ok(()));
		OK
	}

	fn end(&self) -> SendBoxedFuture<Result> {
		self.printed.close();
		self.exit.try_send(ScriptedPty::HUNG_UP).ok();
		Box::pin(async { OK })
	}
}

/// Reads what a script prints.
struct ScriptOutput {
	printed: Pin<Box<Receiver<Bytes>>>,
	/// What was printed at once and not all read.
	left: Bytes,
}

impl AsyncRead for ScriptOutput {
	fn poll_read(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		buffer: &mut [u8],
	) -> Poll<io::Result<usize>> {
		while self.left.is_empty() {
			match self.printed.as_mut().poll_next(cx) {
				Poll::Ready(Some(bytes)) => self.left = bytes,
				Poll::Ready(None) => return Poll::Ready(Ok(0)),
				Poll::Pending => return Poll::Pending,
			}
		}
		let read = self.left.len().min(buffer.len());
		buffer[..read].copy_from_slice(&self.left.split_to(read));
		Poll::Ready(Ok(read))
	}
}

/// Hands a script what is typed.
struct ScriptInput(Sender<Bytes>);

impl AsyncWrite for ScriptInput {
	fn poll_write(
		self: Pin<&mut Self>,
		_: &mut Context<'_>,
		buffer: &[u8],
	) -> Poll<io::Result<usize>> {
		match self.0.try_send(Bytes::copy_from_slice(buffer)) {
			Ok(()) => Poll::Ready(Ok(buffer.len())),
			Err(_) => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
		}
	}

	fn poll_flush(
		self: Pin<&mut Self>,
		_: &mut Context<'_>,
	) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}

	fn poll_close(
		self: Pin<&mut Self>,
		_: &mut Context<'_>,
	) -> Poll<io::Result<()>> {
		Poll::Ready(Ok(()))
	}
}
