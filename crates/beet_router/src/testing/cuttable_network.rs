//! [`CuttableNetwork`], a way to a server a case cuts and mends.
use beet_core::prelude::*;
use std::net::Shutdown;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::Mutex;

/// A port of the machine whose every connection is passed on to a server's,
/// byte for byte, until it is [`cut`](Self::cut): what a tab or a client loses
/// as its network goes, its server none the wiser but for the socket.
///
/// It listens until the process ends.
#[derive(Clone)]
pub struct CuttableNetwork {
	port: u16,
	/// Both ends of each connection crossing it, `None` while it is out.
	crossing: Arc<Mutex<Option<Vec<TcpStream>>>>,
}

impl CuttableNetwork {
	/// A way to the server listening at `server`.
	pub fn new(server: SocketAddr) -> Result<Self> {
		let listener = TcpListener::bind((core::net::Ipv4Addr::LOCALHOST, 0))?;
		let network = Self {
			port: listener.local_addr()?.port(),
			crossing: Arc::new(Mutex::new(Some(default()))),
		};
		let crossing = network.crossing.clone();
		std::thread::spawn(move || {
			for client in listener.incoming().flatten() {
				// refused while it is out, by hanging up
				if let Some(crossing) = &mut *crossing.lock().unwrap() {
					Self::cross(crossing, client, server).ok();
				}
			}
		});
		network.xok()
	}

	/// Passes on what `client` and `server` say until either hangs up.
	fn cross(
		crossing: &mut Vec<TcpStream>,
		client: TcpStream,
		server: SocketAddr,
	) -> Result {
		let server = TcpStream::connect(server)?;
		crossing.extend([client.try_clone()?, server.try_clone()?]);
		for (mut from, mut to) in
			[(client.try_clone()?, server.try_clone()?), (server, client)]
		{
			std::thread::spawn(move || {
				std::io::copy(&mut from, &mut to).ok();
				to.shutdown(Shutdown::Write).ok();
			});
		}
		OK
	}

	/// The port to reach the server by.
	pub fn port(&self) -> u16 { self.port }

	/// Hangs up on whoever is connected, and on whoever connects until it is
	/// mended.
	pub fn cut(&self) {
		for stream in self.crossing.lock().unwrap().take().into_iter().flatten()
		{
			stream.shutdown(Shutdown::Both).ok();
		}
	}

	/// Connects again, none of what was cut coming back.
	pub fn mend(&self) { *self.crossing.lock().unwrap() = Some(default()); }
}
