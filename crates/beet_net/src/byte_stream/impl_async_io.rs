//! The std implementation of [`ByteStream`], [`StreamListener`] and
//! [`StreamDialer`] over `async-io`, on a TCP or a unix socket alike.

use super::ByteStream;
use super::StreamAddr;
use super::StreamDialer;
use super::StreamListener;
use async_io::Async;
use beet_core::prelude::*;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use std::io;
use std::io::Read;
use std::io::Write;
use std::net::Shutdown;
use std::net::ToSocketAddrs;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(unix)]
use std::os::unix::net::UnixStream;

/// A std [`ByteStream`] over [`async_io::Async`], a TCP or a unix socket's.
///
/// Also `futures-io`'s `AsyncRead` and `AsyncWrite`, so an HTTP server's
/// connection machinery serves it whichever socket it came from.
#[derive(Debug)]
pub struct AsyncIoStream {
	socket: SocketStream,
}

#[derive(Debug)]
enum SocketStream {
	Tcp(Async<std::net::TcpStream>),
	#[cfg(unix)]
	Unix(Async<UnixStream>),
}

impl AsyncIoStream {
	/// Connect to `addr`.
	///
	/// ## Errors
	/// Errors with an [`io::Error`](std::io::Error) of the kind the refusal
	/// was, ie one saying nothing listens there.
	pub async fn connect(addr: impl Into<StreamAddr>) -> Result<Self> {
		let addr = addr.into();
		let socket = match &addr {
			StreamAddr::Ip(ip) => Async::<std::net::TcpStream>::connect(*ip)
				.await
				.map(SocketStream::Tcp),
			#[cfg(unix)]
			StreamAddr::Unix(path) => Async::<UnixStream>::connect(path.as_str())
				.await
				.map(SocketStream::Unix),
			#[cfg(not(unix))]
			StreamAddr::Unix(_) => {
				bevybail!("{addr}: unix sockets need a unix host")
			}
		}
		.map_err(|err| {
			std::io::Error::new(
				err.kind(),
				format!("connecting to {addr} failed: {err}"),
			)
		})?;
		Self { socket }.xok()
	}

	/// Connect to the first of `addrs`, the addresses `host` resolved to, that
	/// answers, each tried in turn: a name may resolve to one its server does
	/// not listen on, ie a `localhost` that is `::1` first.
	///
	/// ## Errors
	/// Errors where none answers, naming `host` and the last refusal.
	async fn connect_any(
		host: &str,
		addrs: impl IntoIterator<Item = std::net::SocketAddr>,
	) -> Result<Self> {
		let mut refusal = None;
		for addr in addrs {
			match Self::connect(addr).await {
				Ok(stream) => return Ok(stream),
				Err(err) => refusal = Some(err),
			}
		}
		match refusal {
			Some(err) => bevybail!("{host} did not answer: {err}"),
			None => bevybail!("{host} resolved to no address"),
		}
	}

	/// Run `func` on the std socket, either kind, as a [`Read`] and [`Write`].
	fn with_io<Out>(
		&self,
		func: impl FnOnce(&mut dyn ReadWrite) -> Out,
	) -> Out {
		match &self.socket {
			SocketStream::Tcp(stream) => func(&mut stream.get_ref()),
			#[cfg(unix)]
			SocketStream::Unix(stream) => func(&mut stream.get_ref()),
		}
	}
}

/// A std socket read and written by reference.
trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

impl ByteStream for AsyncIoStream {
	async fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
		loop {
			match self.with_io(|io| io.read(buf)) {
				Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
					self.readable().await?;
				}
				result => return result?.xok(),
			}
		}
	}

	async fn write(&mut self, buf: &[u8]) -> Result<usize> {
		loop {
			match self.with_io(|io| io.write(buf)) {
				Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
					self.writable().await?;
				}
				result => return result?.xok(),
			}
		}
	}

	// the kernel holds every written byte, there is no buffer of our own
	async fn flush(&mut self) -> Result { Ok(()) }

	async fn shutdown_write(&mut self) -> Result {
		match &self.socket {
			SocketStream::Tcp(stream) => {
				stream.get_ref().shutdown(Shutdown::Write)
			}
			#[cfg(unix)]
			SocketStream::Unix(stream) => stream.get_ref().shutdown(Shutdown::Write),
		}?
		.xok()
	}

	fn peer_addr(&self) -> Result<StreamAddr> {
		match &self.socket {
			SocketStream::Tcp(stream) => {
				stream.get_ref().peer_addr()?.xmap(StreamAddr::Ip)
			}
			#[cfg(unix)]
			SocketStream::Unix(stream) => unix_addr(&stream.get_ref().peer_addr()?),
		}
		.xok()
	}

	// a failed readiness wait leaves the failure for the read to raise
	async fn wait_readable(&self) { self.readable().await.ok(); }

	async fn wait_writable(&self) { self.writable().await.ok(); }
}

impl AsyncIoStream {
	async fn readable(&self) -> io::Result<()> {
		match &self.socket {
			SocketStream::Tcp(stream) => stream.readable().await,
			#[cfg(unix)]
			SocketStream::Unix(stream) => stream.readable().await,
		}
	}

	async fn writable(&self) -> io::Result<()> {
		match &self.socket {
			SocketStream::Tcp(stream) => stream.writable().await,
			#[cfg(unix)]
			SocketStream::Unix(stream) => stream.writable().await,
		}
	}
}

impl futures_lite::AsyncRead for AsyncIoStream {
	fn poll_read(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		buf: &mut [u8],
	) -> Poll<io::Result<usize>> {
		match &mut self.get_mut().socket {
			SocketStream::Tcp(stream) => Pin::new(stream).poll_read(cx, buf),
			#[cfg(unix)]
			SocketStream::Unix(stream) => Pin::new(stream).poll_read(cx, buf),
		}
	}
}

impl futures_lite::AsyncWrite for AsyncIoStream {
	fn poll_write(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
		buf: &[u8],
	) -> Poll<io::Result<usize>> {
		match &mut self.get_mut().socket {
			SocketStream::Tcp(stream) => Pin::new(stream).poll_write(cx, buf),
			#[cfg(unix)]
			SocketStream::Unix(stream) => Pin::new(stream).poll_write(cx, buf),
		}
	}

	fn poll_flush(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<io::Result<()>> {
		match &mut self.get_mut().socket {
			SocketStream::Tcp(stream) => Pin::new(stream).poll_flush(cx),
			#[cfg(unix)]
			SocketStream::Unix(stream) => Pin::new(stream).poll_flush(cx),
		}
	}

	fn poll_close(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<io::Result<()>> {
		match &mut self.get_mut().socket {
			SocketStream::Tcp(stream) => Pin::new(stream).poll_close(cx),
			#[cfg(unix)]
			SocketStream::Unix(stream) => Pin::new(stream).poll_close(cx),
		}
	}
}

/// A std [`StreamListener`] over [`async_io::Async`], on a TCP port or a
/// unix socket's file.
///
/// A unix listener takes over a file no live listener answers on, ie one a
/// crashed process left, and removes its file when dropped.
#[derive(Debug)]
pub struct AsyncIoListener {
	socket: SocketListener,
}

#[derive(Debug)]
enum SocketListener {
	Tcp(Async<std::net::TcpListener>),
	#[cfg(unix)]
	Unix {
		listener: Async<UnixListener>,
		path: SmolStr,
	},
}

impl AsyncIoListener {
	/// Listen on `addr`, port `0` for one the OS assigns.
	///
	/// ## Errors
	///
	/// Errors when the address is taken, a unix socket's file is one a live
	/// listener answers on, or a unix socket is asked of a host without them.
	pub fn bind(addr: impl Into<StreamAddr>) -> Result<Self> {
		let addr = addr.into();
		let socket = match &addr {
			StreamAddr::Ip(ip) => Async::<std::net::TcpListener>::bind(*ip)
				.map(SocketListener::Tcp),
			#[cfg(unix)]
			StreamAddr::Unix(path) => {
				Self::clear_stale(path)?;
				if let Some(folder) = std::path::Path::new(path.as_str())
					.parent()
					.filter(|folder| !folder.as_os_str().is_empty())
				{
					fs_ext::create_dir_all(folder)?;
				}
				Async::<UnixListener>::bind(path.as_str()).map(|listener| {
					SocketListener::Unix {
						listener,
						path: path.clone(),
					}
				})
			}
			#[cfg(not(unix))]
			StreamAddr::Unix(_) => {
				bevybail!("{addr}: unix sockets need a unix host")
			}
		}
		.map_err(|err| match err.kind() {
			std::io::ErrorKind::AddrInUse => bevyhow!(
				"another program already listens on {addr}, maybe another run \
				 of this one: stop it, or choose another port"
			),
			_ => bevyhow!("binding {addr} failed: {err}"),
		})?;
		Self { socket }.xok()
	}

	/// Listen on a loopback port the OS assigns.
	pub fn bind_loopback() -> Result<Self> {
		Self::bind((core::net::Ipv4Addr::LOCALHOST, 0))
	}

	/// Remove the file at `path` if it is a socket no listener answers on, so
	/// a restart takes over its own stale socket and never a live one.
	#[cfg(unix)]
	fn clear_stale(path: &str) -> Result {
		use std::os::unix::fs::FileTypeExt;
		let Ok(meta) = std::fs::symlink_metadata(path) else {
			return Ok(());
		};
		if !meta.file_type().is_socket() {
			bevybail!("{path} exists and is not a socket");
		}
		if UnixStream::connect(path).is_ok() {
			bevybail!("{path} is a live socket another listener answers on");
		}
		fs_ext::remove(path)?.xok()
	}

	/// Wait for the next connection, answering it with its peer's address.
	pub async fn accept_with_peer(
		&self,
	) -> Result<(AsyncIoStream, StreamAddr)> {
		match &self.socket {
			SocketListener::Tcp(listener) => {
				let (stream, peer) = listener.accept().await?;
				(SocketStream::Tcp(stream), StreamAddr::Ip(peer))
			}
			#[cfg(unix)]
			SocketListener::Unix { listener, .. } => {
				let (stream, peer) = listener.accept().await?;
				(SocketStream::Unix(stream), unix_addr(&peer))
			}
		}
		.xmap(|(socket, peer)| (AsyncIoStream { socket }, peer))
		.xok()
	}
}

impl From<Async<std::net::TcpListener>> for AsyncIoListener {
	fn from(listener: Async<std::net::TcpListener>) -> Self {
		Self {
			socket: SocketListener::Tcp(listener),
		}
	}
}

impl StreamListener for AsyncIoListener {
	type Stream<'a> = AsyncIoStream;

	async fn accept(&self) -> Result<AsyncIoStream> {
		self.accept_with_peer().await?.0.xok()
	}

	fn local_addr(&self) -> Result<StreamAddr> {
		match &self.socket {
			SocketListener::Tcp(listener) => {
				listener.get_ref().local_addr()?.xmap(StreamAddr::Ip)
			}
			// the path it was bound at, never the kernel's possibly relative
			// rendering of it
			#[cfg(unix)]
			SocketListener::Unix { path, .. } => StreamAddr::Unix(path.clone()),
		}
		.xok()
	}
}

impl Drop for AsyncIoListener {
	fn drop(&mut self) {
		#[cfg(unix)]
		if let SocketListener::Unix { path, .. } = &self.socket {
			fs_ext::remove(path.as_str()).ok();
		}
	}
}

/// A std unix socket address as a [`StreamAddr`], empty when unnamed.
#[cfg(unix)]
fn unix_addr(addr: &std::os::unix::net::SocketAddr) -> StreamAddr {
	addr.as_pathname()
		.map(|path| path.to_string_lossy())
		.unwrap_or_default()
		.xmap(StreamAddr::unix)
}

/// A std [`StreamDialer`] opening TCP connections, resolving names with the
/// system resolver off the async thread.
#[derive(Debug, Default, Clone, Copy)]
pub struct AsyncIoDialer;

impl StreamDialer for AsyncIoDialer {
	type Stream<'a> = AsyncIoStream;

	async fn dial(&self, host: &str, port: u16) -> Result<AsyncIoStream> {
		let name = host.to_string();
		let addrs = async_ext::unblock(move || {
			(name.as_str(), port)
				.to_socket_addrs()
				.map(|addrs| addrs.collect::<Vec<_>>())
		})
		.await
		.map_err(|err| bevyhow!("resolving {host} failed: {err}"))?;
		AsyncIoStream::connect_any(host, addrs).await
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Both sides of one connection on `listener`, the client connecting to
	/// its address.
	async fn pair(
		listener: &AsyncIoListener,
	) -> (AsyncIoStream, AsyncIoStream) {
		let addr = listener.local_addr().unwrap();
		futures_lite::future::zip(
			async { AsyncIoStream::connect(addr).await.unwrap() },
			async { listener.accept().await.unwrap() },
		)
		.await
	}

	/// A half-close is read as the end of stream while the other direction
	/// stays open.
	async fn half_close(mut client: AsyncIoStream, mut server: AsyncIoStream) {
		client.write_all(b"ping").await.unwrap();
		client.shutdown_write().await.unwrap();
		server
			.read_to_end()
			.await
			.unwrap()
			.xpect_eq(b"ping".to_vec());
		server.write_all(b"pong").await.unwrap();
		server.shutdown_write().await.unwrap();
		client
			.read_to_end()
			.await
			.unwrap()
			.xpect_eq(b"pong".to_vec());
	}

	#[beet_core::test]
	async fn tcp_half_close_keeps_reads_open() {
		let listener = AsyncIoListener::bind_loopback().unwrap();
		let port = listener.local_addr().unwrap().socket_addr().unwrap().port();
		let (client, server) = futures_lite::future::zip(
			async { AsyncIoDialer.dial("localhost", port).await.unwrap() },
			async { listener.accept().await.unwrap() },
		)
		.await;
		half_close(client, server).await;
	}

	#[cfg(unix)]
	#[beet_core::test]
	async fn unix_half_close_keeps_reads_open() {
		let dir = TempDir::new().unwrap();
		let path = dir.as_ref().join("half-close.sock");
		let listener =
			AsyncIoListener::bind(StreamAddr::unix(path.to_string_lossy()))
				.unwrap();
		let (client, server) = pair(&listener).await;
		// a unix client binds no file, so its peer is unnamed
		server.peer_addr().unwrap().xpect_eq(StreamAddr::unix(""));
		half_close(client, server).await;
	}

	/// A listener makes its file's folder, a crashed one's file is taken over,
	/// a live one's never is, and a dropped listener removes its own.
	#[cfg(unix)]
	#[beet_core::test]
	async fn unix_socket_file_lifecycle() {
		let dir = TempDir::new().unwrap();
		let addr = StreamAddr::unix(
			dir.as_ref().join("lifecycle.sock").to_string_lossy(),
		);
		let path = addr.unix_path().unwrap().to_string();
		// a stale socket, its listener gone without removing it
		drop(UnixListener::bind(&path).unwrap());
		drop(
			AsyncIoListener::bind(StreamAddr::unix(
				dir.as_ref().join("run/new.sock").to_string_lossy(),
			))
			.unwrap(),
		);
		let listener = AsyncIoListener::bind(addr.clone()).unwrap();
		AsyncIoListener::bind(addr.clone())
			.unwrap_err()
			.to_string()
			.xpect_contains("a live socket");
		drop(listener);
		fs_ext::exists(&path).unwrap().xpect_false();
	}

	/// A name's first address refusing is no failure where its next answers,
	/// and where none does the error names the host and the last refusal.
	#[beet_core::test]
	async fn tries_each_address() {
		let listener = AsyncIoListener::bind_loopback().unwrap();
		let listening = listener.local_addr().unwrap().socket_addr().unwrap();
		// the same port of the other loopback, where nothing listens
		let refusing = std::net::SocketAddr::from((
			std::net::Ipv6Addr::LOCALHOST,
			listening.port(),
		));
		AsyncIoStream::connect_any("mail.example", [refusing, listening])
			.await
			.unwrap();
		AsyncIoStream::connect_any("mail.example", [refusing])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("mail.example did not answer")
			.xpect_contains(&refusing.to_string());
	}

	/// A port nobody listens on refuses the dial.
	#[beet_core::test]
	async fn dial_refused() {
		let port = AsyncIoListener::bind_loopback()
			.unwrap()
			.local_addr()
			.unwrap()
			.socket_addr()
			.unwrap()
			.port();
		AsyncIoDialer.dial("127.0.0.1", port).await.xpect_err();
	}
}
