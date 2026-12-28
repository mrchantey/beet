//! [`OpenPane`], a pane opened from a route of the runtime showing it.
use super::open_pane_menu::PaneRouteQuery;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::system::SystemParam;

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
/// A pane already on that subject's page is shown rather than opened twice, what
/// it was to replace gone all the same, one that has gone on from it is left
/// where it is, and a page of the runtime's own opens another pane each time.
#[derive(Debug, Clone, EntityEvent)]
pub struct OpenPane {
	/// Any entity of the page.
	pub entity: Entity,
	/// The route, its path below the router's root.
	pub route: SmolStr,
	/// What the pane is called, as a menu calls the route unless given.
	pub title: Option<SmolStr>,
	/// What opens another, `route` itself where unset and it led to the page.
	pub opener: Option<SmolStr>,
	/// The pane whose place it takes, gone once this one is there.
	pub replaces: Option<Entity>,
}

/// Opens a pane as it is activated ([`OpenPane`]).
///
/// ```bsx
/// <button {OpenPaneControl{route:"games/chess", in_place:true}}>Chess</button>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, NeedsRuntime)]
#[component(on_add = hook_ext::observe(OpenPaneControl::on_activate))]
pub struct OpenPaneControl {
	/// The route opened.
	pub route: SmolStr,
	/// Whether it opens in the place of the pane the control is in, ie one of
	/// a page listing what may be opened.
	pub in_place: bool,
}

impl OpenPaneControl {
	/// Observer: an activated control opens its route.
	fn on_activate(
		ev: On<PointerUp>,
		controls: Query<&Self>,
		panes: PaneQuery,
		mut commands: Commands,
	) {
		let entity = ev.event_target();
		if let Ok(control) = controls.get(entity) {
			commands.trigger(OpenPane {
				entity,
				route: control.route.clone(),
				title: None,
				opener: None,
				replaces: match control.in_place {
					true => panes.pane_of(entity),
					false => None,
				},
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
			.and_then(|pane| pane.opener().cloned())
			.ok_or_else(|| {
				bevyhow!("no route opened this pane, so none opens another")
			})?;
		commands.trigger(OpenPane {
			entity,
			route,
			title: None,
			opener: None,
			replaces: Some(pane),
		});
		OK
	}
}

/// A page holding one boots its runtime at once, which opens it.
impl NeedsRuntime for OpenAnother {}

/// Observer: asks the route for its page, then opens the pane showing it. One
/// that opens nothing, ie refusing whoever is at the surface, says so there.
///
/// It may be a while, ie a program yet to open its window, and a user who has
/// since moved on is left where they are, the pane opened and not focused.
pub(super) fn open_pane(
	ev: On<OpenPane>,
	panes: PaneQuery,
	surfaces: SurfaceQuery,
	leases: LeaseQuery,
	focus: SurfaceFocus,
	mut commands: Commands,
) -> Result {
	let OpenPane {
		entity,
		route,
		title,
		opener,
		replaces,
	} = ev.event().clone();
	let container = panes.container_of(entity).ok_or_else(|| {
		bevyhow!("`{route}` is opened from a page holding no `<Panes>`")
	})?;
	let surface = surfaces.surface_of(container);
	let caller = leases.caller(container);
	let focused = focus.of(container);
	commands.queue(move |world: &mut World| {
		// a task of the world, since the pane it is asked from may close
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let container_entity = world.entity(container);
			let mut opened = OpenedPage::ask(
				&container_entity,
				surface,
				caller,
				route,
				OpenedBy::Control,
				title,
			)
			.await?;
			opened.entry.opener = opener.or(opened.entry.opener);
			world
				.with(move |world: &mut World| {
					opened.land(world, container, replaces, focused)
				})
				.await
		});
	});
	OK
}

/// What a user pressed to ask a route for its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenedBy {
	/// A control naming the route, which is asked as its own method and called
	/// by it whatever page it leads to.
	Control,
	/// A link, which reads what is there and is called by the page it leads to.
	Link,
}

/// What a route led to.
pub(super) struct OpenedPage {
	/// What a pane goes to.
	pub entry: PaneEntry,
	/// Whether the page's path names what it shows, which is then the one
	/// subject however it was come by.
	pub is_keyed: bool,
}

impl OpenedPage {
	/// What a user pressed to open `route`, itself where nothing is served
	/// there.
	async fn label(container: &AsyncEntity, route: SmolStr) -> SmolStr {
		let path = Url::coerce(&route).with_rooted(true).path().to_vec();
		let Ok(Some(node)) = LivePage::find_served_route(container, path).await
		else {
			return route;
		};
		container
			.with_state::<PaneRouteQuery, _>(move |_, routes| {
				routes.label(&node)
			})
			.await
			.unwrap_or(route)
	}

	/// Asks `route` for its page, as `caller` at `surface`, a toast there saying
	/// where it opens none. It is called `title` where given.
	///
	/// # Errors
	/// Errors where nothing is served there, with its own reason where it
	/// refuses, and where it answers neither a page nor a redirect to one.
	pub async fn ask(
		container: &AsyncEntity,
		surface: Option<Entity>,
		caller: Caller,
		route: SmolStr,
		opened_by: OpenedBy,
		title: Option<SmolStr>,
	) -> Result<Self> {
		let mut opened =
			Self::follow(container, surface, caller, &route, opened_by).await;
		if let (Ok(opened), Some(title)) = (&mut opened, &title) {
			opened.entry.title = title.clone();
		}
		if let (Err(_), Some(surface)) = (&opened, surface) {
			let title = match title {
				Some(title) => title,
				None => Self::label(container, route).await,
			};
			container
				.world()
				.with(move |world: &mut World| {
					Toast::show(
						&mut world.commands(),
						surface,
						format!("{title} did not open"),
					);
					world.flush();
				})
				.await;
		}
		opened
	}

	/// Follows `route` to its page.
	async fn follow(
		container: &AsyncEntity,
		surface: Option<Entity>,
		caller: Caller,
		route: &SmolStr,
		opened_by: OpenedBy,
	) -> Result<Self> {
		let mut redirects =
			RedirectChain::new(Url::coerce(route).with_rooted(true));
		loop {
			let url = redirects.url().clone();
			let node =
				LivePage::find_served_route(container, url.path().to_vec())
					.await?
					.ok_or_else(|| bevyhow!("no route is served at `{url}`"))?;
			if node.is_scene() {
				let page = SmolStr::from(url.to_string());
				let named = match opened_by {
					OpenedBy::Control => route.clone(),
					OpenedBy::Link => page.clone(),
				};
				return Self {
					is_keyed: node
						.path
						.iter()
						.any(|segment| !segment.is_static()),
					entry: PaneEntry {
						title: Self::label(container, named).await,
						page,
						opener: redirects.has_followed().then(|| route.clone()),
					},
				}
				.xok();
			}
			// a page redirected to is read, whatever asked for it
			let method = node
				.method
				.filter(|_| {
					opened_by == OpenedBy::Control && !redirects.has_followed()
				})
				.unwrap_or_default();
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
			let Some(location) = response.redirect_location()? else {
				let response = response.into_result().await?;
				bevybail!(
					"`{url}` answered {}, where opening a pane takes a page or a \
					 redirect to one",
					response.status()
				);
			};
			redirects.follow(location)?;
		}
	}

	/// Opens its pane in `container`, in the place of the pane it `replaces`,
	/// or shows the one already there, `focused` what had the focus as it was
	/// asked for.
	fn land(
		self,
		world: &mut World,
		container: Entity,
		replaces: Option<Entity>,
		focused: Option<Entity>,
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
		let key = Rkey::from(Tid::now());
		let page = self.is_keyed.then(|| self.entry.url());
		if let Some(page) = &page
			&& let Some(pane) = world.with_state::<PaneQuery, _>(|panes| {
				pane_showing(&panes, container, page)
			}) {
			if let Some(replaces) =
				replaces.filter(|replaces| *replaces != pane)
			{
				world.trigger(ArrangePane {
					entity: replaces,
					op: PaneOp::Close,
				});
				// showing the other lays out what is left
				world.flush();
			}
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
		if let Some(page) = &page
			&& let Some(pane) = opening
				.0
				.iter_mut()
				.find(|pane| pane.page.as_ref() == Some(page))
		{
			pane.replaces = pane.replaces.or(replaces);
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
			page,
			column: place.column,
			row: place.row,
			tabbed: place.tabbed,
			replaces,
			focused,
		});
		world.entity_mut(container).insert(opening);
		let pane = Pane {
			title: default(),
			history: History::new(self.entry),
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
	/// The page of the subject it shows, `None` for one that may open twice.
	page: Option<Url>,
	/// Where it opens, a [`Pane`]'s own fields.
	column: u32,
	row: u32,
	tabbed: bool,
	/// The pane whose place it takes, gone once this one is there.
	replaces: Option<Entity>,
	/// What had the focus as it was asked for.
	focused: Option<Entity>,
}

impl OpeningPanes {
	/// The last opened past every other, in no pane's place.
	fn last_place(&self) -> Option<&OpeningPane> {
		self.0.iter().rev().find(|pane| pane.replaces.is_none())
	}
}

/// What has the focus of a surface.
#[derive(SystemParam)]
pub(super) struct SurfaceFocus<'w, 's> {
	focused: Query<'w, 's, Entity, With<Focus>>,
	surfaces: SurfaceQuery<'w, 's>,
	entities: Query<'w, 's, ()>,
}

impl SurfaceFocus<'_, '_> {
	/// What has the focus of the surface `entity` is on.
	pub fn of(&self, entity: Entity) -> Option<Entity> {
		let surface = self.surfaces.surface_of(entity)?;
		self.focused
			.iter()
			.find(|focused| self.surfaces.matches(*focused, surface))
	}

	/// Whether its user has left `focused`, what the surface of `entity` had
	/// focused, for another, rather than it having gone.
	pub fn has_left(&self, entity: Entity, focused: Option<Entity>) -> bool {
		self.of(entity) != focused
			&& focused.is_none_or(|focused| self.entities.contains(focused))
	}
}

/// System: shows and focuses each pane just opened once its record is listed,
/// letting go of the one it replaces. A user who has moved on since it was
/// asked for is left where they are.
pub(super) fn show_opened_panes(
	mut opening: Query<(Entity, &mut OpeningPanes)>,
	panes: PaneQuery,
	focus: SurfaceFocus,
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
			if !focus.has_left(container, opened.focused) {
				commands.trigger(ArrangePane {
					entity: pane,
					op: PaneOp::Show,
				});
			}
			false
		});
		if opening.0.is_empty() {
			commands.entity(container).try_remove::<OpeningPanes>();
		}
	}
}

/// The pane of `container` on `page`, whatever the page itself keeps in its url,
/// one that has gone on from it not among them.
fn pane_showing(
	panes: &PaneQuery,
	container: Entity,
	page: &Url,
) -> Option<Entity> {
	panes
		.panes(container)
		.find(|(_, pane)| {
			pane.history
				.current()
				.is_some_and(|entry| entry.url().path() == page.path())
		})
		.map(|(pane, _)| pane)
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
