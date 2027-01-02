//! The one page walk the syndication routes share.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A page a syndication route lists: where it serves and what it was authored
/// with.
#[derive(Debug, Clone)]
pub(crate) struct SyndicationPage {
	/// The route path within the router's url space, ie `blog/ecs-router`.
	pub path: FwdPath,
	/// The page's authored metadata. Defaulted for a page that declared none,
	/// which is public like any other.
	pub meta: DocMeta,
	/// Who the page credits.
	pub credits: Credits,
	/// The page's route entity.
	pub route: Entity,
	/// The package document the page serves, `None` for a route serving
	/// none ([`ScenePage`]).
	pub document: Option<FwdPath>,
}

impl SyndicationPage {
	/// Whether the page is its folder's index, listing the folder rather
	/// than being an entry in it, whatever its `created`
	/// ([`FolderMeta::is_index`]).
	pub fn is_folder_index(&self) -> bool {
		self.document.as_ref().is_some_and(FolderMeta::is_index)
	}
}

/// Everything a syndication route serializes from: the pages in its scope, the
/// scope itself, and the package identity their urls and titles resolve
/// against.
///
/// Cloned out of the world by [`SyndicationQuery::scope`] so a handler can
/// serialize (and, for a full-content feed, render pages) without holding the
/// world.
pub(crate) struct SyndicationScope {
	/// The listed pages under this route's scope, in route-tree order.
	pub pages: Vec<SyndicationPage>,
	/// The path this route is declared at, ie the url a feed names as its own
	/// scope root.
	pub root: FwdPath,
	/// The site identity: the fallback title and description, and the origin
	/// every absolute url is joined onto.
	pub package: RuntimeConfig,
	/// The entity owning this url space's [`RouteTree`], ie where a
	/// full-content document re-enters dispatch to render a page.
	pub router: Entity,
}

impl SyndicationScope {
	/// A page path as an absolute url, ie
	/// [`RuntimeConfig::absolute_url`] against this site's origin.
	pub fn url(&self, path: &FwdPath) -> Result<Url> {
		self.package.absolute_url(path.as_str())
	}

	/// `page`'s own content, nothing a layout contributed, rendered as
	/// `media_type`: the `--root=content` render of [`LivePage::scoped`], the
	/// one boundary every syndication consumer reads, so a feed and a search
	/// index can never disagree about where a page's content begins.
	///
	/// `None` when the page fails to render, with a warning naming it: one
	/// broken page drops its own entry rather than failing the whole document.
	/// Recursion is not a hazard, since a page never requests the feed.
	pub async fn render_content(
		&self,
		world: &AsyncWorld,
		page: &SyndicationPage,
		media_type: MediaType,
	) -> Option<String> {
		let request = Request::get(page.path.with_leading_slash())
			.with_param("root", "content");
		LivePage::scoped(&world.entity(self.router), request, async |live| {
			live.render(&media_type).await
		})
		.await
		.and_then(|bytes| bytes.as_utf8().map(str::to_string))
		.inspect_err(|err| {
			warn!(
				"syndication: skipping '{}', it failed to render: {err}",
				page.path
			)
		})
		.ok()
	}
}

/// The route-tree walk every syndication route shares: from the declaring
/// route, find the url space it belongs to, scope to the subtree it was
/// declared in, and collect the listed pages beneath it.
///
/// A [`SystemParam`] rather than an ad-hoc traversal because four async
/// handlers read the same three-query shape through `with_state`.
#[derive(SystemParam)]
pub(crate) struct SyndicationQuery<'w, 's> {
	trees: AncestorQuery<'w, 's, &'static RouteTree>,
	paths: Query<'w, 's, &'static PathPattern>,
	metas: Query<'w, 's, &'static DocMeta>,
	route_metas: Query<'w, 's, &'static RouteMeta>,
	drafts: Res<'w, DraftPolicy>,
	scene_pages: Query<'w, 's, &'static ScenePage>,
	actors: ActorQuery<'w, 's>,
	package: Res<'w, RuntimeConfig>,
}

impl SyndicationQuery<'_, '_> {
	/// The site identity every url resolves against.
	pub fn package(&self) -> &RuntimeConfig { &self.package }

	/// Who `meta` credits, a document's of the package linked at or above
	/// `entity` ([`ActorQuery::credits`]).
	pub fn credits(&self, entity: Entity, meta: &DocMeta) -> Result<Credits> {
		self.actors.credits(entity, meta)
	}

	/// The scope of the syndication route at `route`.
	///
	/// # Errors
	/// Errors when the route is in no [`RouteTree`], ie it has no [`Router`]
	/// ancestor.
	///
	/// [`Router`]: crate::prelude::Router
	pub fn scope(&self, route: Entity) -> Result<SyndicationScope> {
		// this route's own position minus its filename segment, so a
		// `<Sitemap/>` serving at `blog/sitemap.xml` covers the `blog` subtree
		// and one at the root covers the whole url space
		let root = self
			.paths
			.get(route)?
			.annotated_path()
			.parent()
			.unwrap_or_default();
		SyndicationScope {
			pages: self.listed(route, &root)?,
			root,
			package: self.package.clone(),
			router: self.trees.get_entity(route)?,
		}
		.xok()
	}

	/// The listed pages under `root` in the url space `entity` belongs to, in
	/// route-tree order: every public page, never a draft or an unlisted one,
	/// in any build. The one selection every syndication face lists, a social
	/// card set and a standard.site publication included.
	///
	/// # Errors
	/// Errors when `entity` is in no [`RouteTree`], and where a page credits
	/// an author who is no actor of its package.
	pub fn listed(
		&self,
		entity: Entity,
		root: &FwdPath,
	) -> Result<Vec<SyndicationPage>> {
		self.pages_of(self.trees.get(entity)?, root)
	}

	/// [`listed`](Self::listed), `None` until `entity`'s url space has its
	/// [`RouteTree`], for what is asked as a site loads.
	///
	/// # Errors
	/// Errors where a page credits an author who is no actor of its package.
	pub fn try_listed(
		&self,
		entity: Entity,
		root: &FwdPath,
	) -> Result<Option<Vec<SyndicationPage>>> {
		self.trees
			.get(entity)
			.ok()
			.map(|tree| self.pages_of(tree, root))
			.transpose()
	}

	fn pages_of(
		&self,
		tree: &RouteTree,
		root: &FwdPath,
	) -> Result<Vec<SyndicationPage>> {
		// a draft is invisible in production exactly as it is to dispatch;
		// the syndication routes additionally drop every
		// page that is not public, the unlisted (which serve but are
		// advertised nowhere) and a draft in every build.
		let filter = PageFilter::of_process(*self.drafts);
		tree.find_subtree(&root.segments())
			.unwrap_or(tree)
			.flatten_nodes()
			.into_iter()
			.filter(|node| {
				let meta = self.metas.get(node.entity).ok();
				node.is_public_page(meta, filter)
					&& RouteMeta::is_listed(
						self.route_metas.get(node.entity).ok(),
						meta,
					)
			})
			.map(|node| {
				let path = node.path.annotated_path().clone();
				let meta =
					self.metas.get(node.entity).cloned().unwrap_or_default();
				SyndicationPage {
					credits: self
						.credits(node.entity, &meta)
						.map_err(|err| bevyhow!("page '{path}': {err}"))?,
					path,
					meta,
					route: node.entity,
					document: self
						.scene_pages
						.get(node.entity)
						.ok()
						.map(|page| page.document.clone()),
				}
				.xok()
			})
			.collect()
	}
}

/// The fixture site every syndication test serializes, so the four documents
/// are asserted against one authored surface rather than four look-alikes.
#[cfg(test)]
pub(crate) mod test_fixtures {
	use crate::prelude::*;
	use beet_core::prelude::*;
	// read by the fixtures gated on `compile`
	#[allow(unused_imports)]
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A router world whose [`RuntimeConfig`] names the site the syndication
	/// routes resolve their urls and fall back to their titles from.
	pub fn syndication_world(homepage: Option<&str>) -> World {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(RuntimeConfig {
			title: "Beetmania".into(),
			description: "Recipes, growing guides and gentle warnings for people who love beets".into(),
			homepage: homepage.map(Url::coerce),
			..default()
		});
		world
	}

	/// The document of the actor a package's posts credit, by its path.
	#[cfg(feature = "compile")]
	pub const BEET_LOVER: (&str, &str) = (
		"actors/beetlover.md",
		"+++\ntitle = \"Beet Lover\"\n\n[Actor]\nkind = \"person\"\n\n[AtprotoIdentity]\nhandle = \"beetlover.beet.org\"\ndid = \"did:plc:xfhml5eyathkdgloyiresv4d\"\n+++\n",
	);

	/// A page route at `path` carrying `meta`, ie a [`DocMeta`] and maybe a
	/// [`RouteMeta`], its body the one paragraph `page`. The metadata sits on
	/// the route, where a scan finds it, and on the content each request
	/// builds, where a layout reads it, as a discovered file's frontmatter does.
	pub fn page(
		path: &str,
		meta: impl 'static + Send + Sync + Clone + Bundle,
	) -> impl Bundle {
		(
			render_action::fixed_func_route(path, {
				let meta = meta.clone();
				move || (meta.clone(), rsx! { <p>"page"</p> })
			}),
			PageRoute,
			meta,
		)
	}

	/// A published post's frontmatter.
	pub fn post(title: &str, created: &str) -> DocMeta {
		DocMeta {
			title: Some(title.into()),
			description: Some(format!("all about {title}")),
			byline: Some("Beet Lover".into()),
			created: PrecisionDate::parse(created).ok(),
			..default()
		}
	}

	/// A router serving a home page and a `blog` subtree of three posts (one
	/// public and edited since publication, one public, one unlisted) plus a
	/// draft, the blog a standard.site publication of `beetmania.beet.org`,
	/// and whatever syndication markup the case declares.
	pub fn spawn_syndication_router(
		world: &mut World,
		markup: Snippet,
	) -> Entity {
		spawn_syndication_router_with(world, (), markup)
	}

	/// [`spawn_syndication_router`] with `router` on the router entity, ie the
	/// store its declarations read or the layout its pages wear.
	pub fn spawn_syndication_router_with(
		world: &mut World,
		router: impl Bundle,
		markup: Snippet,
	) -> Entity {
		let root = world
			.spawn((Router, router, children![
				page("", DocMeta {
					title: Some("Beetmania".into()),
					..default()
				}),
				page("blog", DocMeta {
					title: Some("Blog".into()),
					..default()
				}),
				page("blog/full-stack-bevy", {
					let mut meta = post("Full Stack Bevy", "2025-07-11");
					meta.updated = PrecisionDate::parse("2025-09-01").ok();
					meta
				}),
				page("blog/ecs-router", post("ECS Router", "2025-08-09")),
				page(
					"blog/hidden",
					(post("Hidden", "2025-08-20"), RouteMeta {
						visibility: RouteVisibility::Unlisted,
						..default()
					},)
				),
				page("blog/wip", DocMeta {
					draft: true,
					..post("Work In Progress", "2025-08-25")
				}),
			]))
			.flush();
		// the blog's index declares a publication, on its route alone as a
		// `RoutesFolder` lands it
		#[cfg(feature = "dag_cbor")]
		{
			let blog = RouteTree::of(world, root)
				.unwrap()
				.find(&["blog"])
				.unwrap()
				.entity;
			world
				.entity_mut(blog)
				.insert(StandardSitePub::new("beetmania.beet.org"));
		}
		world
			.spawn_template(Snippet::from_bundle((ChildOf(root), markup)))
			.unwrap();
		world.flush();
		root
	}

	/// The fixture site wearing layouts as `site/` declares its own: a
	/// document shell (a head, a nav, a `<main>` around the page, a footer) on
	/// every page, and inside it the article layout, `<FrontmatterHeader/>`
	/// above the post its route declares an article's opening for, on the
	/// blog's dated post `blog/full-stack-bevy`.
	#[cfg(feature = "compile")]
	pub async fn spawn_layout_router(world: &mut World) -> Entity {
		let store = BlobStore::temp();
		for (path, source) in [
			(
				"FixtureLayout.bsx",
				"<html><head><title>Beet</title><style>main { margin: 0 }</style></head>\
				 <body><nav>Home</nav><main><slot/></main><footer>Bye</footer></body></html>",
			),
			("ArticleLayout.bsx", "<FrontmatterHeader/><slot/>"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), source)
				.await
				.unwrap();
		}
		let linked = test_package::link(world, &store).await;
		world
			.spawn((
				store,
				linked,
				Router,
				Layout::document(fwd_path!("FixtureLayout.bsx")),
				children![
					page("", DocMeta {
						title: Some("Beetmania".into()),
						..default()
					}),
					(
						PathPartial::new("blog"),
						Layout::document(fwd_path!("ArticleLayout.bsx")),
						FrontmatterBody::ARTICLE,
						children![page(
							"full-stack-bevy",
							post("Full Stack Bevy", "2025-07-11")
						)]
					),
				],
			))
			.flush()
	}
}
