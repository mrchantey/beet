//! [`CuttableNetwork`], a way to a server a case cuts and mends.
use beet_core::prelude::*;
use std::io::Read;
use std::io::Write;
use std::net::Shutdown;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// A port of the machine whose every connection is passed on to a server's,
/// byte for byte, until it is [`cut`](Self::cut) or falls
/// [`silent`](Self::silence): what a tab or a client loses as its network goes,
/// its server none the wiser but for the socket.
///
/// It listens until the process ends.
#[derive(Clone)]
pub struct CuttableNetwork {
	port: u16,
	crossing: Arc<Crossing>,
}

/// What crosses the network.
struct Crossing {
	/// Where the server listens.
	server: SocketAddr,
	state: Mutex<CrossingState>,
	/// Told as it is no longer silent.
	heard: Condvar,
}

struct CrossingState {
	/// Both ends of each connection, `None` while the network is cut.
	streams: Option<Vec<TcpStream>>,
	/// Whether what is said waits.
	is_silent: bool,
}

impl CuttableNetwork {
	/// A way to the server listening at `server`.
	pub fn new(server: SocketAddr) -> Result<Self> {
		let listener = TcpListener::bind((core::net::Ipv4Addr::LOCALHOST, 0))?;
		let network = Self {
			port: listener.local_addr()?.port(),
			crossing: Arc::new(Crossing {
				server,
				state: Mutex::new(CrossingState {
					streams: Some(default()),
					is_silent: false,
				}),
				heard: default(),
			}),
		};
		let crossing = network.crossing.clone();
		std::thread::spawn(move || {
			for client in listener.incoming().flatten() {
				crossing.cross(client).ok();
			}
		});
		network.xok()
	}

	/// The port to reach the server by.
	pub fn port(&self) -> u16 { self.port }

	/// Hangs up on whoever is connected, and on whoever connects until it is
	/// mended.
	pub fn cut(&self) {
		let streams = self.crossing.state().streams.take();
		for stream in streams.into_iter().flatten() {
			stream.shutdown(Shutdown::Both).ok();
		}
		self.crossing.heard.notify_all();
	}

	/// Passes nothing on until it is mended and hangs up on nobody, as a
	/// machine asleep or a signal lost does: what either end says waits.
	pub fn silence(&self) { self.crossing.state().is_silent = true; }

	/// Connects again: none of what was cut comes back, and all that waited is
	/// passed on.
	pub fn mend(&self) {
		let mut state = self.crossing.state();
		state.is_silent = false;
		state.streams.get_or_insert_default();
		self.crossing.heard.notify_all();
	}
}

impl Crossing {
	fn state(&self) -> MutexGuard<'_, CrossingState> {
		self.state.lock().unwrap_or_else(|err| err.into_inner())
	}

	/// Passes on what `client` and the server say until either hangs up,
	/// hanging up at once while the network is cut.
	fn cross(self: &Arc<Self>, client: TcpStream) -> Result {
		let mut state = self.state();
		let Some(streams) = &mut state.streams else {
			return OK;
		};
		let server = TcpStream::connect(self.server)?;
		streams.extend([client.try_clone()?, server.try_clone()?]);
		for (from, to) in
			[(client.try_clone()?, server.try_clone()?), (server, client)]
		{
			let crossing = self.clone();
			std::thread::spawn(move || crossing.pass_on(from, to));
		}
		OK
	}

	/// Passes on to `to` all that is read of `from`, and its end.
	fn pass_on(&self, mut from: TcpStream, mut to: TcpStream) {
		let mut bytes = [0; 16 * 1024];
		loop {
			let read = from.read(&mut bytes).unwrap_or_default();
			let state = self.state();
			drop(self.heard.wait_while(state, |state| {
				state.is_silent && state.streams.is_some()
			}));
			if read == 0 || to.write_all(&bytes[..read]).is_err() {
				to.shutdown(Shutdown::Write).ok();
				return;
			}
		}
	}
}
