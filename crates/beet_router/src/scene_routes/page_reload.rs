//! What a page activated per request does when its package reloads.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The work following the latest [`PackageReloaded`]: the render diagnostics
/// of the pages it changed, then a repaint of every in-world [`Navigator`].
/// A later reload replaces it and so cancels it at its next await, so a burst
/// of saves never reports the routes a later reload swapped out as errors.
/// A watched launch starts it too ([`Self::launched`]).
#[derive(Default, Resource)]
pub(crate) struct PageReloadTail(Option<AsyncTask>);

impl PageReloadTail {
	/// Start a watched launch's first report: once its entry settles, the
	/// render diagnostics of every page, as a reload backing no page directly
	/// runs them, so the dev loop names what its launch loaded wrong, ie a tag
	/// a rename left unregistered, before any edit. A reload landing first
	/// replaces it.
	pub(crate) fn launched(world: &mut World) {
		let tail = world.run_task_local(async move |world: AsyncWorld| {
			TemplatePending::settle(&world).await;
			log_all_render_diagnostics(&world, None).await;
			Ok(())
		});
		world.get_resource_or_init::<Self>().0 = Some(tail);
	}
}

/// Observer: once a package has reloaded, run the render diagnostics of the
/// pages the change backs (every page when a change backs none directly, a
/// layout every page wears), so an unknown tag, dead link or unknown class an
/// edit introduced logs loudly, then repaint each in-world [`Navigator`], a
/// terminal or a browser tab's runtime, since a page is activated per request
/// and nothing holds it between requests. The repaint goes last so the
/// navigator's fresh page is the last render of each node the diagnostics'
/// builds shared.
pub(crate) fn follow_package_reload(
	ev: On<PackageReloaded>,
	mut commands: Commands,
) {
	let changed = ev.event().changed.clone();
	commands.queue(move |world: &mut World| {
		let tail = world.run_task_local(async move |world: AsyncWorld| {
			let routes = world
				.with(move |world: &mut World| changed_routes(world, &changed))
				.await;
			log_all_render_diagnostics(&world, routes).await;
			let navigators = world.with(Navigator::all_in_world).await;
			for navigator in navigators {
				Navigator::reload(world.entity(navigator)).await?;
			}
			Ok(())
		});
		world.get_resource_or_init::<PageReloadTail>().0 = Some(tail);
	});
}

/// The [`ScenePage`] routes serving exactly the `changed` package paths,
/// `None` (every page) when any change backs no page directly or nothing
/// specific changed.
fn changed_routes(
	world: &mut World,
	changed: &[FwdPath],
) -> Option<HashSet<Entity>> {
	if changed.is_empty() {
		return None;
	}
	let by_document = world
		.with_state::<Query<(Entity, &ScenePage), Without<Retired>>, _>(
			|routes| {
				routes
					.iter()
					.map(|(entity, page)| (page.document.clone(), entity))
					.collect::<HashMap<_, _>>()
			},
		);
	changed
		.iter()
		.map(|path| by_document.get(path).copied())
		.collect()
}
