//! The std implementation of [`TcpStream`], [`TcpListener`] and [`TcpDialer`]
//! over `async-io`.

use super::TcpDialer;
use super::TcpListener;
use super::TcpStream;
use async_io::Async;
use beet_core::prelude::*;
use core::net::SocketAddr;
use std::io::Read;
use std::io::Write;
use std::net::Shutdown;
use std::net::ToSocketAddrs;

/// A std [`TcpStream`] over [`async_io::Async`].
#[derive(Debug)]
pub struct AsyncIoTcpStream {
	stream: Async<std::net::TcpStream>,
}

impl AsyncIoTcpStream {
	/// Connect to `addr`.
	pub async fn connect(addr: SocketAddr) -> Result<Self> {
		Async::<std::net::TcpStream>::connect(addr)
			.await
			.map_err(|err| bevyhow!("tcp connect {addr} failed: {err}"))?
			.xmap(|stream| Self { stream })
			.xok()
	}
}

impl TcpStream for AsyncIoTcpStream {
	async fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
		self.stream
			.read_with(|mut stream| stream.read(buf))
			.await?
			.xok()
	}

	async fn write(&mut self, buf: &[u8]) -> Result<usize> {
		self.stream
			.write_with(|mut stream| stream.write(buf))
			.await?
			.xok()
	}

	// the kernel holds every written byte, there is no buffer of our own
	async fn flush(&mut self) -> Result { Ok(()) }

	async fn shutdown_write(&mut self) -> Result {
		self.stream.get_ref().shutdown(Shutdown::Write)?.xok()
	}

	fn peer_addr(&self) -> Result<SocketAddr> {
		self.stream.get_ref().peer_addr()?.xok()
	}

	// a failed readiness wait leaves the failure for the read to raise
	async fn wait_readable(&self) { self.stream.readable().await.ok(); }

	async fn wait_writable(&self) { self.stream.writable().await.ok(); }
}

/// A std [`TcpListener`] over [`async_io::Async`].
#[derive(Debug)]
pub struct AsyncIoTcpListener {
	listener: Async<std::net::TcpListener>,
}

impl AsyncIoTcpListener {
	/// Listen on `addr`, port `0` for one the OS assigns.
	pub fn bind(addr: SocketAddr) -> Result<Self> {
		Async::<std::net::TcpListener>::bind(addr)
			.map_err(|err| bevyhow!("tcp bind {addr} failed: {err}"))?
			.xmap(|listener| Self { listener })
			.xok()
	}

	/// Listen on a loopback port the OS assigns.
	pub fn bind_loopback() -> Result<Self> {
		Self::bind((core::net::Ipv4Addr::LOCALHOST, 0).into())
	}

	/// The address this listener is bound to, its port the assigned one.
	pub fn local_addr(&self) -> Result<SocketAddr> {
		self.listener.get_ref().local_addr()?.xok()
	}
}

impl TcpListener for AsyncIoTcpListener {
	type Stream<'a> = AsyncIoTcpStream;

	async fn accept(&self) -> Result<AsyncIoTcpStream> {
		let (stream, _peer) = self.listener.accept().await?;
		AsyncIoTcpStream { stream }.xok()
	}
}

/// A std [`TcpDialer`], resolving names with the system resolver off the
/// async thread.
#[derive(Debug, Default, Clone, Copy)]
pub struct AsyncIoTcpDialer;

impl TcpDialer for AsyncIoTcpDialer {
	type Stream<'a> = AsyncIoTcpStream;

	async fn dial(&self, host: &str, port: u16) -> Result<AsyncIoTcpStream> {
		let name = host.to_string();
		let addrs = async_ext::unblock(move || {
			(name.as_str(), port)
				.to_socket_addrs()
				.map(|addrs| addrs.collect::<Vec<_>>())
		})
		.await
		.map_err(|err| bevyhow!("resolving {host} failed: {err}"))?;
		// the first address answering wins, the last failure is the error
		let mut failure = bevyhow!("{host} resolved to no address");
		for addr in addrs {
			match AsyncIoTcpStream::connect(addr).await {
				Ok(stream) => return Ok(stream),
				Err(err) => failure = err,
			}
		}
		Err(failure)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	/// A half-close is read as the end of stream while the other direction
	/// stays open.
	#[beet_core::test]
	async fn half_close_keeps_reads_open() {
		let listener = AsyncIoTcpListener::bind_loopback().unwrap();
		let port = listener.local_addr().unwrap().port();
		let (mut client, mut server) = futures_lite::future::zip(
			async { AsyncIoTcpDialer.dial("localhost", port).await.unwrap() },
			async { listener.accept().await.unwrap() },
		)
		.await;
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

	/// A port nobody listens on refuses the dial.
	#[beet_core::test]
	async fn dial_refused() {
		let port = AsyncIoTcpListener::bind_loopback()
			.unwrap()
			.local_addr()
			.unwrap()
			.port();
		AsyncIoTcpDialer.dial("127.0.0.1", port).await.xpect_err();
	}
}
