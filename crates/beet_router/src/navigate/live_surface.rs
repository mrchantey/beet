//! [`LiveSurface`], the surface a request's page is being built for.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The surface a request's page is being built for: the [`PageHost`] a
/// navigator will bind the page to, hold and repaint.
///
/// Rides [`Request::extensions`] and nothing else, never a header or a param,
/// so no transport can carry one and no client can claim a page is live. The
/// in-world navigator inserts it on every request it builds, and nothing else
/// does. A build reads it through
/// [`RequestContext::surface`](crate::prelude::RequestContext::surface).
///
/// [`PageHost`]: crate::prelude::PageHost
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveSurface(Entity);

impl LiveSurface {
	/// Mark `request` as built for `host`.
	#[cfg_attr(not(feature = "std"), expect(dead_code))]
	pub(crate) fn insert(request: &mut Request, host: Entity) {
		request.extensions.insert(Self(host));
	}

	/// The surface `request` is built for, `None` for a page rendered once and
	/// released.
	pub fn of(request: &Request) -> Option<Entity> {
		request.extensions.get::<Self>().map(|surface| surface.0)
	}
}
