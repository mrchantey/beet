//! [`PageCaller`]: who a page a server renders is for.
use crate::prelude::*;
use beet_core::prelude::*;

/// On the root of a page built to answer a request a server accepted: who
/// asked, by whose grants the package's own records are read beneath it
/// ([`Records`]), so a page shows nobody what its records route would refuse
/// them.
///
/// A browser proves nobody as it opens a page, so it is anyone's unless a
/// middleware said otherwise, a [`Caller`] it proved or a [`Requester`] it
/// knows by their did. A page built for a surface is its
/// user's instead ([`UserSurfaceRef`]), and one with neither is the package's
/// own process's, which holds every grant, ie what its operator asks at a
/// command line.
#[derive(Debug, Clone, PartialEq, Eq, Deref, Component)]
pub struct PageCaller(Caller);

impl PageCaller {
	/// A page for anyone, ie one tree answering every request.
	pub const ANYONE: Self = Self(Caller::Anonymous);

	/// Who a request of `parts` and `extensions` is made by, `None` where
	/// nobody is proved and no server accepted it, or it is the operator's.
	///
	/// ## Example
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let caller = |request: Request| {
	/// 	PageCaller::of(request.parts(), &request.extensions)
	/// };
	/// caller(Request::get("/")).xpect_none();
	/// let served = || Arrival::now().stamp(Request::get("/"));
	/// caller(served()).xpect_eq(Some(PageCaller::ANYONE));
	/// caller(Operator::stamp(served())).xpect_none();
	/// let ada = Requester::new("did:web:ada.example").stamp(served());
	/// caller(ada).unwrap().did().unwrap().to_string()
	/// 	.xpect_eq("did:web:ada.example");
	/// ```
	pub fn of(parts: &RequestParts, extensions: &Extensions) -> Option<Self> {
		if extensions.get::<Operator>().is_some() {
			return None;
		}
		if let Some(caller) = extensions.get::<Caller>() {
			return Some(Self(caller.clone()));
		}
		(parts.arrived_by() == ArrivedBy::Server).then(|| {
			extensions
				.get::<Requester>()
				// one known by anything but an account holds no account's grant
				.and_then(|requester| Did::parse(requester.as_str()).ok())
				.map_or(Self::ANYONE, |did| Self(Caller::Account(did)))
		})
	}
}
