//! [`FollowsLinks`], an element showing a page of its own, whose links are its
//! to follow.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// On an element showing a page within its surface's own, ie a pane's: a link
/// in it goes where [`page`](Self::page) leads, and one to another page of the
/// runtime is followed here ([`FollowLink`]) rather than by the surface.
///
/// The link's nearest is the one that follows it, and the surface where none
/// is around it. A browser is told each link resolved, so its own menu opens
/// what a press would.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub struct FollowsLinks {
	/// The url of the page shown, what a link in it is relative to.
	pub page: Url,
}

/// Asks what [`FollowsLinks`] to go to a page of its runtime, or to a place in
/// the one it shows, as a link in it is followed.
#[derive(Debug, Clone, EntityEvent)]
pub struct FollowLink {
	/// What follows it.
	pub entity: Entity,
	/// Where the link leads, resolved against the page shown.
	pub url: Url,
}

/// Asks what [`FollowsLinks`] to say it shows `url`, the page it shows having
/// changed what its own url says: nothing is loaded, and nowhere is gone to.
#[derive(Debug, Clone, EntityEvent)]
pub struct ReplaceUrl {
	/// What shows the page.
	pub entity: Entity,
	/// The page's url from now.
	pub url: Url,
}

/// The page something shows is at `url` now, changed elsewhere, ie on another
/// surface showing it: nothing is loaded, and what the page reads of its url it
/// reads again.
#[derive(Debug, Clone, EntityEvent)]
pub struct UrlReplaced {
	/// What shows the page.
	pub entity: Entity,
	/// The page's url now.
	pub url: Url,
}

/// The links of a rendered tree and what follows each.
#[derive(SystemParam)]
pub struct LinkQuery<'w, 's> {
	followers: Query<'w, 's, (Entity, &'static FollowsLinks)>,
	tree: RenderTreeQuery<'w, 's>,
	elements: ElementQuery<'w, 's>,
}

impl LinkQuery<'_, '_> {
	/// The nearest around `entity` that [`FollowsLinks`] and the page it
	/// shows, `None` where the surface follows its links.
	pub fn follower_of(&self, entity: Entity) -> Option<(Entity, &Url)> {
		// most surfaces have none, whose links climb no tree
		if self.followers.is_empty() {
			return None;
		}
		self.tree
			.iter_ancestors_inclusive(entity)
			.find_map(|entity| self.followers.get(entity).ok())
			.map(|(entity, follower)| (entity, &follower.page))
	}

	/// The `href` of the link `entity` as its surface is told it, `None` for
	/// one told as written: what is no link, what no [`FollowsLinks`] is
	/// around, what names another site and what is a script.
	pub fn resolved_href(&self, entity: Entity) -> Option<String> {
		let (_, page) = self.follower_of(entity)?;
		let link = self.elements.get_as::<LinkView>(entity).ok()?;
		link.element.attribute("href")?;
		let url = Url::coerce(link.href);
		(!url.is_external() && !html_ext::is_script_address(link.href))
			.then(|| page.join(url).to_string())
	}

	/// The [`resolved_href`](Self::resolved_href) of each link under `root`,
	/// itself among them.
	pub fn resolved_hrefs(&self, root: Entity) -> HashMap<Entity, String> {
		if self.followers.is_empty() {
			return default();
		}
		self.tree
			.iter_descendants_inclusive(root)
			.filter_map(|entity| Some((entity, self.resolved_href(entity)?)))
			.collect()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// What the link `href` in a page at `/docs/intro?tab=2` is told as.
	fn resolved(href: &str) -> Option<String> {
		let mut world = World::new();
		let page = world
			.spawn(rsx! { <p><a href=href.to_string()>"there"</a></p> })
			.flush();
		world.spawn((
			FollowsLinks {
				page: Url::coerce("/docs/intro?tab=2"),
			},
			children![Portal::new(page)],
		));
		world
			.with_state::<LinkQuery, _>(|links| links.resolved_hrefs(page))
			.into_values()
			.next()
	}

	/// Each spelling of a link is read against the page it is on, through the
	/// portal showing it, and another site's is left as written.
	#[beet_core::test]
	fn resolves_against_the_page_shown() {
		for (href, expected) in [
			("next", Some("/docs/next")),
			("../blog", Some("/blog")),
			("/blog", Some("/blog")),
			("?tab=3", Some("/docs/intro?tab=3")),
			("#top", Some("/docs/intro?tab=2#top")),
			("https://example.org/x", None),
			("mailto:ada@example.org", None),
		] {
			resolved(href).as_deref().xpect_eq(expected);
		}
	}
}
