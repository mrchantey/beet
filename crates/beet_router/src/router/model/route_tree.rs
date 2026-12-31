use crate::prelude::*;
use alloc::collections::VecDeque;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Marker component that excludes an entity from the [`RouteTree`].
///
/// Internal actions like fallback chain handlers should not appear
/// as routable endpoints. Adding this component prevents them from
/// being collected during route tree construction. A route swap stages
/// its new routes under it and [`Retired`] requires it, so the tree never
/// holds a route's old and new paths together.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub struct RouteHidden;

/// Marks a route that renders a user-facing page, the routes that populate the
/// navigation [`RouteSidebar`](crate::prelude::RouteSidebar).
///
/// Attached by a [`RoutesFolder`](crate::prelude::RoutesFolder) to each page it
/// serves, and by hand to a page route declared any other way, ie another
/// package's page mounted in this one:
/// `<Route path="keys" {(ScenePage{document:"workspace/keys.bsx"}, PageRoute)}/>`.
/// Infrastructure routes (`Status`, `AnalyticsBeacon`, `ClientIoRoute`) never
/// carry it and stay out of the nav.
///
/// Requires a [`RouteMeta`](beet_ui::prelude::RouteMeta), so a page whose
/// file declares none is a public page with every default rather than one
/// the nav, the feeds and publishing all skip.
///
/// Distinct from [`PageRequest`]: a `PageRoute` marks a route entity, while a
/// [`PageRequest`] is the render handle such a route produces per request.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(feature = "std", require(beet_ui::prelude::RouteMeta))]
pub struct PageRoute;

/// Collects all routes (actions and scene routes) in an entity hierarchy and
/// arranges them into a validated tree.
///
/// Inserted on each url space's root as its routes rebuild, woken by a
/// [`PathPartial`] or a [`RouteHidden`] landing or leaving, a route's action or
/// the params it declares landing, and a built or loaded template settling; the
/// rebuild writes each route's [`PathPattern`].
/// Ensures there is only a single route for any given path pattern and
/// detects two dynamic segments that would cause ambiguous routing.
///
/// ## Validation Rules
/// - Only one route per exact path pattern
/// - No two dynamic segments at one level may match one path segment
///   ([`PathPatternSegment::overlaps`])
/// - Greedy segments must be the last segment in a path
///
/// A route breaking one is left out, the rest served, and reported as a
/// [`RouteClash`].
///
/// ## Precedence
/// At each level a static segment is tried before an affixed one, and an
/// affixed one before a bare dynamic one, so `@about` answers before
/// `@:handle`, and `designs/board`, a page, before `designs/*store-path?`, the
/// files of its folder. A path the first goes no further with is the next's,
/// ie `designs/board/plan.png`.
#[derive(Debug, Clone, Component)]
pub struct RouteTree {
	/// The path pattern for this tree node.
	pub path: PathPattern,
	/// The route at this exact path, if any.
	node: Option<ActionNode>,
	/// Child nodes in the tree.
	pub children: Vec<RouteTree>,
}

impl RouteTree {
	/// Returns the [`ActionNode`] at this level of the tree, if any.
	pub fn node(&self) -> Option<&ActionNode> { self.node.as_ref() }

	/// The tree of `nodes`, the first holding its path where two would clash,
	/// beside each clash left out of it.
	///
	/// ## Errors
	///
	/// Errors where a node's path is no pattern.
	pub fn from_nodes(
		nodes: Vec<ActionNode>,
	) -> Result<(Self, Vec<RouteClash>)> {
		/// A tree under construction, its children keyed by annotated
		/// segment beside the segment itself.
		#[derive(Default)]
		struct Node {
			children: HashMap<String, (PathPatternSegment, Node)>,
			route: Option<ActionNode>,
		}

		impl Node {
			/// The first route here or beneath.
			fn first_route(&self) -> Option<&ActionNode> {
				self.route.as_ref().or_else(|| {
					self.children
						.values()
						.find_map(|(_, child)| child.first_route())
				})
			}

			/// The route `added` cannot sit beside, if any.
			fn clash(&self, added: &ActionNode) -> Option<&ActionNode> {
				let mut node = self;
				for segment in added.path.iter() {
					if let Some(route) = node
						.children
						.values()
						.filter(|(existing, _)| {
							existing != segment && existing.overlaps(segment)
						})
						.find_map(|(_, child)| child.first_route())
					{
						return Some(route);
					}
					node =
						&node.children.get(&segment.to_string_annotated())?.1;
				}
				node.route
					.as_ref()
					.filter(|route| !(route.is_shared && added.is_shared))
			}
		}

		let mut root = Node::default();
		let mut clashes = Vec::new();
		for action_node in nodes {
			if let Some(kept) = root.clash(&action_node) {
				clashes.push(RouteClash::new(kept, &action_node));
				continue;
			}
			let mut node = &mut root;
			for segment in action_node.path.iter() {
				node = &mut node
					.children
					.entry(segment.to_string_annotated())
					.or_insert_with(|| (segment.clone(), Node::default()))
					.1;
			}
			// the node at the path's last segment, or the root for an empty one
			node.route.get_or_insert(action_node);
		}

		/// Build the [`RouteTree`] at `segments`, children sorted by path.
		fn build_tree(
			segments: Vec<PathPatternSegment>,
			node: Node,
		) -> Result<RouteTree> {
			let mut children = node
				.children
				.into_values()
				.map(|(segment, child)| {
					let mut child_segments = segments.clone();
					child_segments.push(segment);
					build_tree(child_segments, child)
				})
				.collect::<Result<Vec<_>>>()?;
			// by precedence, so a static answers before an affixed sibling
			children.sort_by(|a, b| {
				let precedence = |tree: &RouteTree| {
					tree.path.last().map(|last| last.precedence())
				};
				precedence(a)
					.cmp(&precedence(b))
					.then_with(|| a.path.cmp(&b.path))
			});
			RouteTree {
				path: PathPattern::from_segments(segments)?,
				node: node.route,
				children,
			}
			.xok()
		}

		(build_tree(Vec::new(), root)?, clashes).xok()
	}

	/// System wrapper around
	/// [`RouteTreeBuilder::rebuild_subtree`](crate::prelude::RouteTreeBuilder::rebuild_subtree),
	/// for callers that only hold a bevy system-running handle rather than a
	/// live [`RouteTreeBuilder`](crate::prelude::RouteTreeBuilder): the scene
	/// reparent and scene-despawn call sites, via
	/// [`run_system_cached_with`](bevy::ecs::world::World::run_system_cached_with).
	pub fn rebuild(
		server: In<Entity>,
		mut builder: RouteTreeBuilder,
	) -> Result {
		builder.rebuild_subtree(*server)
	}

	/// Resolves the [`RouteTree`] governing `entity` from live queries,
	/// returning the entity the winning tree lives on alongside the tree.
	///
	/// A url space at or under `entity` wins over the one hosting it, and among
	/// several the one that [serves pages](Self::serves_pages) wins — that is the
	/// *site* such a caller means (rendering, forwarding a capability call) —
	/// else the first tree found. A server mounted under a command route
	/// (`<Route path="serve" {TuiServer}>`) sits *inside* the command namespace
	/// while serving its own `Router` child, so preferring the enclosing one
	/// would dispatch its pages at the command url space, where no page route
	/// exists. Only when nothing beneath carries a tree does `entity` sit inside
	/// a url space rather than above one, and its enclosing namespace
	/// ([`PathPattern::namespace_root`]) answers.
	///
	/// Lives in the no_std core (rather than as a method on the std-only
	/// `RouteQuery`) so [`find_router`](crate::prelude::find_router), also
	/// no_std, can share it; `RouteQuery::resolve_tree` is a thin wrapper
	/// binding a query's own fields, and [`Self::of`] is the `&World`
	/// counterpart for a caller holding a `World` rather than live queries.
	///
	/// # Errors
	/// Errors when nothing at or under `entity`'s namespace carries a tree.
	pub fn resolve<'a>(
		entity: Entity,
		ancestors: &Query<&ChildOf>,
		paths: &Query<&PathPartial>,
		children_query: &Query<&Children>,
		trees: &'a Query<&RouteTree>,
	) -> Result<(Entity, &'a RouteTree)> {
		// every url space at or under `entity`, nested ones included: a command
		// dispatcher hosts both its own commands and the site under `serve`.
		let mut candidates: Vec<(Entity, &RouteTree)> = Vec::new();
		let mut queue = vec![entity];
		while let Some(entity) = queue.pop() {
			if let Ok(tree) = trees.get(entity) {
				candidates.push((entity, tree));
			}
			if let Ok(children) = children_query.get(entity) {
				queue.extend(children.iter());
			}
		}
		candidates
			.iter()
			.find(|(_, tree)| tree.serves_pages())
			.or(candidates.first())
			.copied()
			// nothing beneath: `entity` sits inside a url space rather than above
			// one, so the space it belongs to is the answer.
			.or_else(|| {
				let near =
					PathPattern::namespace_root(entity, ancestors, paths);
				trees.get(near).ok().map(|tree| (near, tree))
			})
			.ok_or_else(|| bevyhow!("no RouteTree at or under {entity}"))
	}

	/// The [`RouteTree`] at or under `entity`.
	///
	/// A tree lives on its url space's root, ie the `Router` that dispatches it,
	/// and a built entry root is usually its *server* with the router as a child.
	/// A caller holding the root resolves the tree here rather than assuming
	/// which entity carries it.
	///
	/// An entry can hold several url spaces (a command dispatcher whose site is
	/// one of its routes), so the one that serves PAGES wins: that is the site a
	/// caller holding the entry root means (rendering, checking, exporting).
	/// Absent any, the first tree found.
	///
	/// The `&World` counterpart of [`Self::resolve`] (used from a caller
	/// holding a `World` rather than live `Query`s): both implement the same
	/// "prefer serving pages" pick, just over different traversal primitives.
	///
	/// # Errors
	/// Errors when nothing at or under `entity` carries a tree.
	pub fn of(world: &World, entity: Entity) -> Result<&RouteTree> {
		let mut trees = Vec::new();
		let mut queue = vec![entity];
		while let Some(entity) = queue.pop() {
			let entity = world.entity(entity);
			if let Some(tree) = entity.get::<RouteTree>() {
				trees.push(tree);
			}
			if let Some(children) = entity.get::<Children>() {
				queue.extend(children.iter());
			}
		}
		trees
			.iter()
			.find(|tree| tree.serves_pages())
			.or(trees.first())
			.copied()
			.ok_or_else(|| bevyhow!("no RouteTree at or under {entity}"))
	}

	/// Whether any node in this tree renders a page, ie whether this url space
	/// is a *site* rather than a set of commands or an api.
	pub fn serves_pages(&self) -> bool {
		self.iter_dfs()
			.iter()
			.filter_map(|tree| tree.node.as_ref())
			.any(|node| node.is_page_route)
	}

	/// Whether `--help` answers for this whole url space, a [`HelpHandler`]
	/// or a [`CliServer`] at or above its root reaching every route in it.
	pub fn serves_help(&self) -> bool {
		let nodes = self.flatten_nodes();
		!nodes.is_empty() && nodes.iter().all(|node| node.serves_help())
	}

	/// Whether `?help` is a page of this whole url space, whoever asks, a
	/// [`HelpHandler`] at or above its root reaching every route in it.
	#[cfg(feature = "std")]
	pub(crate) fn serves_help_page(&self) -> bool {
		let nodes = self.flatten_nodes();
		!nodes.is_empty() && nodes.iter().all(|node| node.serves_help_page())
	}

	/// All nodes of the tree in depth-first pre-order (reading order): each node
	/// before its children, children in their sorted order. The natural order
	/// for rendering a route tree as a document.
	pub fn iter_dfs(&self) -> Vec<&RouteTree> {
		let mut nodes = Vec::new();
		fn inner<'a>(nodes: &mut Vec<&'a RouteTree>, tree: &'a RouteTree) {
			nodes.push(tree);
			for child in &tree.children {
				inner(nodes, child);
			}
		}
		inner(&mut nodes, self);
		nodes
	}

	/// All nodes of the tree in breadth-first order (level order): every node at
	/// a given depth before any node deeper. The natural order for stepping
	/// siblings before descending.
	pub fn iter_bfs(&self) -> Vec<&RouteTree> {
		let mut nodes = Vec::new();
		let mut queue = VecDeque::from([self]);
		while let Some(tree) = queue.pop_front() {
			nodes.push(tree);
			queue.extend(tree.children.iter());
		}
		nodes
	}

	/// Returns all route paths in the tree as a flat list, in [`iter_dfs`]
	/// (reading) order. Nodes with no matching route are skipped.
	///
	/// [`iter_dfs`]: Self::iter_dfs
	pub fn flatten(&self) -> Vec<PathPattern> {
		self.iter_dfs()
			.into_iter()
			.filter_map(|tree| tree.node.as_ref().map(|_| tree.path.clone()))
			.collect()
	}

	/// Returns all route nodes in the tree as a flat list, in [`iter_dfs`]
	/// (reading) order.
	///
	/// [`iter_dfs`]: Self::iter_dfs
	pub fn flatten_nodes(&self) -> Vec<&ActionNode> {
		self.iter_dfs()
			.into_iter()
			.filter_map(|tree| tree.node.as_ref())
			.collect()
	}

	/// The paths of the public pages in this tree, in reading order: the
	/// pages a sitemap lists, a pdf export prints and `beet render` sweeps
	/// in this process ([`ActionNode::is_public_page`]).
	#[cfg(feature = "std")]
	pub fn public_pages(&self, world: &World) -> Vec<FwdPath> {
		let filter = beet_ui::prelude::PageFilter::of(world);
		self.flatten_nodes()
			.into_iter()
			.filter(|node| {
				node.is_public_page(
					world.entity(node.entity).get::<DocMeta>(),
					filter,
				)
			})
			.map(|node| node.path.annotated_path().clone())
			.collect()
	}

	/// Returns all action nodes in the tree as a flat list, skipping scene route nodes.
	pub fn flatten_action_nodes(&self) -> Vec<&ActionNode> {
		self.flatten_nodes()
			.into_iter()
			.filter(|node| !node.is_scene())
			.collect()
	}

	/// Returns all scene route nodes in the tree as a flat list, skipping non-scene actions.
	pub fn flatten_scene_nodes(&self) -> Vec<&ActionNode> {
		self.flatten_nodes()
			.into_iter()
			.filter(|node| node.is_scene())
			.collect()
	}

	/// The route answering a request at `path` whose command line ended with
	/// the `nested` tokens after a `--`, beside the path it answers at.
	///
	/// The tokens fill the route's greedy capture, each one segment kept
	/// whole, so text opening with a dash reaches it unread as a flag:
	/// `post/main -- '--new is a flag'` answers at `post/main/*text`. A route
	/// taking the tail itself, by its [`RequestParams::NESTED_ARGS`] param or as
	/// any param, is matched by `path` alone and keeps it.
	pub fn find_nested(
		&self,
		path: &[SmolStr],
		nested: &[SmolStr],
	) -> Option<(&ActionNode, Vec<SmolStr>)> {
		let takes_tail = |node: &ActionNode| {
			node.params.takes_any()
				|| node.params.declares_flag(RequestParams::NESTED_ARGS)
		};
		let found = self.find(path);
		if nested.is_empty() || found.is_some_and(takes_tail) {
			return found.map(|node| (node, path.to_vec()));
		}
		let filled = path.iter().chain(nested).cloned().collect::<Vec<_>>();
		self.find(&filled)
			.filter(|node| {
				!takes_tail(node)
					&& node.path.last().is_some_and(|last| last.is_greedy())
					&& path.len() + 1 >= node.path.len()
			})
			.map(|node| (node, filled))
			.or_else(|| found.map(|node| (node, path.to_vec())))
	}

	/// Find a route node matching the given path segments.
	///
	/// Walks the tree looking for an exact match against
	/// the provided path, by [precedence](PathPatternSegment::precedence)
	/// where several match.
	pub fn find(&self, path: &[impl AsRef<str>]) -> Option<&ActionNode> {
		let path_vec: Vec<SmolStr> =
			path.iter().map(|s| s.as_ref().into()).collect();

		fn inner<'a>(
			node: &'a RouteTree,
			path: &[SmolStr],
		) -> Option<&'a ActionNode> {
			if let Some(route) = &node.node {
				if route
					.path
					.parse_path(path)
					.map(|matched| matched.exact_match())
					.unwrap_or(false)
				{
					return Some(route);
				}
			}
			for child in &node.children {
				if let Some(found) = inner(child, path) {
					return Some(found);
				}
			}
			None
		}
		inner(self, &path_vec)
	}

	/// The route whose static segments are `prefix`, every segment after
	/// them dynamic, a route at exactly `prefix` preferred: a route named by
	/// the path a person types, ie `eval/build` for `eval/build/*rubric`.
	pub fn by_prefix(&self, prefix: &str) -> Option<&ActionNode> {
		let segments = prefix
			.split('/')
			.filter(|segment| !segment.is_empty())
			.collect::<Vec<_>>();
		self.iter_dfs()
			.into_iter()
			.filter_map(RouteTree::node)
			.filter(|node| {
				let (head, tail) =
					node.path.split_at(segments.len().min(node.path.len()));
				head.len() == segments.len()
					&& head.iter().zip(&segments).all(|(segment, name)| {
						segment.is_static() && segment.name() == *name
					}) && tail.iter().all(|segment| !segment.is_static())
			})
			.min_by_key(|node| node.path.len())
	}

	/// Find the subtree rooted at the given path prefix.
	///
	/// Walks the tree children matching each segment of `prefix` in
	/// turn, returning the [`RouteTree`] node at that position.
	///
	/// An example usecase for this
	/// is scoping `--help` output to a specific path prefix.
	///
	/// Each segment is matched by [precedence](PathPatternSegment::precedence),
	/// a static child before an affixed one, and an affixed one before a bare
	/// dynamic one, the next tried where the first goes no further.
	///
	/// Returns `None` if no tree node matches the prefix.
	pub fn find_subtree(
		&self,
		prefix: &[impl AsRef<str>],
	) -> Option<&RouteTree> {
		let Some((segment, rest)) = prefix.split_first() else {
			return Some(self);
		};
		// children are sorted by precedence, so the first match wins
		self.children
			.iter()
			.filter(|child| {
				child.path.last().is_some_and(|last| {
					last.match_one(segment.as_ref()).is_some()
				})
			})
			.find_map(|child| child.find_subtree(rest))
	}

	/// The route `path` stops short of: a path the tree holds that no route
	/// answers, one a further required capture would reach, ie `secrets/get`
	/// for `secrets/get/:name`.
	pub fn incomplete(&self, path: &[impl AsRef<str>]) -> Option<&ActionNode> {
		let mut tree = self.find_subtree(path)?;
		while tree.node.is_none() {
			tree = tree.children.iter().find(|child| {
				child.path.last().is_some_and(|last| !last.is_static())
			})?;
		}
		tree.node.as_ref()
	}

	/// The longest route `path` runs on past that takes a tail after a `--`,
	/// ie `run-wasm` for `run-wasm app.wasm`.
	pub fn before_tail(&self, path: &[impl AsRef<str>]) -> Option<&ActionNode> {
		(1..path.len())
			.rev()
			.find_map(|index| self.find(&path[..index]))
			.filter(|node| {
				node.params.declares_flag(RequestParams::NESTED_ARGS)
			})
	}

	/// The route `path` most plausibly misspells, for a "did you mean" hint:
	/// the first segment no tree node matches, swapped for its
	/// [`str_ext::closest`] static sibling. `None` when nothing is that close,
	/// or when the corrected path is not itself a route, so a suggestion can
	/// always be typed as given.
	pub fn closest(&self, path: &[impl AsRef<str>]) -> Option<String> {
		let mut path = path
			.iter()
			.map(|segment| segment.as_ref())
			.collect::<Vec<_>>();
		// the deepest prefix the tree holds, and the first segment past it
		let (missed, parent) = (0..path.len()).rev().find_map(|index| {
			self.find_subtree(&path[..index]).map(|tree| (index, tree))
		})?;
		let siblings = parent.children.iter().filter_map(|child| {
			child
				.path
				.iter()
				.last()
				.filter(|last| last.is_static())
				.map(|last| last.name())
		});
		path[missed] = str_ext::closest(path[missed], siblings)?;
		self.find(&path).map(|_| path.join("/"))
	}
}

/// Two routes one url space cannot hold, the first kept in its [`RouteTree`]
/// and the second left out.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteClash {
	/// The route the tree holds.
	pub kept: Entity,
	/// The path the kept route answers.
	pub kept_path: PathPattern,
	/// The route left out.
	pub refused: Entity,
	/// The path the refused route would answer.
	pub refused_path: PathPattern,
}

impl RouteClash {
	fn new(kept: &ActionNode, refused: &ActionNode) -> Self {
		Self {
			kept: kept.entity,
			kept_path: kept.path.clone(),
			refused: refused.entity,
			refused_path: refused.path.clone(),
		}
	}

	/// The clash as a sentence, `kept` and `refused` saying what each route
	/// is.
	pub fn describe(
		&self,
		kept: impl core::fmt::Display,
		refused: impl core::fmt::Display,
	) -> String {
		let kept_path = self.kept_path.annotated_path();
		let refused_path = self.refused_path.annotated_path();
		match kept_path == refused_path {
			true => format!(
				"Duplicate route: {kept} and {refused} both answer `/{kept_path}` in one url space"
			),
			false => format!(
				"Path conflict: `/{kept_path}`, {kept}, and `/{refused_path}`, {refused}, could both match one path in one url space, neither before the other"
			),
		}
	}
}

impl core::fmt::Display for RouteClash {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.describe(self.kept, self.refused))
	}
}

impl core::fmt::Display for RouteTree {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		fn inner(
			node: &RouteTree,
			f: &mut core::fmt::Formatter<'_>,
		) -> core::fmt::Result {
			if let Some(action) = &node.node {
				let path = node.path.annotated_path();
				if action.is_scene() {
					writeln!(f, "  {} [scene]", path)?;
				} else {
					let input = action.meta.input().type_name();
					let output = action.meta.output().type_name();
					write!(f, "  {}", path)?;
					if let Some(method) = &action.method {
						write!(f, " [{}]", method)?;
					}
					writeln!(f)?;
					writeln!(f, "    input:  {}", input)?;
					writeln!(f, "    output: {}", output)?;
				}
				for param in action.params.flag_fields() {
					writeln!(f, "    {}", param.summary())?;
				}
			}
			for child in &node.children {
				inner(child, f)?;
			}
			Ok(())
		}
		writeln!(f, "Routes:")?;
		inner(self, f)
	}
}
/// How many [`RouteTree`]s were inserted since [`RouteTree::count_rebuilds`],
/// one per url space rebuilt.
#[cfg(test)]
#[derive(Default, Resource)]
struct RouteTreeRebuilds(usize);

#[cfg(test)]
impl RouteTree {
	/// Count every url space rebuilt from here on, read back with
	/// [`Self::rebuilds`].
	pub(crate) fn count_rebuilds(world: &mut World) {
		if !world.contains_resource::<RouteTreeRebuilds>() {
			world.add_observer(
				|_: On<Insert<RouteTree>>,
				 mut rebuilds: ResMut<RouteTreeRebuilds>| {
					rebuilds.0 += 1;
				},
			);
		}
		world.insert_resource(RouteTreeRebuilds::default());
	}

	/// The url spaces rebuilt since [`Self::count_rebuilds`].
	pub(crate) fn rebuilds(world: &World) -> usize {
		world.resource::<RouteTreeRebuilds>().0
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn action_at(path: &str) -> impl Bundle {
		(
			PathPartial::new(path),
			Action::<Request, Response>::new_pure(
				|_: ActionContext<Request>| Response::ok().xok(),
			),
		)
	}

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	#[beet_core::test]
	fn builds_tree_on_spawn() {
		let mut world = router_world();
		let root = world
			.spawn(children![action_at("foo"), action_at("bar")])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		tree.flatten().len().xpect_eq(2);
		tree.flatten_action_nodes().len().xpect_eq(2);
	}

	#[beet_core::test]
	fn nested_paths() {
		let mut world = router_world();
		let root = world
			.spawn((PathPartial::new("api"), children![
				action_at("users"),
				action_at("posts")
			]))
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		let paths: Vec<String> = tree
			.flatten()
			.iter()
			.map(|p| p.annotated_path().to_string())
			.collect();
		paths.contains(&"api/users".to_string()).xpect_true();
		paths.contains(&"api/posts".to_string()).xpect_true();
	}

	/// A server mounted under a command route serves the `Router` *beneath* it,
	/// not the command url space it is addressed from; a route inside a url
	/// space still resolves to the space holding it.
	///
	/// Regression: `beet --entry=site serve --server=tui` resolved the command
	/// dispatcher's tree, so its home page opened on "no route matched /".
	#[beet_core::test]
	fn resolves_a_mounted_servers_own_router() {
		let mut world = router_world();
		let commands = world.spawn(Router).id();
		let server = world
			.spawn((ChildOf(commands), PathPartial::new("serve")))
			.id();
		let site = world.spawn((ChildOf(server), Router)).id();
		let page = world
			.spawn((ChildOf(site), PageRoute, action_at("about")))
			.id();
		world.flush();

		let resolve = |entity: Entity, world: &mut World| {
			world
				.run_system_cached_with::<_, Result<Entity>, _, _>(
					find_router,
					entity,
				)
				.unwrap()
				.unwrap()
		};
		// the mounted server dispatches into its own url space..
		resolve(server, &mut world).xpect_eq(site);
		// ..which is also the site an entry root means, over its commands
		resolve(commands, &mut world).xpect_eq(site);
		// ..and a route resolves the space it belongs to
		resolve(page, &mut world).xpect_eq(site);
	}

	#[beet_core::test]
	fn find_by_path() {
		let mut world = router_world();
		let root = world
			.spawn(children![action_at("foo"), action_at("bar")])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		tree.find(&["foo"]).xpect_some();
		tree.find(&["bar"]).xpect_some();
		tree.find(&["baz"]).xpect_none();
	}

	#[beet_core::test]
	fn find_nested_path() {
		let mut world = router_world();
		let root = world
			.spawn(children![(PathPartial::new("counter"), children![
				action_at("increment"),
				action_at("decrement")
			])])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		tree.find(&["counter", "increment"]).xpect_some();
		tree.find(&["counter", "decrement"]).xpect_some();
		tree.find(&["counter"]).xpect_none();
	}

	#[beet_core::test]
	fn scene_routes_appear_in_route_tree() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
				action_at("action"),
			])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		tree.flatten_scene_nodes().len().xpect_eq(1);
		tree.flatten_action_nodes().len().xpect_eq(1);
	}

	#[beet_core::test]
	fn detects_duplicate_paths() {
		let nodes = vec![
			ActionNode {
				entity: Entity::PLACEHOLDER,
				meta: ActionMeta::of::<(), (), ()>(),
				params: ParamsPattern::default(),
				path: PathPattern::new("foo").unwrap(),
				method: None,
				is_page_route: false,
				is_shared: false,
				description: None,
			},
			ActionNode {
				entity: Entity::PLACEHOLDER,
				meta: ActionMeta::of::<(), (), ()>(),
				params: ParamsPattern::default(),
				path: PathPattern::new("foo").unwrap(),
				method: None,
				is_page_route: false,
				is_shared: false,
				description: None,
			},
		];
		clashes(nodes).xpect_contains("Duplicate route");
	}

	#[beet_core::test]
	fn detects_dynamic_conflicts() {
		let nodes = vec![
			ActionNode {
				entity: Entity::PLACEHOLDER,
				meta: ActionMeta::of::<(), (), ()>(),
				params: ParamsPattern::default(),
				path: PathPattern::new(":foo").unwrap(),
				method: None,
				is_page_route: false,
				is_shared: false,
				description: None,
			},
			ActionNode {
				entity: Entity::PLACEHOLDER,
				meta: ActionMeta::of::<(), (), ()>(),
				params: ParamsPattern::default(),
				path: PathPattern::new(":bar").unwrap(),
				method: None,
				is_page_route: false,
				is_shared: false,
				description: None,
			},
		];
		clashes(nodes).xpect_contains("Path conflict");
	}

	/// What the tree of `nodes` leaves out, a line each.
	fn clashes(nodes: Vec<ActionNode>) -> String {
		RouteTree::from_nodes(nodes)
			.unwrap()
			.1
			.iter()
			.map(RouteClash::to_string)
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// A node at `path`, for the tree's own rules.
	fn node_at(path: &str) -> ActionNode {
		ActionNode {
			entity: Entity::PLACEHOLDER,
			meta: ActionMeta::of::<(), (), ()>(),
			params: ParamsPattern::default(),
			path: PathPattern::new(path).unwrap(),
			method: None,
			is_page_route: false,
			is_shared: false,
			description: None,
		}
	}

	/// An affixed segment sits beside statics, which answer first, and an
	/// overlapping one is refused.
	#[beet_core::test]
	fn affixed_segments_sit_beside_statics() {
		let tree = ["about", "@about", "@:handle/*path?"]
			.map(node_at)
			.to_vec()
			.xmap(RouteTree::from_nodes)
			.unwrap()
			.0;
		let annotated = |path: &[&str]| {
			tree.find(path).unwrap().path.annotated_path().to_string()
		};
		annotated(&["about"]).xpect_eq("about");
		annotated(&["@about"]).xpect_eq("@about");
		annotated(&["@beetmania.beet.org", "docs"]).xpect_eq("@:handle/*path?");
		tree.find(&["docs"]).xpect_none();
		tree.find_subtree(&["@beetmania.beet.org"])
			.unwrap()
			.path
			.annotated_path()
			.to_string()
			.xpect_eq("@:handle");
		for paths in [["@:handle", "@x:user"], ["@:handle", ":page"]] {
			clashes(paths.map(node_at).to_vec())
				.xpect_contains("Path conflict");
		}
	}

	/// A route sits beside one taking anything, which answers what the first
	/// does not: a folder's pages beside its files.
	#[beet_core::test]
	fn a_static_sits_beside_a_dynamic() {
		let (tree, clashes) = ["designs/board", "designs/*file?", "designs"]
			.map(node_at)
			.to_vec()
			.xmap(RouteTree::from_nodes)
			.unwrap();
		clashes.xpect_eq(Vec::new());
		let answering = |path: &str| {
			let path = path.split('/').collect::<Vec<_>>();
			tree.find(&path).unwrap().path.annotated_path().to_string()
		};
		answering("designs").xpect_eq("designs");
		answering("designs/board").xpect_eq("designs/board");
		answering("designs/board.png").xpect_eq("designs/*file?");
		answering("designs/board/plan.png").xpect_eq("designs/*file?");
	}

	/// A prefix the named segment goes no further with is the next one's.
	#[beet_core::test]
	fn a_subtree_is_found_past_a_shorter_named_one() {
		RouteTree::from_nodes(
			["docs/about", ":package/pages/list"].map(node_at).to_vec(),
		)
		.unwrap()
		.0
		.find_subtree(&["docs", "pages"])
		.unwrap()
		.path
		.annotated_path()
		.to_string()
		.xpect_eq(":package/pages");
	}

	/// Two routes on one path leave the second out, everything beside them
	/// served.
	#[beet_core::test]
	fn a_clash_leaves_the_rest_served() {
		let mut world = World::new();
		let nodes = ["board", "board", "about"]
			.map(|path| ActionNode {
				entity: world.spawn_empty().id(),
				..node_at(path)
			})
			.to_vec();
		let [first, second, _] =
			[0, 1, 2].map(|index: usize| nodes[index].entity);
		let (tree, clashes) = RouteTree::from_nodes(nodes).unwrap();
		tree.find(&["board"]).unwrap().entity.xpect_eq(first);
		tree.find(&["about"]).xpect_some();
		clashes.len().xpect_eq(1);
		(clashes[0].kept, clashes[0].refused).xpect_eq((first, second));
	}

	/// A path several parts of a url space declare, each saying it is shared,
	/// is answered by the first, and refused where only one says so.
	#[beet_core::test]
	fn shares_a_route() {
		let mut world = World::new();
		let [first, second] = [(); 2].map(|_| world.spawn_empty().id());
		let nodes = |second_is_shared: bool| {
			[(first, true), (second, second_is_shared)]
				.map(|(entity, is_shared)| ActionNode {
					entity,
					is_shared,
					..node_at("did.json")
				})
				.to_vec()
		};
		RouteTree::from_nodes(nodes(true))
			.unwrap()
			.0
			.find(&["did.json"])
			.unwrap()
			.entity
			.xpect_eq(first);
		clashes(nodes(false)).xpect_contains("Duplicate route");
	}

	#[beet_core::test]
	fn allows_different_static_paths() {
		let nodes = vec![
			ActionNode {
				entity: Entity::PLACEHOLDER,
				meta: ActionMeta::of::<(), (), ()>(),
				params: ParamsPattern::default(),
				path: PathPattern::new("foo").unwrap(),
				method: None,
				is_page_route: false,
				is_shared: false,
				description: None,
			},
			ActionNode {
				entity: Entity::PLACEHOLDER,
				meta: ActionMeta::of::<(), (), ()>(),
				params: ParamsPattern::default(),
				path: PathPattern::new("bar").unwrap(),
				method: None,
				is_page_route: false,
				is_shared: false,
				description: None,
			},
		];
		let (tree, _) = RouteTree::from_nodes(nodes).unwrap();
		tree.flatten().len().xpect_eq(2);
	}

	#[beet_core::test]
	fn display_format() {
		let mut world = router_world();
		let root = world
			.spawn(children![action_at("foo"), action_at("bar"),])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		let output = tree.to_string();
		output.contains("Routes:").xpect_true();
		output.contains("bar").xpect_true();
		output.contains("foo").xpect_true();
	}

	#[beet_core::test]
	fn flatten_nodes_returns_all_routes() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				action_at("alpha"),
				action_at("beta"),
				(PathPartial::new("nested"), children![action_at("gamma")])
			])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		// 3 actions
		tree.flatten_nodes().len().xpect_eq(3);
		tree.flatten_action_nodes().len().xpect_eq(3);
	}

	/// A tree with a nested folder, used to pin the iterator orderings: a root
	/// over `outer` and an `inner` folder holding `deep`.
	fn nested_tree(world: &mut World) -> Entity {
		world
			.spawn(children![
				action_at("outer"),
				(PathPartial::new("inner"), children![action_at("deep")])
			])
			.flush()
	}

	/// Maps a node list to its annotated paths for order assertions.
	fn paths_of(nodes: &[&RouteTree]) -> Vec<String> {
		nodes
			.iter()
			.map(|tree| tree.path.annotated_path().to_string())
			.collect()
	}

	/// DFS yields each node before its children: the `inner` folder node comes
	/// immediately before its `deep` child, ahead of the sorted-later `outer`.
	#[beet_core::test]
	fn iter_dfs_is_reading_order() {
		let mut world = router_world();
		let root = nested_tree(&mut world);
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		// root (empty), then sorted children: inner before its deep child, then outer
		paths_of(&tree.iter_dfs()).xpect_eq(vec![
			"".to_string(),
			"inner".to_string(),
			"inner/deep".to_string(),
			"outer".to_string(),
		]);
	}

	/// BFS yields every node at a depth before any deeper node: both top-level
	/// nodes precede the nested `deep` child.
	#[beet_core::test]
	fn iter_bfs_is_level_order() {
		let mut world = router_world();
		let root = nested_tree(&mut world);
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		// root, then the full first level, then the deeper child
		paths_of(&tree.iter_bfs()).xpect_eq(vec![
			"".to_string(),
			"inner".to_string(),
			"outer".to_string(),
			"inner/deep".to_string(),
		]);
	}

	#[beet_core::test]
	fn tracks_action_entities() {
		let mut world = router_world();
		let root = world.spawn(children![action_at("tracked")]).flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		let node = tree.find(&["tracked"]).unwrap();
		// the entity should be valid and queryable
		world
			.entity(node.entity)
			.contains::<ActionMeta>()
			.xpect_true();
	}

	#[beet_core::test]
	fn find_subtree_returns_scoped_nodes() {
		let mut world = router_world();
		let root = world
			.spawn(children![
				(
					render_action::fixed_func_route("counter", || {
						Element::new("p").with_inner_text("counter")
					}),
					children![action_at("increment"), action_at("decrement"),],
				),
				action_at("other"),
			])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		let subtree = tree.find_subtree(&["counter"]).unwrap();
		// subtree contains the counter scene route + 2 actions
		subtree.flatten_nodes().len().xpect_eq(3);
		subtree.flatten_action_nodes().len().xpect_eq(2);
		// sibling action should not appear in subtree
		subtree
			.flatten_nodes()
			.iter()
			.any(|node| {
				node.path.annotated_path().to_string().contains("other")
			})
			.xpect_false();
	}

	/// A suggestion swaps the first segment the tree does not hold, and is
	/// always a route: a misspelt folder that holds no route of its own
	/// suggests nothing.
	#[beet_core::test]
	fn closest_names_the_misspelt_route() {
		let mut world = router_world();
		let root = nested_tree(&mut world);
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		tree.closest(&["outr"]).xpect_eq(Some("outer".to_string()));
		tree.closest(&["inner", "dep"])
			.xpect_eq(Some("inner/deep".to_string()));
		tree.closest(&["innr", "deep"])
			.xpect_eq(Some("inner/deep".to_string()));
		tree.closest(&["iner"]).xpect_none();
		tree.closest(&["nonesuch"]).xpect_none();
	}

	#[beet_core::test]
	fn find_subtree_returns_none_for_missing_prefix() {
		let mut world = router_world();
		let root = world.spawn(children![action_at("foo")]).flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		tree.find_subtree(&["nonexistent"]).xpect_none();
	}

	#[beet_core::test]
	fn find_subtree_falls_back_to_dynamic_segment() {
		let mut world = router_world();
		let root = world
			.spawn(children![(PathPartial::new(":id"), children![action_at(
				"details"
			),])])
			.flush();
		let tree = world.entity(root).get::<RouteTree>().unwrap();
		// no static "42" child exists, should fall back to :id
		let subtree = tree.find_subtree(&["42"]).unwrap();
		subtree.flatten_action_nodes().len().xpect_eq(1);
		subtree
			.flatten_action_nodes()
			.first()
			.unwrap()
			.path
			.annotated_path()
			.to_string()
			.xpect_contains("details");
	}
}
