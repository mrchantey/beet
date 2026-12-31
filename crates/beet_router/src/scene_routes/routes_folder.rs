//! `<RoutesFolder>`: a folder of the package served as one route per page,
//! read off the package record with no page fetched.
//!
//! The compiler copies every document's frontmatter components onto its entry
//! in the package's folders ([`SceneRef::meta`]), whether or not
//! anything routes it, so anything listing a package's documents reads them
//! with its title, dates and order in one read. A [`RoutesFolder`] is one such
//! lister: as it lands it takes the documents under `src` passing its filter,
//! applies the url rules (the extension dropped, a trailing `index` collapsed,
//! a `slug` renaming the last segment, a numbered prefix setting the order and
//! staying in the url) and spawns one [`ScenePage`] route per page carrying
//! its metadata, so the route tree, the sidebar, the index, the sitemap and
//! the feed know every page without fetching one, and a page's body is
//! activated per request from its cached prefab.
//!
//! A relinked package (a content reload's recompile) spawns again the routes
//! of the pages that came or whose metadata moved, retiring those they replace
//! before they show, so a request in flight keeps its route. Every other page
//! keeps the route it has, its body read from the package now linked, so an
//! edit costs the page it changed however many are served beside it.
//!
//! ```mermaid
//! flowchart TD
//!     compile[compile] --> scenes[each document's metadata on its SceneRef]
//!     scenes --> folder[RoutesFolder lands: documents under src, url rules]
//!     folder --> spawn[one ScenePage route per page, its metadata inserted]
//!     spawn --> request[a request activates the page's prefab]
//! ```
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::reflect::ReflectComponent;
use bevy::reflect::serde::TypedReflectDeserializer;

/// Serves one route per page under `src`, a folder of the package, read
/// off the package record (see the module docs).
///
/// Route paths mirror the file tree: `docs/intro.md` serves at `docs/intro`,
/// and an `index.*` file collapses to its folder (`docs/index.md` serves at
/// `docs`). A page's [`RouteMeta`] then has the last word on both the url and
/// the ordering: a `slug` renames the final segment and a leading `<number>-`
/// on the filename sets the nav order, so `blog/1-full-stack-bevy.md`
/// declaring `slug = "full-stack-bevy"` reads first and serves at
/// `blog/full-stack-bevy`. Add a [`PathPartial`] alongside to prefix every
/// route.
///
/// A [`filter`](Self::filter) narrows which pages are served, so one folder
/// can be served by several declarations: the root excludes a subtree another serves
/// under its own [`Route`](crate::prelude::route), giving that subtree its own
/// layout and redirects while the urls stay where they were.
///
/// A folder [`gathered`](Self::gathered) is also served as one page at its
/// own url, each of its pages in a section in reading order, so a review
/// folder's turns and its concept diff read as one page beside their own.
///
/// ```bsx
/// <RoutesFolder src="routes" filter=GlobFilter{exclude:["blog/**"]}/>
/// <Route path="blog" {Layout(Document("templates/ArticleLayout.bsx"))}>
///     <RoutesFolder src="routes/blog"/>
/// </Route>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ServesDocuments)]
pub struct RoutesFolder {
	/// The pages' folder, a path in the package.
	pub src: FwdPath,
	/// Which of `src`'s pages to serve, matched against each page's path
	/// relative to `src` (eg `blog/1-post.md`). Open by default.
	///
	/// A bare string or list authors the include allowlist
	/// (`filter="docs/**"`); the struct literal names either list
	/// (`filter=GlobFilter{exclude:["blog/**"]}`).
	pub filter: GlobFilter,
	/// Which of `src`'s folders also serve as one page of their pages,
	/// matched against each folder's path relative to `src` (eg
	/// `plans/*/reviews/*`), its pages read in the nav's order: a numbered
	/// one by its number, then the rest of its markup by path, then its other
	/// pages, ie a patch, by path. Empty by default, gathering none.
	pub gathered: GlobFilter,
	/// Whether every page served is [`Unlisted`](RouteVisibility::Unlisted),
	/// whatever it declares, ie a folder of work rather than of posts, so no
	/// document repeats it.
	pub unlisted: bool,
}

/// On a [`RoutesFolder`], the routes it last spawned and what each was spawned
/// from, so a relink spawns again only those it would spawn differently.
#[derive(Default, Component)]
struct FolderRoutes {
	/// The declaration they were spawned by.
	folder: RoutesFolder,
	/// Each page's route, by its document, with the metadata it carries.
	pages: HashMap<FwdPath, (Entity, Map)>,
	/// Each gathered folder's route, by its path, with the documents it reads.
	gathered: HashMap<FwdPath, (Entity, Vec<FwdPath>)>,
}

impl FolderRoutes {
	/// The route in `found` where it was spawned from `source` and still
	/// serves: here, not retired, and with no failure a respawn would clear.
	fn standing<T: PartialEq>(
		world: &World,
		found: Option<&(Entity, T)>,
		source: &T,
	) -> Option<Entity> {
		let (route, spawned_from) = found?;
		let entity = world.get_entity(*route).ok()?;
		(spawned_from == source
			&& !entity.contains::<Retired>()
			&& !entity.contains::<TemplateError>())
		.then_some(*route)
	}
}

/// The page file extensions a [`RoutesFolder`] serves: markup, a patch, and an
/// Office file where the formats are linked.
#[cfg(not(feature = "ooxml"))]
const PAGE_EXTENSIONS: &[&str] =
	&["md", "mdx", "markdown", "html", "bsx", "patch", "diff"];
#[cfg(feature = "ooxml")]
const PAGE_EXTENSIONS: &[&str] = &[
	"md", "mdx", "markdown", "html", "bsx", "patch", "diff", "docx", "pptx",
	"xlsx",
];

/// The extensions of a page written as markup, which a gathered folder reads
/// before its other pages, as a letter's attachments follow it.
const MARKUP_EXTENSIONS: &[&str] = &["md", "mdx", "markdown", "html", "bsx"];

impl ServesDocuments for RoutesFolder {
	fn served(&self) -> ServedDocuments {
		ServedDocuments::folder(ServedFolder {
			folder: self.src.clone(),
			filter: self.filter.clone(),
			extensions: PAGE_EXTENSIONS
				.iter()
				.copied()
				.map(SmolStr::from)
				.collect(),
		})
	}
}

/// Whether `document` is a page of its folder by its content alone, ie a
/// patch, rather than one written as markup.
pub(super) fn is_attachment(document: &FwdPath) -> bool {
	!document
		.extension()
		.is_some_and(|ext| MARKUP_EXTENSIONS.contains(&ext))
}

impl RoutesFolder {
	/// Serve the pages under `src`, a folder of the package.
	pub fn new(src: impl Into<FwdPath>) -> Self {
		Self {
			src: src.into(),
			..default()
		}
	}

	/// Serve only the pages passing `filter`, matched against each path
	/// relative to `src`.
	pub fn with_filter(mut self, filter: GlobFilter) -> Self {
		self.filter = filter;
		self
	}

	/// Also serve each folder passing `gathered` as one page, matched
	/// against each folder's path relative to `src`.
	pub fn with_gathered(mut self, gathered: GlobFilter) -> Self {
		self.gathered = gathered;
		self
	}

	/// Serve every page [`Unlisted`](RouteVisibility::Unlisted).
	pub fn with_unlisted(mut self) -> Self {
		self.unlisted = true;
		self
	}

	/// Observer: spawn the routes of a landed folder from the package linked
	/// above it, swapping out any it spawned before, as one [`WorldBatch`] so
	/// its url space rebuilds once rather than twice per page.
	pub(crate) fn spawn_on_insert(
		ev: On<Insert<RoutesFolder>>,
		mut commands: Commands,
	) {
		let entity = ev.entity;
		commands.queue(move |world: &mut World| {
			WorldBatch::scoped(world, |world| Self::spawn_routes(world, entity))
		});
	}

	/// Observer: a package linked again, ie recompiled by a content reload,
	/// follows it in every folder beneath it. A first link has no folder beneath it yet,
	/// so this is the relink alone.
	pub(crate) fn respawn_on_relink(
		ev: On<Insert<LinkedPackage>>,
		children: Query<&Children>,
		folders: Query<(Entity, &RoutesFolder)>,
		mut commands: Commands,
	) {
		for (folder, declaration) in children
			.iter_descendants(ev.entity)
			.filter_map(|entity| folders.get(entity).ok())
		{
			commands.entity(folder).insert(declaration.clone());
		}
	}

	/// Spawn a route per page of `folder` that has none standing
	/// ([`FolderRoutes`]) and swap out those no longer among them. A page whose url cannot apply (a slug on an index) gets no route and is
	/// raised by name, its siblings serving.
	fn spawn_routes(world: &mut World, folder: Entity) -> Result {
		let Ok(entity) = world.get_entity(folder) else {
			return Ok(());
		};
		let declaration = entity
			.get::<RoutesFolder>()
			.cloned()
			.ok_or_else(|| bevyhow!("no `RoutesFolder` on {folder}"))?;
		let label = format!("<RoutesFolder src=\"{}\">", declaration.src);
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(folder))
			.map_err(|err| bevyhow!("{label}: {err}"))?;
		let package = linked.package();
		// what stands from the spawn before, none of it under another
		// declaration
		let previous = world
			.entity_mut(folder)
			.take::<FolderRoutes>()
			.filter(|previous| previous.folder == declaration)
			.unwrap_or_default();
		let mut current = FolderRoutes {
			folder: declaration.clone(),
			..default()
		};
		let mut spawned = Vec::new();
		let mut failed = Vec::new();
		let mut gathered =
			BTreeMap::<FwdPath, Vec<(Option<u32>, bool, FwdPath)>>::new();
		for (document, within, scene) in
			declaration.pages(package.files(), package.entry())
		{
			let route = match FolderRoutes::standing(
				world,
				previous.pages.get(document),
				&scene.meta,
			) {
				Some(route) => Ok(route),
				None => Self::spawn_page(
					world,
					folder,
					document,
					&within,
					&scene.meta,
				),
			};
			match route {
				Ok(route) => {
					spawned.push(route);
					current
						.pages
						.insert(document.clone(), (route, scene.meta.clone()));
					let parent = within.parent().unwrap_or_default();
					if !declaration.gathered.is_empty()
						&& declaration.gathered.passes(parent.as_str())
					{
						let order = world
							.get::<RouteMeta>(route)
							.and_then(|meta| meta.order);
						let attachment = is_attachment(&document);
						gathered.entry(parent).or_default().push((
							order,
							attachment,
							document.clone(),
						));
					}
				}
				Err(err) => failed.push(format!("`{document}`: {err}")),
			}
		}
		for (within, mut documents) in gathered {
			// a numbered page by its number, the rest of the markup after
			// them by path, then the attachments by path
			documents.sort_by_key(|(order, attachment, path)| {
				(order.is_none(), *order, *attachment, path.clone())
			});
			let documents = documents
				.into_iter()
				.map(|(_, _, document)| document)
				.collect::<Vec<_>>();
			let route =
				Self::check_gathered(world, &within, &spawned).map(|()| {
					FolderRoutes::standing(
						world,
						previous.gathered.get(&within),
						&documents,
					)
					.unwrap_or_else(|| {
						Self::spawn_gathered(world, folder, &within, &documents)
					})
				});
			match route {
				Ok(route) => {
					spawned.push(route);
					current.gathered.insert(within, (route, documents));
				}
				Err(err) => failed.push(format!("`{within}/`: {err}")),
			}
		}
		for route in spawned.iter().filter(|_| declaration.unlisted) {
			if let Some(mut meta) = world.get_mut::<RouteMeta>(*route)
				&& meta.visibility != RouteVisibility::Unlisted
			{
				meta.visibility = RouteVisibility::Unlisted;
			}
		}
		Self::swap_routes(world, folder, &spawned);
		world.entity_mut(folder).insert(current);
		match failed.is_empty() {
			true => Ok(()),
			// reported, never fatal: the healthy siblings are already serving
			false => Err(bevyhow!(
				"{label}: {} page(s) could not be served:\n{}",
				failed.len(),
				failed.join("\n")
			)
			.with_severity(Severity::Error)),
		}
	}

	/// Every page this folder serves of the documents among a package's
	/// `files`, in lexical path order, each with its path relative to
	/// [`src`](Self::src): a page file under it passing the
	/// [`filter`](Self::filter). The package's `entry` is its runtime's root,
	/// never a page, so a folder over the package's own root leaves it out.
	fn pages<'a>(
		&'a self,
		files: &'a FileIndex,
		entry: &'a FwdPath,
	) -> impl Iterator<Item = (&'a FwdPath, FwdPath, &'a SceneRef)> {
		files
			.beneath(&self.src)
			.filter(move |(document, ..)| *document != entry)
			.filter_map(move |(document, within, file)| {
				let scene = file.scene.as_ref()?;
				(Self::is_page(&within) && self.filter.passes(&within))
					.then_some((document, within, scene))
			})
	}

	/// Spawn the page `document`, at `within` this folder, as a hidden
	/// [`ScenePage`] route child of `folder`, its metadata inserted, for
	/// [`swap_routes`](Self::swap_routes) to unhide. Its [`RouteMeta`] is
	/// always among them, the default where it declares none, with the
	/// filename's order applied.
	fn spawn_page(
		world: &mut World,
		folder: Entity,
		document: &FwdPath,
		within: &FwdPath,
		meta: &Map,
	) -> Result<Entity> {
		let route_meta = match meta.get(RouteMeta::DEF.as_str()) {
			Ok(value) => value.clone().into_serde::<RouteMeta>()?,
			Err(_) => RouteMeta::default(),
		}
		.with_file_defaults(within);
		let path = Self::route_path_for(within, &route_meta)?;
		let types = world.resource::<AppTypeRegistry>().clone();
		let registry = types.read();
		let mut route = world.spawn((
			ChildOf(folder),
			route::new(path.as_str(), ScenePage::new(document.clone())),
			HttpMethod::Get,
			// a page is user facing, so it carries `PageRoute` and appears in
			// the nav
			PageRoute,
			RouteHidden,
		));
		for (nsid, value) in meta.iter() {
			let nsid = DefId::parse(nsid.as_str())?;
			// a component this binary does not register is left off, as an
			// unregistered tag still serves its page
			let Some(registration) =
				ReflectLexiconDef::registration(&registry, &nsid)
			else {
				continue;
			};
			let component = registration
				.data::<ReflectComponent>()
				.ok_or_else(|| bevyhow!("`{nsid}` is no component"))?;
			let reflected = ValueDeserializer::new(value.clone())
				.read_seed(TypedReflectDeserializer::new(
					registration,
					&registry,
				))
				.map_err(|err| bevyhow!("`{nsid}` does not read: {err}"))?;
			component.insert(
				&mut route,
				reflected.as_partial_reflect(),
				&registry,
			);
		}
		route.insert(route_meta);
		route.id().xok()
	}

	/// Check that no page of `spawned` serves the url of the gathered folder
	/// `within`, ie its `index.md`.
	///
	/// ## Errors
	/// Errors where one does.
	fn check_gathered(
		world: &World,
		within: &FwdPath,
		spawned: &[Entity],
	) -> Result {
		let partial = PathPartial::new(within.as_str());
		if spawned
			.iter()
			.any(|route| world.get::<PathPartial>(*route) == Some(&partial))
		{
			bevybail!(
				"a page already serves the folder's url, so it cannot be \
				 gathered into one"
			);
		}
		Ok(())
	}

	/// Spawn the folder `within` as one hidden [`FolderPage`] route child of
	/// `folder` reading `documents`, for [`swap_routes`](Self::swap_routes)
	/// to unhide, its order the folder name's number.
	fn spawn_gathered(
		world: &mut World,
		folder: Entity,
		within: &FwdPath,
		documents: &[FwdPath],
	) -> Entity {
		world
			.spawn((
				ChildOf(folder),
				route::new(
					within.as_str(),
					FolderPage::new(documents.iter().cloned()),
				),
				HttpMethod::Get,
				PageRoute,
				RouteHidden,
				RouteMeta::default().with_file_defaults(within),
			))
			.id()
	}

	/// Swap `folder`'s routes for those in `spawned`: every other route a previous
	/// spawn left (a child carrying a [`PathPartial`] not among them) is
	/// retired first, then the new ones are unhidden, so old and new paths never
	/// coexist in the tree (a duplicate fails the rebuild). Runs in one world
	/// access, so no request observes the window between; a route already
	/// [`Retired`] by an earlier swap is left to its sweep.
	fn swap_routes(world: &mut World, folder: Entity, spawned: &[Entity]) {
		let kept = spawned.iter().collect::<HashSet<_>>();
		let previous = world
			.entity(folder)
			.get::<Children>()
			.map(|children| {
				children
					.iter()
					.filter(|child| !kept.contains(child))
					.filter(|child| {
						let child = world.entity(*child);
						child.contains::<PathPartial>()
							&& !child.contains::<Retired>()
					})
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		for route in previous {
			Retired::retire(world, route);
		}
		for route in spawned {
			// one standing is shown already, and touching it rebuilds the tree
			let mut route = world.entity_mut(*route);
			if route.contains::<RouteHidden>() {
				route.remove::<RouteHidden>();
			}
		}
	}

	/// Whether `path`'s extension marks it as a page.
	fn is_page(path: &FwdPath) -> bool {
		path.extension()
			.is_some_and(|ext| PAGE_EXTENSIONS.contains(&ext))
	}

	/// The url a page serves at before its slug: the extension dropped and a
	/// trailing `index` collapsed to its folder, ie `docs/index.md` serves
	/// at `docs`.
	fn route_path_of(within: &FwdPath) -> Result<FwdPath> {
		let mut segments = within.segments();
		if let (Some(stem), Some(last)) =
			(within.file_stem(), segments.last_mut())
		{
			*last = stem;
		}
		if segments.last() == Some(&"index") {
			segments.pop();
		}
		FwdPath::from_segments(&segments)
	}

	/// The url a page serves at: [`route_path_of`](Self::route_path_of) with
	/// its `slug` renaming the final segment.
	///
	/// ## Errors
	/// Errors when an `index` page declares a slug. Such a page collapses into
	/// its folder, so the segment a slug would rename belongs to the
	/// FOLDER: `blog/index.md` with `slug = "journal"` would serve at
	/// `/journal` while every sibling post stayed under `/blog`.
	fn route_path_for(within: &FwdPath, meta: &RouteMeta) -> Result<FwdPath> {
		let route_path = Self::route_path_of(within)?;
		if meta.slug.is_none() {
			return Ok(route_path);
		}
		if within.file_stem() == Some("index") {
			bevybail!(
				"`{within}` declares a slug, but an index page collapses into its \
				 folder, so it has no page segment of its own to rename"
			);
		}
		meta.apply_slug(&route_path)
	}
}

#[cfg(all(test, feature = "compile", feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;

	fn world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// The package of `files` beside a `main.bsx` entry declaring `routes`
	/// under its router, loaded as a launch loads it.
	async fn site(
		world: &mut World,
		routes: &str,
		files: &[(&str, &str)],
	) -> Entity {
		let entry = format!("<Router>{routes}</Router>");
		let mut files = files.to_vec();
		files.push(("main.bsx", &entry));
		test_package::load_files(world, &files).await
	}

	/// The paths `root`'s tree serves, in tree order.
	fn paths(world: &World, root: Entity) -> Vec<String> {
		RouteTree::of(world, root)
			.unwrap()
			.flatten_nodes()
			.into_iter()
			.map(|node| node.path.to_string())
			.collect()
	}

	/// The entity serving `path` under `root`.
	fn route(world: &World, root: Entity, path: &[&str]) -> Entity {
		RouteTree::of(world, root)
			.unwrap()
			.find(path)
			.unwrap()
			.entity
	}

	/// `root` answering `path` as markdown.
	async fn get(world: &mut World, root: Entity, path: &str) -> String {
		world
			.entity_mut(root)
			.exchange(Request::get(path).with_accept(MediaType::Markdown))
			.await
			.unwrap_str()
			.await
	}

	#[beet_core::test]
	fn route_path_of() {
		RoutesFolder::route_path_of(&fwd_path!("docs/intro.md"))
			.unwrap()
			.xpect_eq(fwd_path!("docs/intro"));
		RoutesFolder::route_path_of(&fwd_path!("index.md"))
			.unwrap()
			.xpect_eq(FwdPath::default());
		RoutesFolder::route_path_of(&fwd_path!("docs/index.md"))
			.unwrap()
			.xpect_eq(fwd_path!("docs"));
		RoutesFolder::route_path_of(&fwd_path!("about.bsx"))
			.unwrap()
			.xpect_eq(fwd_path!("about"));
	}

	/// A page's formulas are answered as it is served, to every reader.
	#[beet_core::test]
	async fn serves_a_table_that_computes() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[(
			"routes/index.md",
			"| Item | Price | Qty | Cost |\n|---|---|---|---|\n\
				 | Beets | 2.50 | 4 | =Price * Qty |\n\
				 | Vinegar | 3.00 | 1 | =Price * Qty |\n\
				 | Total | | | =sum(Cost) |\n",
		)])
		.await;
		get(&mut world, root, "")
			.await
			.xpect_contains("| 10 ")
			.xpect_contains("| 13 ")
			.xnot()
			.xpect_contains("=");
		world
			.entity_mut(root)
			.exchange(Request::get("").with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
			.xpect_contains(r#"data-formula="=sum(Cost)""#)
			.xpect_contains(">13</td>");
	}

	/// Every page under the folder serves its activated scene at the url its path
	/// implies, an index collapsing to its folder.
	#[beet_core::test]
	async fn serves_each_page() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[
			("routes/index.md", "# Home\n\nwelcome"),
			("routes/docs/intro.md", "# Intro\n\nthe intro"),
			("routes/about.bsx", "<main><h1>About</h1></main>"),
			// outside the folder, so no page
			("notes.md", "# Notes"),
		])
		.await;
		paths(&world, root).xpect_eq(vec![
			"".to_string(),
			"about".into(),
			"docs/intro".into(),
		]);
		for (path, expected) in [
			("", "welcome"),
			("docs/intro", "the intro"),
			("about", "About"),
		] {
			get(&mut world, root, path).await.xpect_contains(expected);
		}
	}

	/// A numbered page declaring a `slug` serves at the slug and keeps the
	/// number as its order; a numbered page with none keeps the number in its
	/// url.
	#[beet_core::test]
	async fn slug_and_number() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[
			(
				"routes/blog/1-full-stack-bevy.md",
				"+++\n[RouteMeta]\nslug = \"full-stack-bevy\"\n+++\n\n# Post",
			),
			("routes/blog/10-later.md", "# Later"),
		])
		.await;
		let tree = RouteTree::of(&world, root).unwrap().clone();
		tree.find(&["blog", "1-full-stack-bevy"]).xpect_none();
		let slugged = tree.find(&["blog", "full-stack-bevy"]).unwrap().entity;
		world
			.get::<RouteMeta>(slugged)
			.unwrap()
			.order
			.xpect_eq(Some(1));
		let later = tree.find(&["blog", "10-later"]).unwrap().entity;
		world
			.get::<RouteMeta>(later)
			.unwrap()
			.order
			.xpect_eq(Some(10));
	}

	/// An index page has no segment of its own for a slug to rename, so it
	/// gets no route and is raised by name, its siblings serving.
	#[beet_core::test]
	async fn a_slug_on_an_index_is_refused() {
		let mut world = world();
		RaisedErrors::record(&mut world);
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[
			(
				"routes/blog/index.md",
				"+++\n[RouteMeta]\nslug = \"journal\"\n+++\n\n# Blog",
			),
			("routes/blog/post.md", "# Post"),
		])
		.await;
		paths(&world, root).xpect_eq(vec!["blog/post".to_string()]);
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("routes/blog/index.md")
			.xpect_contains("no page segment of its own");
	}

	/// A link to a document's file opens its page, resolved against the
	/// document writing it or the package's root, its fragment kept; a link to
	/// a file no page serves is kept as written, as is one to a page.
	#[beet_core::test]
	async fn a_link_to_a_document_opens_its_page() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[
			(
				"routes/reviews/4-index/1-stop.md",
				"[diff](../../diffs/4-index.md#items) [log](run.log) [rooted](/routes/diffs/5-links.md#rooted) [page](/diffs/5-links) [gone](/routes/gone.md)",
			),
			("routes/diffs/4-index.md", "# Diff"),
			("routes/diffs/5-links.md", "# Links"),
		])
		.await;
		world
			.entity_mut(root)
			.exchange(
				Request::get("reviews/4-index/1-stop")
					.with_accept(MediaType::Html),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains(r#"href="/diffs/4-index#items""#)
			.xpect_contains(r#"href="run.log""#)
			.xpect_contains(r#"href="/diffs/5-links#rooted""#)
			.xpect_contains(r#"href="/diffs/5-links""#)
			.xpect_contains(r#"href="/routes/gone.md""#);
	}

	/// A gathered folder is one page of its pages, the numbered in number
	/// order before the rest, each page served on its own beside it.
	#[beet_core::test]
	async fn a_gathered_folder_is_one_page() {
		let mut world = world();
		let root = site(
			&mut world,
			r#"<RoutesFolder src="plans" gathered="*/reviews/*"/>"#,
			&[
				("plans/folders/reviews/4-index/concept-diff.md", "the diff"),
				(
					"plans/folders/reviews/4-index/changes.patch",
					"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old line\n+the patch\n",
				),
				(
					"plans/folders/reviews/4-index/10-reply.md",
					"the second reply",
				),
				("plans/folders/reviews/4-index/2-reply.md", "the reply"),
				("plans/folders/reviews/4-index/1-stop.md", "the stop"),
				("plans/folders/index.md", "the plan"),
			],
		)
		.await;
		let page = get(&mut world, root, "folders/reviews/4-index").await;
		let at = |text: &str| page.find(text).unwrap();
		(at("the stop") < at("the reply")).xpect_true();
		(at("the reply") < at("the second reply")).xpect_true();
		(at("the second reply") < at("the diff")).xpect_true();
		// a patch, no markup, reads after every markup page
		(at("the diff") < at("the patch")).xpect_true();
		page.contains("the plan").xpect_false();
		get(&mut world, root, "folders/reviews/4-index/2-reply")
			.await
			.xpect_contains("the reply");
	}

	/// A review is one page of its changes: its turns, its concept diff,
	/// then its patch over two repositories beside the tree of their files,
	/// a symbol of the concept diff opening its hunk.
	#[beet_core::test]
	async fn a_review_is_one_page_of_its_changes() {
		let mut world = world();
		// served away from the machine the patch was made on
		world.insert_resource(LocalMachine(Some("elsewhere".into())));
		let review = "plans/folders/reviews/1-review";
		// a patch beside the change, told apart by its name
		const HELD: &str = "\
--- a/entry.bsx
+++ b/entry.bsx
@@ -1 +1 @@
-<the_old_entry/>
+<the_held_entry/>
";
		let patch = "\
Repository: alpha
Root: /runners/r1/repos/alpha
Machine: fixture-machine

diff --git a/alpha/src/lib.rs b/alpha/src/lib.rs
--- a/alpha/src/lib.rs
+++ b/alpha/src/lib.rs
@@ -10,3 +10,4 @@ mod a;
 mod a;
+mod the_new_module;
 mod c;
 mod d;
diff --git a/alpha/src/old.rs b/alpha/src/new.rs
similarity index 100%
rename from src/old.rs
rename to src/new.rs
Repository: beta
Root: /runners/r1/repos/beta
Machine: fixture-machine

diff --git a/beta/README.md b/beta/README.md
new file mode 100644
--- /dev/null
+++ b/beta/README.md
@@ -0,0 +1,2 @@
+# Beta
+the beta readme
";
		let files = [
			(format!("{review}/1-stop.md"), "the stop".to_string()),
			(format!("{review}/2-reply.md"), "the reply".into()),
			(
				format!("{review}/concept-diff.md"),
				"the diff [`a`](zed://file/runners/r1/repos/alpha/src/lib.rs:11)"
					.into(),
			),
			(format!("{review}/changes.patch"), patch.into()),
			(format!("{review}/held.patch"), HELD.into()),
		];
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		let root = site(
			&mut world,
			r#"<RoutesFolder src="plans" gathered="*/reviews/*"/>"#,
			&files,
		)
		.await;
		let page = world
			.entity_mut(root)
			.exchange(
				Request::get("folders/reviews/1-review")
					.with_accept(MediaType::Html),
			)
			.await
			.unwrap_str()
			.await;
		let at = |text: &str| page.find(text).unwrap();
		(at("the stop") < at("the reply")).xpect_true();
		(at("the reply") < at("the diff")).xpect_true();
		(at("the diff") < at("the_new_module")).xpect_true();
		(at("changes.patch</h2>") < at("the_new_module")).xpect_true();
		(at("the_new_module") < at("held.patch</h2>")).xpect_true();
		(at("held.patch</h2>") < at("the_held_entry")).xpect_true();
		// both repositories, each file's section, the renamed one once
		page.as_str()
			.xpect_contains(">alpha<")
			.xpect_contains(">beta<")
			.xpect_contains(r#"id="alpha/src/lib.rs""#)
			.xpect_contains(r#"id="beta/README.md""#)
			.xpect_contains("from src/old.rs")
			.xnot()
			.xpect_contains(r#"id="alpha/src/old.rs""#);
		page.matches(r#"id="alpha/src/new.rs""#).count().xpect_eq(1);
		// the tree links each file's section, with its counts
		for file in ["alpha/src/lib.rs", "alpha/src/new.rs", "beta/README.md"] {
			page.as_str().xpect_contains(format!(r##"href="#{file}""##));
		}
		page.as_str().xpect_contains("+1").xpect_contains("+2");
		// the symbol opens its hunk, and no editor link shows on this machine
		page.as_str()
			.xpect_contains(r##"href="#alpha/src/lib.rs:10""##)
			.xnot()
			.xpect_contains("zed://");
	}

	/// A page that fails to compile serves its refusal, each sibling
	/// serving as written.
	#[beet_core::test]
	async fn a_failed_page_serves_its_refusal() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[
			("routes/good.md", "# Good\n\nas written"),
			// no component has the field `name`
			("routes/bad.md", "---\nname: bad\n---\n\n# Bad"),
		])
		.await;
		paths(&world, root).xpect_eq(vec!["bad".to_string(), "good".into()]);
		get(&mut world, root, "good")
			.await
			.xpect_contains("as written");
		get(&mut world, root, "bad")
			.await
			.xpect_contains("`routes/bad.md` does not compile")
			.xpect_contains("has no field `name`")
			.xnot()
			.xpect_contains(".rs:");
	}

	/// The pages are in lexical path order whatever order the files were
	/// written in.
	#[beet_core::test]
	async fn rows_in_path_order() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="slides"/>"#, &[
			("slides/03-gamma.md", "# Gamma"),
			("slides/01-alpha.md", "# Alpha"),
			("slides/02-beta.md", "# Beta"),
		])
		.await;
		paths(&world, root).xpect_eq(vec![
			"01-alpha".to_string(),
			"02-beta".into(),
			"03-gamma".into(),
		]);
	}

	/// A filtered root folder and a scoped folder under a `<Route>` compose to the
	/// urls one unfiltered folder would serve, the excluded subtree listed once.
	#[beet_core::test]
	async fn a_filter_splits_a_folder() {
		let mut world = world();
		let root = site(
			&mut world,
			r#"<RoutesFolder src="routes" filter=GlobFilter{exclude:["blog/**"]}/>
			<Route path="blog"><RoutesFolder src="routes/blog"/></Route>"#,
			&[
				("routes/index.md", "# Home"),
				("routes/docs/intro.md", "# Intro"),
				("routes/blog/index.md", "# Blog"),
				("routes/blog/1-post.md", "# Post"),
			],
		)
		.await;
		paths(&world, root).xpect_eq(vec![
			"".to_string(),
			"blog".into(),
			"blog/1-post".into(),
			"docs/intro".into(),
		]);
	}

	/// Each route carries the metadata its page declares, markdown
	/// frontmatter and a BSX root spread alike, read off the package record,
	/// and a page declaring no `RouteMeta` carries the default, so every
	/// title is known with no page body fetched.
	#[beet_core::test]
	async fn an_unlisted_folder_lists_no_page() {
		let mut world = world();
		let root = site(
			&mut world,
			r#"<RoutesFolder src="routes" unlisted=true/>"#,
			&[
				("routes/index.md", "# Work"),
				(
					"routes/1-first.md",
					"+++\n[RouteMeta]\nvisibility = \"public\"\n+++\n\n# First",
				),
			],
		)
		.await;
		for path in [&[] as &[&str], &["1-first"]] {
			let meta = world.get::<RouteMeta>(route(&world, root, path));
			RouteMeta::is_listed(meta, None).xpect_false();
		}
		world
			.get::<RouteMeta>(route(&world, root, &["1-first"]))
			.unwrap()
			.order
			.xpect_eq(Some(1));
	}

	#[beet_core::test]
	async fn routes_carry_their_meta_without_a_fetch() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[
			(
				"routes/docs/intro.md",
				"+++\ntitle = \"Getting Started\"\n\n[RouteMeta]\norder = 2\n+++\n\n# Intro",
			),
			(
				"routes/blog/index.bsx",
				r#"<Entity {DocMeta{title: "The Harvest", created: "2025-09-06"}} {RouteMeta{sidebar_label: "Blog"}}><h1>Blog</h1></Entity>"#,
			),
			("routes/post.md", "+++\ntitle = \"A Post\"\n+++\n\n# Post"),
		])
		.await;
		let intro = route(&world, root, &["docs", "intro"]);
		world
			.get::<DocMeta>(intro)
			.unwrap()
			.title
			.as_deref()
			.xpect_eq(Some("Getting Started"));
		world
			.get::<RouteMeta>(intro)
			.unwrap()
			.order
			.xpect_eq(Some(2));
		let blog = route(&world, root, &["blog"]);
		let meta = world.get::<DocMeta>(blog).unwrap();
		meta.title.as_deref().xpect_eq(Some("The Harvest"));
		meta.created
			.unwrap()
			.format_long()
			.xpect_eq("6 September 2025");
		world
			.get::<RouteMeta>(blog)
			.unwrap()
			.sidebar_label
			.as_deref()
			.xpect_eq(Some("Blog"));
		let post = route(&world, root, &["post"]);
		world
			.get::<RouteMeta>(post)
			.unwrap()
			.clone()
			.xpect_eq(RouteMeta::default());
		// no page's body was fetched: only the entry's scene is held
		world.resource::<PrefabCache>().len().xpect_eq(1);
	}

	/// A page's sidebar lists every other page's title, read off the routes,
	/// while
	/// the only bodies fetched are the entry's, the layout's and the page
	/// requested.
	#[beet_core::test]
	async fn the_sidebar_lists_every_title_fetching_one_page() {
		let mut world = world();
		let root = test_package::load_files(&mut world, &[
			(
				"main.bsx",
				r#"<Router {Layout(Document("Layout.bsx"))}><RoutesFolder src="routes"/></Router>"#,
			),
			(
				"Layout.bsx",
				"<html><body><nav><RouteSidebar/></nav><main><slot/></main></body></html>",
			),
			("routes/index.md", "# Home"),
			("routes/alpha.md", "+++\ntitle = \"Alpha Page\"\n+++\n\n# Alpha"),
			("routes/beta.md", "+++\ntitle = \"Beta Page\"\n+++\n\n# Beta"),
		])
		.await;
		world
			.entity_mut(root)
			.exchange(Request::get("alpha").with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
			.xpect_contains("Alpha Page")
			.xpect_contains("Beta Page");
		world.resource::<PrefabCache>().len().xpect_eq(3);
	}

	/// A section naming a component this binary does not register leaves the
	/// page serving with every declaration that did resolve.
	#[beet_core::test]
	async fn an_unknown_section_keeps_the_page() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesFolder src="routes"/>"#, &[(
			"routes/post.md",
			"+++\ntitle = \"Post\"\n[NotInThisBinary]\nfoo = \"bar\"\n+++\n\n# Post",
		)])
		.await;
		let post = route(&world, root, &["post"]);
		world
			.get::<DocMeta>(post)
			.unwrap()
			.title
			.as_deref()
			.xpect_eq(Some("Post"));
	}

	/// Every document of a package carries its metadata on the package
	/// record, routed or not, so a lister with no router (a file explorer)
	/// reads each title with no scene fetched.
	#[beet_core::test]
	async fn every_document_carries_its_metadata() {
		let mut world = world();
		let root = site(&mut world, "", &[
			("routes/post.md", "+++\ntitle = \"A Post\"\n+++\n\n# Post"),
			(
				"notes/plan.bsx",
				r#"<Entity {DocMeta{title: "The Plan"}}><p>plan</p></Entity>"#,
			),
			("notes/untitled.md", "# Untitled"),
		])
		.await;
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let title = |path: &str| {
			linked
				.package()
				.files()
				.scene(&FwdPath::new(path).unwrap())
				.unwrap()
				.meta
				.get(DocMeta::DEF.as_str())
				.ok()
				.map(|value| value.clone().into_serde::<DocMeta>().unwrap())
				.and_then(|meta| meta.title)
		};
		title("routes/post.md").xpect_eq(Some("A Post".to_string()));
		title("notes/plan.bsx").xpect_eq(Some("The Plan".to_string()));
		title("notes/untitled.md").xpect_none();
		// only the entry's scene was fetched
		world.resource::<PrefabCache>().len().xpect_eq(1);
	}

	/// A folder's pages land as one batch, so spawning them again rebuilds the url
	/// space once, where each page used to rebuild it twice, spawned and
	/// unhidden.
	#[beet_core::test]
	async fn a_respawn_rebuilds_once() {
		let mut world = world();
		let pages = (0..10)
			.map(|index| {
				(format!("routes/page-{index}.md"), format!("# {index}"))
			})
			.collect::<Vec<_>>();
		let files = pages
			.iter()
			.map(|(path, body)| (path.as_str(), body.as_str()))
			.collect::<Vec<_>>();
		let root =
			site(&mut world, r#"<RoutesFolder src="routes"/>"#, &files).await;
		let (folder, declaration) = world
			.query::<(Entity, &RoutesFolder)>()
			.single(&world)
			.map(|(folder, declaration)| (folder, declaration.clone()))
			.unwrap();
		RouteTree::count_rebuilds(&mut world);
		// every route stands, so there is nothing to rebuild
		world.entity_mut(folder).insert(declaration.clone());
		world.flush();
		RouteTree::rebuilds(&world).xpect_eq(0);
		world.entity_mut(folder).insert(declaration.with_unlisted());
		world.flush();
		RouteTree::rebuilds(&world).xpect_eq(1);
		paths(&world, root).len().xpect_eq(10);
	}

	/// A package linked again swaps the routes of the pages that came or whose
	/// metadata moved: a new page serves, a route a request still holds
	/// outlives its retirement, hidden from dispatch, until that request
	/// answers, and a page whose body alone changed answers it at the route it
	/// had.
	#[beet_core::test]
	async fn a_relink_swaps_the_routes() {
		let mut world =
			(MinimalPlugins, AsyncPlugin, RouterPlugin).into_world();
		let store = test_package::store(&[
			("routes/about.md", "# About"),
			("routes/news.md", "# News"),
			("routes/team.md", "# Team"),
			(
				"main.bsx",
				r#"<Router><RoutesFolder src="routes"/></Router>"#,
			),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let news = route(&world, root, &["news"]);
		let team = route(&world, root, &["team"]);
		let about = route(&world, root, &["about"]);
		let in_flight = world.get::<RouteInFlight>(about).unwrap().begin();

		for (path, text) in [
			("routes/new.md", "# New page"),
			(
				"routes/about.md",
				"+++\ntitle = \"About us\"\n+++\n\n# About",
			),
			("routes/news.md", "# Fresh news"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		world.flush();
		get(&mut world, root, "new")
			.await
			.xpect_contains("New page");
		get(&mut world, root, "news")
			.await
			.xpect_contains("Fresh news");
		route(&world, root, &["news"]).xpect_eq(news);
		route(&world, root, &["team"]).xpect_eq(team);
		route(&world, root, &["about"]).xpect_not_eq(about);
		world.entity(about).contains::<Retired>().xpect_true();
		drop(in_flight);
		world.update_local();
		world.get_entity(about).is_err().xpect_true();
	}
}
