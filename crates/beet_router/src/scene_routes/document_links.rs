//! A link to a document's file opens its page: as a [`ScenePage`] builds,
//! each `href` naming a package document its url space serves is rewritten to
//! that page's url, so one link serves an editor, which opens the file, and
//! the site, which opens the page.
//!
//! A relative link is resolved against the document that wrote it, never the
//! page's url, so `../diffs/4-the-folder-index.md` in a stop reads the same
//! served on its own page, inside a page gathering several documents, or at a
//! slug. A rooted one, ie `/designs/board.md`, is resolved against the package,
//! as an editor and a git host do.
//!
//! ```mermaid
//! flowchart TD
//!     href[an a element's href] --> rooted{starts with a slash?}
//!     rooted -->|no| writer[resolved against the folder of the document that wrote it]
//!     rooted -->|yes| package[resolved against the package]
//!     writer --> page
//!     package --> page
//!     page{a page serves the resolved document?}
//!     page -->|yes| rewritten[the href is the page's url, its fragment kept]
//!     page -->|no| kept[the href is kept as written]
//! ```
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Rewrites the links of a page's tree naming a served document to
/// that document's page (see the module docs).
#[derive(SystemParam)]
pub struct DocumentLinks<'w, 's> {
	pages: DocumentPages<'w, 's>,
	elements: ElementQueryMut<'w, 's>,
	children: Query<'w, 's, &'static Children>,
	parents: Query<'w, 's, &'static ChildOf>,
	activations: Query<'w, 's, &'static Activation>,
	transients: Query<'w, 's, &'static TransientScene>,
}

impl DocumentLinks<'_, '_> {
	/// Rewrite each link under `content`, built for `route`, whose target is
	/// a document a page of `route`'s url space serves.
	pub fn rewrite(&mut self, content: Entity, route: Entity) {
		// the url space is read once a page has a link to resolve
		let mut pages = None;
		for entity in core::iter::once(content)
			.chain(self.children.iter_descendants(content))
			.collect::<Vec<_>>()
		{
			let Some(link) = self
				.elements
				.get(entity)
				.ok()
				.and_then(|element| element.attribute_str("href"))
				.and_then(FileLink::parse)
			else {
				continue;
			};
			let Some(target) =
				self.writer(entity).and_then(|writer| link.target(writer))
			else {
				continue;
			};
			let pages = pages.get_or_insert_with(|| self.pages.pages(route));
			let Some(page) = pages.get(&target) else {
				continue;
			};
			let href = format!("{}{}", page.url(), link.suffix);
			if let Ok(mut element) = self.elements.get_mut(entity) {
				element.set_attribute("href", href);
			}
		}
	}

	/// The document that wrote `entity`: the nearest scene above it, an
	/// instance's or the page's own, keying it. Content slotted into an
	/// instance is keyed by the document slotting it, so it answers that one.
	fn writer(&self, entity: Entity) -> Option<&FwdPath> {
		let mut next = Some(entity);
		while let Some(above) = next {
			if let Ok(activation) = self.activations.get(above)
				&& activation.keys.get_file_key(entity).is_some()
			{
				return Some(&activation.path);
			}
			if let Ok(transient) = self.transients.get(above)
				&& transient.keys.get_file_key(entity).is_some()
			{
				return Some(&transient.path);
			}
			next = self.parents.get(above).map(ChildOf::parent).ok();
		}
		None
	}
}

/// An href that may name a file of the package: no scheme or host, and a
/// path before any query or fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileLink<'a> {
	/// The file, relative to the writer's folder, ie `../diffs/4.md`, or to
	/// the package where it starts with a `/`.
	path: &'a str,
	/// The query and fragment, kept on the rewritten link, ie `#items`.
	suffix: &'a str,
}

impl<'a> FileLink<'a> {
	/// The file link `href` may be, `None` for a url or a link within the
	/// page.
	fn parse(href: &'a str) -> Option<Self> {
		let split = href.find(['?', '#']).unwrap_or(href.len());
		let (path, suffix) = href.split_at(split);
		let scheme = path
			.split_once(':')
			.is_some_and(|(scheme, _)| !scheme.contains('/'));
		(!path.is_empty() && !path.starts_with("//") && !scheme)
			.then_some(Self { path, suffix })
	}

	/// The package path this link names from a document at `writer`, `None`
	/// where it climbs out of the package.
	fn target(&self, writer: &FwdPath) -> Option<FwdPath> {
		if let Some(path) = self.path.strip_prefix('/') {
			return FwdPath::new(path).ok();
		}
		// cleaned whole, so a `..` climbs the writer's folder before it is
		// refused for leaving the package
		let folder = writer.parent().unwrap_or_default();
		match folder.is_empty() {
			true => FwdPath::new(self.path),
			false => FwdPath::new(format!("{folder}/{}", self.path)),
		}
		.ok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn parses_file_links() {
		FileLink::parse("../diffs/4.md#items").xpect_eq(Some(FileLink {
			path: "../diffs/4.md",
			suffix: "#items",
		}));
		FileLink::parse("concept-diff.md").xpect_eq(Some(FileLink {
			path: "concept-diff.md",
			suffix: "",
		}));
		FileLink::parse("/designs/board.md#cards").xpect_eq(Some(FileLink {
			path: "/designs/board.md",
			suffix: "#cards",
		}));
		for href in [
			"//beetstack.dev/rooted.md",
			"#within",
			"https://beetstack.dev",
			"zed://file/home/a.rs:3",
			"mailto:a@b.c",
		] {
			FileLink::parse(href).xpect_none();
		}
	}

	#[beet_core::test]
	fn resolves_against_its_writer() {
		let writer = fwd_path!("plans/folders/reviews/4-index/1-stop.md");
		FileLink::parse("../../diffs/4.md")
			.unwrap()
			.target(&writer)
			.xpect_eq(Some(fwd_path!("plans/folders/diffs/4.md")));
		FileLink::parse("/designs/board.md")
			.unwrap()
			.target(&writer)
			.xpect_eq(Some(fwd_path!("designs/board.md")));
		FileLink::parse("../../../../../../out.md")
			.unwrap()
			.target(&writer)
			.xpect_none();
	}
}
