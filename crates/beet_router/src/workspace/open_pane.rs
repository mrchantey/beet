//! [`OpenPane`], a pane opened from a route of the runtime showing it.
use super::open_pane_menu::PaneRouteQuery;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// On a route that starts something and answers a redirect to the page showing
/// it, whose last dynamic segment is the key of what it started: a
/// [`OpenPaneMenu`] offers it, under its [`RouteMeta::sidebar_label`].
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
/// A pane already showing that subject is shown rather than opened twice, and a
/// page of the runtime's own opens another pane each time.
#[derive(Debug, Clone, EntityEvent)]
pub struct OpenPane {
	/// Any entity of the page.
	pub entity: Entity,
	/// The route, its path below the router's root.
	pub route: SmolStr,
	/// The pane whose place it takes, gone once this one is there.
	pub replaces: Option<Entity>,
}

/// Opens a pane as it is activated ([`OpenPane`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime)]
#[component(on_add = hook_ext::observe(OpenPaneControl::on_activate))]
pub struct OpenPaneControl {
	/// The route opened.
	pub route: SmolStr,
}

impl OpenPaneControl {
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
impl NeedsRuntime for OpenPaneControl {}

/// Opens another of what the pane around it showed in its place, asking its
/// [`Pane::opener`], as it is activated: a control of its [`WithoutSubject`].
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime)]
#[component(on_add = hook_ext::observe(OpenAnother::on_activate))]
pub struct OpenAnother;

impl OpenAnother {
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
			bevybail!("{entity} is in no pane to open another of");
		};
		let route = panes
			.get(pane)
			.and_then(|pane| pane.opener.clone())
			.ok_or_else(|| {
				bevyhow!("no route opened this pane, so none opens another")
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
impl NeedsRuntime for OpenAnother {}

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
	/// The last param of the page's path, the key of the subject it shows,
	/// `None` for a page taking none.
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
	/// Errors where nothing is served there, with its own reason where it
	/// refuses, and where it answers neither a page nor a redirect to one.
	async fn ask(
		container: &AsyncEntity,
		surface: Option<Entity>,
		caller: Caller,
		route: SmolStr,
	) -> Result<Self> {
		let mut url = Url::coerce(&route).with_rooted(true);
		let mut title = None;
		for hop in 0..=Self::REDIRECT_LIMIT {
			let node =
				LivePage::find_served_route(container, url.path().to_vec())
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
				let response = response.into_result().await?;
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
				.and_then(|pane| panes.get(pane).cloned())
				.unwrap_or_else(|| panes.next_place(container))
		});
		// past any asked for as this was, whose rows are still to come
		let mut opening = world
			.entity_mut(container)
			.take::<OpeningPanes>()
			.unwrap_or_default();
		if opening.0.iter().any(|pane| pane.key == key) {
			world.entity_mut(container).insert(opening);
			return OK;
		}
		let place = match opening.last_place().filter(|_| replaces.is_none()) {
			Some(last) if last.tabbed => Pane {
				row: place.row.max(last.row + 1),
				..place
			},
			Some(last) => Pane {
				column: place.column.max(last.column + 1),
				..place
			},
			None => place,
		};
		opening.0.push(OpeningPane {
			key: key.clone(),
			column: place.column,
			row: place.row,
			tabbed: place.tabbed,
			replaces,
		});
		world.entity_mut(container).insert(opening);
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
		world.trigger(CreateRecord {
			entity: container,
			collection,
			value,
			key: Some(key),
		});
		OK
	}
}

/// On a [`Panes`] whose user just opened some: each until its row arrives.
#[derive(Debug, Default, Clone, Component)]
#[component(clone_behavior = Ignore)]
pub(super) struct OpeningPanes(Vec<OpeningPane>);

/// A pane whose record is written and whose row is still to come.
#[derive(Debug, Clone)]
struct OpeningPane {
	/// Its record's key.
	key: Rkey,
	/// Where it opens, a [`Pane`]'s own fields.
	column: u32,
	row: u32,
	tabbed: bool,
	/// The pane whose place it takes, gone once this one is there.
	replaces: Option<Entity>,
}

impl OpeningPanes {
	/// The last opened past every other, in no pane's place.
	fn last_place(&self) -> Option<&OpeningPane> {
		self.0.iter().rev().find(|pane| pane.replaces.is_none())
	}
}

/// System: shows and focuses each pane just opened once its record is listed,
/// letting go of the one it replaces.
pub(super) fn show_opened_panes(
	mut opening: Query<(Entity, &mut OpeningPanes)>,
	panes: PaneQuery,
	mut commands: Commands,
) {
	for (container, mut opening) in opening.iter_mut() {
		if !opening
			.0
			.iter()
			.any(|pane| pane_named(&panes, container, &pane.key).is_some())
		{
			continue;
		}
		opening.0.retain(|opened| {
			let Some(pane) = pane_named(&panes, container, &opened.key) else {
				return true;
			};
			if let Some((entity, _)) =
				opened.replaces.and_then(|pane| panes.record_of(pane))
			{
				commands.trigger(DeleteRecord { entity });
			}
			commands.trigger(ArrangePane {
				entity: pane,
				op: PaneOp::Show,
			});
			false
		});
		if opening.0.is_empty() {
			commands.entity(container).try_remove::<OpeningPanes>();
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
