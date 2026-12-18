//! [`ListenerAddr`]: the socket a server accepted a request on.
use crate::prelude::*;
use beet_core::prelude::*;

/// The address of the listener a server accepted a request on, stamped into
/// its [`extensions`](Request::extensions) beside its [`Arrival`]: a server
/// giving each client its own unix socket knows a request's client by it,
/// since only that client can open the socket's file.
///
/// An extension, so it is the process's own word and never sent or forged: a
/// header of the same name a client sends is just a header. A request built
/// in process carries none.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let socket = StreamAddr::unix("/run/gateway/r1.sock");
/// let request = ListenerAddr(socket.clone()).stamp(Request::get("/"));
/// ListenerAddr::of(&request).xpect_eq(Some(&socket));
/// ListenerAddr::of(&Request::get("/")).xpect_none();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deref)]
pub struct ListenerAddr(pub StreamAddr);

impl ListenerAddr {
	/// `request` carrying this listener's address, replacing any it carried.
	pub fn stamp(self, mut request: Request) -> Request {
		request.extensions.insert(self);
		request
	}

	/// The listener `request` arrived on, `None` for one no server accepted.
	pub fn of(request: &Request) -> Option<&StreamAddr> {
		request.extensions.get::<Self>().map(|addr| &addr.0)
	}
}
