//! [`StreamAddr`], where a byte stream ends: an IP socket or a unix socket.

use beet_core::prelude::*;
use core::fmt;
use core::net::IpAddr;
use core::net::SocketAddr;

/// One end of a [`ByteStream`](super::ByteStream): an IP socket's address, or
/// a unix socket's path.
///
/// A unix socket is reached only through its file, so the file's permissions
/// decide who connects, and a server giving each client its own socket knows
/// a connection's client by the socket it arrived on.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let ip = StreamAddr::from(([127, 0, 0, 1], 8080));
/// ip.to_string().xpect_eq("127.0.0.1:8080");
/// ip.is_local().xpect_true();
/// let unix = StreamAddr::unix("/run/gateway/r1.sock");
/// unix.to_string().xpect_eq("unix:/run/gateway/r1.sock");
/// unix.ip().xpect_none();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect)]
pub enum StreamAddr {
	/// An IP socket's address.
	Ip(SocketAddr),
	/// A unix socket's path, empty for an unnamed socket, ie the client end of
	/// a connection, which binds no file.
	Unix(SmolStr),
}

impl StreamAddr {
	/// A unix socket at `path`.
	pub fn unix(path: impl Into<SmolStr>) -> Self { Self::Unix(path.into()) }

	/// The IP address, `None` for a unix socket.
	pub fn ip(&self) -> Option<IpAddr> {
		match self {
			Self::Ip(addr) => Some(addr.ip()),
			Self::Unix(_) => None,
		}
	}

	/// The IP socket address, `None` for a unix socket.
	pub fn socket_addr(&self) -> Option<SocketAddr> {
		match self {
			Self::Ip(addr) => Some(*addr),
			Self::Unix(_) => None,
		}
	}

	/// The unix socket's path, `None` for an IP socket.
	pub fn unix_path(&self) -> Option<&str> {
		match self {
			Self::Ip(_) => None,
			Self::Unix(path) => Some(path),
		}
	}

	/// Whether only this machine reaches it: a unix socket, or a loopback IP.
	pub fn is_local(&self) -> bool {
		match self {
			Self::Ip(addr) => addr.ip().is_loopback(),
			Self::Unix(_) => true,
		}
	}

	/// The address another device on this machine's network reaches it at,
	/// where it listens on every one the machine has: the one the machine's
	/// own way out goes by, `None` where it has none. Nothing is sent to learn
	/// it.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	pub fn network_addr(&self) -> Option<SocketAddr> {
		let listening = self
			.socket_addr()
			.filter(|addr| addr.ip().is_unspecified())?;
		// connecting a datagram socket only chooses its route, here to an
		// address set aside for documentation
		let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
		socket.connect(("198.51.100.1", 9)).ok()?;
		SocketAddr::new(socket.local_addr().ok()?.ip(), listening.port())
			.xsome()
	}
}

impl From<SocketAddr> for StreamAddr {
	fn from(addr: SocketAddr) -> Self { Self::Ip(addr) }
}

impl<Ip: Into<IpAddr>> From<(Ip, u16)> for StreamAddr {
	fn from((ip, port): (Ip, u16)) -> Self {
		Self::Ip(SocketAddr::new(ip.into(), port))
	}
}

impl fmt::Display for StreamAddr {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Ip(addr) => write!(f, "{addr}"),
			Self::Unix(path) => write!(f, "unix:{path}"),
		}
	}
}
