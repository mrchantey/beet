//! [`Requester`]: who a middleware said is making a request.
use crate::prelude::*;
use beet_core::prelude::*;

/// Who is making a request, as a middleware that checked it says, ie one
/// verifying a session's cookie or a signature. Stamped into the request's
/// [`extensions`](Request::extensions), so it is the process's own word and
/// never sent or forged.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let request = Arrival::now().stamp(Request::get("/"));
/// Requester::is_stranger(&request).xpect_true();
/// let request = Requester::new("ann").stamp(request);
/// Requester::is_stranger(&request).xpect_false();
/// Requester::of(&request).unwrap().as_str().xpect_eq("ann");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deref)]
pub struct Requester(SmolStr);

impl Requester {
	/// The requester `id`, whatever its middleware knows them by, ie a did.
	pub fn new(id: impl Into<SmolStr>) -> Self { Self(id.into()) }

	/// `request` carrying this requester, replacing any it carried.
	pub fn stamp(self, mut request: Request) -> Request {
		request.extensions.insert(self);
		request
	}

	/// Who `request` is made by, `None` where no middleware said.
	pub fn of(request: &Request) -> Option<&SmolStr> {
		request
			.extensions
			.get::<Self>()
			.map(|requester| &requester.0)
	}

	/// Whether `request` came through a server ([`ArrivedBy::Server`]) and no
	/// middleware said who is making it, so nothing is known of its client.
	pub fn is_stranger(request: &Request) -> bool {
		request.arrived_by() == ArrivedBy::Server && Self::of(request).is_none()
	}
}
