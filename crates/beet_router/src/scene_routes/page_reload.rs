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

/// Observer: a package that failed to reload, or that reloads again after it
/// did, repaints each in-world [`Navigator`], its page then saying so or no
/// longer ([`ReloadFailure`]). A browser asks again of itself, its server
/// telling it the store changed.
pub(crate) fn show_reload_failure(
	_ev: On<Insert<ReloadFailure>>,
	mut commands: Commands,
) {
	commands.queue(repaint_navigators);
}

/// Observer: see [`show_reload_failure`].
pub(crate) fn clear_reload_failure(
	_ev: On<Remove<ReloadFailure>>,
	mut commands: Commands,
) {
	commands.queue(repaint_navigators);
}

/// Repaint every in-world [`Navigator`].
fn repaint_navigators(world: &mut World) {
	world.run_async_local(async move |world: AsyncWorld| {
		for navigator in world.with(Navigator::all_in_world).await {
			Navigator::reload(world.entity(navigator)).await?;
		}
		Ok(())
	});
}

/// The page routes serving exactly the `changed` package paths, a
/// [`ScenePage`]'s document or one of a [`FolderPage`]'s, `None` (every page)
/// when any change backs no page directly or nothing specific changed.
fn changed_routes(
	world: &mut World,
	changed: &[FwdPath],
) -> Option<HashSet<Entity>> {
	if changed.is_empty() {
		return None;
	}
	// a document may back several pages, ie its own and its folder's
	let mut by_document = HashMap::<FwdPath, Vec<Entity>>::default();
	world.with_state::<Query<
		(Entity, Option<&ScenePage>, Option<&FolderPage>),
		(Or<(With<ScenePage>, With<FolderPage>)>, Without<Retired>),
	>, _>(|routes| {
		for (entity, page, folder) in routes.iter() {
			let documents = page
				.map(|page| &page.document)
				.into_iter()
				.chain(folder.into_iter().flat_map(|folder| &folder.documents));
			for document in documents {
				by_document
					.entry(document.clone())
					.or_default()
					.push(entity);
			}
		}
	});
	let mut routes = HashSet::default();
	for path in changed {
		routes.extend(by_document.get(path)?);
	}
	Some(routes)
}

#[cfg(test)]
mod test {
	use super::*;

	/// A change to one of a gathered folder's documents narrows the pass to
	/// the pages serving it, its own and its folder's, and a change backing
	/// no page widens it to every page.
	#[beet_core::test]
	fn narrows_to_the_pages_serving_a_change() {
		let mut world = World::new();
		let stop = world
			.spawn(ScenePage::new(fwd_path!("review/1-stop.md")))
			.id();
		let folder = world
			.spawn(FolderPage::new([
				fwd_path!("review/1-stop.md"),
				fwd_path!("review/2-reply.md"),
			]))
			.id();
		world.spawn(ScenePage::new(fwd_path!("index.md")));

		changed_routes(&mut world, &[fwd_path!("review/2-reply.md")])
			.xpect_eq(Some(HashSet::from_iter([folder])));
		changed_routes(&mut world, &[fwd_path!("review/1-stop.md")])
			.xpect_eq(Some(HashSet::from_iter([stop, folder])));
		changed_routes(&mut world, &[
			fwd_path!("review/2-reply.md"),
			fwd_path!("templates/Layout.bsx"),
		])
		.xpect_none();
		changed_routes(&mut world, &[]).xpect_none();
	}
}
