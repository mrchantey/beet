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
/// A pane already on that subject's page is shown rather than opened twice, the
/// one it was to open in closed all the same, one that has gone on from it is
/// left where it is, and a page of the runtime's own opens another pane each
/// time.
#[derive(Debug, Clone, EntityEvent)]
pub struct OpenPane {
	/// Any entity of the page.
	pub entity: Entity,
	/// The route, its path below the router's root.
	pub route: SmolStr,
	/// What the page it opens on is called, as a menu calls the route unless
	/// given.
	pub title: Option<SmolStr>,
	/// What opens another, `route` itself where unset and it led to the page.
	pub opener: Option<SmolStr>,
	/// Which pane it opens in.
	pub place: OpenPlace,
}

/// Which pane an [`OpenPane`] opens in. A pane its user has taken elsewhere, or
/// closed, before the page is there is left as it is, and one of its own opened.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum OpenPlace {
	/// One of its own, past every other.
	#[default]
	NewPane,
	/// The pane there goes on to it, what it shows behind it.
	Onward(Entity),
	/// The pane there shows it in place of the page it is on, which is nothing
	/// to go back to, ie one whose subject has ended.
	Instead(Entity),
}

impl OpenPlace {
	/// The pane there already.
	fn pane(self) -> Option<Entity> {
		match self {
			Self::NewPane => None,
			Self::Onward(pane) | Self::Instead(pane) => Some(pane),
		}
	}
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
	/// Whether the pane the control is in goes to it, ie one of a page listing
	/// what may be opened, there again as the pane goes back.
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
				place: control
					.in_place
					.then(|| panes.pane_of(entity))
					.flatten()
					.map(OpenPlace::Onward)
					.unwrap_or_default(),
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
	/// Errors where no route led to the page the pane shows.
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
				bevyhow!(
					"no route led to the page this pane shows, so none opens \
					 another"
				)
			})?;
		commands.trigger(OpenPane {
			entity,
			route,
			title: None,
			opener: None,
			place: OpenPlace::Instead(pane),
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
		place,
	} = ev.event().clone();
	let container = panes.container_of(entity).ok_or_else(|| {
		bevyhow!("`{route}` is opened from a page holding no `<Panes>`")
	})?;
	let surface = surfaces.surface_of(container);
	let caller = leases.caller(container);
	let asked =
		AskedFrom::new(OpenedBy::Control, place, &panes, focus.of(container));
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
					opened.land(world, container, asked)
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
	/// What `route` is called, as a sidebar calls it, itself where nothing is
	/// served there.
	async fn label(container: &AsyncEntity, route: SmolStr) -> SmolStr {
		let path = Url::from_root(&route).path().to_vec();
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
		let mut redirects = RedirectChain::new(Url::from_root(route));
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
						opener: redirects.has_followed().then(|| route.clone()),
						..PaneEntry::new(
							page,
							Self::label(container, named).await,
						)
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

	/// Whether it is what asking for it started, which runs on whether or not
	/// anything shows it.
	pub fn is_started(&self) -> bool {
		self.is_keyed && self.entry.opener.is_some()
	}

	/// Shows it in `container` where it was `asked` for, or shows the pane
	/// already on it. A link is read where it is, whatever else is on its page.
	pub fn land(
		self,
		world: &mut World,
		container: Entity,
		asked: AskedFrom,
	) -> Result {
		let place = asked.place(world);
		let is_read = asked.opened_by == OpenedBy::Link && !asked.is_superseded;
		let page = (self.is_keyed && !is_read).then(|| self.entry.clone());
		// one already there, else about to be, is not opened twice
		let there = page.as_ref().and_then(|page| {
			let url = page.url();
			world
				.with_state::<PaneQuery, _>(|panes| {
					pane_showing(&panes, container, &url)
				})
				.map(Some)
				.or_else(|| {
					world
						.get::<OpeningPanes>(container)?
						.0
						.iter()
						.any(|pane| pane.is_on(&url))
						.then_some(None)
				})
		});
		if let Some(there) = there {
			if let Some(left) = place.pane().filter(|left| Some(*left) != there)
			{
				world.trigger(ArrangePane {
					entity: left,
					op: PaneOp::Close,
				});
				// showing the other lays out what is left
				world.flush();
			}
			if let Some(pane) = there.filter(|_| !asked.is_superseded) {
				world.trigger(ArrangePane {
					entity: pane,
					op: PaneOp::Show,
				});
			}
			return OK;
		}
		match place {
			OpenPlace::NewPane => {
				self.open(world, container, asked.focused(world))
			}
			OpenPlace::Onward(pane) | OpenPlace::Instead(pane) => {
				let mut pane_mut = world.get_mut::<Pane>(pane).unwrap();
				let history = &mut pane_mut.history;
				match (place, history.current_mut()) {
					(OpenPlace::Instead(_), Some(shown)) => *shown = self.entry,
					_ => history.push(self.entry),
				}
				if !asked.has_left(world, pane) {
					world.trigger(ArrangePane {
						entity: pane,
						op: PaneOp::Show,
					});
				}
				OK
			}
		}
	}

	/// Opens a pane of its own in `container`, `focused` what had the focus as
	/// it was asked for, `None` where its user has gone on since.
	fn open(
		self,
		world: &mut World,
		container: Entity,
		focused: Option<Option<Entity>>,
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
		let place = world
			.with_state::<PaneQuery, _>(|panes| panes.next_place(container));
		// past any asked for as this was, whose rows are still to come
		let mut opening = world
			.entity_mut(container)
			.take::<OpeningPanes>()
			.unwrap_or_default();
		let place = match opening.0.last() {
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
			page: self.is_keyed.then(|| self.entry.clone()),
			column: place.column,
			row: place.row,
			tabbed: place.tabbed,
			focused,
		});
		world.entity_mut(container).insert(opening);
		let pane = Pane {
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

/// Where a page was asked for, and what its user was at.
#[derive(Debug, Clone, Copy)]
pub(super) struct AskedFrom {
	opened_by: OpenedBy,
	place: OpenPlace,
	/// The entry the pane it is to open in was on.
	entry: Option<Tid>,
	/// What had the focus of the surface.
	focused: Option<Entity>,
	/// Whether its user has asked for another since.
	pub is_superseded: bool,
}

impl AskedFrom {
	/// Asked for now, `focused` what has the focus.
	pub fn new(
		opened_by: OpenedBy,
		place: OpenPlace,
		panes: &PaneQuery,
		focused: Option<Entity>,
	) -> Self {
		Self {
			opened_by,
			place,
			entry: place.pane().and_then(|pane| Self::shown(panes.get(pane)?)),
			focused,
			is_superseded: false,
		}
	}

	/// The entry `pane` is on.
	fn shown(pane: &Pane) -> Option<Tid> {
		pane.history.current().map(|entry| entry.id)
	}

	/// Where it opens now: the pane it was asked for in while that is where it
	/// was, else one of its own.
	fn place(&self, world: &World) -> OpenPlace {
		self.place
			.pane()
			.and_then(|pane| world.get::<Pane>(pane))
			.filter(|pane| {
				!self.is_superseded
					&& !pane.closed && Self::shown(pane) == self.entry
			})
			.map(|_| self.place)
			.unwrap_or_default()
	}

	/// What had the focus, `None` where its user has gone on since.
	fn focused(&self, world: &World) -> Option<Option<Entity>> {
		let is_elsewhere = self.is_superseded
			|| self.place.pane().is_some() && self.place(world) != self.place;
		(!is_elsewhere).then_some(self.focused)
	}

	/// Whether its user, at the surface of `entity`, has left what had the
	/// focus.
	fn has_left(&self, world: &mut World, entity: Entity) -> bool {
		world.with_state::<SurfaceFocus, _>(|focus| {
			focus.has_left(entity, self.focused)
		})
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
	/// The entry of the subject it shows, `None` for one that may open twice.
	page: Option<PaneEntry>,
	/// Where it opens, a [`Pane`]'s own fields.
	column: u32,
	row: u32,
	tabbed: bool,
	/// What had the focus as it was asked for, `None` where its user had gone
	/// on by the time it opened.
	focused: Option<Option<Entity>>,
}

impl OpeningPane {
	/// Whether it opens on the subject whose page is at `url`.
	fn is_on(&self, url: &Url) -> bool {
		self.page.as_ref().is_some_and(|page| page.is_on(url))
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

/// System: shows and focuses each pane just opened once its record is listed. A
/// user who has moved on since it was asked for is left where they are.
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
			if opened
				.focused
				.is_some_and(|focused| !focus.has_left(container, focused))
			{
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
				.is_some_and(|entry| entry.is_on(page))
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
