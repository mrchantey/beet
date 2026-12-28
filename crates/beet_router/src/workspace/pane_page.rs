//! [`PanePage`], the page a pane is on and where its links go.
use super::open_pane::*;
use super::page_instance::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;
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
#[reflect(Component, Default, NeedsRuntime)]
#[require(PageInstance, PageScrolls, ScrollPosition)]
pub struct PanePage;

/// A page holding one boots its runtime at once, which builds the page shown.
impl NeedsRuntime for PanePage {}

/// Where a [`PanePage`] was scrolled to on each page of its pane's history, on
/// its own surface alone, whose units they are.
#[derive(Debug, Default, Clone, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct PageScrolls {
	/// The history as last shown.
	history: History<PaneEntry>,
	/// Where each of its entries was left, `None` for one not shown here yet.
	left: Vec<Option<IVec2>>,
	/// Whether the page shown is still to arrive, its scroll another's.
	is_arriving: bool,
}

/// The link a [`PanePage`] is asking its runtime for, the last followed.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct AskedLink(Url);

impl PageScrolls {
	/// Shows `history` in place of the one last shown, whose page is scrolled
	/// to `offset`, keeping where each entry they share was left. Answers whether
	/// the pane went anywhere, which its page rewriting its own url is not.
	fn show(&mut self, history: History<PaneEntry>, offset: IVec2) -> bool {
		if !self.is_arriving
			&& let Some(left) =
				self.left.get_mut(self.history.position as usize)
		{
			*left = Some(offset);
		}
		let last = core::mem::replace(&mut self.history, history);
		// one edited where it stands, ie its page's own url
		let shown = self.history.position as usize;
		let is_edited = last.position == self.history.position
			&& last.entries.len() == self.history.entries.len()
			&& last
				.entries
				.iter()
				.zip(&self.history.entries)
				.enumerate()
				.all(|(idx, (last, entry))| {
					last == entry
						|| (idx == shown
							&& last.url().path() == entry.url().path())
				});
		if !is_edited {
			// past the limit the oldest went
			let gone = self
				.history
				.entries
				.first()
				.and_then(|first| {
					last.entries.iter().position(|entry| entry == first)
				})
				.unwrap_or_default();
			let shared = last.entries[gone..]
				.iter()
				.zip(&self.history.entries)
				.take_while(|(last, entry)| last == entry)
				.count();
			self.left.drain(..gone);
			self.left.truncate(shared);
		}
		self.left.resize(self.history.entries.len(), None);
		!is_edited
	}

	/// Lets go of where any page ahead of the one shown was left, which a link
	/// followed from here goes in place of.
	fn forget_ahead(&mut self) {
		let ahead = self.history.position as usize + 1;
		self.left
			.iter_mut()
			.skip(ahead)
			.for_each(|left| *left = None);
	}
}

impl PanePage {
	/// System: shows each the page its pane is on, as the pane goes elsewhere.
	pub(super) fn show(
		mut pages: Query<
			(Entity, &mut PageInstance, &mut PageScrolls, &ScrollPosition),
			With<Self>,
		>,
		panes: PaneQuery,
		mut commands: Commands,
	) {
		for (entity, mut instance, mut scrolls, scroll) in pages.iter_mut() {
			let Some(pane) =
				panes.pane_of(entity).and_then(|pane| panes.get(pane))
			else {
				continue;
			};
			if scrolls.history == pane.history {
				continue;
			}
			if scrolls.show(pane.history.clone(), scroll.offset) {
				// a link followed before the pane went elsewhere leads nowhere
				commands.entity(entity).try_remove::<AskedLink>();
			}
			let route = pane.page().cloned();
			if instance.route != route {
				scrolls.is_arriving = true;
				instance.route = route;
			}
		}
	}

	/// Observer: a page there is what its links are relative to, shown from its
	/// top until [`settle`](Self::settle) scrolls it.
	pub(super) fn arrive(
		ev: On<PageShown>,
		mut pages: Query<(&PageInstance, &mut ScrollPosition), With<Self>>,
		mut commands: Commands,
	) {
		let Ok((instance, mut scroll)) = pages.get_mut(ev.entity) else {
			return;
		};
		scroll.offset = IVec2::ZERO;
		match &instance.route {
			Some(route) => {
				commands.entity(ev.entity).try_insert(FollowsLinks {
					page: Self::url(route),
				});
			}
			None => {
				commands.entity(ev.entity).try_remove::<FollowsLinks>();
			}
		}
	}

	/// System: scrolls each page just arrived to where it was left, else to the
	/// place its url names, once nothing in it is loading, before which there is
	/// less of it to scroll. One its user has scrolled by then stays there.
	pub(super) fn settle(
		mut pages: Query<
			(Entity, &FollowsLinks, &mut PageScrolls, &mut ScrollPosition),
			With<Self>,
		>,
		loading: Query<(), With<Loading>>,
		tree: RenderTreeQuery,
		elements: ElementQueryMut,
		mut commands: Commands,
	) {
		for (entity, follows, mut scrolls, mut scroll) in pages.iter_mut() {
			if !scrolls.is_arriving
				|| scrolls
					.history
					.current()
					.is_none_or(|entry| entry.url() != follows.page)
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
			let position = scrolls.history.position as usize;
			match scrolls.left.get(position).copied().flatten() {
				Some(left) => scroll.offset = left,
				None => {
					if let Some(place) = follows
						.page
						.fragment()
						.and_then(|id| tree.find_by_id(entity, id, &elements))
					{
						commands.entity(place).try_insert(ScrollToElement);
					}
				}
			}
		}
	}

	/// Observer: a link in the page is followed in its pane, whose user stays
	/// with it unless they have moved on as it was asked for.
	///
	/// # Errors
	/// Errors where the runtime leads to no page there.
	pub(super) fn follow(
		ev: On<FollowLink>,
		mut pages: Query<(&FollowsLinks, &mut ScrollPosition), With<Self>>,
		panes: PaneQuery,
		tree: RenderTreeQuery,
		elements: ElementQueryMut,
		surfaces: SurfaceQuery,
		leases: LeaseQuery,
		focus: SurfaceFocus,
		mut commands: Commands,
	) {
		let FollowLink { entity, url } = ev.event().clone();
		let Ok((shown, mut scroll)) = pages.get_mut(entity) else {
			return;
		};
		// a place in the page shown, its top where the link names none
		if url.path_and_query() == shown.page.path_and_query() {
			commands.entity(entity).try_remove::<AskedLink>();
			match url.fragment() {
				Some(id) => {
					if let Some(place) = tree.find_by_id(entity, id, &elements)
					{
						commands.entity(place).try_insert(ScrollToElement);
					}
				}
				None => scroll.offset = IVec2::ZERO,
			}
			return;
		}
		let Some(pane) = panes.pane_of(entity) else {
			return;
		};
		let surface = surfaces.surface_of(entity);
		let caller = leases.caller(entity);
		let focused = focus.of(entity);
		commands.entity(entity).try_insert(AskedLink(url.clone()));
		commands.queue(move |world: &mut World| {
			// a task of the world, since the pane may close as it is asked
			world.run_async_local(async move |world: AsyncWorld| -> Result {
				let page = world.entity(entity);
				let opened = OpenedPage::ask(
					&page,
					surface,
					caller,
					url.to_string().into(),
					OpenedBy::Link,
					None,
				)
				.await?;
				world
					.with(move |world: &mut World| {
						// its user has since followed another, or gone back
						if world.get::<AskedLink>(entity)
							!= Some(&AskedLink(url))
						{
							return;
						}
						world.entity_mut(entity).remove::<AskedLink>();
						let Some(mut pane_ref) = world.get_mut::<Pane>(pane)
						else {
							return;
						};
						pane_ref.history.push(opened.entry);
						if let Some(mut scrolls) =
							world.get_mut::<PageScrolls>(entity)
						{
							scrolls.forget_ahead();
						}
						let has_left =
							world.with_state::<SurfaceFocus, _>(|focus| {
								focus.has_left(entity, focused)
							});
						if !has_left {
							world.entity_mut(pane).insert(FocusPane);
						}
					})
					.await;
				OK
			});
		});
	}

	/// Observer: the page's own url is its pane's entry, what the page keeps
	/// there found on the next launch, and the page is as it was.
	pub(super) fn replace_url(
		ev: On<ReplaceUrl>,
		mut pages: Query<
			(
				&mut PageInstance,
				&mut PageScrolls,
				&mut FollowsLinks,
				&mut AskedPage,
			),
			With<Self>,
		>,
		panes: PaneQuery,
		mut commands: Commands,
	) {
		let Ok((mut instance, mut scrolls, mut follows, mut asked)) =
			pages.get_mut(ev.entity)
		else {
			return;
		};
		let Some(pane) = panes.pane_of(ev.entity) else {
			return;
		};
		let page = SmolStr::from(ev.url.to_string());
		// its pane may have gone on since the page asked
		let Some(entry) = scrolls
			.history
			.current_mut()
			.filter(|entry| entry.url() == follows.page)
		else {
			return;
		};
		let last = core::mem::replace(&mut entry.page, page.clone());
		// all of one page, so none of them has it built again
		instance.route = Some(page.clone());
		asked.route = Some(page.clone());
		follows.page = ev.url.clone();
		commands.entity(pane).queue_silenced(
			move |mut entity: EntityWorldMut| {
				if let Some(mut pane) = entity.get_mut::<Pane>()
					&& pane.page() == Some(&last)
					&& let Some(entry) = pane.history.current_mut()
				{
					entry.page = page;
				}
			},
		);
	}

	/// The url of the page `route` names.
	pub(super) fn url(route: &str) -> Url {
		Url::coerce(route).with_rooted(true)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The pages named `pages`, at the last.
	fn history(pages: impl IntoIterator<Item = usize>) -> History<PaneEntry> {
		let mut history = History::default();
		for page in pages {
			history.push(PaneEntry {
				page: format!("page/{page}").into(),
				..default()
			});
		}
		history
	}

	/// Where each page was left stays with it as the oldest go and as the page
	/// rewrites its own url, and goes with the pages a link goes in place of.
	#[beet_core::test]
	fn keeps_where_each_page_was_left() {
		let left = |scrolls: &PageScrolls| {
			scrolls
				.left
				.iter()
				.flatten()
				.map(|offset| offset.y)
				.collect::<Vec<_>>()
		};
		let offset = |down| IVec2::new(0, down);
		let mut scrolls = PageScrolls::default();
		let limit = History::<PaneEntry>::LIMIT;
		scrolls.show(history(0..limit - 1), IVec2::ZERO);
		scrolls.show(history(0..limit), offset(7));
		scrolls.show(history(0..limit + 1), offset(8));
		left(&scrolls).xpect_eq(vec![7, 8]);
		scrolls.left[limit - 3].xpect_eq(Some(offset(7)));
		// its own url rewritten, which is no other page
		let mut edited = scrolls.history.clone();
		edited.back();
		scrolls.show(edited.clone(), offset(9));
		edited.current_mut().unwrap().page =
			format!("page/{}?tab=2", limit - 1).into();
		scrolls.show(edited.clone(), offset(10));
		left(&scrolls).xpect_eq(vec![7, 10, 9]);
		// another in place of the one ahead
		edited.push(PaneEntry::default());
		scrolls.show(edited, offset(11));
		left(&scrolls).xpect_eq(vec![7, 11]);
	}
}
