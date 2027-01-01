//! [`LiveSurface`], the surface a request's page is being built for.
#[cfg(feature = "std")]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(all(feature = "json", feature = "scene"))]
use beet_scene::prelude::FollowedCollection;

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

	/// Say whose `root` is, a tree built to answer a request of `parts` and
	/// `extensions`: its surface's user's ([`link`](Self::link)), else, where a
	/// server accepted it, whoever asked's ([`PageCaller`]), a page every
	/// request shares ([`PersistentPage`]) being anyone's. Said once, and what
	/// a tree built before then read as the package itself is read again.
	#[cfg(feature = "std")]
	pub(crate) fn link_user(
		world: &mut World,
		parts: &RequestParts,
		extensions: &Extensions,
		root: Entity,
	) {
		if let Some(surface) = Self::of(extensions) {
			Self::link(world, surface, root);
			return;
		}
		#[cfg(feature = "json")]
		if let Some(caller) = PageCaller::of(parts, extensions)
			&& let Ok(mut entity) = world.get_entity_mut(root)
		{
			if entity.contains::<PageCaller>() {
				return;
			}
			entity.insert(match entity.contains::<PersistentPage>() {
				true => PageCaller::ANYONE,
				false => caller,
			});
			#[cfg(feature = "scene")]
			FollowedCollection::read_below(world, root);
		}
		#[cfg(not(feature = "json"))]
		let _ = parts;
	}

	/// Link `root`, a tree built for `surface`, to it ([`UserSurfaceRef`]), so
	/// what it reads and saves is its user's. A page every surface shares
	/// ([`PersistentPage`]) is no one surface's, so where `surface` is one of
	/// many people's ([`ConnectedUser`]) it is marked nobody's
	/// ([`UserlessPage`]).
	#[cfg(feature = "std")]
	pub(crate) fn link(world: &mut World, surface: Entity, root: Entity) {
		// a surface may close while its page builds, which is then nobody's
		let Ok(surface_ref) = world.get_entity(surface) else {
			#[cfg(feature = "json")]
			if let Ok(mut root) = world.get_entity_mut(root)
				&& !root.contains::<PersistentPage>()
			{
				root.insert(UserlessPage);
			}
			return;
		};
		#[cfg(feature = "json")]
		let is_connected = surface_ref.contains::<ConnectedUser>();
		#[cfg(not(feature = "json"))]
		let is_connected = {
			let _ = surface_ref;
			false
		};
		let Ok(mut root) = world.get_entity_mut(root) else {
			return;
		};
		match (root.contains::<PersistentPage>(), is_connected) {
			(false, _) => {
				root.insert(UserSurfaceRef(surface));
			}
			#[cfg(feature = "json")]
			(true, true) => {
				root.insert(UserlessPage);
			}
			_ => {}
		}
	}
}
