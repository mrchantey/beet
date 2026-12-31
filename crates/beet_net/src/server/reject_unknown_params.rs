//! The strict url space: a command line carrying a param nothing on its route
//! declares is refused rather than silently skipped.
use crate::prelude::*;
use beet_core::prelude::*;

/// Refuse, with a `400`, a command line carrying a param its route does not take,
/// naming each and the declared param it most plausibly misspells:
/// `deploy --elevate` answers `did you mean --elevated?` rather than running a
/// plain deploy.
///
/// What a route takes is what its [`ParamsPattern`] holds: every param an
/// extractor running for it declares by taking it, the route's own and its
/// steps' ([`RouteParams`]) and those of the middleware and servers above it
/// ([`SubtreeParams`]). A route taking [`AnyParams`] refuses nothing.
///
/// A misspelt flag silently ignored is a different command run, so every
/// [`CliServer`] is strict by requirement. It holds a request whose address was
/// typed ([`TypedAddress`]) and no other: a page is linked with
/// `?utm_source=..` by whoever likes it, so one router serving both a command
/// line and http refuses `--elevate` and opens the link.
///
/// It governs the url space it heads: the router it sits on, or the one
/// beneath the server it sits on, never a router nested further down. An
/// unmatched path typed in a strict url space is refused the same way when it
/// misspells a route, so `serv` answers `did you mean serve?`.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RejectUnknownParams;

/// A request whose address, its path and params, a person typed on a command
/// line, the one kind a [`RejectUnknownParams`] holds.
///
/// Every request that [arrived by the command line](ArrivedBy::CommandLine) is
/// one. A page opened from a command line arrives as its surface does, ie an
/// ssh peer's [by a server](ArrivedBy::Server), so its first request carries
/// this among its [`extensions`](Request::extensions), which no transport
/// sends.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// TypedAddress::of(&Request::from_cli_str("deploy --elevated")).xpect_true();
/// let mut page = Request::get("/docs?slide=3");
/// TypedAddress::of(&page).xpect_false();
/// TypedAddress::insert(&mut page);
/// TypedAddress::of(&page).xpect_true();
/// ```
#[derive(Debug, Clone, Copy)]
pub struct TypedAddress;

impl TypedAddress {
	/// Mark the address of `request` as typed.
	pub fn insert(request: &mut Request) { request.extensions.insert(Self); }

	/// Whether the address of `request` was typed.
	pub fn of(request: &Request) -> bool {
		request.arrived_by() == ArrivedBy::CommandLine
			|| request.extensions.get::<Self>().is_some()
	}
}

/// Whether a url space is governed by a [`RejectUnknownParams`], the cheap
/// half of the check, made by a router on every request it routes.
#[derive(SystemParam)]
pub struct RejectUnknownParamsQuery<'w, 's> {
	ancestors: Query<'w, 's, &'static ChildOf>,
	policies: Query<'w, 's, (), With<RejectUnknownParams>>,
	paths: Query<'w, 's, &'static PathPartial>,
}

impl RejectUnknownParamsQuery<'_, '_> {
	/// Whether the url space `root` heads rejects unknown params: a
	/// [`RejectUnknownParams`] on it, or on an ancestor below the next
	/// enclosing url space root ([`PathPartial::root`]).
	pub fn governs(&self, root: Entity) -> bool {
		self.ancestors
			.iter_ancestors_inclusive(root)
			.enumerate()
			.take_while(|(index, entity)| {
				*index == 0
					|| !self.paths.get(*entity).is_ok_and(|path| path.is_root)
			})
			.any(|(_, entity)| self.policies.contains(entity))
	}
}
