//! [`OpenPane`], a pane opened from a route of the runtime showing it.
use super::pane_openers::PaneRouteQuery;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// On a route that starts something and answers a redirect to the page showing
/// it, whose last dynamic segment is the key of what it started: a
/// [`PaneOpeners`] offers it, under its [`RouteMeta::sidebar_label`].
///
/// Asked as its own method, by whoever is at the surface asking
/// ([`SurfaceCaller`]), whose [`Caller`] is among the request's extensions.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PaneOpener;

/// Opens a pane showing what `route` leads to, in the [`Panes`] around `entity`,
/// else its page's own: the page it serves, or for any other route the page it
/// redirects to.
///
/// A pane already showing that is shown rather than opened twice.
#[derive(Debug, Clone, EntityEvent)]
pub struct OpenPane {
	/// Any entity of the page.
	pub entity: Entity,
	/// The route, its path below the router's root.
	pub route: SmolStr,
	/// The pane whose place it takes, closed as it opens.
	pub replaces: Option<Entity>,
}

/// Opens a pane as it is activated ([`OpenPane`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime)]
#[component(on_add = hook_ext::observe(OpensPane::on_activate))]
pub struct OpensPane {
	/// The route opened.
	pub route: SmolStr,
}

impl OpensPane {
	/// Observer: an activated control opens its route.
	fn on_activate(
		ev: On<PointerUp>,
		controls: Query<&Self>,
		mut commands: Commands,
	) {
		let entity = ev.event_target();
		if let Ok(control) = controls.get(entity) {
			commands.trigger(OpenPane {
				entity,
				route: control.route.clone(),
				replaces: None,
			});
		}
	}
}

/// A page holding one boots its runtime at once, which opens it.
impl NeedsRuntime for OpensPane {}

/// Opens another of what the pane around it showed in its place, asking its
/// [`Pane::opener`], as it is activated: a control of its [`PaneGone`].
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime)]
#[component(on_add = hook_ext::observe(ReopenPane::on_activate))]
pub struct ReopenPane;

impl ReopenPane {
	/// Observer: an activated control asks the opener of its pane again.
	///
	/// # Errors
	/// Errors where nothing opened the pane.
	fn on_activate(
		ev: On<PointerUp>,
		panes: PaneQuery,
		mut commands: Commands,
	) -> Result {
		let entity = ev.event_target();
		let Some(pane) = panes.pane_of(entity) else {
			bevybail!("{entity} is in no pane to open again");
		};
		let route = panes
			.place(pane)
			.and_then(|place| place.opener.clone())
			.ok_or_else(|| {
				bevyhow!("no route opened this pane, so none opens it again")
			})?;
		commands.trigger(OpenPane {
			entity,
			route,
			replaces: Some(pane),
		});
		OK
	}
}

/// A page holding one boots its runtime at once, which opens it.
impl NeedsRuntime for ReopenPane {}

/// Observer: asks the route for its page, then opens the pane showing it. One
/// that opens nothing, ie refusing whoever is at the surface, says so there.
pub(super) fn open_pane(
	ev: On<OpenPane>,
	panes: PaneQuery,
	surfaces: SurfaceQuery,
	leases: LeaseQuery,
	mut commands: Commands,
) -> Result {
	let OpenPane {
		entity,
		route,
		replaces,
	} = ev.event().clone();
	let container = panes.container_of(entity).ok_or_else(|| {
		bevyhow!("`{route}` is opened from a page holding no `<Panes>`")
	})?;
	let surface = surfaces.surface_of(container);
	let caller = leases.caller(container);
	commands.queue(move |world: &mut World| {
		// a task of the world, since the pane it is asked from may close
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let opened = OpenedPage::ask(
				&world.entity(container),
				surface,
				caller,
				route.clone(),
			)
			.await;
			if let (Err(_), Some(surface)) = (&opened, surface) {
				let label =
					OpenedPage::label(&world.entity(container), route).await;
				world
					.with(move |world: &mut World| {
						Toast::show(
							&mut world.commands(),
							surface,
							format!("{label} did not open"),
						);
						world.flush();
					})
					.await;
			}
			let opened = opened?;
			world
				.with(move |world: &mut World| {
					opened.land(world, container, replaces)
				})
				.await
		});
	});
	OK
}

/// What a route led to.
struct OpenedPage {
	/// What its pane is called.
	title: SmolStr,
	/// The path of the page showing it.
	page: SmolStr,
	/// The route asked, where it was not the page itself.
	opener: Option<SmolStr>,
	/// The key of the subject the page shows, `None` for a page of its own.
	key: Option<Rkey>,
}

impl OpenedPage {
	/// The most redirects followed.
	const REDIRECT_LIMIT: usize = 8;

	/// What a user pressed to open `route`, itself where nothing is served
	/// there.
	async fn label(container: &AsyncEntity, route: SmolStr) -> SmolStr {
		let path = Url::coerce(&route).with_rooted(true).path().to_vec();
		let Ok(Some(node)) = LivePage::find_page(container, path).await else {
			return route;
		};
		container
			.with_state::<PaneRouteQuery, _>(move |_, routes| {
				routes.label(node.entity)
			})
			.await
			.unwrap_or(route)
	}

	/// Asks `route` for its page, as `caller` at `surface`.
	///
	/// # Errors
	/// Errors where nothing is served there, or it answers neither a page nor a
	/// redirect to one.
	async fn ask(
		container: &AsyncEntity,
		surface: Option<Entity>,
		caller: Caller,
		route: SmolStr,
	) -> Result<Self> {
		let mut url = Url::coerce(&route).with_rooted(true);
		let mut title = None;
		for hop in 0..=Self::REDIRECT_LIMIT {
			let node = LivePage::find_page(container, url.path().to_vec())
				.await?
				.ok_or_else(|| bevyhow!("no route is served at `{url}`"))?;
			let serving = node.entity;
			let label = container
				.with_state::<PaneRouteQuery, _>(move |_, routes| {
					routes.label(serving)
				})
				.await?;
			let title = title.get_or_insert(label);
			if node.is_scene() {
				return Self {
					title: title.clone(),
					page: url.to_string().into(),
					opener: (hop > 0).then(|| route.clone()),
					key: Self::key_of(&node, &url)?,
				}
				.xok();
			}
			// a page redirected to is read, whatever asked for it
			let method = node.method.filter(|_| hop == 0).unwrap_or_default();
			let mut request = Request::new(method, url.clone());
			request.extensions.insert(caller.clone());
			if let Some(surface) = surface {
				LiveSurface::insert(&mut request, surface);
			}
			let router = container
				.with_state::<AncestorQuery<&RouteTree>, _>(|entity, trees| {
					trees.get_entity(entity)
				})
				.await??;
			let response =
				container.world().entity(router).exchange(request).await;
			if !response.status().is_redirect_location() {
				bevybail!(
					"`{url}` answered {}, where opening a pane takes a page or a \
					 redirect to one",
					response.status()
				);
			}
			let location =
				response
					.parts
					.headers
					.get::<header::Location>()
					.ok_or_else(|| bevyhow!("`{url}` redirects nowhere"))??;
			url = url.join(Url::coerce(location));
			if url.authority().is_some() {
				bevybail!("`{route}` leads out of this runtime, to `{url}`");
			}
		}
		bevybail!(
			"`{route}` redirected more than {} times",
			Self::REDIRECT_LIMIT
		)
	}

	/// The key `url` gives the last dynamic segment of `node`'s path, `None`
	/// where it has none.
	///
	/// # Errors
	/// Errors where it is no record key.
	fn key_of(node: &ActionNode, url: &Url) -> Result<Option<Rkey>> {
		let Some(name) = node
			.path
			.iter()
			.rev()
			.find(|segment| !segment.is_static())
			.map(|segment| segment.name().to_string())
		else {
			return Ok(None);
		};
		node.path
			.parse_path(url.path())?
			.captures
			.get(&name)
			.and_then(|captured| captured.first())
			.map(|key| Rkey::parse(key))
			.transpose()
	}

	/// Opens its pane in `container`, in the place of the pane it `replaces`,
	/// or shows the one already there.
	fn land(
		self,
		world: &mut World,
		container: Entity,
		replaces: Option<Entity>,
	) -> Result {
		let collection = world
			.get::<RecordRows>(container)
			.and_then(|rows| rows.collection.clone())
			.ok_or_else(|| {
				bevyhow!(
					"a pane is opened as a record, and this `<Panes>` lists no \
					 collection"
				)
			})?;
		let key = self.key.unwrap_or_else(|| Tid::now().into());
		if let Some(pane) = world.with_state::<PaneQuery, _>(|panes| {
			pane_named(&panes, container, &key)
		}) {
			world.trigger(ArrangePane {
				entity: pane,
				op: PaneOp::Show,
			});
			return OK;
		}
		let place = world.with_state::<PaneQuery, _>(|panes| {
			replaces
				.and_then(|pane| panes.place(pane).cloned())
				.unwrap_or_else(|| panes.next_place(container))
		});
		let pane = Pane {
			title: self.title,
			page: Some(self.page),
			opener: self.opener,
			closed: false,
			..place
		};
		let value = {
			let registry = world.resource::<AppTypeRegistry>().read();
			reflect_value_ext::reflect_to_value(&pane, &registry)
				.ok_or_else(|| bevyhow!("a `Pane` does not serialize"))?
		};
		world.entity_mut(container).insert(OpeningPane(key.clone()));
		world.trigger(CreateRecord {
			entity: container,
			collection,
			value,
			key: Some(key),
		});
		if let Some(entity) = replaces {
			let row = world.with_state::<PaneQuery, _>(|panes| {
				panes.record_of(entity).map(|(row, _)| row)
			});
			if let Some(entity) = row {
				world.trigger(DeleteRecord { entity });
			}
		}
		OK
	}
}

/// On a [`Panes`] whose user just opened the pane of that key, which is shown
/// and focused as its row arrives.
#[derive(Debug, Clone, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct OpeningPane(Rkey);

/// System: shows each pane just opened once its record is listed.
pub(super) fn show_opened_panes(
	opening: Query<(Entity, &OpeningPane)>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	for (container, OpeningPane(key)) in opening.iter() {
		if let Some(pane) = pane_named(&panes, container, key) {
			commands.entity(container).try_remove::<OpeningPane>();
			commands.trigger(ArrangePane {
				entity: pane,
				op: PaneOp::Show,
			});
		}
	}
}

/// The pane of `container` whose record is `key`.
fn pane_named(
	panes: &PaneQuery,
	container: Entity,
	key: &Rkey,
) -> Option<Entity> {
	panes.panes(container).map(|(pane, _)| pane).find(|pane| {
		panes.record_of(*pane).is_some_and(|(_, record)| {
			matches!(
				&record.id,
				Some(RecordId::Named { key: named, .. }) if named == key
			)
		})
	})
}
