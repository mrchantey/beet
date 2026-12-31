//! A request's body as the mini server reads it off a connection.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use futures_lite::AsyncRead;
use futures_lite::AsyncReadExt;
use futures_lite::AsyncWrite;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::task::Context;
use std::task::Poll;

/// Why the rest of a request's body never arrived.
#[derive(Debug, thiserror::Error)]
pub(crate) enum IncomingBodyError {
	/// The client closed the connection inside it.
	#[error("the client hung up inside its request's body")]
	HungUp,
	/// Its framing is not http.
	#[error("{0}")]
	Malformed(String),
	/// The connection failed.
	#[error(transparent)]
	Io(#[from] std::io::Error),
}

impl IncomingBodyError {
	fn malformed(err: BevyError) -> Self { Self::Malformed(err.to_string()) }
}

/// A request's body still arriving on its connection, read a chunk at a time
/// so memory follows the bytes that arrive, never the length declared.
pub(crate) struct IncomingBody {
	/// What arrived with the request's head.
	arrived: Vec<u8>,
	framing: BodyFraming,
}

impl IncomingBody {
	/// How much is read from the connection at once.
	pub const READ_CHUNK: usize = 64 * 1024;

	/// The body `head`, a request's raw head, declares, of which `arrived`
	/// came with it.
	pub fn new(
		head: &[u8],
		arrived: Vec<u8>,
	) -> Result<Self, IncomingBodyError> {
		Ok(Self {
			framing: BodyFraming::parse(head)
				.map_err(IncomingBodyError::malformed)?,
			arrived,
		})
	}

	/// How many bytes are still to come, `None` for a chunked body, which
	/// never says.
	pub fn remaining(&self) -> Option<u64> { self.framing.remaining() }

	/// The next bytes of it from `stream`, `None` past the last.
	pub async fn next(
		&mut self,
		stream: &mut (impl AsyncRead + Unpin),
	) -> Result<Option<Bytes>, IncomingBodyError> {
		while !self.framing.is_done() {
			let mut chunk = core::mem::take(&mut self.arrived);
			if chunk.is_empty() {
				// never past a declared end
				let want = self
					.remaining()
					.unwrap_or(u64::MAX)
					.min(Self::READ_CHUNK as u64) as usize;
				chunk.resize(want, 0);
				let len = stream.read(&mut chunk).await?;
				if len == 0 {
					return Err(IncomingBodyError::HungUp);
				}
				chunk.truncate(len);
			}
			let body = self
				.framing
				.decode(chunk)
				.map_err(IncomingBodyError::malformed)?;
			// a chunk's framing alone is no bytes of the body
			if !body.is_empty() {
				return Ok(Some(body.into()));
			}
		}
		Ok(None)
	}

	/// Everything read from `reader` as a streamed [`Body`], what already
	/// arrived `first`, and whether its end was reached.
	///
	/// A client that hangs up or sends no http inside it ends it with a `400`
	/// [`HttpError`], so a route never takes a part for the whole.
	pub fn into_body(
		self,
		first: Bytes,
		reader: impl 'static + Send + Unpin + AsyncRead,
	) -> (Body, BodyEnd) {
		let end = BodyEnd::default();
		let ended = end.clone();
		let first = beet_core::exports::futures_lite::stream::iter(
			(!first.is_empty()).then_some(Ok(first)),
		);
		let rest = beet_core::exports::futures_lite::stream::unfold(
			Some((self, reader)),
			move |state| {
				let ended = ended.clone();
				async move {
					let (mut body, mut reader) = state?;
					match body.next(&mut reader).await {
						Ok(Some(chunk)) => {
							Some((Ok(chunk), Some((body, reader))))
						}
						Ok(None) => {
							ended.0.store(true, Ordering::Release);
							None
						}
						// nothing follows an error
						Err(err) => Some((
							Err(HttpError::new(
								StatusCode::BAD_REQUEST,
								err.to_string(),
							)
							.into()),
							None,
						)),
					}
				}
			},
		);
		(
			Body::stream(futures_lite::StreamExt::chain(first, rest)),
			end,
		)
	}
}

/// Whether a streamed request body was read to its end, shared with the
/// stream a route was given.
#[derive(Debug, Default, Clone)]
pub(crate) struct BodyEnd(Arc<AtomicBool>);

impl BodyEnd {
	/// Whether the end was reached.
	pub fn is_reached(&self) -> bool { self.0.load(Ordering::Acquire) }
}

/// One connection held by both the route reading its request's body and the
/// server writing the answer, each polling it in turn.
pub(crate) struct SharedStream<S>(Arc<Mutex<S>>);

impl<S> SharedStream<S> {
	/// Share `stream`.
	pub fn new(stream: S) -> Self { Self(Arc::new(Mutex::new(stream))) }

	/// The connection, for the length of one poll.
	fn lock(&self) -> MutexGuard<'_, S> {
		self.0
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
	}
}

impl<S> Clone for SharedStream<S> {
	fn clone(&self) -> Self { Self(self.0.clone()) }
}

impl<S: AsyncRead + Unpin> AsyncRead for SharedStream<S> {
	fn poll_read(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		buf: &mut [u8],
	) -> Poll<std::io::Result<usize>> {
		Pin::new(&mut *self.lock()).poll_read(cx, buf)
	}
}

impl<S: AsyncWrite + Unpin> AsyncWrite for SharedStream<S> {
	fn poll_write(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<std::io::Result<usize>> {
		Pin::new(&mut *self.lock()).poll_write(cx, buf)
	}

	fn poll_flush(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<std::io::Result<()>> {
		Pin::new(&mut *self.lock()).poll_flush(cx)
	}

	fn poll_close(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<std::io::Result<()>> {
		Pin::new(&mut *self.lock()).poll_close(cx)
	}
}
