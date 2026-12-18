//! The trait-only byte stream seam: a connected [`ByteStream`], a
//! [`StreamListener`] accepting them and a [`StreamDialer`] opening them.
//!
//! beet's own traits, as the [`UdpSocket`](crate::prelude::UdpSocket) seam is,
//! so neither `futures-io` nor `embedded-io-async` is a public dependency: the
//! std impl wraps `async-io`, and the esp impl wraps embassy-net's
//! `TcpSocket`, whose futures are not `Send`.
//!
//! A stream exposes readiness ([`wait_readable`](ByteStream::wait_readable),
//! [`wait_writable`](ByteStream::wait_writable)) beside its reads and writes,
//! so one task can serve both directions of a pair without splitting either
//! stream: embassy-net's split writer cannot half-close, and a half-close is
//! how a tunneled protocol says it has finished sending.

use crate::prelude::*;
use beet_core::prelude::*;
use core::future::Future;

/// A connected byte stream, a TCP or a unix socket's.
///
/// [`read`](Self::read) answers `Ok(0)` once the peer has half-closed, and
/// [`shutdown_write`](Self::shutdown_write) half-closes this side, its reads
/// staying open.
pub trait ByteStream {
	/// Read into `buf`, answering how many bytes arrived, `0` at the peer's
	/// end of stream.
	fn read(&mut self, buf: &mut [u8]) -> impl Future<Output = Result<usize>>;

	/// Write from `buf`, answering how many bytes the stack took, at least one
	/// for a non-empty `buf`.
	fn write(&mut self, buf: &[u8]) -> impl Future<Output = Result<usize>>;

	/// Wait until every written byte has been handed to the stack.
	fn flush(&mut self) -> impl Future<Output = Result>;

	/// Send FIN after any pending bytes, so the peer reads its end of stream;
	/// reads stay open.
	fn shutdown_write(&mut self) -> impl Future<Output = Result>;

	/// The address of the peer this stream is connected to, an empty
	/// [`StreamAddr::Unix`] for a unix socket's client, which binds no file.
	fn peer_addr(&self) -> Result<StreamAddr>;

	/// Resolve once a [`read`](Self::read) would answer without waiting: bytes
	/// have arrived, the peer half-closed, or the stream failed.
	fn wait_readable(&self) -> impl Future<Output = ()>;

	/// Resolve once a [`write`](Self::write) would take bytes without
	/// waiting, or the stream failed.
	fn wait_writable(&self) -> impl Future<Output = ()>;

	/// Write all of `buf`, failing if the stack takes no bytes.
	fn write_all(&mut self, buf: &[u8]) -> impl Future<Output = Result> {
		async move {
			let mut written = 0;
			while written < buf.len() {
				match self.write(&buf[written..]).await? {
					0 => bevybail!("tcp write took no bytes"),
					taken => written += taken,
				}
			}
			Ok(())
		}
	}

	/// Read every byte until the peer half-closes.
	fn read_to_end(&mut self) -> impl Future<Output = Result<Vec<u8>>> {
		async move {
			let mut bytes = Vec::new();
			let mut chunk = [0u8; 512];
			loop {
				match self.read(&mut chunk).await? {
					0 => return Ok(bytes),
					read => bytes.extend_from_slice(&chunk[..read]),
				}
			}
		}
	}
}

/// A listening socket, accepting one connected [`ByteStream`] per call.
///
/// Several concurrent [`accept`](Self::accept) calls on one listener each
/// take their own connection, so a pool of accept loops serves connections
/// side by side without spawning.
pub trait StreamListener {
	/// The stream an accept yields.
	type Stream<'a>: ByteStream
	where
		Self: 'a;

	/// Wait for the next connection.
	fn accept(&self) -> impl Future<Output = Result<Self::Stream<'_>>>;

	/// The address this listener is bound to, which every connection it
	/// accepts arrived on.
	fn local_addr(&self) -> Result<StreamAddr>;
}

/// Opens outbound TCP connections by host name, resolving it on the
/// dialer's own stack: a blocking resolver natively, the network stack's DNS
/// client on a bare target.
pub trait StreamDialer {
	/// The stream a dial yields.
	type Stream<'a>: ByteStream
	where
		Self: 'a;

	/// Connect to `port` on `host`, a name or an IP literal (an IPv6 literal
	/// without its brackets).
	fn dial(
		&self,
		host: &str,
		port: u16,
	) -> impl Future<Output = Result<Self::Stream<'_>>>;
}
