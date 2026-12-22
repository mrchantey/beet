//! [`Accepted`], one connection a server's listener took.
use crate::prelude::*;
use beet_core::prelude::*;
use core::fmt;

/// Where one accepted connection came from and arrived on, stamped onto
/// every request read off it.
#[derive(Debug, Clone)]
pub(crate) struct Accepted {
	/// The client's address, unnamed for a unix socket's.
	pub peer: StreamAddr,
	/// The listener's own address.
	pub listener: StreamAddr,
}

impl Accepted {
	/// `request` stamped with its [`ListenerAddr`] and [`PeerAddr`] and,
	/// from an IP peer, the peer address header a router middleware (eg
	/// analytics) reads the client from.
	pub fn stamp(&self, request: Request) -> Request {
		match self.peer.socket_addr() {
			Some(peer) => {
				request.with_header_raw(PEER_ADDR_HEADER, &peer.to_string())
			}
			None => request,
		}
		.xmap(|request| ListenerAddr(self.listener.clone()).stamp(request))
		.xmap(|request| PeerAddr(self.peer.clone()).stamp(request))
	}

	/// Whether the client is on this machine, which a TLS server serves
	/// plaintext rather than redirecting.
	pub fn is_local(&self) -> bool { self.peer.is_local() }
}

impl fmt::Display for Accepted {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match &self.peer {
			StreamAddr::Unix(path) if path.is_empty() => {
				write!(f, "{}", self.listener)
			}
			peer => write!(f, "{peer}"),
		}
	}
}
