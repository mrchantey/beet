//! [`Arrival`]: when a server accepted a request.
use crate::prelude::*;
use beet_core::prelude::*;

/// When a server accepted a request, stamped into its
/// [`extensions`](Request::extensions) as it is read off the transport,
/// before it waits for a world: a Worker's turn, a native server's dispatch
/// permit. What is judged against the moment a request reached the process,
/// rather than the moment it is handled, reads it, ie a runtime key's
/// signature window ([`RuntimeKeyring::verify`]), so a request queued behind
/// a stalled exchange keeps the age it had on arrival.
///
/// An extension, so it is the process's own word and never sent: a request
/// forwarded to another process is stamped again by the server accepting it.
/// A request built in process carries none, and a reader falls back to its
/// own clock. Stamping one says too that a server accepted the request
/// ([`ArrivedBy::Server`]).
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let arrived = Timestamp::from_secs(1_700_000_000);
/// let request = Arrival::at(arrived).stamp(Request::get("/"));
/// Arrival::of(&request).xpect_eq(Some(arrived));
/// Arrival::of(&Request::get("/")).xpect_none();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival(Timestamp);

impl Arrival {
	/// A request arriving now.
	pub fn now() -> Self { Self(Timestamp::now()) }

	/// A request that arrived at `arrived`, ie a gateway's own record of it.
	pub fn at(arrived: Timestamp) -> Self { Self(arrived) }

	/// When the request arrived.
	pub fn time(&self) -> Timestamp { self.0 }

	/// `request` carrying this arrival, replacing any it carried, and arrived
	/// by a server.
	pub fn stamp(self, mut request: Request) -> Request {
		request
			.request_parts_mut()
			.set_arrived_by(ArrivedBy::Server);
		request.extensions.insert(self);
		request
	}

	/// When `request` arrived, `None` for one no server accepted.
	pub fn of(request: &Request) -> Option<Timestamp> {
		request.extensions.get::<Self>().map(Self::time)
	}
}
