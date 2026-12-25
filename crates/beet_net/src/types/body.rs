//! HTTP body types for request and response handling.
//!
//! This module provides the [`Body`] type, which represents the body of an
//! HTTP request or response. It supports both in-memory bytes and streaming
//! content.
//!
//! # Example
//!
//! ```
//! # use beet_net::prelude::*;
//! // Create from bytes
//! let body: Body = "Hello, world!".into();
//!
//! // Create from a stream
//! let stream = beet_core::exports::futures_lite::stream::once(Ok(bytes::Bytes::from("data")));
//! let body = Body::stream(stream);
//! ```

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::tasks::futures_lite::StreamExt;
use bytes::Bytes;
use core::ops::Range;
use core::pin::Pin;
use futures_core::Stream;
#[cfg(target_arch = "wasm32")]
use send_wrapper::SendWrapper;

cfg_if! {
	if #[cfg(target_arch = "wasm32")] {
		/// A stream of body chunks, `Send` on non-wasm platforms.
		pub trait MaybeSendStream: Stream<Item = Result<Bytes>> + 'static {}
		impl<T> MaybeSendStream for T where T: Stream<Item = Result<Bytes>> + 'static {}
	} else {
		/// A stream of body chunks, `Send` on non-wasm platforms.
		pub trait MaybeSendStream:
			Stream<Item = Result<Bytes>> + Send + 'static
		{
		}
		impl<T> MaybeSendStream for T where
			T: Stream<Item = Result<Bytes>> + Send + 'static
		{
		}
	}
}

/// The chunks of a streamed [`Body`].
///
/// `Send` and `Sync` whatever the stream is, so a [`Body`] rides a component:
/// natively a stream is only ever polled through `&mut`, and on wasm it never
/// leaves its one thread.
pub struct BodyStream {
	#[cfg(target_arch = "wasm32")]
	chunks: SendWrapper<Pin<Box<dyn MaybeSendStream>>>,
	#[cfg(not(target_arch = "wasm32"))]
	chunks: bevy::platform::cell::SyncCell<Pin<Box<dyn MaybeSendStream>>>,
	/// What [`Body::into_bytes`] may hold of it, `None` for any length.
	limit: Option<BufferLimit>,
}

/// How much of a streamed [`Body`] may be held in memory at once, see
/// [`Body::with_buffer_limit`].
#[derive(Debug, Clone, Copy)]
struct BufferLimit {
	/// The most bytes buffered.
	max: usize,
	/// The length the sender declared, so a body over the limit is refused
	/// before any of it is read.
	declared: Option<u64>,
}

impl BodyStream {
	fn new(stream: impl MaybeSendStream) -> Self {
		Self {
			#[cfg(target_arch = "wasm32")]
			chunks: SendWrapper::new(Box::pin(stream)),
			#[cfg(not(target_arch = "wasm32"))]
			chunks: bevy::platform::cell::SyncCell::new(Box::pin(stream)),
			limit: None,
		}
	}
}

impl Stream for BodyStream {
	type Item = Result<Bytes>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut core::task::Context<'_>,
	) -> core::task::Poll<Option<Self::Item>> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				self.chunks.as_mut().poll_next(cx)
			} else {
				self.chunks.get().as_mut().poll_next(cx)
			}
		}
	}
}

/// The body of an HTTP request or response.
///
/// Bodies can be either in-memory [`Bytes`] or a streaming source.
/// The type implements [`Stream`] for async iteration.
pub enum Body {
	/// In-memory bytes content.
	Bytes(Bytes),
	/// A streaming body source.
	Stream(BodyStream),
}

impl Body {
	/// Clone an in-memory body, or `None` for a stream, which cannot be replayed.
	///
	/// A caller that has to hand a request on while holding a borrow of it (a
	/// server facet receives `&Request`) needs the body too, and an argv-derived
	/// or buffered body is always the in-memory arm. `Bytes` is reference
	/// counted, so the copy is cheap.
	pub fn try_clone(&self) -> Option<Self> {
		match self {
			Body::Bytes(bytes) => Some(Body::Bytes(bytes.clone())),
			Body::Stream(_) => None,
		}
	}

	/// Creates a streaming body from the given stream.
	pub fn stream(stream: impl 'static + MaybeSendStream) -> Self {
		Body::Stream(BodyStream::new(stream))
	}

	/// Refuse to buffer more than `max` bytes of this body where it is
	/// streamed: [`into_bytes`](Self::into_bytes), and all that reads
	/// through it, answers a `413` past them, and at once where the
	/// `declared` length already is. Reading it a chunk at a time
	/// ([`next`](Self::next)) is not limited, so a route taking a large file
	/// passes it on as it arrives. What a server hands its routes
	/// ([`ServerLimits::max_body_bytes`]).
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let chunks = ["hello", " world"].map(|chunk| Ok(chunk.into()));
	/// Body::stream(beet_core::exports::futures_lite::stream::iter(chunks))
	///     .with_buffer_limit(8, None)
	///     .into_bytes()
	///     .await
	///     .unwrap_err()
	///     .downcast_ref::<HttpError>()
	///     .unwrap()
	///     .status_code
	///     .xpect_eq(StatusCode::CONTENT_TOO_LARGE);
	/// # });
	/// ```
	pub fn with_buffer_limit(
		mut self,
		max: usize,
		declared: Option<u64>,
	) -> Self {
		if let Body::Stream(stream) = &mut self {
			stream.limit = Some(BufferLimit { max, declared });
		}
		self
	}

	/// Converts this body into a [`TextStream`] of UTF-8 string chunks.
	#[cfg(feature = "std")]
	pub fn into_text_stream(self) -> TextStream {
		stream_ext::bytes_to_text(self)
	}
}

impl Default for Body {
	fn default() -> Self { Body::Bytes(Bytes::new()) }
}

impl core::fmt::Debug for Body {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Body::Bytes(bytes) => write!(f, "Body::Bytes({:?})", bytes),
			Body::Stream(_) => write!(f, "Body::Stream(...)"),
		}
	}
}

impl Stream for Body {
	type Item = Result<Bytes>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut core::task::Context<'_>,
	) -> core::task::Poll<Option<Self::Item>> {
		match &mut *self {
			Body::Bytes(bytes) => {
				if !bytes.is_empty() {
					let taken = core::mem::take(bytes);
					core::task::Poll::Ready(Some(Ok(taken)))
				} else {
					core::task::Poll::Ready(None)
				}
			}
			Body::Stream(stream) => Pin::new(stream).poll_next(cx),
		}
	}
}

/// A borrowed slice is copied; every owned form moves in without a copy.
impl From<&[u8]> for Body {
	fn from(bytes: &[u8]) -> Self { Body::Bytes(Bytes::copy_from_slice(bytes)) }
}
impl From<&str> for Body {
	fn from(text: &str) -> Self {
		Body::Bytes(Bytes::copy_from_slice(text.as_bytes()))
	}
}
impl From<String> for Body {
	fn from(text: String) -> Self { Body::Bytes(Bytes::from(text)) }
}
impl<const N: usize> From<&'static [u8; N]> for Body {
	fn from(bytes: &'static [u8; N]) -> Self {
		Body::Bytes(Bytes::from_static(bytes))
	}
}
impl From<Bytes> for Body {
	fn from(bytes: Bytes) -> Self { Body::Bytes(bytes) }
}
impl From<Vec<u8>> for Body {
	fn from(bytes: Vec<u8>) -> Self { Body::Bytes(Bytes::from(bytes)) }
}

impl Body {
	/// Maximum buffer size for parsing streaming bodies.
	///
	/// Any body with a content length greater than this will be parsed as a stream.
	pub const MAX_BUFFER_SIZE: usize = 1 * 1024 * 1024; // 1 MB

	/// Consumes the body and returns the full content as bytes.
	///
	/// For streaming bodies, this collects all chunks into a single buffer.
	///
	/// ## Errors
	///
	/// Errors with a `413` [`HttpError`] past the body's
	/// [`with_buffer_limit`](Self::with_buffer_limit), where it has one.
	pub async fn into_bytes(self) -> Result<Bytes> {
		let limit = match self {
			Body::Bytes(bytes) => return Ok(bytes),
			Body::Stream(ref stream) => stream.limit,
		};
		let Some(BufferLimit { max, declared }) = limit else {
			return self.into_bytes_within(usize::MAX).await;
		};
		if declared.is_some_and(|declared| declared > max as u64) {
			return Err(Self::too_large(max));
		}
		self.into_bytes_within(max).await
	}

	/// The `413` of a body longer than the `max` bytes its reader takes.
	fn too_large(max: usize) -> BevyError {
		HttpError::new(
			StatusCode::CONTENT_TOO_LARGE,
			format!("the body is longer than {max} bytes"),
		)
		.into()
	}

	/// [`into_bytes`](Self::into_bytes) under a limit of the reader's own in
	/// place of the body's, refusing a body longer than `max` bytes as it
	/// arrives, so a public route never buffers more than it reads.
	///
	/// ## Errors
	///
	/// Errors with a `413` [`HttpError`] past `max` bytes.
	pub async fn into_bytes_within(mut self, max: usize) -> Result<Bytes> {
		let mut buffer = bytes::BytesMut::new();
		while let Some(chunk) = self.next().await? {
			if buffer.len() + chunk.len() > max {
				return Err(Self::too_large(max));
			}
			buffer.extend_from_slice(&chunk);
		}
		buffer.freeze().xok()
	}

	/// The bytes of `range` alone, less where the body ends first: the rest is
	/// let go as it arrives, and nothing past the range is read.
	pub async fn into_range(mut self, range: Range<u64>) -> Result<Bytes> {
		if let Body::Bytes(bytes) = &self {
			return WholeFiles::cut(bytes, range).xok();
		}
		let mut kept = bytes::BytesMut::new();
		let mut offset = 0;
		while offset < range.end
			&& let Some(chunk) = self.next().await?
		{
			kept.extend_from_slice(&WholeFiles::cut(
				&chunk,
				range.start.saturating_sub(offset)..range.end - offset,
			));
			offset += chunk.len() as u64;
		}
		kept.freeze().xok()
	}

	/// Consumes the body and returns the content as a UTF-8 string.
	pub async fn into_string(self) -> Result<String> {
		String::from_utf8(Vec::from(self.into_bytes().await?))?.xok()
	}

	/// Consumes the body and deserializes the content as JSON.
	#[cfg(feature = "json")]
	pub async fn into_json<T: serde::de::DeserializeOwned>(self) -> Result<T> {
		let bytes = self.into_bytes().await?;
		MediaType::Json.deserialize(&bytes)
	}

	/// Creates a body by serializing `value` as JSON.
	#[cfg(feature = "json")]
	pub fn from_json<T: serde::Serialize>(value: &T) -> Result<Self> {
		MediaType::Json
			.serialize(value)
			.map(|bytes| Body::Bytes(Bytes::from(bytes)))
	}

	/// Creates a body from [`MediaBytes`], using the raw bytes.
	pub fn from_media(bytes: MediaBytes) -> Self { Body::Bytes(bytes.into()) }

	/// Consumes the body and deserializes using the given [`MediaType`].
	#[cfg(feature = "serde")]
	pub async fn into_media_type<T: serde::de::DeserializeOwned>(
		self,
		media_type: MediaType,
	) -> Result<T> {
		let bytes = self.into_bytes().await?;
		media_type.deserialize(&bytes)
	}

	/// Consumes the body and returns it as [`MediaBytes`], tagging the bytes with
	/// `content_type` (defaulting to [`MediaType::Bytes`] when `None`).
	///
	/// The shared body of [`Request::into_media_bytes`](crate::prelude::Request::into_media_bytes)
	/// and [`Response::into_media_bytes`](crate::prelude::Response::into_media_bytes),
	/// which each read their own `content-type` header and delegate here.
	pub async fn into_media_bytes(
		self,
		content_type: Option<MediaType>,
	) -> Result<MediaBytes> {
		let media_type = content_type.unwrap_or(MediaType::Bytes);
		MediaBytes::new(media_type, self.into_bytes().await?).xok()
	}

	/// Consumes the body and decodes it into a [`Value`].
	///
	/// A `json` body is parsed into a structured [`Value`] (a [`Value::Map`] for an
	/// object), so callers can read fields directly. Any other declared text media
	/// type decodes (lossily) as a [`Value::Str`]; a declared non-text type stays
	/// [`Value::Bytes`]; with no type the bytes are a string if valid UTF-8, else
	/// bytes. Uses beet's own [`Value`]; the json parse rides the `json` feature
	/// (without it, a json body falls back to a string).
	/// The shared body of [`Request::into_value`](crate::prelude::Request::into_value)
	/// and [`Response::into_value`](crate::prelude::Response::into_value).
	pub async fn into_value(
		self,
		content_type: Option<MediaType>,
	) -> Result<Value> {
		let bytes = self.into_bytes().await?;
		let value = match content_type {
			// json parses into a structured value so fields are directly readable.
			#[cfg(feature = "json")]
			Some(MediaType::Json) => MediaType::Json.deserialize(&bytes)?,
			// a declared text type is decoded as UTF-8 (lossily, never failing).
			Some(media_type) if media_type.is_text() => {
				Value::str(String::from_utf8_lossy(&bytes).into_owned())
			}
			// a declared non-text type stays bytes.
			Some(_) => Value::Bytes(Vec::from(bytes)),
			// no type: a string if valid UTF-8, else bytes.
			None => match String::from_utf8(Vec::from(bytes)) {
				Ok(text) => Value::str(text),
				Err(err) => Value::Bytes(err.into_bytes()),
			},
		};
		value.xok()
	}

	/// The bytes of an in-memory body, `None` for a stream.
	pub fn as_bytes(&self) -> Option<&Bytes> {
		match self {
			Body::Bytes(bytes) => Some(bytes),
			Body::Stream(_) => None,
		}
	}

	/// Attempts to extract bytes without consuming a stream.
	///
	/// Returns `None` if this is a streaming body.
	// temp antipattern while migrating beet_router
	pub fn try_into_bytes(self) -> Option<Bytes> {
		match self {
			Body::Bytes(bytes) => Some(bytes),
			Body::Stream(_) => None,
		}
	}

	/// Returns the next chunk of data from the body.
	///
	/// For byte bodies, returns the entire content on the first call if not empty, then `None`.
	/// For streaming bodies, returns chunks as they become available.
	pub async fn next(&mut self) -> Result<Option<Bytes>> {
		match self {
			Body::Bytes(bytes) if !bytes.is_empty() => {
				Ok(Some(core::mem::take(bytes)))
			}
			Body::Bytes(_) => Ok(None),
			Body::Stream(stream) => match stream.next().await {
				Some(result) => Ok(Some(result?)),
				None => Ok(None),
			},
		}
	}

	/// Compares two bodies for byte equality.
	///
	/// Only returns `true` if both bodies are byte-based and contain the same data.
	/// Streaming bodies are never considered equal.
	pub fn bytes_eq(&self, other: &Self) -> bool {
		match (self, other) {
			(Body::Bytes(a), Body::Bytes(b)) => a == b,
			_ => false,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	async fn into_text_stream_from_bytes() {
		let body: Body = "hello world".into();
		let mut stream = body.into_text_stream();

		stream
			.next()
			.await
			.unwrap()
			.unwrap()
			.xpect_eq("hello world");
		stream.next().await.xpect_none();
	}

	#[beet_core::test]
	async fn into_text_stream_from_stream() {
		let byte_stream = futures_lite::stream::iter(vec![
			Ok(Bytes::from("hello ")),
			Ok(Bytes::from("world")),
		]);
		let body = Body::stream(byte_stream);
		let mut stream = body.into_text_stream();

		stream.next().await.unwrap().unwrap().xpect_eq("hello ");
		stream.next().await.unwrap().unwrap().xpect_eq("world");
		stream.next().await.xpect_none();
	}

	#[beet_core::test]
	async fn into_text_stream_multibyte_split() {
		// '€' = [0xE2, 0x82, 0xAC], split across two chunks
		let byte_stream = futures_lite::stream::iter(vec![
			Ok(Bytes::from_static(&[b'a', 0xE2])),
			Ok(Bytes::from_static(&[0x82, 0xAC, b'b'])),
		]);
		let body = Body::stream(byte_stream);
		let mut stream = body.into_text_stream();

		stream.next().await.unwrap().unwrap().xpect_eq("a");
		stream.next().await.unwrap().unwrap().xpect_eq("€b");
		stream.next().await.xpect_none();
	}

	#[beet_core::test]
	async fn into_text_stream_empty_body() {
		let body = Body::default();
		let mut stream = body.into_text_stream();
		stream.next().await.xpect_none();
	}
}
