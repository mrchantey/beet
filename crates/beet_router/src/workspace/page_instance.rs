//! [`PageInstance`], a page of this runtime shown in another.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// Shows the page a route of the same runtime serves in this element, its
/// layout left off, as an [`Instance`] shows a document.
///
/// ```bsx
/// <PageInstance route="docs/about"/>
/// ```
///
/// The page is built for the surface showing it, as navigating there builds it,
/// and again as the route changes, and goes with this element. Rendered once for
/// a client with no surface here it is a link to the page, so nothing a route's
/// own middleware refuses is ever read through one. A route serving no page, and
/// one already shown around this element, says so in its place.
///
/// Its children are its own to write.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes, NeedsRuntime, ReachesHosts)]
#[require(Element = Element::new("div"))]
pub struct PageInstance {
	/// The url of the page from the router's root, ie a route with the params
	/// the page reads there, `None` for nothing.
	#[reflect(default)]
	pub route: Option<SmolStr>,
}

impl ElementAttributes for PageInstance {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id"];
}

/// A page holding one boots its runtime at once, which builds the page shown.
impl NeedsRuntime for PageInstance {}

/// The page shown is its route's to say, and shows under the policy of the page
/// holding it.
impl ReachesHosts for PageInstance {
	fn hosts(&self) -> ReachedHosts { ReachedHosts::Any }
}

/// The page a [`PageInstance`] last asked for: its route, and the surface it is
/// for, `None` for a page rendered once.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct AskedPage {
	pub route: Option<SmolStr>,
	pub surface: Option<Entity>,
}

/// The page a [`PageInstance`] asked for is in it, or what says why none is.
#[derive(Debug, Clone, EntityEvent)]
pub(super) struct PageShown {
	/// The element showing it.
	pub entity: Entity,
}

/// What the page a [`PageInstance`] shows was built of, despawned with it.
#[derive(Debug, Component)]
#[component(clone_behavior = Ignore, on_discard = ShownPage::release)]
struct ShownPage(Vec<Entity>);

impl ShownPage {
	/// Hook: the page goes with the element showing it.
	fn release(mut world: DeferredWorld, cx: HookContext) {
		let built = world
			.get::<Self>(cx.entity)
			.map(|shown| shown.0.clone())
			.unwrap_or_default();
		world
			.commands()
			.queue(move |world: &mut World| LivePage::despawn(world, built));
	}
}

impl PageInstance {
	/// System: shows each instance the page its route names, once it is on a
	/// surface, and again as either changes.
	pub(super) fn show(
		instances: Query<(Entity, &Self, Option<&AskedPage>)>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		for (entity, instance, asked) in instances.iter() {
			let ask = AskedPage {
				route: instance.route.clone().filter(|route| !route.is_empty()),
				surface: surfaces.surface_of(entity),
			};
			if asked == Some(&ask) {
				continue;
			}
			commands
				.queue(move |world: &mut World| Self::ask(world, entity, ask));
		}
	}

	/// Starts what `ask` shows in `entity`.
	fn ask(world: &mut World, entity: Entity, ask: AskedPage) -> Result {
		let Ok(mut instance) = world.get_entity_mut(entity) else {
			return OK;
		};
		instance.insert(ask.clone());
		match (ask.route.clone(), ask.surface) {
			(None, _) => Self::land(world, entity, &ask, Vec::new(), None),
			// a page rendered once links to it
			(Some(route), None) => {
				let href = Url::from_root(&route).to_string();
				let link = world
					.spawn_template(rsx! { <a href=href>{route}</a> })?
					.id();
				Self::land(world, entity, &ask, vec![link], Some(link));
			}
			(Some(route), Some(surface)) => {
				Loading::hold::<Self>(&mut instance);
				// a task of the world, since one of the element's own would go
				// with it and leave what it built
				world.run_async_local(async move |world: AsyncWorld| {
					let instance = world.entity(entity);
					let built = Self::build(&instance, surface, &route).await;
					world
						.with(move |world: &mut World| -> Result {
							let (built, content) = match built {
								Ok(built) => built,
								Err(err) => {
									warn!(
										"`{route}` is not shown: {}",
										HttpError::reason_of(&err)
									);
									let reason = SmolStr::from(
										Navigator::told(world, surface, err),
									);
									let notice = world
										.spawn_template(rsx! {
											<PageInstanceNotice reason=reason/>
										})?
										.id();
									(vec![notice], notice)
								}
							};
							Self::land(
								world,
								entity,
								&ask,
								built,
								Some(content),
							);
							OK
						})
						.await
				});
			}
		}
		OK
	}

	/// Shows `content` in `entity`, of what was `built` for `ask`, or lets it go
	/// where another was asked for since.
	fn land(
		world: &mut World,
		entity: Entity,
		ask: &AskedPage,
		built: Vec<Entity>,
		content: Option<Entity>,
	) {
		let Some(mut instance) = world
			.get_entity_mut(entity)
			.ok()
			.filter(|instance| instance.get::<AskedPage>() == Some(ask))
		else {
			LivePage::despawn(world, built);
			return;
		};
		let entity = instance.id();
		// a user in what it showed is left at the top of what it shows now
		let holds_focus = instance.world_scope(|world| {
			world
				.with_state::<(Query<Entity, With<Focus>>, RenderTreeQuery), _>(
					|(focused, tree)| {
						focused.iter().any(|focused| {
							focused != entity
								&& tree
									.iter_ancestors_inclusive(focused)
									.any(|ancestor| ancestor == entity)
						})
					},
				)
		});
		instance.despawn_children();
		instance.insert(ShownPage(built));
		if let Some(content) = content {
			instance.with_child(Portal::new(content));
		}
		if holds_focus {
			instance.trigger(|entity| RequestFocus { entity });
		}
		instance.trigger(|entity| PageShown { entity });
		Loading::release::<Self>(&mut instance);
	}

	/// The page `route` serves for `surface`, and all it was built of.
	///
	/// # Errors
	/// Errors where nothing is served there, what is serves no page, or the page
	/// is around this element.
	async fn build(
		instance: &AsyncEntity,
		surface: Entity,
		route: &str,
	) -> Result<(Vec<Entity>, Entity)> {
		let mut request = Request::get(Url::from_root(route));
		LiveSurface::insert(&mut request, surface);
		// its urls are the surface's own site's, as a page gone to there says
		if let Some(mount) = instance
			.with_state::<MountQuery, _>(|entity, mounts| {
				mounts.of(entity).cloned()
			})
			.await?
		{
			mount.mark(request.request_parts_mut());
		}
		let node =
			LivePage::find_served_route(instance, request.path().clone())
				.await?
				.filter(ActionNode::is_scene)
				.ok_or_else(|| bevyhow!("No page is served at `{route}`"))?;
		let serving = node.entity;
		let is_within = instance
			.with_state::<(RenderTreeQuery, Query<&ScopeOf>), _>(
				move |entity, (tree, scopes)| {
					tree.iter_ancestors_inclusive(entity).any(|ancestor| {
						ancestor == serving
							|| scopes
								.get(ancestor)
								.is_ok_and(|scope| scope.anchor() == serving)
					})
				},
			)
			.await?;
		if is_within {
			bevybail!("`{route}` is the page this is on");
		}
		LivePage::build_shown(instance, node, request).await
	}
}

/// Says why a [`PageInstance`] shows no page.
#[template]
fn PageInstanceNotice(#[prop] reason: SmolStr) -> impl Bundle {
	rsx! {
		<p role="alert" {Classes::new([classes::ERROR_TEXT])}>{reason}</p>
	}
}
