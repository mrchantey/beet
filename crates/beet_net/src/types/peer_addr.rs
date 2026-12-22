//! [`PeerAddr`]: the client a server accepted a request from.
use crate::prelude::*;
use beet_core::prelude::*;

/// The address of the client a server accepted a request from, stamped into
/// its [`extensions`](Request::extensions) beside its [`ListenerAddr`]: what
/// a request trusted to someone on this machine alone reads
/// ([`is_local`](Self::is_local)), never a header a client or a proxy set.
///
/// An extension, so it is the process's own word and never sent or forged. A
/// request built in process carries none.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let peer = StreamAddr::from(core::net::SocketAddr::from(([127, 0, 0, 1], 5000)));
/// let request = PeerAddr(peer).stamp(Request::get("/"));
/// PeerAddr::is_local(&request).xpect_true();
/// PeerAddr::is_local(&Request::get("/")).xpect_false();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deref)]
pub struct PeerAddr(pub StreamAddr);

impl PeerAddr {
	/// `request` carrying this client's address, replacing any it carried.
	pub fn stamp(self, mut request: Request) -> Request {
		request.extensions.insert(self);
		request
	}

	/// The client `request` came from, `None` for one no server accepted.
	pub fn of(request: &Request) -> Option<&StreamAddr> {
		request.extensions.get::<Self>().map(|addr| &addr.0)
	}

	/// Whether `request` came straight from this machine: a server accepted
	/// it from a loopback address or a unix socket, and no proxy forwarded
	/// it, which would make a remote client look local, ie a tunnel to a
	/// loopback port. A request built in process is no client's.
	pub fn is_local(request: &Request) -> bool {
		let forwarded = ["forwarded", "x-forwarded-for", "cf-connecting-ip"]
			.into_iter()
			.any(|header| request.headers().first_raw(header).is_some());
		!forwarded && Self::of(request).is_some_and(StreamAddr::is_local)
	}
}
