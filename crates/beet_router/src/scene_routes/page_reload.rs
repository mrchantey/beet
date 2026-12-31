//! What a page activated per request does when its package reloads.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The work following the latest [`PackageReloaded`]: the render diagnostics
/// of the pages it changed, a repaint of every in-world [`Navigator`], then
/// the diagnostics an earlier one never finished.
/// A later reload replaces it and so cancels it at its next await, so a burst
/// of saves never reports the routes a later reload swapped out as errors.
/// A watched launch starts it too ([`Self::launched`]).
#[derive(Default, Resource)]
pub(crate) struct PageReloadTail {
	/// The running work, none before the first and once nothing is left.
	task: Option<AsyncTask>,
	/// The paths of each change whose pages are not all checked yet, oldest
	/// first, a watched launch's empty, which is every page: what a cancelled
	/// tail leaves to the one replacing it.
	unchecked: Vec<Vec<FwdPath>>,
}

impl PageReloadTail {
	/// Start a watched launch's first report: once its entry settles, the
	/// render diagnostics of every page, as a reload backing no page directly
	/// runs them, so the dev loop names what its launch loaded wrong, ie a tag
	/// a rename left unregistered, before any edit. A reload landing first
	/// shows and checks what it changed, then goes on with these.
	pub(crate) fn launched(world: &mut World) {
		let mut tail = world.get_resource_or_init::<Self>();
		tail.unchecked.insert(0, Vec::new());
		if tail.task.is_some() {
			return;
		}
		let task = world.run_task_local(async move |world: AsyncWorld| {
			TemplatePending::settle(&world).await;
			Self::check_rest(&world).await;
			Ok(())
		});
		world.get_resource_or_init::<Self>().task = Some(task);
	}

	/// Follow a reload that changed the files at `changed`. A pass over every
	/// page it cancels goes on after it from the pages it had left, unless the
	/// change is to every page.
	fn reloaded(world: &mut World, changed: Vec<FwdPath>) {
		if changed_routes(world, &changed).is_none() {
			let checked = world
				.query_filtered::<Entity, With<RouteFindings>>()
				.iter(world)
				.collect::<Vec<_>>();
			for route in checked {
				world.entity_mut(route).remove::<RouteFindings>();
			}
		}
		let task = world.run_task_local(async move |world: AsyncWorld| {
			// a pass over every page is long, so its change shows before it too
			let every = world
				.with(|world: &mut World| Self::latest_routes(world).is_none())
				.await;
			if every {
				Navigator::reload_all(&world)
					.await
					.ok(/* the repaint after the pass says it */);
			}
			Self::check_latest(&world).await;
			let repainted = Navigator::reload_all(&world).await;
			Self::check_rest(&world).await;
			repainted
		});
		let mut tail = world.get_resource_or_init::<Self>();
		tail.unchecked.push(changed);
		tail.task = Some(task);
	}

	/// The routes of the latest change left to check, `None` every page.
	fn latest_routes(world: &mut World) -> Option<HashSet<Entity>> {
		let changed = world
			.get_resource_or_init::<Self>()
			.unchecked
			.last()
			.cloned()
			.unwrap_or_default();
		changed_routes(world, &changed)
	}

	/// Run the diagnostics of the latest change left to check, a pass over
	/// every page checking all of them.
	async fn check_latest(world: &AsyncWorld) {
		let (routes, checked) = world
			.with(|world: &mut World| {
				let routes = Self::latest_routes(world);
				let unchecked = &world.get_resource_or_init::<Self>().unchecked;
				let first = match routes {
					Some(_) => unchecked.len().saturating_sub(1),
					None => 0,
				};
				(routes, unchecked[first..].to_vec())
			})
			.await;
		let routes = match routes {
			Some(routes) => RouteSelection::Only(routes),
			None => RouteSelection::Unchecked,
		};
		log_all_render_diagnostics(world, routes).await;
		// by value, a change latched meanwhile being another
		world
			.with(move |world: &mut World| {
				let mut tail = world.get_resource_or_init::<Self>();
				for changed in &checked {
					if let Some(idx) =
						tail.unchecked.iter().position(|other| other == changed)
					{
						tail.unchecked.remove(idx);
					}
				}
			})
			.await;
	}

	/// Run the diagnostics of every change left to check, the latest first,
	/// and end the tail.
	async fn check_rest(world: &AsyncWorld) {
		while !world.with(Self::end_if_checked).await {
			Self::check_latest(world).await;
		}
	}

	/// Whether nothing is left to check, the running work then let go.
	fn end_if_checked(world: &mut World) -> bool {
		let mut tail = world.get_resource_or_init::<Self>();
		if !tail.unchecked.is_empty() {
			return false;
		}
		if let Some(task) = tail.task.take() {
			task.detach();
		}
		true
	}
}

/// Observer: once a package has reloaded, run the render diagnostics of the
/// pages the change backs (every page when a change backs none directly, a
/// layout every page wears), so an unknown tag, dead link or unknown class an
/// edit introduced logs loudly, then repaint each in-world [`Navigator`], a
/// terminal or a browser tab's runtime, since a page is activated per request
/// and nothing holds it between requests. The repaint follows the pages'
/// diagnostics so the navigator's fresh page is the last render of each node
/// the diagnostics' builds shared, and goes before a pass over every page as
/// well, so the change shows at once.
pub(crate) fn follow_package_reload(
	ev: On<PackageReloaded>,
	mut commands: Commands,
) {
	let changed = ev.event().changed.clone();
	commands.queue(move |world: &mut World| {
		PageReloadTail::reloaded(world, changed)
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
		Navigator::reload_all(&world).await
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

	/// A launch ending after a reload has begun, its page edited as it loaded,
	/// leaves the reload its work and adds its own report after it.
	#[beet_core::test]
	async fn a_launch_follows_a_reload_begun_before_it() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let passes = Store::<usize>::default();
		let counted = passes.clone();
		world.add_observer(move |_: On<RoutesChecked>| {
			counted.set(counted.get() + 1);
		});
		world.spawn(ScenePage::new(fwd_path!("index.md")));
		PageReloadTail::reloaded(&mut world, vec![fwd_path!("index.md")]);
		PageReloadTail::launched(&mut world);
		AsyncRunner::settle_async_tasks(&mut world).await;
		// the edited page's, then every page's
		passes.get().xpect_eq(2);
		let tail = world.resource::<PageReloadTail>();
		tail.unchecked.xpect_empty();
		tail.task.is_none().xpect_true();
	}
	/// An edit to one page during the pass over every page checks that page,
	/// then the pages the pass had left: none it had checked again.
	#[cfg(all(feature = "compile", feature = "markdown"))]
	#[beet_core::test]
	async fn a_pass_goes_on_after_an_edit() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let checked = Store::<Vec<FwdPath>>::default();
		let seen = checked.clone();
		// the first page checked is edited at once
		world.add_observer(
			move |ev: On<Insert<RouteFindings>>,
			      pages: Query<&ScenePage>,
			      mut commands: Commands| {
				let Ok(page) = pages.get(ev.entity) else {
					return;
				};
				let document = page.document.clone();
				seen.push(document.clone());
				if seen.get().len() == 1 {
					commands.queue(move |world: &mut World| {
						PageReloadTail::reloaded(world, vec![document])
					});
				}
			},
		);
		test_package::load_files(&mut world, &[
			(
				"main.bsx",
				r#"<Router><RoutesFolder src="routes"/></Router>"#,
			),
			("routes/index.md", "# Home"),
			("routes/one.md", "# One"),
			("routes/two.md", "# Two"),
		])
		.await;
		PageReloadTail::launched(&mut world);
		AsyncRunner::settle_async_tasks(&mut world).await;
		let mut checked = checked.get();
		let first = checked[0].clone();
		checked[..2]
			.to_vec()
			.xpect_eq(vec![first.clone(), first.clone()]);
		checked[2..].contains(&first).xpect_false();
		checked.sort();
		checked.dedup();
		checked.len().xpect_eq(3);
		world.resource::<PageReloadTail>().unchecked.xpect_empty();
	}
}
