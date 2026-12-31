//! The one `SystemParam` a [`RouteTree`] rebuild threads, instead of its
//! queries and [`Commands`] passed separately.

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
	params: ParamsQuery<'w, 's>,
	existing_trees: Query<'w, 's, Entity, With<RouteTree>>,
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
		self.existing_trees.iter()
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
	/// answer one path.
	pub fn rebuild_subtree(&mut self, root: Entity) -> Result {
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
				Err(err) => return Err(err),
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
				bevybail!(
					"{pattern}: the action `{}` is {}, so it cannot answer a request: declare it `#[action(exchange)]`, or mount it with `route::exchange`",
					item.1.name(),
					item.1.signatures(),
				);
			}
			let params = self.params.of_pattern(route, &pattern)?;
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
			.existing_trees
			.iter()
			.filter(|entity| self.is_at_or_under(*entity, root))
			.filter(|entity| !spaces.iter().any(|(space, _)| space == entity))
			.collect();
		for entity in stale {
			self.commands.entity(entity).remove::<RouteTree>();
		}
		for (space_root, nodes) in spaces {
			self.commands
				.entity(space_root)
				.insert(RouteTree::from_nodes(nodes)?);
		}
		Ok(())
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
		let mut world = World::new();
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
		let mut dirtied = |world: &mut World| {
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
}
