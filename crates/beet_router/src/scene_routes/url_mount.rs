//! [`UrlMount`]: where a forwarded url space is served.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The path a forwarding route stripped before handing a request to the url
/// space answering it ([`RequestParts::mount`]), ie `/@beetmania.beet.org`
/// for [`ServeHandles`](crate::prelude::ServeHandles), so a page that url
/// space renders roots its own urls under it
/// ([`rebase_tree`](Self::rebase_tree)): its `<a href="/docs">` reaches
/// `/@beetmania.beet.org/docs`, not the host's `/docs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlMount(SmolStr);

impl UrlMount {
	/// The attributes whose value is a url a page's reader follows or fetches.
	pub const URL_ATTRIBUTES: &'static [&'static str] =
		&["href", "src", "action", "formaction", "poster"];

	/// The mount `parts` was forwarded under, `None` for a request answered
	/// where it arrived.
	pub fn of(parts: &RequestParts) -> Option<Self> {
		Some(parts.mount())
			.filter(|mount| !mount.is_empty())
			.map(|mount| Self(mount.into()))
	}

	/// The mount `path` names, ie `/@beetmania.beet.org`, `None` for an empty
	/// one.
	pub fn new(path: &str) -> Option<Self> {
		let path = path.trim_matches('/');
		(!path.is_empty()).then(|| Self(format!("/{path}").into()))
	}

	/// Forward `parts`, asked for by the url a reader sees, into the url
	/// space below this mount, as the route serving it does: `false`, and
	/// `parts` as they were, where the url is not below it.
	pub fn enter(&self, parts: &mut RequestParts) -> bool {
		let Some(below) = self.below(parts.url()) else {
			return false;
		};
		*parts.url_mut() = below;
		self.mark(parts);
		true
	}

	/// Mark `parts`, already in the url space below this mount, as forwarded
	/// under it, so what it is answered roots its own urls here.
	pub fn mark(&self, parts: &mut RequestParts) {
		parts.push_mount(self.0.trim_start_matches('/'));
	}

	/// `url`, one a reader sees, as the url space below this mount names it,
	/// `None` for one not below it.
	pub fn below(&self, url: &Url) -> Option<Url> {
		let segments = self.0.trim_start_matches('/').split('/');
		let count = segments.clone().count();
		let is_below = url.path().len() >= count
			&& url
				.path()
				.iter()
				.zip(segments)
				.all(|(segment, mounted)| segment.as_str() == mounted);
		is_below.then(|| url.clone().with_path(url.path()[count..].to_vec()))
	}

	/// The mount's path, ie `/@beetmania.beet.org`.
	pub fn as_str(&self) -> &str { &self.0 }

	/// `url` rooted under this mount when it is root relative (`/docs`), `None`
	/// for any other url (`docs`, `//cdn.example`, `https://..`) or one
	/// already below the mount, so a tree rebased twice is rebased once.
	pub fn rebase(&self, url: &str) -> Option<String> {
		let mount = self.as_str();
		let below_mount = url.strip_prefix(mount).is_some_and(|rest| {
			rest.is_empty() || rest.starts_with(['/', '?', '#'])
		});
		(url.starts_with('/') && !url.starts_with("//") && !below_mount)
			.then(|| format!("{mount}{url}"))
	}

	/// [`rebase`](Self::rebase), an address already elsewhere as it is.
	pub fn rebased(&self, url: &str) -> SmolStr {
		self.rebase(url)
			.map(Into::into)
			.unwrap_or_else(|| url.into())
	}

	/// Root the url `response` redirects to under this mount.
	pub fn rebase_response(&self, mut response: Response) -> Response {
		if let Some(Ok(location)) =
			response.parts.headers.get::<header::Location>()
			&& let Some(location) = self.rebase(&location)
		{
			response.parts.headers.set::<header::Location>(location);
		}
		response
	}

	/// Root every url attribute ([`URL_ATTRIBUTES`](Self::URL_ATTRIBUTES)) in
	/// the render tree at `root` under this mount.
	pub fn rebase_tree(&self, world: &mut World, root: Entity) {
		let rebased = world.with_state::<(
			RenderTreeQuery,
			Query<&Attributes>,
			Query<(Entity, &Attribute, &Value)>,
		), _>(|(tree, elements, attributes)| {
			tree.iter_descendants_inclusive(root)
				.filter_map(|entity| elements.get(entity).ok())
				.flat_map(|element| {
					element
						.iter()
						.filter_map(|attribute| attributes.get(attribute).ok())
				})
				.filter(|(_, key, _)| {
					Self::URL_ATTRIBUTES.contains(&key.as_str())
				})
				.filter_map(|(entity, _, value)| {
					value
						.as_str()
						.ok()
						.and_then(|url| self.rebase(url))
						.map(|url| (entity, url))
				})
				.collect::<Vec<_>>()
		});
		for (entity, url) in rebased {
			world.entity_mut(entity).insert(Value::new(url));
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A tab opened at a mounted page's own url asks for what its server was
	/// asked for.
	#[beet_core::test]
	fn enters_the_url_space_below_it() {
		let mount = UrlMount::new("/@beetmania.beet.org").unwrap();
		let mut parts = RequestParts::get("/@beetmania.beet.org/docs?page=2");
		mount.enter(&mut parts).xpect_true();
		parts.url().to_string().xpect_eq("/docs?page=2");
		UrlMount::of(&parts).xpect_eq(Some(mount.clone()));
		let mut parts = RequestParts::get("/docs");
		mount.enter(&mut parts).xpect_false();
		UrlMount::of(&parts).xpect_none();
	}

	#[beet_core::test]
	fn rebases_root_relative_urls() {
		let mut parts = RequestParts::get("/docs");
		UrlMount::of(&parts).xpect_none();
		parts.push_mount("@beetmania.beet.org");
		let mount = UrlMount::of(&parts).unwrap();
		mount
			.rebase("/docs")
			.unwrap()
			.xpect_eq("/@beetmania.beet.org/docs");
		mount.rebase("/").unwrap().xpect_eq("/@beetmania.beet.org/");
		for url in [
			"docs",
			"//cdn.example/a.js",
			"https://beetmania.beet.org/",
			"/@beetmania.beet.org",
			"/@beetmania.beet.org/docs",
			"/@beetmania.beet.org?page=2",
			"#growing",
		] {
			mount.rebase(url).xpect_none();
		}
		// a sibling sharing the mount's text is no part of it
		mount
			.rebase("/@beetmania.beet.orgs")
			.unwrap()
			.xpect_eq("/@beetmania.beet.org/@beetmania.beet.orgs");
	}
}
