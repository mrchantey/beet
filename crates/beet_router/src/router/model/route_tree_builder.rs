//! The one `SystemParam` a [`RouteTree`] rebuild threads, instead of its
//! queries and [`Commands`] passed separately.

use super::route_pattern::RouteMountQuery;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Everything a [`RouteTree`] rebuild needs, bundled into one system param so
/// a caller threads one value instead of its queries and [`Commands`]
/// separately.
#[derive(SystemParam)]
pub struct RouteTreeBuilder<'w, 's> {
	ancestors: Query<'w, 's, &'static ChildOf>,
	#[cfg(feature = "scene")]
	children: Query<'w, 's, &'static Children>,
	paths: Query<'w, 's, &'static PathPartial>,
	// the url space roots, bucketed ahead of the routes that land under them
	space_roots: Query<'w, 's, (Entity, &'static PathPartial)>,
	actions: Query<'w, 's, ActionQueryItem<'static>>,
	hidden: Query<'w, 's, (), With<RouteHidden>>,
	// the pattern each route last composed
	composed: Query<'w, 's, (Entity, &'static PathPattern)>,
	patterns: RoutePatternQuery<'w, 's>,
	mounts: RouteMountQuery<'w, 's>,
	params: ParamsQuery<'w, 's>,
	existing_trees: Query<'w, 's, (Entity, &'static RouteTree)>,
	// the package a url space is of, and whether it is still loading
	#[cfg(feature = "scene")]
	packages: AncestorQuery<
		'w,
		's,
		(Entity, Has<beet_scene::prelude::PackageLoading>),
		With<beet_scene::prelude::LinkedPackage>,
	>,
	commands: Commands<'w, 's>,
}

impl RouteTreeBuilder<'_, '_> {
	/// The namespace `entity` belongs to: the nearest ancestor `Router`
	/// ([`PathPattern::namespace_root`]), else the document root.
	pub fn namespace_of(&self, entity: Entity) -> Entity {
		PathPattern::namespace_root(entity, &self.ancestors, &self.paths)
	}

	/// The namespaces the routes at or beneath `built` belong to, none where it
	/// holds no route, ie a page: what was built elsewhere stands, so a page
	/// built for a request costs nothing by the routes beside it.
	///
	/// Descends from each of `built` that no other owns, so its hierarchy is
	/// whole by now ([`Self::is_at_or_under`]).
	#[cfg(feature = "scene")]
	pub(crate) fn namespaces_built(&self, built: &[Entity]) -> Vec<Entity> {
		let owned = built.iter().copied().collect::<HashSet<_>>();
		let mut namespaces = built
			.iter()
			.copied()
			.filter(|entity| {
				!self
					.ancestors
					.get(*entity)
					.is_ok_and(|parent| owned.contains(&parent.parent()))
			})
			.filter(|entity| {
				self.children
					.iter_descendants_inclusive::<Children>(*entity)
					.any(|entity| self.paths.contains(entity))
			})
			.map(|entity| self.namespace_of(entity))
			.collect::<Vec<_>>();
		namespaces.sort();
		namespaces.dedup();
		namespaces
	}

	/// Every entity that currently carries a [`RouteTree`].
	pub fn existing_roots(&self) -> impl Iterator<Item = Entity> + '_ {
		self.existing_trees.iter().map(|(entity, _)| entity)
	}

	/// The one grouping walk every [`RouteTree`] rebuild trigger runs: descend
	/// `root`'s subtree, bucket every live route by its own
	/// [`PathPattern::namespace_root`] (a nested `Router` owns its own
	/// namespace and tree, so its routes never bucket to an ancestor), and
	/// insert a fresh tree per bucket.
	///
	/// Every url space root in the subtree is a bucket from the moment it
	/// exists, empty until its routes land: a `Router` declared ahead of its
	/// routes (a scaffolded entry, a router filled at runtime) answers
	/// not-found, rather than failing every dispatch, `--help` included, for
	/// want of a tree.
	///
	/// Every namespace, not just `root`'s: a mounted scene rooted in its own
	/// `Router` is a url space of its own, and reparenting is exactly when its
	/// ancestry (and so its namespace) settles.
	///
	/// Each route's [`PathPattern`] is composed here ([`RoutePatternQuery`]), at
	/// the one point its ancestry, its action and the params that action
	/// declares have all landed, whichever order they did.
	///
	/// Any subtree entity that currently carries a [`RouteTree`] but is not a
	/// bucket this pass, no longer a namespace root (reparented away) or a
	/// document-root fallback left with no live routes, has it removed. This
	/// closes the phantom-tree class: a stale tree that would otherwise keep
	/// dispatching routes that no longer live there. An entity that is no
	/// longer a route loses its [`PathPattern`] the same way.
	///
	/// ## Errors
	///
	/// Errors where a route's pattern or params contradict themselves
	/// ([`RoutePattern`]), its action cannot answer a request, or two routes
	/// answer one path ([`RouteClash`]), once every tree is inserted without
	/// it: a route the tree already held keeps its path. A package still
	/// loading fails its load instead, and one already serving is warned of,
	/// see [`report`](Self::report).
	pub fn rebuild_subtree(&mut self, root: Entity) -> Result {
		let mut faults = Vec::new();
		// the url space roots first, so a routeless one still gets its tree
		let mut spaces: Vec<(Entity, Vec<ActionNode>)> = self
			.space_roots
			.iter()
			.filter(|(entity, partial)| {
				partial.is_root && self.is_at_or_under(*entity, root)
			})
			.map(|(entity, _)| (entity, Vec::new()))
			.collect();
		for item in self.actions.iter() {
			let route = item.0;
			if !self.is_route(route) || !self.is_at_or_under(route, root) {
				continue;
			}
			let hidden = self.hidden.contains(route);
			let pattern = self.patterns.of(route);
			let path = match pattern.path() {
				Ok(path) => path,
				// a hidden route answers nothing, so it fails as it is shown
				Err(_) if hidden => continue,
				Err(err) => {
					faults.push(err);
					continue;
				}
			};
			if self.composed.get(route).ok().map(|(_, path)| path)
				!= Some(&path)
			{
				self.commands.entity(route).insert(path.clone());
			}
			if hidden {
				continue;
			}
			if !item.1.matches::<Request, Response>() {
				faults.push(bevyhow!(
					"{pattern}: the action `{}` is {}, so it cannot answer a request: declare it `#[action(exchange)]`, or mount it with `route::exchange`",
					item.1.name(),
					item.1.signatures(),
				));
				continue;
			}
			let params = match self.params.of_pattern(route, &pattern) {
				Ok(params) => params,
				Err(err) => {
					faults.push(err);
					continue;
				}
			};
			let node = ActionNode::from_query(item, path, params);
			let space_root = self.namespace_of(route);
			match spaces.iter_mut().find(|(space, _)| *space == space_root) {
				Some((_, nodes)) => nodes.push(node),
				None => spaces.push((space_root, vec![node])),
			}
		}
		for (entity, _) in self.composed.iter() {
			if !self.is_route(entity) && self.is_at_or_under(entity, root) {
				self.commands.entity(entity).remove::<PathPattern>();
			}
		}
		let stale: Vec<Entity> = self
			.existing_roots()
			.filter(|entity| self.is_at_or_under(*entity, root))
			.filter(|entity| !spaces.iter().any(|(space, _)| space == entity))
			.collect();
		for entity in stale {
			self.commands.entity(entity).remove::<RouteTree>();
		}
		for (space_root, mut nodes) in spaces {
			// a route already served comes first, so one added later never
			// takes its path, those sharing one keeping the order they are in
			if let Ok((_, served)) = self.existing_trees.get(space_root) {
				let served = served
					.flatten_nodes()
					.into_iter()
					.map(|node| node.entity)
					.collect::<HashSet<_>>();
				nodes.sort_by_key(|node| {
					!node.is_shared && !served.contains(&node.entity)
				});
			}
			let (tree, clashes) = RouteTree::from_nodes(nodes)?;
			faults.extend(clashes.iter().map(|clash| {
				bevyhow!(
					"{}",
					clash.describe(
						self.mounts.of(clash.kept),
						self.mounts.of(clash.refused)
					)
				)
			}));
			self.commands.entity(space_root).insert(tree);
		}
		self.warn_action_less_routes(root);
		self.report(root, faults)
	}

	/// Warn of each route under `root` that carries a [`PathPartial`] but no
	/// action and nothing beneath it to serve: a `route::new(path, markup)`
	/// whose bundle has no action, which a router silently never reaches since
	/// it dispatches only an entity that carries an action. A url space root (a
	/// [`Router`]) and a prefix parent (one with a route beneath it) carry no
	/// action by design and are spared.
	fn warn_action_less_routes(&self, root: Entity) {
		for (_, pattern) in self.action_less_routes(root) {
			warn!(
				"the route `{pattern}` carries no action, so the router never serves it: give it a handler with `route::exchange`, a page with `render_action::fixed_func_route`, or remove its path"
			);
		}
	}

	/// Each route under `root` that carries a [`PathPartial`] but no action and
	/// nothing beneath it to serve, by its pattern: a `route::new(path, markup)`
	/// whose bundle has no action, which a router silently never reaches. A url
	/// space root (a [`Router`]) and a prefix parent (one with a route beneath
	/// it) carry no action by design and are spared.
	pub(crate) fn action_less_routes(
		&self,
		root: Entity,
	) -> Vec<(Entity, RoutePattern)> {
		self.space_roots
			.iter()
			.filter(|(entity, _)| {
				!self.is_space_root(*entity)
					&& self.is_at_or_under(*entity, root)
					&& !self.hidden.contains(*entity)
					&& !self.actions.contains(*entity)
					&& !self.has_route_descendant(*entity)
			})
			.map(|(entity, _)| (entity, self.patterns.of(entity)))
			.collect()
	}

	/// Whether an action sits beneath `entity`, ie it is a prefix parent
	/// grouping routes rather than a leaf meant to serve one itself.
	fn has_route_descendant(&self, entity: Entity) -> bool {
		self.actions.iter().any(|item| {
			item.0 != entity
				&& self.ancestors.iter_ancestors(item.0).any(|a| a == entity)
		})
	}

	/// Every url space at or under each of `roots` rebuilt, see
	/// [`rebuild_subtree`](Self::rebuild_subtree).
	///
	/// ## Errors
	///
	/// Errors with every fault of every one of them.
	pub(crate) fn rebuild_subtrees(
		&mut self,
		roots: impl IntoIterator<Item = Entity>,
	) -> Result {
		roots
			.into_iter()
			.filter_map(|root| self.rebuild_subtree(root).err())
			.collect::<Vec<_>>()
			.xmap(Self::join_faults)
	}

	/// Report what the trees at and under `root` left out. A package still
	/// loading fails its load ([`TemplateError`]), so what is awaiting it says
	/// so and nothing runs against part of it. One already serving, ie edited
	/// since, goes on serving and is warned of. Any other tree raises it.
	fn report(&mut self, root: Entity, faults: Vec<BevyError>) -> Result {
		let Err(err) = Self::join_faults(faults) else {
			return OK;
		};
		#[cfg(feature = "scene")]
		match self.packages.get(root) {
			Ok((package, true)) => {
				self.commands
					.entity(package)
					.insert_if_new(TemplateError::new(err));
				return OK;
			}
			Ok((_, false)) => {
				return Err(err.with_severity(Severity::Warning));
			}
			Err(_) => {}
		}
		#[cfg(not(feature = "scene"))]
		let _ = root;
		Err(err)
	}

	/// `faults` as one error at the severity of the worst, a line each.
	fn join_faults(faults: Vec<BevyError>) -> Result {
		let Some(severity) = faults.iter().map(BevyError::severity).max()
		else {
			return OK;
		};
		match <[_; 1]>::try_from(faults) {
			Ok([only]) => Err(only),
			Err(faults) => {
				let lines = faults
					.iter()
					.map(|err| err.to_string())
					.collect::<Vec<_>>();
				Err(bevyhow!("{}", lines.join("\n")).with_severity(severity))
			}
		}
	}

	/// Whether `entity` is a route: an action whose entity itself carries a
	/// [`PathPartial`] that is not a url space root's. A child of a route, ie
	/// a sequence's step, carries none and is no route. An adapter alone is one,
	/// ie a [`RouteMatrixStep`], since it answers the request itself.
	pub(crate) fn is_route(&self, entity: Entity) -> bool {
		self.actions.contains(entity)
			&& self.paths.get(entity).is_ok_and(|path| !path.is_root)
	}

	/// Each action under `root` that answers a request and that nothing in its
	/// url space can reach, by its name: no route, hidden or shown, and no step
	/// of any action ([`ParamsQuery`]), ie a tag missing its `<Route path>`, a
	/// bare `<ServePackage/>`, or one in a group nothing runs. Read once a tree
	/// has settled, since a route's path may land after its action.
	pub fn unmounted(&self, root: Entity) -> Vec<(Entity, SmolStr)> {
		let run = self
			.actions
			.iter()
			.filter(|item| !self.is_space_root(item.0))
			.flat_map(|item| self.params.steps(item.0))
			.collect::<HashSet<_>>();
		self.actions
			.iter()
			.filter(|item| {
				let entity = item.0;
				item.1.matches::<Request, Response>()
					&& !self.paths.contains(entity)
					&& !self.hidden.contains(entity)
					&& !run.contains(&entity)
					&& self.is_at_or_under(entity, root)
					&& self
						.ancestors
						.iter_ancestors(entity)
						.any(|ancestor| self.is_space_root(ancestor))
			})
			.map(|item| (item.0, item.1.name().short()))
			.collect()
	}

	/// Whether a url space is rooted at `entity`, ie a [`Router`].
	fn is_space_root(&self, entity: Entity) -> bool {
		self.paths.get(entity).is_ok_and(|path| path.is_root)
	}

	/// Whether `entity` is `root` or sits anywhere beneath it.
	///
	/// Walks up from `entity` through [`ChildOf`] rather than down from `root`
	/// through [`Children`]: a child's own `ChildOf` is set the moment it is
	/// spawned, while the parent's `Children` is maintained by a deferred
	/// relationship hook, so descending sees a hierarchy one command flush
	/// stale — which silently drops the routes most recently added to a router.
	pub(crate) fn is_at_or_under(&self, entity: Entity, root: Entity) -> bool {
		self.ancestors
			.iter_ancestors_inclusive_once::<ChildOf>(entity)
			.any(|ancestor| ancestor == root)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Two readers on one route naming one key with different types are a
	/// contradiction, refused by the tree build rather than at dispatch.
	#[beet_core::test]
	fn a_param_conflict_fails_the_build() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct TreePortNumber {
			port: u16,
		}
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct TreePortName {
			port: String,
		}
		let mut world = CorePlugin::world();
		let root = world.spawn(SubtreeParams::new::<TreePortNumber>()).id();
		world.spawn((
			ChildOf(root),
			ActionMeta::of::<(), Request, Response>(),
			PathPartial::new("serve"),
			RouteParams::new::<TreePortName>(),
		));
		world
			.run_system_once_with::<_, _, Result, _>(RouteTree::rebuild, root)
			.unwrap()
			.unwrap_err()
			.to_string()
			.xpect_contains("conflicting declarations of `--port`");
	}

	/// A page built in or beside a url space dirties none, however deep it is,
	/// and a route built below a page dirties the one it lands in.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn only_a_route_dirties_its_namespace() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world.spawn(Router).flush();
		let page = world
			.spawn((ChildOf(router), Element::new("main"), children![
				Element::new("p")
			]))
			.id();
		let detached = world.spawn(Element::new("main")).id();
		let paragraph = world.get::<Children>(page).unwrap()[0];
		let dirtied = |world: &mut World| {
			world.with_state::<RouteTreeBuilder, _>(|builder| {
				builder.namespaces_built(&[page, paragraph, detached])
			})
		};
		dirtied(&mut world).xpect_empty();
		world.spawn((ChildOf(paragraph), PathPartial::new("deploy")));
		dirtied(&mut world).xpect_eq(vec![router]);
	}

	/// A router owns its url space from the moment it exists: with no routes
	/// its tree is empty, so a request into it answers not-found rather than
	/// failing dispatch for want of a tree.
	#[beet_core::test]
	async fn routeless_router_owns_an_empty_tree() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world.spawn(Router).flush();
		RouteTree::of(&world, router)
			.unwrap()
			.find(&["anything"])
			.xpect_none();
		world
			.entity_mut(router)
			.exchange(Request::get("anything"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A route with a path but no action (markup alone) is flagged, so its
	/// silent 404 warns at build. A url space root, a prefix parent grouping a
	/// real route, and an action route carry on unflagged.
	#[beet_core::test]
	fn an_action_less_route_is_flagged() {
		let handler = || {
			exchange_ext::handler(|req| {
				Response::ok().with_body(req.take().path_string())
			})
		};
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router::with_defaults(), children![
				// a path with no action, the one a router never serves
				route::new("orphan", ()),
				// a real handler route
				route::exchange("greet", handler()),
				// a prefix parent grouping a real route
				(PathPartial::new("api"), children![route::exchange(
					"users",
					handler()
				)]),
			]))
			.flush();
		let flagged = world.with_state::<RouteTreeBuilder, _>(|builder| {
			builder
				.action_less_routes(router)
				.into_iter()
				.map(|(_, pattern)| pattern.to_string())
				.collect::<Vec<_>>()
		});
		flagged.len().xpect_eq(1);
		flagged[0].as_str().xpect_contains("orphan");
	}
}
