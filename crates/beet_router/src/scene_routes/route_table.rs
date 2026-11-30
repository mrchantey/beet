//! The route table: a `<RoutesDir>`'s pages listed at compile, so a runtime
//! spawns its routes from the package record with no page read.
//!
//! [`RoutesDir`] is the authored declaration. At compile it hoists onto its
//! document's scene record ([`RoutesDirs`], scene meta), and once the whole
//! branch is compiled the router's package meta lists every document under
//! the declared directory, applies the url rules (the extension dropped, a
//! trailing `index` collapsed, a `slug` renaming the last segment, a numbered
//! prefix setting the order and staying in the url) and writes the rows, each
//! page's metadata read off its scene record, into the package record's
//! [`RouteTable`]. At runtime the declaration's observer spawns one
//! [`ScenePage`] route per row carrying that metadata, so the route tree, the
//! sidebar, the index, the sitemap and the feed know every page without
//! fetching one, and a page's body is activated per request from its cached
//! prefab.
//!
//! The table rides the package record, so each branch has its own, and a
//! relinked package (a content reload's recompile) swaps every dir's rows,
//! retiring the old routes before the new ones show, so a request in flight
//! keeps its route.
//!
//! ```mermaid
//! flowchart TD
//!     dir[RoutesDir in a document] --> scene[RoutesDirs on its scene record]
//!     scene --> table[RouteTable rows on the package record]
//!     table --> spawn[one ScenePage route per row, its metadata hoisted]
//!     spawn --> request[a request activates the page's prefab]
//! ```
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::reflect::ReflectComponent;
use bevy::reflect::TypeRegistry;
use bevy::reflect::serde::TypedReflectDeserializer;
use bevy::reflect::serde::TypedReflectSerializer;
use serde::de::DeserializeSeed;

/// Serves one route per page under `src`, a directory of the package, listed
/// when the package compiles (see the module docs).
///
/// Route paths mirror the file tree: `docs/intro.md` serves at `docs/intro`,
/// and an `index.*` file collapses to its directory (`docs/index.md` serves at
/// `docs`). A page's [`RouteMeta`] then has the last word on both the url and
/// the ordering: a `slug` renames the final segment and a leading `<number>-`
/// on the filename sets the nav order, so `blog/1-full-stack-bevy.md`
/// declaring `slug = "full-stack-bevy"` reads first and serves at
/// `blog/full-stack-bevy`. Add a [`PathPartial`] alongside to prefix every
/// route.
///
/// A [`filter`](Self::filter) narrows which pages are served, so one directory
/// can be served by several dirs: the root excludes a subtree another serves
/// under its own [`Route`](crate::prelude::route), giving that subtree its own
/// layout and redirects while the urls stay where they were.
///
/// ```bsx
/// <RoutesDir src="routes" filter={GlobFilter{exclude:["blog/**"]}}/>
/// <Route path="blog" {Layout(Document("templates/ArticleLayout.bsx"))}>
///     <RoutesDir src="routes/blog"/>
/// </Route>
/// ```
#[derive(
	Debug, Default, Clone, PartialEq, Component, Reflect, Serialize, Deserialize,
)]
#[reflect(Component, Default, SceneMeta)]
pub struct RoutesDir {
	/// The pages' directory, a path in the package.
	pub src: FwdPath,
	/// Which of `src`'s pages to serve, matched against each page's path
	/// relative to `src` (eg `blog/1-post.md`). Open by default.
	///
	/// A bare string or list authors the include allowlist
	/// (`filter="docs/**"`); the struct literal names either list
	/// (`filter={GlobFilter{exclude:["blog/**"]}}`).
	pub filter: GlobFilter,
}

/// Every [`RoutesDir`] a document declares, scene meta of its record, which
/// the router's package meta reads to write the [`RouteTable`].
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, PackageMeta, Serialize, Deserialize)]
pub struct RoutesDirs(pub Vec<RoutesDir>);

/// The router's package meta, `org.beet.router#routeTable`: the pages of every
/// [`RoutesDir`] a package declares, one entry per distinct declaration.
///
/// Keyed by the declaration's value, since its rows are a function of that
/// value and the branch's files alone: two dirs declaring the same `src` and
/// `filter` serve the same rows, and a dir finds its own the moment it lands.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct RouteTable(pub Vec<RouteTableEntry>);

/// One [`RoutesDir`] declaration and the pages it serves.
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct RouteTableEntry {
	/// The declaration.
	pub dir: RoutesDir,
	/// Its pages, in lexical path order.
	pub rows: Vec<RouteRow>,
}

/// One page of a [`RoutesDir`].
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct RouteRow {
	/// The page's document, a path in the package.
	pub document: FwdPath,
	/// The url it serves at, relative to its dir.
	pub path: FwdPath,
	/// The metadata the page declares, each frontmatter component of its scene
	/// record keyed by its NSID, its [`RouteMeta`] always among them with the
	/// filename's order applied.
	pub meta: Map,
}

/// The page file extensions a [`RoutesDir`] serves, an Office file's among
/// them where the formats are linked.
#[cfg(not(feature = "ooxml"))]
const PAGE_EXTENSIONS: &[&str] = &["md", "mdx", "markdown", "html", "bsx"];
#[cfg(feature = "ooxml")]
const PAGE_EXTENSIONS: &[&str] = &[
	"md", "mdx", "markdown", "html", "bsx", "docx", "pptx", "xlsx",
];

impl RoutesDir {
	/// Serve the pages under `src`, a directory of the package.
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

	/// Observer: spawn the routes of a landed dir from the [`RouteTable`] of
	/// the package linked above it, swapping out any it spawned before.
	pub(crate) fn spawn_on_insert(
		ev: On<Insert<RoutesDir>>,
		mut commands: Commands,
	) {
		let entity = ev.entity;
		commands
			.queue(move |world: &mut World| Self::spawn_routes(world, entity));
	}

	/// Observer: a package linked again, ie recompiled by a content reload,
	/// swaps the rows of every dir beneath it. A first link has no dir beneath
	/// it yet, so this is the relink alone.
	pub(crate) fn respawn_on_relink(
		ev: On<Insert<LinkedPackage>>,
		children: Query<&Children>,
		dirs: Query<(Entity, &RoutesDir)>,
		mut commands: Commands,
	) {
		for (dir, declaration) in children
			.iter_descendants(ev.entity)
			.filter_map(|entity| dirs.get(entity).ok())
		{
			commands.entity(dir).insert(declaration.clone());
		}
	}

	/// Spawn `dir`'s rows as routes and swap out the set before them.
	fn spawn_routes(world: &mut World, dir: Entity) -> Result {
		let Ok(entity) = world.get_entity(dir) else {
			return Ok(());
		};
		let declaration = entity
			.get::<RoutesDir>()
			.cloned()
			.ok_or_else(|| bevyhow!("no `RoutesDir` on {dir}"))?;
		let label = format!("<RoutesDir src=\"{}\">", declaration.src);
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(dir))
			.map_err(|err| bevyhow!("{label}: {err}"))?;
		let rows = linked
			.package()
			.body()
			.try_get::<RouteTable>()?
			.unwrap_or_default()
			.0
			.into_iter()
			.find(|entry| entry.dir == declaration)
			.map(|entry| entry.rows)
			.ok_or_else(|| {
				bevyhow!(
					"{label}: the package record lists no routes for it, so \
					 it was compiled by a binary without the router"
				)
			})?;
		let spawned = rows
			.into_iter()
			.map(|row| row.spawn(world, dir))
			.collect::<Result<Vec<_>>>()?;
		Self::swap_routes(world, dir, &spawned);
		Ok(())
	}

	/// Swap `dir`'s routes for the ones just `spawned`: every route a previous
	/// spawn left (a child carrying a [`PathPattern`] not among them) is
	/// retired first, then the new set is unhidden, so at no flush do old and
	/// new paths coexist in the tree (a duplicate fails the rebuild). Runs in
	/// one world access, so no request observes the window between; a route
	/// already [`Retired`] by an earlier swap is left to its sweep.
	fn swap_routes(world: &mut World, dir: Entity, spawned: &[Entity]) {
		let previous = world
			.entity(dir)
			.get::<Children>()
			.map(|children| {
				children
					.iter()
					.filter(|child| !spawned.contains(child))
					.filter(|child| {
						let child = world.entity(*child);
						child.contains::<PathPattern>()
							&& !child.contains::<Retired>()
					})
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		for route in previous {
			Retired::retire(world, route);
		}
		for route in spawned {
			world.entity_mut(*route).remove::<RouteHidden>();
		}
	}

	/// The rows of this dir over a package's documents, `scenes` by path, in
	/// lexical path order: the url rules applied to each page under
	/// [`src`](Self::src) passing the [`filter`](Self::filter), its
	/// frontmatter components read off its scene record. The package's
	/// `entry` is its runtime's root, never a page, so a dir over the
	/// package's own directory leaves it out.
	///
	/// ## Errors
	/// Errors naming the document whose `slug` cannot apply, or whose
	/// metadata does not read.
	pub(crate) fn rows(
		&self,
		scenes: &BTreeMap<FwdPath, EntityBodyRecord>,
		entry: &FwdPath,
		registry: &TypeRegistry,
	) -> Result<Vec<RouteRow>> {
		scenes
			.iter()
			.filter(|(document, _)| *document != entry)
			.filter_map(|(document, record)| {
				let within = match self.src.is_empty() {
					true => document.clone(),
					false => document.strip_prefix(&self.src)?,
				};
				(Self::is_page(&within) && self.filter.passes(&within))
					.then_some((document, within, record))
			})
			.map(|(document, within, record)| {
				RouteRow::new(document, &within, record, registry)
					.map_err(|err| bevyhow!("`{document}`: {err}"))
			})
			.collect()
	}

	/// Whether `path`'s extension marks it as a page.
	fn is_page(path: &FwdPath) -> bool {
		path.extension()
			.is_some_and(|ext| PAGE_EXTENSIONS.contains(&ext))
	}

	/// The url a page serves at before its slug: the extension dropped and a
	/// trailing `index` collapsed to its directory, ie `docs/index.md` serves
	/// at `docs`. Shared with the codegen collection scan, so a url never
	/// depends on which listed the file.
	pub(crate) fn route_path_of(within: &FwdPath) -> Result<FwdPath> {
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
	/// its directory, so the segment a slug would rename belongs to the
	/// DIRECTORY: `blog/index.md` with `slug = "journal"` would serve at
	/// `/journal` while every sibling post stayed under `/blog`.
	fn route_path_for(within: &FwdPath, meta: &RouteMeta) -> Result<FwdPath> {
		let route_path = Self::route_path_of(within)?;
		if meta.slug.is_none() {
			return Ok(route_path);
		}
		if within.file_stem() == Some("index") {
			bevybail!(
				"`{within}` declares a slug, but an index page collapses into its \
				 directory, so it has no page segment of its own to rename"
			);
		}
		meta.apply_slug(&route_path)
	}
}

impl SceneMeta for RoutesDir {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let dir = cx.get::<Self>()?.clone();
		let mut dirs = cx.meta_mut::<RoutesDirs>();
		if !dirs.0.contains(&dir) {
			dirs.0.push(dir);
		}
		Ok(())
	}
}

impl PackageMeta for RoutesDirs {
	fn apply(cx: &mut PackageMetaContext) -> Result {
		let dirs = cx.scene().get::<Self>()?;
		let types = cx.world.resource::<AppTypeRegistry>().clone();
		let registry = types.read();
		for dir in dirs.0 {
			let listed =
				cx.world.get::<RouteTable>(cx.meta).is_some_and(|table| {
					table.0.iter().any(|entry| entry.dir == dir)
				});
			if listed {
				continue;
			}
			let rows = dir.rows(cx.scenes, cx.entry, &registry)?;
			cx.meta_mut::<RouteTable>()
				.0
				.push(RouteTableEntry { dir, rows });
		}
		Ok(())
	}
}

impl RouteRow {
	/// The row of the page `document`, at `within` its dir, read off its scene
	/// `record`.
	fn new(
		document: &FwdPath,
		within: &FwdPath,
		record: &EntityBodyRecord,
		registry: &TypeRegistry,
	) -> Result<Self> {
		let route = record
			.try_get::<RouteMeta>()?
			.unwrap_or_default()
			.with_file_defaults(within);
		let path = RoutesDir::route_path_for(within, &route)?;
		let mut meta = Map::default();
		for (nsid, value) in record.components().filter(|(nsid, _)| {
			ReflectLexiconDef::registration(registry, nsid).is_some_and(
				|registration| {
					registration.data::<ReflectFrontmatter>().is_some()
				},
			)
		}) {
			meta.insert(nsid.as_str(), Value::from(value.clone()));
		}
		meta.insert(
			RouteMeta::NSID.as_str(),
			Value::from_serde(TypedReflectSerializer::new(&route, registry))?,
		);
		Self {
			document: document.clone(),
			path,
			meta,
		}
		.xok()
	}

	/// Spawn this row as a hidden [`ScenePage`] route child of `dir`, its
	/// metadata inserted, for [`RoutesDir::swap_routes`] to unhide.
	fn spawn(self, world: &mut World, dir: Entity) -> Result<Entity> {
		let types = world.resource::<AppTypeRegistry>().clone();
		let registry = types.read();
		let mut route = world.spawn((
			ChildOf(dir),
			route::new(
				self.path.as_str(),
				ScenePage::new(self.document.clone()),
			),
			HttpMethod::Get,
			ExportStrategy::Static,
			// a page is user facing, so it carries `PageRoute` and appears in
			// the nav
			PageRoute,
			RouteHidden,
		));
		for (nsid, value) in self.meta.iter() {
			let nsid = Nsid::parse(nsid.as_str())?;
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
			let reflected =
				TypedReflectDeserializer::new(registration, &registry)
					.deserialize(ValueDeserializer::new(value.clone()))
					.map_err(|err| {
						bevyhow!(
							"`{}`: `{nsid}` does not read: {err}",
							self.document
						)
					})?;
			component.insert(
				&mut route,
				reflected.as_partial_reflect(),
				&registry,
			);
		}
		route.id().xok()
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
		RoutesDir::route_path_of(&fwd_path!("docs/intro.md"))
			.unwrap()
			.xpect_eq(fwd_path!("docs/intro"));
		RoutesDir::route_path_of(&fwd_path!("index.md"))
			.unwrap()
			.xpect_eq(FwdPath::default());
		RoutesDir::route_path_of(&fwd_path!("docs/index.md"))
			.unwrap()
			.xpect_eq(fwd_path!("docs"));
		RoutesDir::route_path_of(&fwd_path!("about.bsx"))
			.unwrap()
			.xpect_eq(fwd_path!("about"));
	}

	/// Every page under the dir serves its activated scene at the url its path
	/// implies, an index collapsing to its directory.
	#[beet_core::test]
	async fn serves_each_page() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesDir src="routes"/>"#, &[
			("routes/index.md", "# Home\n\nwelcome"),
			("routes/docs/intro.md", "# Intro\n\nthe intro"),
			("routes/about.bsx", "<main><h1>About</h1></main>"),
			// outside the dir, so no page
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
		let root = site(&mut world, r#"<RoutesDir src="routes"/>"#, &[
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

	/// An index page has no segment of its own for a slug to rename, so the
	/// package does not compile, naming it.
	#[beet_core::test]
	async fn a_slug_on_an_index_is_refused() {
		let mut world = world();
		let store = test_package::store(&[
			(
				"routes/blog/index.md",
				"+++\n[RouteMeta]\nslug = \"journal\"\n+++\n\n# Blog",
			),
			("main.bsx", r#"<Router><RoutesDir src="routes"/></Router>"#),
		])
		.await;
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile_documents(&world, &store).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("routes/blog/index.md")
			.xpect_contains("no page segment of its own");
	}

	/// The rows are in lexical path order whatever order the files were
	/// written in.
	#[beet_core::test]
	async fn rows_in_path_order() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesDir src="slides"/>"#, &[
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

	/// A filtered root dir and a scoped dir under a `<Route>` compose to the
	/// urls one unfiltered dir would serve, the excluded subtree listed once.
	#[beet_core::test]
	async fn a_filter_splits_a_dir() {
		let mut world = world();
		let root = site(
			&mut world,
			r#"<RoutesDir src="routes" filter={GlobFilter{exclude:["blog/**"]}}/>
			<Route path="blog"><RoutesDir src="routes/blog"/></Route>"#,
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
	/// frontmatter and a BSX root spread alike, read off the scene records,
	/// and a page declaring no `RouteMeta` carries the default, so every
	/// title is known with no page body fetched.
	#[beet_core::test]
	async fn routes_carry_their_meta_without_a_fetch() {
		let mut world = world();
		let root = site(&mut world, r#"<RoutesDir src="routes"/>"#, &[
			(
				"routes/docs/intro.md",
				"+++\ntitle = \"Getting Started\"\n\n[RouteMeta]\norder = 2\n+++\n\n# Intro",
			),
			(
				"routes/blog/index.bsx",
				r#"<Fragment {DocMeta{title: "The Harvest", created: "2025-09-06"}} {RouteMeta{sidebar_label: "Blog"}}><h1>Blog</h1></Fragment>"#,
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
				r#"<Router {Layout(Document("Layout.bsx"))}><RoutesDir src="routes"/></Router>"#,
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
		let root = site(&mut world, r#"<RoutesDir src="routes"/>"#, &[(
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

	/// A package declaring no `RoutesDir` carries no table.
	#[beet_core::test]
	async fn no_dir_no_table() {
		let mut world = world();
		let root = site(&mut world, "", &[("routes/post.md", "# Post")]).await;
		world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.body()
			.try_get::<RouteTable>()
			.unwrap()
			.xpect_none();
	}

	/// A page added swaps the rows as the package is linked again: the new page
	/// serves, and a route a request still holds outlives its retirement, hidden
	/// from dispatch, until that request answers.
	#[beet_core::test]
	async fn a_relink_swaps_the_rows() {
		let mut world =
			(MinimalPlugins, AsyncPlugin, RouterPlugin).into_world();
		let store = test_package::store(&[
			("routes/about.md", "# About"),
			("main.bsx", r#"<Router><RoutesDir src="routes"/></Router>"#),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let about = route(&world, root, &["about"]);
		let in_flight = world.get::<RouteInFlight>(about).unwrap().begin();

		store
			.insert(&fwd_path!("routes/new.md"), "# New page")
			.await
			.unwrap();
		world
			.run_async_local_then(async move |world| {
				entry_build::relink_entry(&world, root).await
			})
			.await
			.unwrap();
		world.flush();
		get(&mut world, root, "new")
			.await
			.xpect_contains("New page");
		route(&world, root, &["about"]).xpect_not_eq(about);
		world.entity(about).contains::<Retired>().xpect_true();
		drop(in_flight);
		world.update_local();
		world.get_entity(about).is_err().xpect_true();
	}
}
