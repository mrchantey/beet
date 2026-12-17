//! The generated listing of documents in folders, read off the package
//! record with no document fetched.
//!
//! [`FolderIndex`] is the listing half of frontmatter driven content: a blog
//! index is a `<FolderIndex sort="order desc"/>` rather than a hand-kept list
//! that drifts from the posts it points at, and a homepage lists several
//! folders at once, its picks pinned first.
//!
//! ```mermaid
//! flowchart TD
//!     scenes[the package record's documents, each with its frontmatter] --> pins[the pinned documents, as written]
//!     scenes --> folders[each listed folder's documents, interspersed by the sort]
//!     pins --> list[pins first, a document listed once, capped at the limit]
//!     folders --> list
//!     list --> entry[an entry per document, linked to its page or out]
//! ```
//!
//! A folder's documents are those directly in it and the index of each folder
//! directly in it, so `routes/` lists `about.md` and `blog/index.bsx`, never
//! its own `index.md`, which is the listing itself. A document has a page when
//! a [`RoutesFolder`](crate::prelude::RoutesFolder) serves it ([`DocumentPages`]),
//! and an entry links to it there, else to the document's `link_url`,
//! `video_url` or `image_url`, the first it declares.
//!
//! # Cards
//!
//! With an `item` document each entry is an [`Instance`] of it, a card the
//! author writes. The entry's frontmatter components land on the instance
//! ([`FrontmatterMirror::insert_into`]), so the card reads them as a page
//! reads its own, by type through the reserved `$entity:Instance/` place:
//! `$entity:Instance/DocMeta.title`, `$entity:Instance/DateRange.start`. A
//! document declaring no title is given one from its file, as the default
//! entry heads it, and a component an entry lacks reads as nothing.
//!
//! What the listing computes rather than the document declares lands beside
//! them as a [`FolderEntry`]: `$entity:Instance/FolderEntry.href`, `.number`,
//! `.thumbnail` and `.dates`.
//!
//! ```text
//! <!-- templates/Card.bsx -->
//! <article class="card-outlined">
//! 	<img src=$entity:Instance/FolderEntry.thumbnail alt=$entity:Instance/DocMeta.title/>
//! 	<h3><a href=$entity:Instance/FolderEntry.href>{$entity:Instance/DocMeta.title}</a></h3>
//! </article>
//!
//! <!-- a page -->
//! <FolderIndex folders=["routes/presentations"] item="templates/Card.bsx"/>
//! ```

use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::reflect::TypeRegistry;

/// Documents in folders of the package, rendered as a linked index: a
/// numbered heading, an `AUTHOR · DATE` eyebrow, the document's thumbnail and
/// its description (see the module docs).
///
/// Pins come first in the order written, then every listed folder's
/// documents, interspersed and ordered by `sort`. A document listed twice,
/// pinned and in a folder or in two folders, appears once at its first
/// place unless `allow_duplicates` is set, and `limit` caps the whole list,
/// pins included. A folder lists only documents declaring a [`DocMeta`],
/// and no listing shows a document a reader browsing the site would not find
/// ([`RouteMeta::is_browsable`]).
///
/// An entry's `#N` is its place in its own folder under the default sort
/// ([`SortOrder::default`]), whatever this listing's sort, so post `#1` stays
/// post `#1` in a blog listed newest first.
///
/// A `folders` entry or `pin` naming no document of the package is a build
/// error `beet check` reports, the rest of the listing rendering.
///
/// With an `item` document each entry renders as an instance of it, a card
/// reading the entry's frontmatter (see the module docs).
///
/// ```bsx
/// <FolderIndex sort="order desc"/>
/// <FolderIndex
///     folders=["routes/blog", "routes/presentations"]
///     pin=["routes/presentations/1-tool-engines.md"]
///     sort="created desc"
///     limit=4
///     item="templates/Card.bsx"/>
/// ```
///
/// Builds inside a route render, reading [`RequestContext`] for the page it
/// is placed on.
#[template(system)]
pub fn FolderIndex(
	/// The folders listed, each a package path, ie `routes/blog`. Where none
	/// are named, the folder of the document placing the index.
	#[prop(default)]
	folders: Vec<FwdPath>,
	/// The documents listed first, in the order written, each a package path,
	/// ie `routes/blog/1-full-stack-bevy.md`.
	#[prop(default)]
	pin: Vec<FwdPath>,
	/// The order the folders' documents are listed in, ie `created desc`,
	/// [`SortOrder::default`] where unset.
	#[prop(default)]
	sort: SortOrder,
	/// At most this many entries, pins included.
	#[prop(default)]
	limit: Option<usize>,
	/// List a document at every place it is named rather than at its first.
	#[prop(default)]
	allow_duplicates: bool,
	/// The card each entry renders as, a package path, ie
	/// `templates/Card.bsx`. Where unset, the numbered heading, byline,
	/// thumbnail and description.
	#[prop(default)]
	item: Option<DocPath>,
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
	cards: SocialCardQuery,
	types: Res<AppTypeRegistry>,
) -> Result<impl Bundle> {
	let cx = stack.current();
	let linked = linked.get(cx.route())?;
	let listing = FolderListing {
		scenes: linked.package().scenes(),
		entry: linked.package().entry(),
		registry: &types.read(),
		is_prod: BootstrapConfig::get().is_prod(),
	};
	let folders = match folders.is_empty() {
		false => folders,
		true => vec![
			pages
				.document(cx.route())
				.and_then(|document| document.parent())
				.ok_or_else(|| {
					bevyhow!(
						"`<FolderIndex/>` names no `folders`, and the page it is \
						 placed on is no document whose folder it could list"
					)
				})?,
		],
	};
	let mut missing = Vec::new();
	let mut entries = Vec::new();
	for document in &pin {
		match listing.scenes.0.get(document) {
			Some(scene) => {
				entries.extend(listing.mirror(document, scene)?.filter(
					|entry| entry.route().is_browsable(listing.is_prod),
				))
			}
			None => missing.push(format!("pins `{document}`")),
		}
	}
	let mut listed = Vec::new();
	for folder in &folders {
		if !listing.holds_any(folder) {
			missing.push(format!("lists the folder `{folder}`"));
		}
		listed.extend(listing.folder(folder)?);
	}
	entries.extend(sort.sort(listed, |entry, field| entry.sort_key(field)));
	if !allow_duplicates {
		let mut seen = HashSet::<FwdPath>::default();
		entries.retain(|entry| seen.insert(entry.path().clone()));
	}
	if let Some(limit) = limit {
		entries.truncate(limit);
	}
	let numbers = listing.numbers(&entries)?;
	let served = pages.pages(cx.router());
	// a name with no document rides `TemplateError` on an empty entity of
	// its own, so `beet check` reports it and the listing still renders
	let error = (!missing.is_empty()).then(|| {
		Snippet::from_bundle(TemplateError::new(bevyhow!(
			"`<FolderIndex/>` {}, which names no document of the package",
			missing.join(", ")
		)))
	});
	let rendered = match item {
		Some(item) => {
			let thumbnails = cards.hrefs()?;
			entries
				.into_iter()
				.map(|entry| {
					let page = served.get(entry.path());
					let listed = FolderEntry::new(
						&entry,
						numbers.get(entry.path()).copied(),
						page.map(DocumentPage::url),
						page.and_then(|page| thumbnails.get(&page.route))
							.map(SmolStr::as_str),
					);
					let item = item.clone();
					Snippet::from_bundle(OnSpawn::new(
						move |spawned: &mut EntityWorldMut| -> Result {
							card_components(&entry, spawned)?;
							spawned.insert((listed, Instance::new(item)));
							Ok(())
						},
					))
				})
				.collect::<Vec<_>>()
		}
		None => entries
			.iter()
			.enumerate()
			.map(|(idx, entry)| {
				index_entry(
					numbers.get(entry.path()).copied(),
					entry,
					served.get(entry.path()).map(DocumentPage::url),
					idx > 0,
				)
			})
			.collect(),
	};
	let items = error.into_iter().chain(rendered).collect::<Vec<_>>();
	rsx! { {items} }.xok()
}

/// An index entry's heading link. A heading is the loudest line of its entry,
/// so the prose underline would only clutter it: the link reads by its primary
/// color at rest and the underline returns on hover.
pub const INDEX_LINK: ClassName = ClassName::new_static("index-link");

/// The index's own rules, contributed by [`RouterPlugin`](crate::prelude::RouterPlugin)
/// through [`RuleSet::extend_rules`] beside the page shell's, so they compose with
/// the material set and outweigh the bare `a` underline by class specificity.
pub(crate) fn folder_index_rules() -> Vec<Rule> {
	vec![
		Rule::new()
			.with_selector(Selector::class(INDEX_LINK))
			.with_canonical(DecorationLine::DEFAULT),
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::class(INDEX_LINK),
				Selector::state(ElementState::Hovered),
			]))
			.with_canonical(DecorationLine::underline()),
	]
}

/// What a [`FolderIndex`] computes for one entry rather than its document
/// declares, on each `item` card's instance beside the entry's frontmatter
/// components, so a card reads it as one of them,
/// `$entity:Instance/FolderEntry.href`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct FolderEntry {
	/// Where the entry links, its page, else the first of the document's
	/// `link_url`, `video_url` and `image_url` it declares.
	pub href: Option<String>,
	/// The entry's `#N`, its place in its own folder under the default sort,
	/// `None` for a pin its folder would not list.
	pub number: Option<u32>,
	/// The entry's thumbnail: the document's own image, else its YouTube
	/// video's poster ([`DocMeta::social_image_url`]), else its page's social
	/// card ([`SocialCards`](crate::prelude::SocialCards)), so a page in a
	/// site with cards always has one.
	pub thumbnail: Option<String>,
	/// The document's [`DateRange`] spelled for a reader
	/// ([`DateRange::format_long`]), ie `March 2016 to 2018`.
	pub dates: Option<String>,
}

impl FolderEntry {
	/// The entry for `entry`, its `number`, its `page` and that page's social
	/// card `card`.
	fn new(
		entry: &FrontmatterMirror,
		number: Option<usize>,
		page: Option<String>,
		card: Option<&str>,
	) -> Self {
		let fallback = DocMeta::default();
		let meta = entry.doc().unwrap_or(&fallback);
		Self {
			href: entry_href(meta, page),
			number: number.map(|number| number as u32),
			thumbnail: meta
				.social_image_url()
				.map(|url| url.to_string())
				.or_else(|| card.map(str::to_string)),
			dates: entry.get::<DateRange>().map(DateRange::format_long),
		}
	}
}

/// Each package document's page: the route serving it, found in a url space
/// by the [`ScenePage`] naming it.
#[derive(SystemParam)]
pub struct DocumentPages<'w, 's> {
	pages: Query<'w, 's, &'static ScenePage>,
	routes: RouteQuery<'w, 's>,
}

/// The page a route serves a document at, see [`DocumentPages`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentPage {
	/// The route serving it.
	pub route: Entity,
	/// The route's path within its url space, ie `blog/ecs-router`.
	pub path: FwdPath,
}

impl DocumentPage {
	/// The page's site-rooted url, ie `/blog/ecs-router`.
	pub fn url(&self) -> String { self.path.with_leading_slash() }
}

impl DocumentPages<'_, '_> {
	/// The document the route `route` serves, `None` where it serves none.
	pub fn document(&self, route: Entity) -> Option<&FwdPath> {
		self.pages.get(route).ok().map(|page| &page.document)
	}

	/// Each document's page in the url space governing `router`
	/// ([`RouteQuery::resolve_tree`]), by package path, the first route
	/// serving a document in tree order where several do.
	pub fn pages(&self, router: Entity) -> HashMap<FwdPath, DocumentPage> {
		let mut pages = HashMap::<FwdPath, DocumentPage>::default();
		let Ok((_, tree)) = self.routes.resolve_tree(router) else {
			return pages;
		};
		for node in tree.flatten_nodes() {
			if let Ok(page) = self.pages.get(node.entity) {
				pages.entry(page.document.clone()).or_insert_with(|| {
					DocumentPage {
						route: node.entity,
						path: node.path.annotated_path().clone(),
					}
				});
			}
		}
		pages
	}
}

/// What a listing reads documents from: the package's documents, its entry,
/// which is never one, and the registry reading their frontmatter.
struct FolderListing<'a> {
	scenes: &'a Scenes,
	entry: &'a FwdPath,
	registry: &'a TypeRegistry,
	is_prod: bool,
}

impl FolderListing<'_> {
	/// The frontmatter of `document`, `None` for the package's entry, which
	/// is no listed document.
	fn mirror(
		&self,
		document: &FwdPath,
		scene: &SceneRef,
	) -> Result<Option<FrontmatterMirror>> {
		if document == self.entry {
			return Ok(None);
		}
		FrontmatterMirror::new(document.clone(), &scene.meta, self.registry)?
			.xsome()
			.xok()
	}

	/// The documents `folder` lists, in no order: each directly in it, and
	/// each index of a folder directly in it, declaring a [`DocMeta`] and
	/// browsable.
	fn folder(&self, folder: &FwdPath) -> Result<Vec<FrontmatterMirror>> {
		let mut entries = Vec::new();
		for (document, scene) in self.scenes.0.iter().filter(|(document, _)| {
			Self::listing_folder(document).as_ref() == Some(folder)
		}) {
			entries.extend(self.mirror(document, scene)?.filter(|entry| {
				entry.doc().is_some()
					&& entry.route().is_browsable(self.is_prod)
			}));
		}
		entries.xok()
	}

	/// Whether any document of the package lies within `folder`.
	fn holds_any(&self, folder: &FwdPath) -> bool {
		self.scenes.0.keys().any(|document| {
			document != self.entry && document.strip_prefix(folder).is_some()
		})
	}

	/// The folder whose listing holds `document`: its own, or for an index,
	/// the folder above the one it collapses into. `None` for a root index.
	fn listing_folder(document: &FwdPath) -> Option<FwdPath> {
		let parent = document.parent().unwrap_or_default();
		match document.file_stem() == Some("index") {
			true if parent.is_empty() => None,
			true => parent.parent().unwrap_or_default().xsome(),
			false => parent.xsome(),
		}
	}

	/// Each of `entries`' `#N`: its place in its own folder's listing under
	/// the default sort.
	fn numbers(
		&self,
		entries: &[FrontmatterMirror],
	) -> Result<HashMap<FwdPath, usize>> {
		let folders = entries
			.iter()
			.filter_map(|entry| Self::listing_folder(entry.path()))
			.collect::<HashSet<FwdPath>>();
		let mut numbers = HashMap::<FwdPath, usize>::default();
		for folder in folders {
			let listed = SortOrder::default()
				.sort(self.folder(&folder)?, |entry, field| {
					entry.sort_key(field)
				});
			for (idx, entry) in listed.into_iter().enumerate() {
				numbers.insert(entry.path().clone(), idx + 1);
			}
		}
		numbers.xok()
	}
}

/// One index entry: the `<hr/>` separating it from the entry above (every
/// entry but the first), its heading linking to `page` or out, then whichever
/// of the byline, thumbnail and description the frontmatter supplied.
fn index_entry(
	number: Option<usize>,
	entry: &FrontmatterMirror,
	page: Option<String>,
	separator: bool,
) -> Snippet {
	let fallback = DocMeta::default();
	let meta = entry.doc().unwrap_or(&fallback);
	let rule = match separator {
		true => rsx! { <hr/> },
		false => Snippet::from_bundle(()),
	};
	let href = entry_href(meta, page);
	let title = meta
		.title
		.clone()
		.or_else(|| entry_title(entry.path()))
		.unwrap_or_default();
	let heading = match number {
		Some(number) => format!("#{number} — {title}"),
		None => title.clone(),
	};
	let heading = match href.clone() {
		Some(href) => {
			rsx! { <h4><a {Classes::new([INDEX_LINK])} href=href>{heading}</a></h4> }
		}
		None => rsx! { <h4>{heading}</h4> },
	};
	let byline = article_byline(meta);
	// the entry's own thumbnail, alt-texted by the title it illustrates
	let thumbnail = meta.image_url.as_ref().map(|src| {
		let (src, alt) = (src.to_string(), title.clone());
		match href.clone() {
			Some(href) => rsx! { <a href=href><img src=src alt=alt/></a> },
			None => rsx! { <img src=src alt=alt/> },
		}
	});
	let description = match meta.description.clone() {
		Some(text) => rsx! { <p>{text}</p> },
		None => Snippet::from_bundle(()),
	};
	rsx! {
		{rule}
		{heading}
		{byline}
		{thumbnail}
		{description}
	}
}

/// Land `entry`'s frontmatter components on the card instance `spawned`, a
/// title from its file where it declares none.
fn card_components(
	entry: &FrontmatterMirror,
	spawned: &mut EntityWorldMut,
) -> Result {
	let registry = spawned.resource::<AppTypeRegistry>().clone();
	entry.insert_into(spawned, &registry.read())?;
	let mut doc = spawned.entry::<DocMeta>().or_default().into_mut();
	if doc.title.is_none() {
		doc.title = entry_title(entry.path());
	}
	Ok(())
}

/// Where an entry links: its `page`, else the first of the document's
/// `link_url`, `video_url` and `image_url` it declares.
fn entry_href(meta: &DocMeta, page: Option<String>) -> Option<String> {
	page.or_else(|| {
		[&meta.link_url, &meta.video_url, &meta.image_url]
			.into_iter()
			.find_map(|url| url.as_ref().map(Url::to_string))
	})
}

/// A title for a document declaring none, from its file's stem, or its
/// folder's name for an index.
fn entry_title(document: &FwdPath) -> Option<String> {
	match document.file_stem() {
		Some("index") => document.parent()?.last_segment_title(),
		_ => document.clone().with_extension("").last_segment_title(),
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A post's frontmatter, as a numbered blog post declares it.
	fn post(title: &str, created: &str, rest: &str) -> String {
		format!(
			"+++\ntitle = \"{title}\"\ndescription = \"about {title}\"\ncreated = \"{created}\"\nauthors = [\"Beet Lover\"]\n{rest}+++\n\n# {title}"
		)
	}

	/// The blog posts every listing case shares, one a draft.
	fn blog() -> Vec<(&'static str, String)> {
		vec![
			(
				"routes/blog/1-full-stack-bevy.md",
				post(
					"Full Stack Bevy",
					"2025-07-11",
					"[RouteMeta]\nslug = \"full-stack-bevy\"\n",
				),
			),
			(
				"routes/blog/2-ecs-router.md",
				post("ECS Router", "2025-08-09", ""),
			),
			(
				"routes/blog/3-declarative-state.md",
				post(
					"Declarative State",
					"2025-11-03",
					"[RouteMeta]\nvisibility = \"draft\"\n",
				),
			),
		]
	}

	/// The entry every listing case loads, serving `routes` through one
	/// `RoutesFolder`.
	const MAIN: &str = r#"<Router><RoutesFolder src="routes"/></Router>"#;

	/// `extra` beside the `blog()` posts and the entry [`MAIN`], loaded as a
	/// launch loads them.
	async fn load(extra: Vec<(String, String)>) -> (World, Entity) {
		load_entry(MAIN, extra).await
	}

	/// `extra` beside the `blog()` posts and the entry `main`.
	async fn load_entry(
		main: &str,
		extra: Vec<(String, String)>,
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let files = blog()
			.into_iter()
			.map(|(path, text)| (path.to_string(), text))
			.chain(extra)
			.chain([("main.bsx".to_string(), main.to_string())])
			.collect::<Vec<_>>();
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		let root = test_package::load_files(&mut world, &files).await;
		(world, root)
	}

	/// `root` answering `path` as HTML.
	async fn get(world: &mut World, root: Entity, path: &str) -> String {
		world
			.entity_mut(root)
			.exchange(Request::get(path).with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
	}

	/// The files `extra` names, owned.
	fn owned(extra: &[(&str, &str)]) -> Vec<(String, String)> {
		extra
			.iter()
			.map(|(path, text)| (path.to_string(), text.to_string()))
			.collect()
	}

	/// A page at `routes/listing.bsx` placing `index` in its `<main>`.
	fn listing_page(index: &str) -> (String, String) {
		(
			"routes/listing.bsx".into(),
			format!(
				r#"<Entity {{DocMeta{{title: "Listing"}}}}><main>{index}</main></Entity>"#
			),
		)
	}

	/// The `<main>` of the listing page placing `index`, beside `extra`.
	async fn listing(index: &str, extra: &[(&str, &str)]) -> String {
		let mut files = owned(extra);
		files.push(listing_page(index));
		let (mut world, root) = load(files).await;
		main(&get(&mut world, root, "listing").await).to_string()
	}

	/// The `<main>` of a rendered page, the listing alone.
	fn main(html: &str) -> &str {
		let start = html.find("<main>").unwrap();
		let end = html.find("</main>").unwrap();
		&html[start..end + "</main>".len()]
	}

	/// The headings of a rendered listing, in order.
	fn headings(html: &str) -> Vec<String> {
		html.split("<h4>")
			.skip(1)
			.map(|heading| {
				let heading = &heading[..heading.find("</h4>").unwrap()];
				// the text of a linked heading
				let heading = heading
					.rsplit_once("\">")
					.map_or(heading, |(_, text)| text);
				heading.trim_end_matches("</a>").replace("&mdash;", "—")
			})
			.collect()
	}

	#[beet_core::test]
	async fn renders_entries_in_order() {
		listing(r#"<FolderIndex folders=["routes/blog"]/>"#, &[])
			.await
			.xpect_snapshot();
	}

	/// End to end through the real page path: a discovered `blog/index.bsx`
	/// placing `<FolderIndex/>` lists the posts beside it, newest first, at the
	/// urls their `slug` names, numbered by their place in ascending order.
	#[beet_core::test]
	async fn lists_discovered_posts() {
		let (mut world, root) = load(owned(&[(
			"routes/blog/index.bsx",
			r#"<Entity {DocMeta{title: "Blog"}}><main><h1>Blog</h1><FolderIndex sort="order desc"/></main></Entity>"#,
		)]))
		.await;
		main(&get(&mut world, root, "blog").await)
			.to_string()
			.xpect_snapshot();
	}

	#[beet_core::test]
	async fn pins_come_first() {
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/blog"] pin=["routes/blog/2-ecs-router.md"] allow_duplicates=true/>"#,
				&[],
			)
			.await,
		)
		.xpect_eq(vec![
			"#2 — ECS Router".to_string(),
			"#1 — Full Stack Bevy".into(),
			"#2 — ECS Router".into(),
			"#3 — Declarative State".into(),
		]);
	}

	#[beet_core::test]
	async fn duplicates_list_once_by_default() {
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/blog", "routes/blog"] pin=["routes/blog/2-ecs-router.md"]/>"#,
				&[],
			)
			.await,
		)
		.xpect_eq(vec![
			"#2 — ECS Router".to_string(),
			"#1 — Full Stack Bevy".into(),
			"#3 — Declarative State".into(),
		]);
	}

	/// Each place a document is named lists it, two folders naming it twice.
	#[beet_core::test]
	async fn allow_duplicates_lists_each_place() {
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/blog", "routes/blog"] allow_duplicates=true sort="created desc" limit=4/>"#,
				&[],
			)
			.await,
		)
		.xpect_eq(vec![
			"#3 — Declarative State".to_string(),
			"#3 — Declarative State".into(),
			"#2 — ECS Router".into(),
			"#2 — ECS Router".into(),
		]);
	}

	#[beet_core::test]
	async fn limit_counts_pins() {
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/blog"] pin=["routes/blog/3-declarative-state.md"] limit=2/>"#,
				&[],
			)
			.await,
		)
		.xpect_eq(vec![
			"#3 — Declarative State".to_string(),
			"#1 — Full Stack Bevy".into(),
		]);
	}

	/// Two folders list as one, by the default sort's `order` then `created`,
	/// each entry numbered in its own folder.
	#[beet_core::test]
	async fn intersperses_folders_by_the_default_sort() {
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/blog", "routes/talks"]/>"#,
				&[
					(
						"routes/talks/1-beets-at-scale.md",
						"+++\ntitle = \"Beets at Scale\"\ncreated = \"2025-08-01\"\n+++\n",
					),
					(
						"routes/talks/2-pickling.md",
						"+++\ntitle = \"Pickling\"\ncreated = \"2025-06-01\"\n+++\n",
					),
				],
			)
			.await,
		)
		.xpect_eq(vec![
			"#1 — Full Stack Bevy".to_string(),
			"#1 — Beets at Scale".into(),
			"#2 — Pickling".into(),
			"#2 — ECS Router".into(),
			"#3 — Declarative State".into(),
		]);
	}

	/// A field of a component no listing code knows sorts the listing, an
	/// ongoing span's end after every other.
	#[beet_core::test]
	async fn sorts_by_a_component_field() {
		let job = |title: &str, range: &str| {
			format!("+++\ntitle = \"{title}\"\nDateRange = \"{range}\"\n+++\n")
		};
		let (farm, market, patch) = (
			job("Farmhand", "2016/2018"),
			job("Market Stall", "2016/2018-06"),
			job("The Patch", "2019/.."),
		);
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/jobs"] sort="DateRange.end desc"/>"#,
				&[
					("routes/jobs/farmhand.md", &farm),
					("routes/jobs/market-stall.md", &market),
					("routes/jobs/the-patch.md", &patch),
					(
						"routes/jobs/undated.md",
						"+++\ntitle = \"Undated\"\n+++\n",
					),
				],
			)
			.await,
		)
		.xpect_eq(vec![
			"#3 — The Patch".to_string(),
			"#1 — Farmhand".into(),
			"#2 — Market Stall".into(),
			"#4 — Undated".into(),
		]);
	}

	#[beet_core::test]
	async fn missing_values_sort_last_descending() {
		headings(
			&listing(
				r#"<FolderIndex folders=["routes/blog", "routes/notes"] sort="created desc"/>"#,
				&[("routes/notes/undated.md", "+++\ntitle = \"Undated\"\n+++\n")],
			)
			.await,
		)
		.last()
		.unwrap()
		.clone()
		.xpect_eq("#1 — Undated");
	}

	/// A document no route serves links to its `link_url`, and a page-less
	/// folder lists it all the same, its order read off its frontmatter.
	#[beet_core::test]
	async fn a_document_without_a_page_links_out() {
		listing(r#"<FolderIndex folders=["talks"]/>"#, &[
				(
					"talks/beets.md",
					"+++\ntitle = \"Beets\"\nlink_url = \"https://beetmania.beet.org/beets\"\n\n[RouteMeta]\norder = 2\n+++\n",
				),
				(
					"talks/pickling.md",
					"+++\ntitle = \"Pickling\"\nvideo_url = \"https://youtu.be/7koepBSRoUI\"\n\n[RouteMeta]\norder = 1\n+++\n",
				),
			("talks/unlinked.md", "+++\ntitle = \"Unlinked\"\n+++\n"),
		])
		.await
		.xpect_contains(r#"href="https://youtu.be/7koepBSRoUI" class="index-link">#1 &mdash; Pickling"#)
		.xpect_contains(r#"href="https://beetmania.beet.org/beets" class="index-link">#2 &mdash; Beets"#)
		.xpect_contains("<h4>#3 &mdash; Unlinked</h4>");
	}

	/// A pin or folder naming no document is reported by `beet check`, the
	/// rest of the listing rendering.
	#[beet_core::test]
	async fn check_flags_a_missing_pin() {
		let (mut world, root) = load(vec![listing_page(
			r#"<FolderIndex folders=["routes/blog", "routes/gone"] pin=["routes/blog/9-missing.md"]/>"#,
		)])
		.await;
		let report = world
			.run_async_then(async move |world| {
				CheckReport::check_routes(&world, root).await
			})
			.await
			.unwrap();
		report
			.diagnostics
			.iter()
			.find(|diagnostic| diagnostic.message.contains("FolderIndex"))
			.unwrap()
			.xmap(|diagnostic| {
				diagnostic.is_error().xpect_true();
				diagnostic.message.clone()
			})
			.xpect_contains("pins `routes/blog/9-missing.md`")
			.xpect_contains("lists the folder `routes/gone`");
		get(&mut world, root, "listing")
			.await
			.xpect_contains("Full Stack Bevy");
	}

	/// A card reading its entry's title.
	const TITLE_CARD: &str =
		r#"<article>{$entity:Instance/DocMeta.title}</article>"#;

	/// The `<article>`s of a rendered listing, in order.
	fn articles(html: &str) -> Vec<String> {
		html.split("<article>")
			.skip(1)
			.map(|article| {
				article[..article.find("</article>").unwrap()].to_string()
			})
			.collect()
	}

	/// The `<main>` of a listing placing `index`, its card `card` at
	/// `templates/Card.bsx`, beside `extra`.
	async fn card_listing(
		index: &str,
		card: &str,
		extra: &[(&str, &str)],
	) -> String {
		let mut extra = extra.to_vec();
		extra.push(("templates/Card.bsx", card));
		listing(index, &extra).await
	}

	#[beet_core::test]
	async fn instances_the_card_per_entry() {
		card_listing(
			r#"<FolderIndex folders=["routes/blog"] sort="order desc" item="templates/Card.bsx"/>"#,
			TITLE_CARD,
			&[],
		)
		.await
		.xmap(|html| articles(&html))
		.xpect_eq(vec![
			"Declarative State".to_string(),
			"ECS Router".into(),
			"Full Stack Bevy".into(),
		]);
	}

	/// A card reads its entry's frontmatter components by type, beside the
	/// [`FolderEntry`] the listing computes.
	#[beet_core::test]
	async fn reads_the_frontmatter_as_components() {
		card_listing(
			r#"<FolderIndex folders=["routes/jobs"] item="templates/Card.bsx"/>"#,
			r#"<article>{$entity:Instance/DocMeta.title}|{$entity:Instance/DocMeta.created}|{$entity:Instance/DocMeta.authors.[0]}|{$entity:Instance/DateRange.start}|{$entity:Instance/DateRange.end}|{$entity:Instance/FolderMeta.threaded_announce}|{$entity:Instance/FolderEntry.href}</article>"#,
			&[(
				"routes/jobs/farmhand.md",
				"+++\ntitle = \"Farmhand\"\ncreated = \"2016-03\"\nauthors = [\"Beet Lover\"]\nDateRange = \"2016-03/2018\"\ntags = [\"farming\"]\n+++\n",
			)],
		)
		.await
		.xmap(|html| articles(&html))
		.xpect_eq(vec![
			// a component the entry lacks reads as nothing
			"Farmhand|2016-03|Beet Lover|2016-03|2018|null|/jobs/farmhand"
				.to_string(),
		]);
	}

	/// A card showing its entry's thumbnail as text.
	const IMAGE_CARD: &str =
		r#"<article>{$entity:Instance/FolderEntry.thumbnail}</article>"#;

	#[beet_core::test]
	async fn thumbnail_falls_back_to_youtube() {
		card_listing(
			r#"<FolderIndex folders=["talks"] item="templates/Card.bsx"/>"#,
			IMAGE_CARD,
			&[
				(
					"talks/1-own-image.md",
					"+++\ntitle = \"Own\"\nimage_url = \"https://beetmania.beet.org/beet.png\"\nvideo_url = \"https://youtu.be/7koepBSRoUI\"\n+++\n",
				),
				(
					"talks/2-video.md",
					"+++\ntitle = \"Video\"\nvideo_url = \"https://youtu.be/7koepBSRoUI\"\n+++\n",
				),
				("talks/3-bare.md", "+++\ntitle = \"Bare\"\n+++\n"),
			],
		)
		.await
		.xmap(|html| articles(&html))
		.xpect_eq(vec![
			"https://beetmania.beet.org/beet.png".to_string(),
			"https://i.ytimg.com/vi/7koepBSRoUI/hqdefault.jpg".into(),
			// no page, so no social card
			"null".into(),
		]);
	}

	/// A page with no image of its own shows its social card, where the site
	/// declares a set.
	#[beet_core::test]
	async fn thumbnail_falls_back_to_the_social_card() {
		let (mut world, root) = load_entry(
			r#"<Router><SocialCards font="assets/fonts/Inter.ttf"/><RoutesFolder src="routes"/></Router>"#,
			owned(&[("templates/Card.bsx", IMAGE_CARD)])
				.into_iter()
				.chain([listing_page(
					r#"<FolderIndex folders=["routes/blog"] item="templates/Card.bsx"/>"#,
				)])
				.collect(),
		)
		.await;
		articles(main(&get(&mut world, root, "listing").await)).xpect_eq(vec![
			"/assets/og/blog/full-stack-bevy.png".to_string(),
			"/assets/og/blog/2-ecs-router.png".into(),
			// a draft is in no set
			"null".into(),
		]);
	}

	/// An entry's number is its place in its own folder under the default sort,
	/// whatever the listing's sort, and absent for a pin its folder would
	/// not list.
	#[beet_core::test]
	async fn numbers_by_place_in_its_own_folder() {
		card_listing(
			r#"<FolderIndex folders=["routes/blog", "routes/talks"] pin=["routes/talks/notes.md"] sort="created desc" item="templates/Card.bsx"/>"#,
			r#"<article>{$entity:Instance/DocMeta.title} {$entity:Instance/FolderEntry.number}</article>"#,
			&[
				(
					"routes/talks/1-beets-at-scale.md",
					"+++\ntitle = \"Beets at Scale\"\ncreated = \"2025-08-01\"\n+++\n",
				),
				(
					"routes/talks/2-pickling.md",
					"+++\ntitle = \"Pickling\"\ncreated = \"2025-06-01\"\n+++\n",
				),
				// no `DocMeta`, so its folder lists it not
				("routes/talks/notes.md", "# Notes"),
			],
		)
		.await
		.xmap(|html| articles(&html))
		.xpect_eq(vec![
			"Notes null".to_string(),
			"Declarative State 3".into(),
			"ECS Router 2".into(),
			"Beets at Scale 1".into(),
			"Full Stack Bevy 1".into(),
			"Pickling 2".into(),
		]);
	}

	/// The site's own card shows its image, span and link only where an
	/// entry has them.
	#[beet_core::test]
	async fn the_site_card_renders_what_an_entry_has() {
		let html = card_listing(
			r#"<FolderIndex folders=["routes/jobs", "jobs"] item="templates/Card.bsx"/>"#,
			include_str!("../../../../../site/templates/Card.bsx"),
			&[
				(
					"routes/jobs/1-farmhand.md",
					"+++\ntitle = \"Farmhand\"\ndescription = \"Weeding the beet rows\"\nimage_url = \"https://beetmania.beet.org/farm.png\"\nDateRange = \"2016-03/2018\"\n+++\n",
				),
				(
					"routes/jobs/2-the-patch.md",
					"+++\ntitle = \"The Patch\"\nDateRange = \"2019/..\"\n+++\n",
				),
				("jobs/3-unlinked.md", "+++\ntitle = \"Unlinked\"\n+++\n"),
			],
		)
		.await;
		let cards = html.split("<article").skip(1).collect::<Vec<_>>();
		cards[0]
			.to_string()
			.xpect_contains(
				r#"<img src="https://beetmania.beet.org/farm.png" alt="Farmhand""#,
			)
			.xpect_contains(r#"<a href="/jobs/1-farmhand">Farmhand</a>"#)
			.xpect_contains("March 2016 to 2018")
			.xpect_contains("Weeding the beet rows");
		cards[1]
			.to_string()
			.xpect_contains("2019 to present")
			.xnot()
			.xpect_contains("<img");
		cards[2]
			.to_string()
			.xpect_contains("<h3>Unlinked</h3>")
			.xnot()
			.xpect_contains(" to ");
	}
}
