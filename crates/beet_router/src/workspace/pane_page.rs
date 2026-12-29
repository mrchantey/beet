//! [`PanePage`], the page a pane is on and where its links go.
use super::open_pane::*;
use super::page_instance::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::ecs::system::SystemParam;
use bevy::math::IVec2;

/// Shows in a [`Pane`]'s [`PaneBody`] the page its [`Pane::history`] is on, as a
/// [`PageInstance`] does, and follows a link in it there: the pane alone goes
/// to the page, which joins its history.
///
/// ```bsx
/// <PaneBody {PanePage}/>
/// ```
///
/// A link to a place in the page shown scrolls to it, and one the runtime
/// serves no page for says so and goes nowhere. Each page is left scrolled
/// where it was and is there again as the pane goes back to it.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime, ReachesHosts)]
#[require(PageInstance, PageScrolls, ScrollPosition)]
pub struct PanePage;

/// A page holding one shows any page of its site, whose browser keeps it to the
/// hosts of the page it loaded.
impl ReachesHosts for PanePage {
	fn hosts(&self) -> ReachedHosts { ReachedHosts::Any }
}

/// A page holding one boots its runtime at once, which builds the page shown.
impl NeedsRuntime for PanePage {}

/// Where a [`PanePage`] was scrolled to on each page of its pane's history, on
/// its own surface alone, whose units they are.
#[derive(Debug, Default, Clone, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct PageScrolls {
	/// The entry it is on, a [`PaneEntry::id`].
	entry: Tid,
	/// Where each entry shown here was left.
	left: HashMap<Tid, IVec2>,
	/// Whether the page of that entry is still to arrive, its scroll another's.
	is_arriving: bool,
}

/// The link a [`PanePage`] is asking its runtime for, the last followed.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct AskedLink(Url);

impl PageScrolls {
	/// Goes to the page `history` is on from one scrolled to `offset`, letting go
	/// of where any page no longer in it was left.
	fn go(&mut self, history: &History<PaneEntry>, offset: IVec2) {
		if !core::mem::replace(&mut self.is_arriving, true) {
			self.left.insert(self.entry, offset);
		}
		self.left.retain(|id, _| {
			history.entries.iter().any(|entry| entry.id == *id)
		});
		self.entry =
			history.current().map(|entry| entry.id).unwrap_or_default();
	}
}

/// The page a [`PanePage`] shows and what says so of it, whose url changes in
/// place as the page's own state does, none of it built again.
#[derive(QueryData)]
#[query_data(mutable)]
pub(super) struct PanePageUrl {
	instance: &'static mut PageInstance,
	asked: &'static mut AskedPage,
	follows: &'static mut FollowsLinks,
	shown: &'static ShownEntry,
}

impl PanePageUrlItem<'_, '_> {
	/// Says the page shown is at `page`, below `mount`, and answers its url.
	fn set(&mut self, page: &SmolStr, mount: Option<&UrlMount>) -> Url {
		let url = PanePage::url(page, mount);
		self.instance.route = Some(page.clone());
		// all of one page, so none of them has it built again
		self.asked.route = Some(page.clone());
		self.follows.page = url.clone();
		url
	}
}

impl PanePage {
	/// System: shows each the page its pane is on, as the pane goes elsewhere. A
	/// page whose url changed where it is, ie edited on another surface, stays
	/// and reads it again ([`UrlReplaced`]).
	pub(super) fn show(
		mut pages: Query<
			(Entity, &mut PageScrolls, &ScrollPosition),
			With<Self>,
		>,
		mut urls: ParamSet<(Query<&mut PageInstance>, Query<PanePageUrl>)>,
		panes: PaneQuery,
		mounts: MountQuery,
		mut commands: Commands,
	) {
		for (entity, mut scrolls, scroll) in pages.iter_mut() {
			let Some(pane) =
				panes.pane_of(entity).and_then(|pane| panes.get(pane))
			else {
				continue;
			};
			let entry = pane.history.current();
			let id = entry.map(|entry| entry.id).unwrap_or_default();
			let Ok(route) =
				urls.p0().get(entity).map(|instance| instance.route.clone())
			else {
				continue;
			};
			let is_there = scrolls.entry == id;
			if is_there && route.as_ref() == pane.page() {
				continue;
			}
			if is_there
				&& let Some(entry) = entry
				&& route
					.is_some_and(|route| entry.is_on(&Url::from_root(route)))
				&& let Ok(mut page) = urls.p1().get_mut(entity)
				&& page.shown.0 == id
			{
				let url = page.set(&entry.page, mounts.of(entity));
				commands.trigger(UrlReplaced { entity, url });
				continue;
			}
			if !is_there {
				// a link followed before the pane went elsewhere leads nowhere
				commands.entity(entity).try_remove::<AskedLink>();
			}
			scrolls.go(&pane.history, scroll.offset);
			let mut instances = urls.p0();
			let Ok(mut instance) = instances.get_mut(entity) else {
				continue;
			};
			match instance.route.as_ref() == pane.page() {
				// the page is there already
				true => {
					commands.entity(entity).try_insert((
						ShownEntry(id),
						ScrollPosition::default(),
					));
				}
				false => instance.route = pane.page().cloned(),
			}
		}
	}

	/// Observer: a page there is what its links are relative to, shown from its
	/// top until [`settle`](Self::settle) scrolls it.
	pub(super) fn arrive(
		ev: On<PageShown>,
		mut pages: Query<
			(&PageInstance, &PageScrolls, &mut ScrollPosition),
			With<Self>,
		>,
		mounts: MountQuery,
		mut commands: Commands,
	) {
		let Ok((instance, scrolls, mut scroll)) = pages.get_mut(ev.entity)
		else {
			return;
		};
		scroll.offset = IVec2::ZERO;
		match &instance.route {
			Some(route) => {
				commands.entity(ev.entity).try_insert((
					FollowsLinks {
						page: Self::url(route, mounts.of(ev.entity)),
					},
					ShownEntry(scrolls.entry),
				));
			}
			None => {
				commands
					.entity(ev.entity)
					.try_remove::<(FollowsLinks, ShownEntry)>();
			}
		}
	}

	/// System: scrolls each page just arrived to where it was left, else to the
	/// place its url names, once nothing in it is loading, before which there is
	/// less of it to scroll. One its user has scrolled by then stays there.
	pub(super) fn settle(
		mut pages: Query<
			(
				Entity,
				&FollowsLinks,
				&ShownEntry,
				&mut PageScrolls,
				&mut ScrollPosition,
			),
			With<Self>,
		>,
		loading: Query<(), With<Loading>>,
		tree: RenderTreeQuery,
		mut places: PlaceQuery,
	) {
		for (entity, follows, shown, mut scrolls, mut scroll) in
			pages.iter_mut()
		{
			if !scrolls.is_arriving
				|| scrolls.entry != shown.0
				|| tree
					.iter_descendants_inclusive(entity)
					.any(|entity| loading.contains(entity))
			{
				continue;
			}
			scrolls.is_arriving = false;
			if scroll.offset != IVec2::ZERO {
				continue;
			}
			match scrolls.left.get(&scrolls.entry) {
				Some(left) => scroll.offset = *left,
				None => places.scroll_to(entity, &follows.page),
			}
		}
	}

	/// Observer: a link in the page is followed in its pane, whose user stays
	/// with it unless they have moved on as it was asked for. What one no longer
	/// wanted started all the same has a pane of its own.
	///
	/// # Errors
	/// Errors where the runtime leads to no page there.
	pub(super) fn follow(
		ev: On<FollowLink>,
		mut pages: Query<
			(&FollowsLinks, &mut ScrollPosition, Option<&AskedLink>),
			With<Self>,
		>,
		panes: PaneQuery,
		surfaces: SurfaceQuery,
		mounts: MountQuery,
		leases: LeaseQuery,
		focus: SurfaceFocus,
		mut places: PlaceQuery,
		mut commands: Commands,
	) -> Result {
		let FollowLink { entity, url } = ev.event().clone();
		let Ok((shown, mut scroll, asked)) = pages.get_mut(entity) else {
			return OK;
		};
		// a place in the page shown, its top where the link names none
		if url.path_and_query() == shown.page.path_and_query() {
			commands.entity(entity).try_remove::<AskedLink>();
			match url.fragment() {
				Some(_) => places.scroll_to(entity, &url),
				None => scroll.offset = IVec2::ZERO,
			}
			return OK;
		}
		let link = AskedLink(url.clone());
		// pressed twice, it is asked once
		if asked == Some(&link) {
			return OK;
		}
		let Some((pane, container)) = panes
			.pane_of(entity)
			.and_then(|pane| Some((pane, panes.container_of(pane)?)))
		else {
			return OK;
		};
		let route = match mounts.of(entity) {
			Some(mount) => mount.below(&url).ok_or_else(|| {
				bevyhow!(
					"{url} is outside the url space served below `{}`",
					mount.as_str()
				)
			})?,
			None => url,
		};
		let surface = surfaces.surface_of(entity);
		let caller = leases.caller(entity);
		let mut asked = AskedFrom::new(
			OpenedBy::Link,
			OpenPlace::Onward(pane),
			&panes,
			focus.of(entity),
		);
		commands.entity(entity).try_insert(link.clone());
		commands.queue(move |world: &mut World| {
			// a task of the world, since the pane may close as it is asked
			world.run_async_local(async move |world: AsyncWorld| -> Result {
				let opened = OpenedPage::ask(
					&world.entity(container),
					surface,
					caller,
					route.to_string().into(),
					OpenedBy::Link,
					None,
				)
				.await;
				world
					.with(move |world: &mut World| -> Result {
						// its user has since followed another, or gone back
						asked.is_superseded =
							world.get::<AskedLink>(entity) != Some(&link);
						if !asked.is_superseded {
							world.entity_mut(entity).remove::<AskedLink>();
						}
						let opened = opened?;
						if asked.is_superseded && !opened.is_started()
							|| world.get_entity(container).is_err()
						{
							return OK;
						}
						opened.land(world, container, asked)
					})
					.await
			});
		});
		OK
	}

	/// Observer: the page's own url is its pane's entry, what the page keeps
	/// there found on the next launch, and the page is as it was.
	pub(super) fn replace_url(
		ev: On<ReplaceUrl>,
		mut pages: Query<PanePageUrl, With<Self>>,
		panes: PaneQuery,
		mounts: MountQuery,
		mut commands: Commands,
	) {
		let Ok(mut shown) = pages.get_mut(ev.entity) else {
			return;
		};
		let id = shown.shown.0;
		// its pane may have gone on since the page asked
		let Some(pane) = panes.pane_of(ev.entity).filter(|pane| {
			panes
				.get(*pane)
				.and_then(|pane| pane.history.current())
				.is_some_and(|entry| entry.id == id)
		}) else {
			return;
		};
		let mount = mounts.of(ev.entity);
		let page = mount
			.and_then(|mount| mount.below(&ev.url))
			.unwrap_or_else(|| ev.url.clone())
			.to_string()
			.xmap(SmolStr::from);
		shown.set(&page, mount);
		commands.entity(pane).queue_silenced(
			move |mut entity: EntityWorldMut| {
				if let Some(mut pane) = entity.get_mut::<Pane>()
					&& let Some(entry) = pane
						.history
						.current_mut()
						.filter(|entry| entry.id == id)
				{
					entry.page = page;
				}
			},
		);
	}

	/// The url of the page `route` names, as a reader of a site below `mount`
	/// sees it.
	fn url(route: &str, mount: Option<&UrlMount>) -> Url {
		let url = Url::from_root(route);
		mount
			.and_then(|mount| mount.rebase(&url.to_string()))
			.map(Url::from)
			.unwrap_or(url)
	}
}

/// The places within a page a url names by its fragment.
#[derive(SystemParam)]
pub(super) struct PlaceQuery<'w, 's> {
	tree: RenderTreeQuery<'w, 's>,
	elements: ElementQueryMut<'w, 's>,
	commands: Commands<'w, 's>,
}

impl PlaceQuery<'_, '_> {
	/// Scrolls the page on `entity` to the place `url` names, nowhere where it
	/// names none the page has.
	fn scroll_to(&mut self, entity: Entity, url: &Url) {
		if let Some(place) = url
			.fragment()
			.and_then(|id| self.tree.find_by_id(entity, id, &self.elements))
		{
			self.commands.entity(place).try_insert(ScrollToElement);
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Where each page was left stays with it as the oldest go and as the page
	/// rewrites its own url, and goes with the pages a link goes in place of,
	/// though it leads to one of them.
	#[beet_core::test]
	fn keeps_where_each_page_was_left() {
		let offset = |down| IVec2::new(0, down);
		let mut history = History::default();
		let mut scrolls = PageScrolls::default();
		let go = |scrolls: &mut PageScrolls,
		          history: &History<PaneEntry>,
		          down: i32| {
			scrolls.go(history, offset(down));
			scrolls.is_arriving = false;
			let mut left =
				scrolls.left.values().map(|left| left.y).collect::<Vec<_>>();
			left.sort();
			left
		};
		for page in 0..History::<PaneEntry>::LIMIT {
			history.push(PaneEntry::new(format!("page/{page}"), ""));
		}
		go(&mut scrolls, &history, 0).xpect_eq(Vec::<i32>::new());
		history.push(PaneEntry::new("next", ""));
		go(&mut scrolls, &history, 7).xpect_eq(vec![7]);
		// its own url rewritten, which is no other page
		history.current_mut().unwrap().page = "next?tab=2".into();
		history.back();
		go(&mut scrolls, &history, 9).xpect_eq(vec![7, 9]);
		// the same page followed anew in place of the one ahead
		history.push(PaneEntry::new("next?tab=2", ""));
		go(&mut scrolls, &history, 11).xpect_eq(vec![11]);
	}
}
