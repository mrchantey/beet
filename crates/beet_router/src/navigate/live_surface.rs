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
/// [`RequestContext::surface`](crate::prelude::RequestContext::surface),
/// the context carrying its request's extensions.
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

	/// The surface a request carrying `extensions` is built for, `None` for a
	/// page rendered once and released.
	pub fn of(extensions: &Extensions) -> Option<Entity> {
		extensions.get::<Self>().map(|surface| surface.0)
	}

	/// Lend `root`, a tree built for `surface`, the session `surface` keeps
	/// ([`SessionTableStore`]) as its user's tables ([`SessionUserTables`]),
	/// so a package designating none keeps what the session's user saves
	/// for the session. A surface keeping none lends nothing.
	#[cfg(feature = "json")]
	pub(crate) fn lend_session(
		world: &mut World,
		surface: Entity,
		root: Entity,
	) {
		let Some(tables) = world
			.get_entity(surface)
			.ok()
			.filter(|surface| surface.contains::<SessionTableStore>())
			.and_then(|surface| surface.get::<TableStore>().cloned())
		else {
			return;
		};
		if let Ok(mut root) = world.get_entity_mut(root) {
			root.insert(SessionUserTables(tables));
		}
	}
}
