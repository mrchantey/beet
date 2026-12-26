//! The page route each request builds its own of, see [`PrefabPage`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Marks a [`Route`] whose page is its one `<template>` child, a [`Prefab`]
/// cloned afresh for every request, so each surface viewing the route holds
/// its own tree: its own `<input>` value, scroll offset and focus.
///
/// ```bsx
/// <Route path="notes" {PrefabPage}>
///     <template>
///         <input bx:ref="draft" name="draft" type="text"/>
///         <p>"each surface types into its own"</p>
///     </template>
/// </Route>
/// ```
///
/// The template is built once, with the route, and held inert ([`Held`]);
/// a request clones it with [`Prefab::clone_content_under`], every entity
/// reference within it (a `$ref`) remapped to the clone. A clone runs no
/// `#[template]`, which expanded away when the prefab was built, so per
/// request work is a component's `on_add`, which sees the request through
/// [`RequestContextStack`], [`RequestContext::surface`] included, and may
/// park async work on the page ([`TemplatePending::park_task`]), which the
/// page settles before its first render.
///
/// Where a [`FixedPage`] is one tree every surface shares, this is one per
/// request, released after an http render and held by a navigator's surface
/// until it navigates away.
///
/// ## Errors
///
/// Errors naming the route when it has no `<template>` child or several, and
/// with the clone's [`TemplateError`] when any part of it failed to build.
#[action(exchange)]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn PrefabPage(cx: ActionContext<Request>) -> Result<PageRequest> {
	let caller = cx.caller.clone();
	PrefabPage::serve(&caller, cx.take()).await
}

impl PrefabPage {
	/// Clone the template of `caller`, the route, into a fresh detached page
	/// root for `request`, its extensions and body carried into the clone's
	/// [`RequestContext`].
	async fn serve(
		caller: &AsyncEntity,
		request: Request,
	) -> Result<PageRequest> {
		let route = caller.id();
		let parts = request.parts().clone();
		let extensions = request.extensions.clone();
		let body = RequestContext::read_body(request).await?;
		caller
			.world()
			.with(move |world: &mut World| -> Result<PageRequest> {
				let prefab = Self::prefab(world, route)?;
				// a scope of its route, so the page reads its store, package
				// and theme
				let root = world.spawn(ScopeOf(route)).id();
				let cx = RequestContext::of_route(world, parts, root, route)?
					.with_extensions(extensions)
					.with_body(body);
				// the clone's hooks and the commands they queue run inside
				// both scopes, so each sees the request and parks on the page
				let cloned = RequestContextStack::scoped(world, cx, |world| {
					TemplateBuildRoot::scoped(world, root, |world| -> Result {
						Prefab::clone_content_under(world, prefab, root, ())?;
						world.flush();
						Ok(())
					})
				});
				if let Err(err) = cloned {
					world.entity_mut(root).despawn();
					return Err(err);
				}
				PageRoot::insert(&mut world.entity_mut(root), vec![root]);
				PageRequest(root).xok()
			})
			.await
	}

	/// The one [`Prefab`] child of `route`.
	fn prefab(world: &mut World, route: Entity) -> Result<Entity> {
		let found = world.with_state::<(
			Query<&Children>,
			Query<(), (With<Prefab>, Allow<Held>)>,
		), _>(|(children, prefabs)| {
			children
				.get(route)
				.into_iter()
				.flat_map(|children| children.iter())
				.filter(|child| prefabs.contains(*child))
				.collect::<Vec<_>>()
		});
		let name = || PathPattern::describe_route(world, route);
		match found.as_slice() {
			[prefab] => (*prefab).xok(),
			[] => bevybail!(
				"{} is a `PrefabPage` with no `<template>` child: its page \
				 is the one template it holds",
				name()
			),
			_ => bevybail!(
				"{} is a `PrefabPage` with several `<template>` children: \
				 its page is the one template it holds",
				name()
			),
		}
	}
}

/// What the [`PrefabPage`] tests here and the navigator's share: markup
/// spawned under a router, and components that observe or delay a clone.
#[cfg(test)]
pub(crate) mod test_fixtures {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	/// Register the fixture types, so markup can spread them.
	pub fn register_fixtures(world: &mut World) {
		world.init_resource::<SeenSurfaces>();
		let registry = world.resource::<AppTypeRegistry>().clone();
		let mut registry = registry.write();
		registry.register::<Probe>();
		registry.register::<Delayed>();
		registry.register::<Points>();
	}

	/// Build `markup` as a child of `router`.
	pub fn spawn_markup(world: &mut World, router: Entity, markup: &str) {
		let body = BsxParser::body(world, markup).unwrap();
		world.spawn(ChildOf(router)).insert_template(body).unwrap();
		world.flush();
	}

	/// The surface each [`Probe`] cloned for a request saw, in order.
	#[derive(Debug, Default, Resource)]
	pub struct SeenSurfaces(pub Vec<Option<Entity>>);

	/// Records [`RequestContext::surface`] as a request clones it.
	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = Probe::on_add)]
	pub struct Probe;

	impl Probe {
		fn on_add(mut world: DeferredWorld, _cx: HookContext) {
			// the template's own build runs outside any request
			let Some(surface) = world
				.resource::<RequestContextStack>()
				.try_current()
				.map(RequestContext::surface)
			else {
				return;
			};
			world.resource_mut::<SeenSurfaces>().0.push(surface);
		}
	}

	/// Parks a task on the page as a request clones it, which writes
	/// `landed` into the entity's first text child, or fails the page.
	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = hook_ext::entity_hook(Delayed::park))]
	pub struct Delayed {
		/// Fail the page rather than land.
		pub fail: bool,
	}

	impl Delayed {
		fn park(entity: &mut EntityCommands) {
			entity.queue(|mut entity: EntityWorldMut| {
				if entity
					.world()
					.resource::<RequestContextStack>()
					.try_current()
					.is_none()
				{
					return;
				}
				let fail = entity.get::<Self>().unwrap().fail;
				TemplatePending::park_task(
					&mut entity,
					PendingKind::Passive,
					"a delayed fixture",
					move |entity, guard| async move {
						time_ext::sleep_millis(20).await;
						let id = entity.id();
						entity
							.world()
							.with(move |world: &mut World| {
								match fail {
									true => {
										world.entity_mut(guard.root()).insert(
											TemplateError::new(
												CloneError::new(bevyhow!(
													"a parked failure"
												)),
											),
										);
									}
									false => {
										let text = world
											.entity(id)
											.get::<Children>()
											.unwrap()[0];
										world
											.entity_mut(text)
											.insert(Value::new("landed"));
									}
								}
								guard.resolve(world);
							})
							.await;
					},
				)
				.unwrap();
			});
		}
	}

	/// Names another entity, which a clone remaps.
	#[derive(Debug, Clone, Component, Reflect, MapEntities)]
	#[reflect(Component, MapEntities, Default)]
	pub struct Points(#[entities] pub Entity);

	impl Default for Points {
		fn default() -> Self { Self(Entity::PLACEHOLDER) }
	}
}

#[cfg(test)]
mod test {
	use super::test_fixtures::*;
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A router world with the fixtures registered and `markup` under its
	/// router, which it answers.
	fn router_world(markup: &str) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		register_fixtures(&mut world);
		let router = world.spawn(Router).flush();
		spawn_markup(&mut world, router, markup);
		(world, router)
	}

	/// The route at `path` under `router`.
	fn route_at(world: &mut World, router: Entity, path: &str) -> Entity {
		world
			.entity(router)
			.get::<RouteTree>()
			.unwrap()
			.find(&[SmolStr::new(path)])
			.unwrap()
			.entity
	}

	/// The page the route at `path` answers `request` with, unrendered.
	async fn build(
		world: &mut World,
		router: Entity,
		path: &str,
		request: Request,
	) -> Result<Entity> {
		let route = route_at(world, router, path);
		world
			.run_async_then(async move |world| {
				world
					.entity(route)
					.call::<Request, PageRequest>(request)
					.await
					.map(|page| page.0)
			})
			.await
	}

	/// `root` and every descendant.
	fn subtree(world: &World, root: Entity) -> HashSet<Entity> {
		let mut found = HashSet::default();
		let mut stack = vec![root];
		while let Some(entity) = stack.pop() {
			found.insert(entity);
			if let Some(children) = world.get::<Children>(entity) {
				stack.extend(children.iter());
			}
		}
		found
	}

	const NOTES: &str = r#"<Route path="notes" {PrefabPage}>
		<template>
			<input bx:ref="draft" name="draft" type="text"/>
			<p {(Probe, Points($entity:draft))}>"each surface types into its own"</p>
		</template>
	</Route>"#;

	/// Two requests build two trees sharing no entity, each `$ref` landing
	/// in its own clone.
	#[beet_core::test]
	async fn each_request_clones_its_own() {
		let (mut world, router) = router_world(NOTES);
		let first = build(&mut world, router, "notes", Request::get("notes"))
			.await
			.unwrap();
		let second = build(&mut world, router, "notes", Request::get("notes"))
			.await
			.unwrap();
		let trees = [first, second].map(|page| subtree(&world, page));
		trees[0].is_disjoint(&trees[1]).xpect_true();
		for (page, tree) in [first, second].iter().zip(&trees) {
			// a page renders its content, never a `<template>` around it
			let points = tree
				.iter()
				.find_map(|entity| world.get::<Points>(*entity))
				.unwrap();
			tree.contains(&points.0).xpect_true();
			world
				.get::<Element>(points.0)
				.unwrap()
				.tag()
				.xpect_eq("input");
			tree.iter()
				.filter_map(|entity| world.get::<Element>(*entity))
				.any(|element| element.tag() == "template")
				.xpect_false();
			world.entity(*page).contains::<PageRoot>().xpect_true();
		}
	}

	/// An http request renders the page and leaves none of it behind.
	#[beet_core::test]
	async fn an_http_render_releases_its_page() {
		let (mut world, router) = router_world(NOTES);
		let get = async |world: &mut World| {
			world
				.entity_mut(router)
				.exchange(Request::get("notes"))
				.await
				.unwrap_str()
				.await
		};
		get(&mut world)
			.await
			.as_str()
			.xpect_contains("each surface types into its own")
			.xnot()
			.xpect_contains("<template");
		let baseline = world.iter_entities().count();
		get(&mut world).await;
		world.iter_entities().count().xpect_eq(baseline);
		// only the held template's own probe remains
		world.query::<&Probe>().iter(&world).count().xpect_eq(0);
	}

	/// A widget reading its request in a `<template>`, built once for every
	/// request, is an error saying where it builds, never a panic.
	#[beet_core::test]
	async fn refuses_a_request_widget_in_a_template() {
		let (mut world, router) = router_world("");
		let body = beet_scene::prelude::BsxParser::body(
			&world,
			r#"<Route path="notes" {PrefabPage}><template><RouteSidebar/></template></Route>"#,
		)
		.unwrap();
		world
			.spawn(ChildOf(router))
			.insert_template(body)
			.map(|_| ())
			.unwrap_err()
			.to_string()
			.xpect_contains("built per request");
	}

	/// A route holding no `<template>`, or two, is refused naming it.
	#[beet_core::test]
	async fn refuses_a_route_without_one_template() {
		for markup in [
			r#"<Route path="notes" {PrefabPage}><p>"bare"</p></Route>"#,
			r#"<Route path="notes" {PrefabPage}>
				<template><p>"one"</p></template>
				<template><p>"two"</p></template>
			</Route>"#,
		] {
			let (mut world, router) = router_world(markup);
			build(&mut world, router, "notes", Request::get("notes"))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("`<Route path=\"notes\">`");
		}
	}

	/// An http request is built for no surface, whatever header or param it
	/// carries: a surface rides the request's extensions alone, which no
	/// transport sets.
	#[beet_core::test]
	async fn no_client_can_claim_a_surface() {
		let (mut world, router) = router_world(NOTES);
		let claim = Request::get("notes")
			.with_header_raw("live-surface", "0v1")
			.with_param("surface", "0v1");
		let (parts, body) = claim.into_parts();
		let request = Request::from_parts(parts, body);
		LiveSurface::of(&request.extensions).xpect_none();
		world
			.entity_mut(router)
			.exchange(request)
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		world
			.resource::<SeenSurfaces>()
			.0
			.clone()
			.xpect_eq(vec![None]);
	}

	/// An `<Instance>` in the template builds, once its document is read,
	/// inside the request its clone was built for, so what it holds reads
	/// the request as the rest of the page does.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn an_instance_reads_its_request() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		register_fixtures(&mut world);
		let (store, linked) = crate::launch::test_package::link_files(
			&mut world,
			&[("Probed.bsx", r#"<p {Probe}>"probed"</p>"#)],
		)
		.await;
		let router = world.spawn((store, linked, Router)).flush();
		spawn_markup(
			&mut world,
			router,
			r#"<Route path="notes" {PrefabPage}>
				<template><Instance document="Probed.bsx"/></template>
			</Route>"#,
		);
		world
			.entity_mut(router)
			.exchange(Request::get("notes"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("probed");
		world
			.resource::<SeenSurfaces>()
			.0
			.clone()
			.xpect_eq(vec![None]);
	}

	/// A hook parking a task delays the answer until its guard resolves, and a
	/// parked failure fails the request, leaving no page.
	#[beet_core::test]
	async fn a_parked_task_settles_before_the_answer() {
		let (mut world, router) = router_world(
			r#"<Entity>
				<Route path="landed" {PrefabPage}>
					<template><p {Delayed}>"waiting"</p></template>
				</Route>
				<Route path="failed" {PrefabPage}>
					<template><p {Delayed{fail:true}}>"waiting"</p></template>
				</Route>
			</Entity>"#,
		);
		world
			.entity_mut(router)
			.exchange(Request::get("landed"))
			.await
			.unwrap_str()
			.await
			.as_str()
			.xpect_contains("landed")
			.xnot()
			.xpect_contains("waiting");
		world
			.entity_mut(router)
			.exchange(Request::get("failed"))
			.await
			.status()
			.is_server_error()
			.xpect_true();
		world.query::<&Delayed>().iter(&world).count().xpect_eq(0);
		world.query::<&PageRoot>().iter(&world).count().xpect_eq(0);
	}
}
