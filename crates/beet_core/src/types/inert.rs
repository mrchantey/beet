//! [`Inert`]: a subtree that renders but does not behave, and
//! [`RequestHost`]: an inert tree whose host answers real requests.
use crate::prelude::*;

/// Stops this entity's subtree behaving while it still renders, HTML's word
/// for it: resolved by ancestry, so one world holds an inert subtree beside
/// running ones.
///
/// It gates the ways an action starts unasked, each asking
/// `AncestorQuery<(), With<Inert>>::contains` and nothing else: the load verb
/// (`CallOnReady`), the start verb (`CallOnStart`) and an input event reaching
/// a handler (a `bx:event:<event>` script). An explicit call still runs, since it
/// is deliberate. A plain system is not reached and keeps running unless it
/// filters on the marker.
///
/// A render only build inserts it on its root (`check`, `export-pdf`), as do
/// a fetch host (a Worker, a service worker) beside [`RequestHost`], and the
/// scene editor on the preview it takes input on as selection.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = CorePlugin::world();
/// let root = world.spawn(Inert).id();
/// let child = world.spawn(ChildOf(root)).id();
/// world
/// 	.run_system_once(move |inert: AncestorQuery<(), With<Inert>>| {
/// 		inert.contains(child)
/// 	})
/// 	.unwrap()
/// 	.xpect_true();
/// Inert::holds(&world, child).xpect_true();
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Inert;

impl Inert {
	/// Whether `entity` or an ancestor is [`Inert`], the check for code
	/// holding the [`World`] rather than a system's [`AncestorQuery`], ie a
	/// hook's queued command claiming hardware.
	pub fn holds(world: &World, entity: Entity) -> bool {
		AncestorQuery::world_lineage(world, entity)
			.into_iter()
			.any(|entity| world.get::<Inert>(entity).is_some())
	}
}

/// Marks an [`Inert`] tree whose host answers real requests itself, a
/// Cloudflare Worker or a browser's service worker: nothing in it starts
/// unasked, its declared servers staying down since the host is the server,
/// yet what a request does as it is answered is live, ie the analytics event
/// it records. An export or a check rendering the same tree carries
/// [`Inert`] alone, so its requests leave no trace.
///
/// A request-time effect asks for the nearest inert ancestor that is no
/// host, `AncestorQuery<(), (With<Inert>, Without<RequestHost>)>`, so an
/// inert subtree beneath a host (an editor's preview) stays silent.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RequestHost;
