//! [`LiveSurface`], the surface a request's page is being built for.
#[cfg(feature = "std")]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(all(feature = "std", feature = "json"))]
use beet_ui::prelude::SurfaceCaller;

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

	/// Say whose `root` is, a page being built to answer a request of `parts`
	/// and `extensions`: its surface's user's ([`link`](Self::link)), else
	/// whoever asked's ([`PageCaller::of`]), as often as it is asked. A page is
	/// anyone's until then and somebody's from then on, so a later step of the
	/// same request that knows less of who made it takes nothing back.
	/// Answers whether that changed who it is for, so what was read before is
	/// being read again.
	#[cfg(feature = "std")]
	pub(crate) fn link_user(
		world: &mut World,
		parts: &RequestParts,
		extensions: &Extensions,
		root: Entity,
	) -> bool {
		#[cfg(feature = "json")]
		let held = world.get::<PageCaller>(root).cloned();
		match Self::of(extensions) {
			Some(surface) => Self::link(world, surface, root),
			#[cfg(feature = "json")]
			None => {
				Self::set_caller(world, root, PageCaller::of(parts, extensions))
			}
			#[cfg(not(feature = "json"))]
			None => {
				let _ = parts;
			}
		}
		cfg_if! {
			if #[cfg(feature = "json")] {
				world.get::<PageCaller>(root) != held.as_ref()
			} else {
				false
			}
		}
	}

	/// Give `root` to `caller` unless it is somebody's already. One tree
	/// answering every request ([`PersistentPage`]) is whoever runs this
	/// process's for as long as nobody else has asked for it, and anyone's
	/// from then on.
	#[cfg(all(feature = "std", feature = "json"))]
	fn set_caller(world: &mut World, root: Entity, caller: PageCaller) {
		let Ok(mut root) = world.get_entity_mut(root) else {
			return;
		};
		let held = root.get::<PageCaller>().cloned();
		let caller = match root.get_mut::<PersistentPage>() {
			Some(mut page) => {
				if caller != PageCaller::PACKAGE {
					page.is_shared = true;
				}
				match page.is_shared {
					true => PageCaller::ANYONE,
					false => caller,
				}
			}
			None => match held {
				Some(ref held) if held.is_proven() => return,
				_ => caller,
			},
		};
		if held.as_ref() != Some(&caller) {
			root.insert(caller);
		}
	}

	/// Link `root`, a tree built for `surface`, to it ([`UserSurfaceRef`]), so
	/// what it reads and saves is its user's, and say who it is for: who is
	/// at it ([`SurfaceCaller`]), else whoever runs this process. A page every
	/// surface shares ([`PersistentPage`]) is no one surface's, so where
	/// `surface` is one of many people's ([`ConnectedUser`]) it is marked
	/// nobody's ([`UserlessPage`]).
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
		// a surface of this machine's is whoever runs the process's, and one
		// held for somebody elsewhere theirs
		#[cfg(feature = "json")]
		let caller = surface_ref
			.get::<SurfaceCaller>()
			.map_or(PageCaller::PACKAGE, |caller| caller.0.clone().into());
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
				#[cfg(feature = "json")]
				if !is_connected {
					let root = root.id();
					Self::set_caller(world, root, caller);
				}
			}
			#[cfg(feature = "json")]
			(true, true) => {
				root.insert(UserlessPage);
			}
			#[cfg(feature = "json")]
			(true, false) => {
				let root = root.id();
				Self::set_caller(world, root, caller);
			}
			#[cfg(not(feature = "json"))]
			_ => {}
		}
	}
}
