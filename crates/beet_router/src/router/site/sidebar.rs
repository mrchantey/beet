//! Collects a [`RouteTree`] into the target-agnostic `beet_ui` [`Sidebar`]
//! widget's render tree ([`SidebarNode`]).
//!
//! [`SidebarState`] walks the route tree, applies per-route [`SidebarInfo`]
//! overrides (label/order/expanded, sourced from markdown frontmatter via
//! [`DocMeta`](beet_ui::prelude::DocMeta)), computes active-link +
//! auto-expansion against a `current_path`, sorts siblings in natural order, and
//! returns the `Vec<SidebarNode>` the widget renders. The widget itself emits
//! the `<nav>`/`<details>`/`<a>` DOM, so this module no longer hand-rolls bundles.
//!
//! # Example
//!
//! ```rust,no_run
//! # use beet_router::prelude::*;
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! let state = SidebarState::new(fwd_path!("docs/getting-started"))
//!     .with_info(fwd_path!("docs"), SidebarInfo {
//!         label: Some("Documentation".into()),
//!         ..default()
//!     });
//! // let nodes = state.collect(&tree);
//! // let sidebar = world.spawn_template(rsx!{ <Sidebar nodes=nodes/> });
//! ```

use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// The document [`Head`] with a per-route `<title>` and url: the base [`Head`]
/// omits its own `<title>` and this widget owns the single one, bound to the
/// route's [`DocMeta`] title (`@entity:PageRoot::DocMeta.title`) so it differs
/// per route and stays live. The route's whole [`DocMeta`] is handed to the base
/// [`Head`] so its social card previews this page, falling back to
/// [`PackageConfig`](beet_core::prelude::PackageConfig) per field, along with
/// this request's own absolute url as the canonical one (none for a page
/// whose [`PageStatus`] is an error), and an
/// [`Unlisted`](RouteVisibility::Unlisted) route's [`RouteMeta`] marks it
/// `noindex`. The declared [`IconSet`], when the world holds one, is linked
/// from its declaration: its icons and its web app manifest. The declared
/// [`SocialCards`], when the world holds them, hand the head this page's card
/// (else the root route's) as its social image. A page of a published
/// standard.site publication links its records ([`StandardSiteQuery`]).
/// Its children are further tags of the `<head>` (stylesheets, fonts, ...),
/// after the icons and records.
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so
/// a BSX layout declares `<RouteHead>...</RouteHead>`. Builds inside a layout
/// render (it reads [`RequestContext`]).
#[template(system)]
pub fn RouteHead(
	stack: Res<RequestContextStack>,
	metas: Query<&DocMeta>,
	route_metas: Query<&RouteMeta>,
	statuses: Query<&PageStatus>,
	icon_sets: Query<&IconSet>,
	cards: SocialCardQuery,
	standard_site: StandardSiteQuery,
	pkg: Res<PackageConfig>,
) -> Result<impl Bundle> {
	let cx = stack.current();
	// the route's own metadata, read off the rendered content exactly as the
	// `<title>` binding resolves it, so the social card previews this page.
	let meta = metas.get(cx.content()).cloned().unwrap_or_default();
	// the SSR seed: the resolved title rendered before any document sync. The
	// binding then keeps it live and per-route, so the title is never sticky.
	let seed = meta.title.clone().unwrap_or_else(|| pkg.title.to_string());
	let title = route_title(&seed)?;
	// this page's canonical url. Unlike the syndication routes, which cannot
	// serve a relative `<loc>` at all, a head has plenty to say without an
	// origin, so an unset `homepage` simply omits the tag. An error page has
	// no address of its own, so it claims none.
	let omit_canonical =
		statuses.get(cx.content()).is_ok_and(PageStatus::is_error);
	let url = pkg.absolute_url(cx.current_path().as_str()).ok();
	let noindex = route_metas
		.get(cx.route())
		.is_ok_and(|route| route.visibility == RouteVisibility::Unlisted);
	let icons = match icon_sets.iter().collect::<Vec<_>>().as_slice() {
		[] => None,
		[icon_set] => Some(icon_links(icon_set)?),
		_ => bevybail!(
			"more than one `IconSet` declared: a site has one set of icons"
		),
	};
	let (social_image, social_image_alt) = cards.preview(cx.route())?.unzip();
	let records = standard_site
		.links(cx.current_path())
		.into_iter()
		.map(|(rel, href)| rsx! { <link rel={rel} href={href}/> })
		.collect::<Vec<_>>();
	rsx! {
		<Head omit_title=true meta=meta url=url omit_canonical=omit_canonical noindex=noindex social_image=social_image social_image_alt=social_image_alt>
			<title>{title}</title>
			{icons}
			{records}
		</Head>
	}
	.xok()
}

/// The `<link>`s naming `icon_set`'s icons and its web app manifest.
fn icon_links(icon_set: &IconSet) -> Result<impl Bundle> {
	let icons = icon_set
		.links()?
		.into_iter()
		.map(|link| {
			let dark = link.dark_href.map(|href| href.to_string());
			rsx! {
				<link
					rel={link.rel}
					type={link.mime}
					sizes={link.sizes.to_string()}
					href={link.href.to_string()}
					{Attribute::bundle_option("data-dark-href", dark)}
				/>
			}
		})
		.collect::<Vec<_>>();
	let manifest = icon_set.manifest_href()?.to_string();
	rsx! {
		{icons}
		<link rel="manifest" href=manifest/>
	}
	.xok()
}

/// The bound text child of the route `<title>`: a [`Value`] seeded with the
/// resolved title (so SSR renders it before any sync) plus, under `json`, a
/// [`ReflectFieldRef`] resolving `@entity:PageRoot::DocMeta.title` — the
/// nearest render-root ancestor, hopping the layout's [`LayoutContent`] into the
/// transcluded route content. Re-resolved each sync pass and each request, so the
/// title tracks the current route. Without `json` it stays the static seed.
///
/// # Errors
/// Errors when [`DocMeta`] declares no `title`, which
/// [`ReflectFieldRef::of`] catches at construction rather than leaving a
/// binding that silently syncs nothing.
fn route_title(seed: &str) -> Result<impl Bundle> {
	let value = Value::new(seed);
	#[cfg(feature = "json")]
	return (
		value,
		ReflectFieldRef::of::<DocMeta>("title")?
			.with_target(BindingTarget::Reserved("PageRoot".into())),
	)
		.xok();
	#[cfg(not(feature = "json"))]
	return value.xok();
}

/// The route-tree navigation rail as a widget: collects the route tree this
/// page belongs to into [`Sidebar`] nodes against the current request, applying
/// each route entity's [`DocMeta`] (scan-time or parsed frontmatter) as its
/// [`SidebarInfo`] override.
///
/// The tree is read directly off the [`RequestContext::router`] handle — the
/// entity owning this request's [`RouteTree`] — rather than picking an arbitrary
/// world [`RouteTree`] or re-walking the hierarchy. That handle is resolved once
/// when the context is built (the nearest tree-bearing ancestor of the matched
/// route), so the widget does an O(1) component get with no ancestor walk of its
/// own — it could not walk to the tree anyway, being built in the detached layout
/// subtree (the content is transcluded by [`Portal`]). Reading the threaded
/// handle scopes the nav to *this request's* served tree even when other
/// [`RouteTree`]s share the world (eg a dev-command router alongside a served
/// site).
///
/// Registered by name (see [`RouterPlugin`](crate::prelude::RouterPlugin)), so
/// a BSX layout places it with `<RouteSidebar/>`. Builds inside a layout render
/// (it reads [`RequestContext`]); only [`PageRoute`] routes a reader may browse
/// to appear ([`RouteMeta::is_browsable`], so infra routes like `/status` and
/// unlisted pages are absent), and `exclude` adds site-specific
/// globs.
#[template(system)]
pub fn RouteSidebar(
	/// Show the synthetic `Home` entry. Disable when the header links home.
	#[prop(default = true)]
	home: bool,
	/// Glob patterns excluded from the nav, eg `["export"]`.
	#[prop]
	exclude: Vec<String>,
	stack: Res<RequestContextStack>,
	trees: Query<&RouteTree>,
	metas: Query<(Option<&DocMeta>, &RouteMeta)>,
) -> impl Bundle {
	let cx = stack.current();
	let is_prod = BootstrapConfig::get().is_prod();
	let nodes = trees
		.get(cx.router())
		.map(|tree| {
			let mut state =
				SidebarState::new(cx.current_path().clone()).with_home(home);
			for pattern in &exclude {
				state = state.with_exclude(pattern);
			}
			// each route's metadata drives its label/order/expansion/visibility
			for node in tree.flatten_nodes() {
				if let Ok((meta, route)) = metas.get(node.entity) {
					state = state.with_info(
						node.path.annotated_path(),
						SidebarInfo::of_page(route, meta, is_prod),
					);
				}
			}
			state.collect(tree)
		})
		.unwrap_or_default();
	rsx! { <Sidebar nodes=nodes/> }
}

/// Per-route override for a sidebar entry, derived from the page's
/// [`DocMeta`](beet_ui::prelude::DocMeta).
///
/// Unset fields fall back to derived defaults: the label to the route's last
/// path segment, expansion to "open when the current path is a descendant".
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SidebarInfo {
	/// Display label override. Defaults to the last path segment.
	pub label: Option<String>,
	/// Sort order within siblings. Lower values come first.
	pub order: Option<u32>,
	/// Force the branch open (`Some(true)`) or closed (`Some(false)`); `None`
	/// auto-expands when the current path is a descendant.
	pub expanded: Option<bool>,
	/// Omit the page's own entry; its browsable children are still listed,
	/// under a branch that no longer links.
	pub hidden: bool,
}

impl SidebarInfo {
	/// The nav slice of a page's route metadata in a process of the given
	/// stage: the label resolved through [`RouteMeta::sidebar_label`], so an
	/// unlabelled page falls back to its document's title, and hidden unless
	/// [`RouteMeta::is_browsable`].
	pub fn of_page(
		route: &RouteMeta,
		doc: Option<&DocMeta>,
		is_prod: bool,
	) -> Self {
		Self {
			label: route.sidebar_label(doc).map(String::from),
			order: route.order,
			expanded: route.expanded,
			hidden: !route.is_browsable(is_prod),
		}
	}
}

/// Collector that turns a [`RouteTree`] into a [`SidebarNode`] render tree.
///
/// Holds the current page path (for active-link + auto-expansion) and per-path
/// [`SidebarInfo`] overrides.
#[derive(Debug, Clone)]
pub struct SidebarState {
	/// The current page path, used for active-link detection and auto-expansion.
	pub current_path: FwdPath,
	/// Per-path override configuration.
	pub infos: HashMap<FwdPath, SidebarInfo>,
	/// Glob filter for paths whose subtree is omitted from the nav (eg infra
	/// routes like `status`/`analytics`). Allows every path by default.
	pub filter: GlobFilter,
	/// Whether to prepend the synthetic "Home" entry. `true` by default; set
	/// `false` when the header already links home.
	pub show_home: bool,
}

impl SidebarState {
	/// Create a new collector targeting the given current path.
	pub fn new(current_path: impl Into<FwdPath>) -> Self {
		Self {
			current_path: current_path.into(),
			infos: HashMap::default(),
			filter: GlobFilter::default(),
			show_home: true,
		}
	}

	/// Toggle the synthetic "Home" entry. Pass `false` to omit it, eg when the
	/// page header already carries a home link.
	pub fn with_home(mut self, show_home: bool) -> Self {
		self.show_home = show_home;
		self
	}

	/// Set the override for a specific path.
	pub fn with_info(
		mut self,
		path: impl Into<FwdPath>,
		info: SidebarInfo,
	) -> Self {
		self.infos.insert(path.into(), info);
		self
	}

	/// Omit routes matching the glob `pattern` (and their subtrees) from the
	/// collected nav, eg `status`. Allows every path by default.
	pub fn with_exclude(mut self, pattern: &str) -> Self {
		self.filter = self.filter.with_exclude(pattern);
		self
	}

	/// Include only routes matching the glob `pattern` (and their subtrees) in the
	/// collected nav, eg `docs/**`. Allows every path by default.
	pub fn with_include(mut self, pattern: &str) -> Self {
		self.filter = self.filter.with_include(pattern);
		self
	}

	/// Collect the top-level [`SidebarNode`] list for the [`Sidebar`] widget.
	///
	/// Emits a synthetic "Home" entry followed by a recursively collected,
	/// order-sorted node for each routable child of the tree.
	pub fn collect(&self, tree: &RouteTree) -> Vec<SidebarNode> {
		let mut nodes = if self.show_home {
			vec![self.home_node()]
		} else {
			Vec::new()
		};
		for child in self.sort_children(tree) {
			if let Some(node) = self.collect_node(child) {
				nodes.push(node);
			}
		}
		nodes
	}

	/// The synthetic "Home" entry linking to `/`, active when at the root path.
	fn home_node(&self) -> SidebarNode {
		SidebarNode {
			display_name: "Home".into(),
			path: Some(FwdPath::default()),
			children: Vec::new(),
			expanded: false,
			active: self.current_path.segments().is_empty(),
		}
	}

	/// Recursively collect a tree node, returning `None` when it has neither a
	/// route nor any routable children.
	fn collect_node(&self, tree: &RouteTree) -> Option<SidebarNode> {
		let path = tree.path.annotated_path().clone();
		let info = self.infos.get(&path);
		let children: Vec<SidebarNode> = self
			.sort_children(tree)
			.into_iter()
			.filter_map(|child| self.collect_node(child))
			.collect();
		// only page routes belong in the nav; infra/data routes (eg
		// `/status`) carry no [`PageRoute`] marker, and a
		// hidden page is reachable by its link alone.
		let has_page_route = tree.node().is_some_and(|node| node.is_page_route)
			&& !info.is_some_and(|info| info.hidden);

		if children.is_empty() {
			// leaf: only render if it is a page route
			if !has_page_route {
				return None;
			}
			Some(SidebarNode {
				display_name: self.label(&path, info),
				path: Some(path.clone()),
				children,
				expanded: false,
				active: path == self.current_path,
			})
		} else {
			// branch: collapsible, optionally also a link if it is a page route
			let expanded = match info.and_then(|info| info.expanded) {
				Some(value) => value,
				None => self.is_ancestor_of_current(&path),
			};
			Some(SidebarNode {
				display_name: self.label(&path, info),
				path: has_page_route.then(|| path.clone()),
				children,
				expanded,
				active: has_page_route && path == self.current_path,
			})
		}
	}

	/// The display label: the page's own (its `sidebar_label`, else its
	/// title), else its last segment in title case, so a page with no title,
	/// `color_schemes`, reads `Color Schemes`.
	fn label(&self, path: &FwdPath, info: Option<&SidebarInfo>) -> String {
		info.and_then(|info| info.label.clone()).unwrap_or_else(|| {
			path.last_segment_title().unwrap_or_else(|| "Home".into())
		})
	}

	/// Sort children by configured order, then natural order by path,
	/// dropping any whose path is excluded, borrowed since a walk visits
	/// every subtree.
	fn sort_children<'a>(&self, tree: &'a RouteTree) -> Vec<&'a RouteTree> {
		let mut children: Vec<&RouteTree> = tree
			.children
			.iter()
			.filter(|child| self.filter.passes(child.path.annotated_path()))
			.collect();
		children.sort_by(|a, b| {
			let path_a = a.path.annotated_path();
			let path_b = b.path.annotated_path();
			let order = |path: &FwdPath| {
				self.infos
					.get(path)
					.and_then(|info| info.order)
					.unwrap_or(u32::MAX)
			};
			match order(path_a).cmp(&order(path_b)) {
				std::cmp::Ordering::Equal => {
					natural_cmp(path_a.as_ref(), path_b.as_ref())
				}
				other => other,
			}
		});
		children
	}

	/// Whether the current path is at or beneath the given path.
	fn is_ancestor_of_current(&self, path: &FwdPath) -> bool {
		let prefix = path.segments();
		prefix.is_empty() || self.current_path.segments().starts_with(&prefix)
	}
}

use std::cmp::Ordering;

/// Compare with [natural sort order](https://blog.codinghorror.com/sorting-for-humans-natural-sort-order/)
///
/// Shared with [`RouteIndex`](crate::prelude::RouteIndex), so a generated page
/// listing orders siblings exactly as the nav does.
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
	let mut a = a.chars().peekable();
	let mut b = b.chars().peekable();

	loop {
		match (a.peek(), b.peek()) {
			(None, None) => return Ordering::Equal,
			(None, _) => return Ordering::Less,
			(_, None) => return Ordering::Greater,

			(Some(c1), Some(c2))
				if c1.is_ascii_digit() && c2.is_ascii_digit() =>
			{
				// collect full number chunks
				let mut n1 = String::new();
				let mut n2 = String::new();

				while let Some(c) = a.peek() {
					if c.is_ascii_digit() {
						n1.push(*c);
						a.next();
					} else {
						break;
					}
				}

				while let Some(c) = b.peek() {
					if c.is_ascii_digit() {
						n2.push(*c);
						b.next();
					} else {
						break;
					}
				}

				// compare as numbers (fallback to length if large)
				let ord = n1.len().cmp(&n2.len()).then(n1.cmp(&n2));
				if ord != Ordering::Equal {
					return ord;
				}
			}

			_ => {
				let c1 = a.next().unwrap();
				let c2 = b.next().unwrap();
				let ord = c1.cmp(&c2);
				if ord != Ordering::Equal {
					return ord;
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_net::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// Spawn the `Sidebar` widget from collected nodes and render it to HTML.
	fn render_sidebar(world: &mut World, nodes: Vec<SidebarNode>) -> String {
		let entity = world
			.spawn_template(rsx! { <Sidebar nodes=nodes/> })
			.unwrap()
			.id();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				entity,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// Build a route tree from a spawned hierarchy.
	fn tree_of(world: &mut World, root: Entity) -> RouteTree {
		world.entity(root).get::<RouteTree>().unwrap().clone()
	}

	/// A page route at `path` carrying the [`PageRoute`] marker the nav filters
	/// on. The rendered content is irrelevant to collection, which keys off the
	/// route path plus the marker, so every test route shares one body.
	fn page_route(path: &str) -> impl Bundle {
		(
			render_action::fixed_func_route(path, || rsx! { <p>"page"</p> }),
			PageRoute,
		)
	}

	#[beet_core::test]
	fn natural_compare() {
		let mut v = vec!["page10", "page1", "page2"];
		v.sort_by(|a, b| natural_cmp(a, b));
		assert_eq!(v, vec!["page1", "page2", "page10"]);
	}

	#[beet_core::test]
	fn collects_home_and_leaves() {
		let mut world = router_world();
		let root = world
			.spawn(children![page_route("about"), page_route("docs"),])
			.flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!("about")).collect(&tree);
		// home + about + docs
		nodes.len().xpect_eq(3);
		nodes[0].display_name.as_str().xpect_eq("Home");
		nodes[1].display_name.as_str().xpect_eq("About");
		nodes[2].display_name.as_str().xpect_eq("Docs");
	}

	#[beet_core::test]
	fn marks_active_leaf() {
		let mut world = router_world();
		let root = world
			.spawn(children![page_route("about"), page_route("docs"),])
			.flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!("about")).collect(&tree);
		// home is not active, the `about` leaf is
		nodes[0].active.xpect_false();
		nodes[1].active.xpect_true();
		nodes[2].active.xpect_false();
	}

	#[beet_core::test]
	fn marks_active_home() {
		let mut world = router_world();
		let root = world.spawn(children![page_route("about")]).flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!("")).collect(&tree);
		nodes[0].active.xpect_true();
	}

	#[beet_core::test]
	fn nested_branch_auto_expands_active_path() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				page_route("about"),
				(PathPartial::new("docs"), children![
					page_route("intro"),
					page_route("api"),
				]),
			])
			.flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!("docs/intro")).collect(&tree);
		// home, about, docs(branch)
		let docs = nodes.iter().find(|n| n.display_name == "Docs").unwrap();
		docs.expanded.xpect_true();
		docs.path.is_none().xpect_true();
		// the active leaf is inside the branch
		docs.children
			.iter()
			.find(|n| n.display_name == "Intro")
			.unwrap()
			.active
			.xpect_true();
	}

	#[beet_core::test]
	fn collapses_unrelated_branches() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				(PathPartial::new("docs"), children![page_route("intro"),]),
				(PathPartial::new("blog"), children![page_route("post1"),]),
			])
			.flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!("docs/intro")).collect(&tree);
		nodes
			.iter()
			.find(|n| n.display_name == "Docs")
			.unwrap()
			.expanded
			.xpect_true();
		nodes
			.iter()
			.find(|n| n.display_name == "Blog")
			.unwrap()
			.expanded
			.xpect_false();
	}

	#[beet_core::test]
	fn custom_label_override() {
		let mut world = router_world();
		let root = world.spawn(children![page_route("about")]).flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!(""))
			.with_info(fwd_path!("about"), SidebarInfo {
				label: Some("About Us".into()),
				..default()
			})
			.collect(&tree);
		nodes
			.iter()
			.any(|n| n.display_name == "About Us")
			.xpect_true();
		nodes
			.iter()
			.any(|n| n.display_name == "About")
			.xpect_false();
	}

	/// A page a browsing reader must not find is omitted, even when it is the
	/// current page: an unlisted one always, a draft in production. A hidden
	/// branch keeps its browsable children under a label that no longer links.
	#[beet_core::test]
	fn omits_unbrowsable_pages() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				page_route("about"),
				(page_route("docs"), children![page_route("intro")]),
			])
			.flush();
		let tree = tree_of(&mut world, root);
		let page = |visibility| RouteMeta {
			visibility,
			..default()
		};

		// production: an unlisted page is reachable by its link alone
		let nodes = SidebarState::new(fwd_path!("about"))
			.with_info(
				fwd_path!("about"),
				SidebarInfo::of_page(
					&page(RouteVisibility::Unlisted),
					None,
					true,
				),
			)
			.with_info(
				fwd_path!("docs"),
				SidebarInfo::of_page(&page(RouteVisibility::Draft), None, true),
			)
			.collect(&tree);
		nodes
			.iter()
			.any(|node| node.display_name == "About")
			.xpect_false();
		let docs = nodes
			.iter()
			.find(|node| node.display_name == "Docs")
			.unwrap();
		docs.path.is_none().xpect_true();
		docs.children.len().xpect_eq(1);
	}

	#[beet_core::test]
	fn sort_by_order() {
		let mut world = router_world();
		let root = world
			.spawn(children![page_route("zulu"), page_route("alpha"),])
			.flush();
		let tree = tree_of(&mut world, root);

		// give zulu a lower order so it sorts ahead of alpha
		let nodes = SidebarState::new(fwd_path!(""))
			.with_info(fwd_path!("zulu"), SidebarInfo {
				order: Some(0),
				..default()
			})
			.collect(&tree);
		// nodes[0] is Home, then zulu, then alpha
		nodes[1].display_name.as_str().xpect_eq("Zulu");
		nodes[2].display_name.as_str().xpect_eq("Alpha");
	}

	#[beet_core::test]
	fn is_ancestor_of_current() {
		let state = SidebarState::new(fwd_path!("docs/getting-started"));
		state
			.is_ancestor_of_current(&fwd_path!("docs"))
			.xpect_true();
		state
			.is_ancestor_of_current(&fwd_path!("docs/getting-started"))
			.xpect_true();
		state
			.is_ancestor_of_current(&fwd_path!("blog"))
			.xpect_false();
		// root is ancestor of everything
		state
			.is_ancestor_of_current(&FwdPath::default())
			.xpect_true();
	}

	#[beet_core::test]
	fn forced_expansion() {
		let mut world = router_world();
		let root = world
			.spawn(children![(PathPartial::new("docs"), children![
				page_route("intro"),
			])])
			.flush();
		let tree = tree_of(&mut world, root);

		// current path is NOT under docs, but force expansion
		let nodes = SidebarState::new(fwd_path!("about"))
			.with_info(fwd_path!("docs"), SidebarInfo {
				expanded: Some(true),
				..default()
			})
			.collect(&tree);
		nodes
			.iter()
			.find(|n| n.display_name == "Docs")
			.unwrap()
			.expanded
			.xpect_true();
	}

	#[beet_core::test]
	fn branch_with_route_carries_path() {
		let mut world = router_world();
		let root = world
			.spawn(children![(page_route("docs"), children![page_route(
				"intro"
			)],)])
			.flush();
		let tree = tree_of(&mut world, root);

		let nodes = SidebarState::new(fwd_path!("docs")).collect(&tree);
		let docs = nodes.iter().find(|n| n.display_name == "Docs").unwrap();
		// branch carries its own route, and is active at /docs
		docs.path.is_some().xpect_true();
		docs.active.xpect_true();
	}

	/// A fixture tree exercising order, natural sort, nesting, exclusion and a
	/// hidden page renders exactly its snapshot.
	#[beet_core::test]
	fn renders_fixture_tree() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				page_route("about"),
				page_route("status"),
				(PathPartial::new("docs"), children![
					page_route("page10"),
					page_route("page2"),
					page_route("intro"),
					(PathPartial::new("guides"), children![
						page_route("first"),
						page_route("secret"),
					]),
				]),
				(PathPartial::new("blog"), children![page_route("post")]),
			])
			.flush();
		let tree = tree_of(&mut world, root);
		let nodes = SidebarState::new(fwd_path!("docs/guides/first"))
			.with_exclude("status")
			.with_info(fwd_path!("blog"), SidebarInfo {
				order: Some(0),
				..default()
			})
			.with_info(fwd_path!("docs/intro"), SidebarInfo {
				order: Some(0),
				label: Some("Start Here".into()),
				..default()
			})
			.with_info(fwd_path!("docs/guides/secret"), SidebarInfo {
				hidden: true,
				..default()
			})
			.collect(&tree);
		render_sidebar(&mut world, nodes).xpect_snapshot();
	}

	/// End-to-end: render the widget from a collected tree and check the
	/// produced HTML carries `aria-current`, `<details open>`, and hrefs.
	#[beet_core::test]
	fn renders_to_html() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				page_route("about"),
				(PathPartial::new("docs"), children![page_route("intro"),]),
			])
			.flush();
		let tree = tree_of(&mut world, root);
		let nodes = SidebarState::new(fwd_path!("docs/intro")).collect(&tree);

		let html = render_sidebar(&mut world, nodes);
		html.xpect_contains("aria-current")
			.xpect_contains("<details open")
			.xpect_contains("/about")
			.xpect_contains("/docs/intro");
	}
}
