//! Where the keyboard goes when what it is on goes away.
//!
//! Somebody who sees a page looks and points, and somebody who does not has only
//! the keyboard's place on it, so a row removed from under it must not drop it
//! to nothing. What has the [`Focus`] is remembered with what is around it
//! ([`FocusPlace`]), and as it is despawned or hidden the focus goes to the first
//! of these there is:
//!
//! 1. The same control in the next row, else in the row before.
//! 2. Where that leaves its list empty, what adds a row to it ([`AddsRowsTo`]),
//!    else what follows the list.
//! 3. The first control of what was drawn in its place, ie the sign in form as
//!    its user signs out.
//! 4. The nearest control before it, else after it, else the page's heading.
//!
//! What a user was typing in is not followed into the next row's text, where the
//! rest of a word would land in something they never chose: the row itself takes
//! the focus, and a step goes on to its first control.
//!
//! Only a surface whose focus went has it moved, and never one whose user left
//! it, ie by a click beside. Nor does a page shown in place of another keep it.
//! [`FocusMoves`] turns it off for part of a page.
use super::focus::LayoutQuery;
use super::focus::is_removed;
use super::is_text_control;
use crate::prelude::*;
use beet_core::prelude::*;

/// Whether the focus is moved for the user in the part of a page beneath it,
/// each as it is unless told otherwise:
///
/// ```html
/// <ul bx:for="$collection:org.example.todo" {FocusMoves{created:false}}>
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct FocusMoves {
	/// To what is beside it, as what has it is removed or hidden.
	pub lost: bool,
	/// To the first field of a row its user adds.
	pub created: bool,
}

impl Default for FocusMoves {
	fn default() -> Self {
		Self {
			lost: true,
			created: true,
		}
	}
}

/// On what a user last added a row to a list by, a button or a form, where the
/// focus goes once the list has no row left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct AddsRowsTo(pub Entity);

/// On a surface, what has its [`Focus`] and what is around it, as it last stood.
#[derive(Debug, Clone, Component)]
pub(crate) struct FocusPlace {
	focused: Entity,
	/// The page it is on.
	page: Entity,
	is_text: bool,
	/// Every entity holding it, innermost first.
	holders: Vec<Entity>,
	/// Each row of a list it is in, outermost first.
	rows: Vec<RowPlace>,
	/// Every control of the page in order.
	controls: Vec<Entity>,
	/// What had the focus before, where it is on no page, ie in a toast.
	left: Option<Entity>,
}

/// A row the focus is in.
#[derive(Debug, Clone)]
struct RowPlace {
	list: Entity,
	/// Every row of the list in order.
	rows: Vec<Entity>,
	/// Which of them the focus is in.
	row: usize,
	/// Which control of the row has it.
	control: usize,
	tag: SmolStr,
	/// Whether the rows are what a page is made of, ie panes, which place the
	/// focus themselves.
	is_content: bool,
}

/// On a surface, what its focus was last sent to as what had it went, where it is
/// until its user moves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
struct FocusSent(Entity);

/// The controls of each page as they are shown.
#[derive(SystemParam)]
pub(crate) struct FocusPlaceQuery<'w, 's> {
	entities: Query<'w, 's, ()>,
	focusables: Query<'w, 's, (), With<Focusable>>,
	focused: Query<'w, 's, Entity, With<Focus>>,
	elements: ElementQuery<'w, 's>,
	attributes: Query<'w, 's, &'static Attributes>,
	attribute: Query<'w, 's, (&'static Attribute, &'static Value)>,
	tree: RenderTreeQuery<'w, 's>,
	layouts: LayoutQuery<'w, 's>,
	surfaces: SurfaceQuery<'w, 's>,
	pages: Query<'w, 's, &'static SurfaceRefs>,
	parents: Query<'w, 's, &'static ChildOf>,
	children: Query<'w, 's, &'static Children>,
	rows: Query<'w, 's, (), With<ReactiveChild>>,
	/// What a [`Show`] shows is a part in place of another, not a row.
	shows: Query<'w, 's, (), With<Show>>,
	content_rows: Query<'w, 's, (), With<ContentRows>>,
	adders: Query<'w, 's, (Entity, &'static AddsRowsTo)>,
	places: Query<'w, 's, &'static FocusPlace>,
	sent: Query<'w, 's, &'static FocusSent>,
}

impl FocusPlaceQuery<'_, '_> {
	/// The surface `entity` is shown on, as part of its page or over it, ie a
	/// toast.
	pub fn surface_of(&self, entity: Entity) -> Option<Entity> {
		self.surfaces.surface_of(entity).or_else(|| {
			self.tree
				.iter_ancestors_inclusive(entity)
				.find(|ancestor| self.pages.contains(*ancestor))
		})
	}

	/// What has the focus of `surface`.
	pub fn focused_on(&self, surface: Entity) -> Option<Entity> {
		self.focused
			.iter()
			.find(|entity| self.surface_of(*entity) == Some(surface))
	}

	/// Whether the user of `surface` has left the focus on its page where it
	/// was last sent, whatever they went to over the page, ie a toast's undo.
	pub fn is_unmoved(&self, surface: Entity) -> bool {
		self.sent.get(surface).is_ok_and(|sent| {
			self.places.get(surface).is_ok_and(|place| {
				place.left.unwrap_or(place.focused) == sent.0
			})
		})
	}

	/// Whether `entity` itself takes a place on the page, whatever holds it.
	fn is_drawn(&self, entity: Entity) -> bool {
		!is_removed(&self.layouts, entity)
			&& !self.has_attribute(entity, "hidden")
	}

	fn has_attribute(&self, entity: Entity, name: &str) -> bool {
		self.attributes.get(entity).is_ok_and(|attributes| {
			attributes
				.iter()
				.filter_map(|attribute| self.attribute.get(attribute).ok())
				.any(|(attribute, value)| {
					***attribute == *name && *value != Value::Bool(false)
				})
		})
	}

	/// Whether `entity` is there and shown.
	fn is_shown(&self, entity: Entity) -> bool {
		self.entities.contains(entity)
			&& self.tree.is_shown(entity)
			&& self
				.tree
				.iter_ancestors_inclusive(entity)
				.all(|ancestor| self.is_drawn(ancestor))
	}

	/// Each control at or below `root` that can take the focus, in order.
	pub fn controls(&self, root: Entity) -> Vec<Entity> {
		let mut controls = Vec::new();
		let mut stack = vec![self.tree.resolve(root)];
		while let Some(entity) = stack.pop() {
			if !self.is_drawn(entity) {
				continue;
			}
			if self.focusables.contains(entity)
				&& !self.has_attribute(entity, "disabled")
			{
				controls.push(entity);
			}
			stack.extend(self.tree.children(entity).rev());
		}
		controls
	}

	/// Whether `entity` is typed in.
	pub fn is_text(&self, entity: Entity) -> bool {
		self.elements
			.get(entity)
			.is_ok_and(|element| is_text_control(&element))
	}

	fn tag(&self, entity: Entity) -> SmolStr {
		self.elements
			.get(entity)
			.map(|element| element.tag().into())
			.unwrap_or_default()
	}

	/// The first element at or below `root` that `filter` picks.
	fn element(
		&self,
		root: Entity,
		filter: impl Fn(&str) -> bool,
	) -> Option<Entity> {
		self.tree
			.iter_descendants_inclusive_depth_first(root)
			.find(|entity| {
				self.elements
					.get(*entity)
					.is_ok_and(|element| filter(element.tag()))
			})
	}

	/// Where `focused` is on the `page` of `surface`, `None` while it is not
	/// shown, `last` being the surface's place before.
	fn place(
		&self,
		surface: Entity,
		focused: Entity,
		last: Option<&FocusPlace>,
	) -> Option<FocusPlace> {
		if !self.is_shown(focused) {
			return None;
		}
		let page = self.pages.get(surface).ok()?.page();
		let holders = self
			.tree
			.iter_ancestors_inclusive(focused)
			.skip(1)
			.collect::<Vec<_>>();
		let is_on_page = focused == page || holders.contains(&page);
		let tag = self.tag(focused);
		let rows = holders
			.iter()
			.rev()
			.filter(|holder| self.rows.contains(**holder))
			.filter_map(|row| {
				let list = self.parents.get(*row).ok()?.parent();
				if self.shows.contains(list) {
					return None;
				}
				let rows = self
					.children
					.get(list)
					.ok()?
					.iter()
					.filter(|child| self.rows.contains(*child))
					.collect::<Vec<_>>();
				RowPlace {
					list,
					row: rows.iter().position(|other| other == row)?,
					rows,
					control: self
						.controls(*row)
						.iter()
						.position(|control| *control == focused)
						.unwrap_or_default(),
					tag: tag.clone(),
					is_content: self.content_rows.contains(list),
				}
				.xsome()
			})
			.collect();
		FocusPlace {
			focused,
			page,
			is_text: self.is_text(focused),
			holders,
			rows,
			controls: self.controls(page),
			left: match last {
				Some(last) if !is_on_page && last.focused == focused => {
					last.left
				}
				Some(last) if !is_on_page => Some(last.focused),
				_ => None,
			},
		}
		.xsome()
	}

	/// Where the focus goes from `place`, whose own went.
	fn next(&self, place: &FocusPlace) -> Option<Entity> {
		if let Some(left) = place.left {
			return self.is_shown(left).then_some(left);
		}
		let gone = place
			.rows
			.iter()
			.find(|row| !self.is_shown(row.rows[row.row]));
		match gone {
			Some(row) if row.is_content => return None,
			Some(row) => {
				if let Some(next) =
					self.next_row(row, place.is_text).or_else(|| {
						self.adder(row.list).or_else(|| self.after(place))
					}) {
					return Some(next);
				}
			}
			None => {
				if let Some(next) = self.in_place(place) {
					return Some(next);
				}
			}
		}
		self.beside(place)
			.or_else(|| self.element(place.page, |tag| tag == "h1"))
	}

	/// The control of `place` in the next row, else the one before, the row
	/// itself where the user was typing.
	fn next_row(&self, place: &RowPlace, is_text: bool) -> Option<Entity> {
		let (before, after) = place.rows.split_at(place.row);
		let row = after
			.iter()
			.skip(1)
			.chain(before.iter().rev())
			.find(|row| self.is_shown(**row))?;
		let itself = || self.element(*row, |_| true);
		if is_text {
			return itself();
		}
		let controls = self.controls(*row);
		controls
			.get(place.control)
			.filter(|control| self.tag(**control) == place.tag)
			.or(controls.first())
			.copied()
			.or_else(itself)
	}

	/// What a user last added a row to `list` by, a form's first control.
	fn adder(&self, list: Entity) -> Option<Entity> {
		self.adders
			.iter()
			.filter(|(adder, adds)| adds.0 == list && self.is_shown(*adder))
			.find_map(|(adder, _)| self.controls(adder).first().copied())
	}

	/// The first control shown after where the focus was, which for an emptied
	/// list its page most often adds to it by.
	fn after(&self, place: &FocusPlace) -> Option<Entity> {
		let index = place.index()?;
		place.controls[index + 1..]
			.iter()
			.find(|control| self.is_shown(**control))
			.copied()
	}

	/// The first control shown since where the focus was.
	fn in_place(&self, place: &FocusPlace) -> Option<Entity> {
		let holder = place
			.holders
			.iter()
			.find(|holder| self.is_shown(**holder))?;
		self.controls(*holder)
			.into_iter()
			.find(|control| !place.controls.contains(control))
	}

	/// The nearest control still shown before where the focus was, else after.
	fn beside(&self, place: &FocusPlace) -> Option<Entity> {
		place.controls[..place.index()?]
			.iter()
			.rev()
			.find(|control| self.is_shown(**control))
			.copied()
			.or_else(|| self.after(place))
	}
}

impl FocusPlace {
	/// Where what has the focus is among the controls of its page.
	fn index(&self) -> Option<usize> {
		self.controls
			.iter()
			.position(|control| *control == self.focused)
	}

	/// System: each surface whose focus went has it moved beside where it was.
	pub(crate) fn follow(
		places: Populated<(Entity, &FocusPlace)>,
		query: FocusPlaceQuery,
		moves: AncestorQuery<&FocusMoves>,
		awaiting: Query<(), With<AwaitsRow>>,
		mut frames: MessageWriter<RequestFrame>,
		mut commands: Commands,
	) {
		for (surface, place) in places.iter() {
			let focused = query.focused_on(surface);
			let is_shown = query.is_shown(place.focused);
			// moved by its user is held anew, what it was on remembered, and a
			// row they asked for is to take it
			if focused.is_some_and(|other| other != place.focused || is_shown)
				|| awaiting.contains(surface)
			{
				continue;
			}
			commands.entity(surface).try_remove::<Self>();
			let is_same_page = query
				.pages
				.get(surface)
				.is_ok_and(|page| page.page() == place.page);
			let is_wanted = place
				.holders
				.iter()
				.find(|holder| query.entities.contains(**holder))
				.and_then(|holder| moves.get(*holder).ok())
				.is_none_or(|moves| moves.lost);
			if is_shown || !is_same_page || !is_wanted {
				continue;
			}
			if let Some(next) = query.next(place) {
				FocusArrival::send(&mut commands, next);
				commands.entity(surface).try_insert(FocusSent(next));
				frames.write(RequestFrame);
			}
		}
	}

	/// System: remember what has each surface's focus and what is around it, as
	/// it moves and as the page around it changes.
	pub(crate) fn hold(
		focused: Populated<(Entity, Ref<Focus>)>,
		changed: Query<(), Changed<Children>>,
		places: Query<&FocusPlace>,
		query: FocusPlaceQuery,
		mut commands: Commands,
	) {
		let is_changed = !changed.is_empty();
		for (entity, focus) in focused.iter() {
			if !is_changed && !focus.is_added() {
				continue;
			}
			let Some(surface) = query.surface_of(entity) else {
				continue;
			};
			let last = places.get(surface).ok();
			if let Some(place) = query.place(surface, entity, last) {
				commands.entity(surface).try_insert(place);
			}
		}
	}
}

/// On a surface whose user asked for a row that is yet to be listed, so the
/// focus waits for it. What takes it, and until when, is whoever asked's.
#[derive(Debug, Clone, Component)]
pub(crate) struct AwaitsRow {
	/// The row's collection.
	pub collection: Nsid,
	/// The row's key.
	pub key: Rkey,
	/// Which of its controls takes the focus, its first field where `None`.
	pub control: Option<usize>,
	/// What the user asked by, which has the focus until then.
	pub asked_by: Option<Entity>,
	/// When they asked.
	pub asked: Instant,
}

impl AwaitsRow {
	/// How long a row is waited for, one refused never coming.
	pub const PATIENCE: Duration = Duration::from_secs(3);
}

#[cfg(all(test, feature = "template"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A page on a surface, and the surface.
	fn page(content: impl Bundle) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins((TemplatePlugin, FocusPlugin));
		let world = app.world_mut();
		let surface = world.spawn_empty().id();
		let page = world.spawn(content).id();
		world.entity_mut(page).insert(SurfaceRef(surface));
		world.flush();
		(app, surface)
	}

	/// A list of a row for each of `names`, a field and a button in each.
	fn list(names: &[&str]) -> impl Bundle {
		let rows = names
			.iter()
			.map(|name| {
				let id = |part: &str| format!("{name}-{part}");
				rsx! {
					<li {ReactiveChild} id={name.to_string()}>
						<input id={id("field")}/>
						<button id={id("done")}>"Done"</button>
						<button id={id("remove")}>"Remove"</button>
					</li>
				}
			})
			.collect::<Vec<_>>();
		rsx! {
			<main>
				<h1 id="heading">"Our week"</h1>
				<a id="home" href="/">"Home"</a>
				<ul id="list">{rows}</ul>
				<button id="add">"Add"</button>
			</main>
		}
	}

	fn find(app: &mut App, id: &str) -> Entity {
		let elements = app
			.world_mut()
			.query_filtered_once::<Entity, With<Element>>();
		app.world_mut()
			.with_state::<ElementQuery, _>(|query| {
				elements.into_iter().find(|entity| {
					query.get(*entity).unwrap().attribute_string("id") == id
				})
			})
			.unwrap()
	}

	/// Focus `id`, then the id of what has the focus once `change` is made.
	fn after(
		app: &mut App,
		id: &str,
		change: impl FnOnce(&mut App),
	) -> Option<String> {
		let entity = find(app, id);
		app.world_mut().trigger(RequestFocus { entity });
		step(app);
		change(app);
		step(app);
		let focused =
			app.world_mut().query_filtered_once::<Entity, With<Focus>>();
		app.world_mut().with_state::<ElementQuery, _>(|query| {
			focused.first().map(|entity| {
				query.get(*entity).unwrap().attribute_string("id")
			})
		})
	}

	fn step(app: &mut App) {
		app.world_mut().run_schedule(PostParseTree);
		app.world_mut().flush();
	}

	fn remove(id: &'static str) -> impl FnOnce(&mut App) {
		move |app| {
			let entity = find(app, id);
			app.world_mut().entity_mut(entity).despawn();
		}
	}

	/// The same control of the next row takes it, else of the row before.
	#[beet_core::test]
	fn a_removed_row_gives_it_to_the_next() {
		let (mut app, _) = page(list(&["one", "two", "three"]));
		after(&mut app, "two-remove", remove("two"))
			.xpect_eq(Some("three-remove".into()));
		after(&mut app, "three-done", remove("three"))
			.xpect_eq(Some("one-done".into()));
	}

	/// The rest of a word typed lands in no other row's text: the row takes the
	/// focus itself.
	#[beet_core::test]
	fn typing_goes_on_in_no_other_row() {
		let (mut app, _) = page(list(&["one", "two"]));
		after(&mut app, "one-field", remove("one"))
			.xpect_eq(Some("two".into()));
	}

	/// The last row leaves it with what adds one, else what follows the list.
	#[beet_core::test]
	fn an_emptied_list_gives_it_to_what_adds() {
		let (mut app, _) = page(list(&["one"]));
		after(&mut app, "one-remove", remove("one"))
			.xpect_eq(Some("add".into()));

		let (mut app, _) = page(list(&["one"]));
		let (home, row) = (find(&mut app, "home"), find(&mut app, "one"));
		let list = app.world().get::<ChildOf>(row).unwrap().parent();
		app.world_mut().entity_mut(home).insert(AddsRowsTo(list));
		after(&mut app, "one-remove", remove("one"))
			.xpect_eq(Some("home".into()));
	}

	/// A row kept, a focus its user took elsewhere and a list that turned it
	/// off are each left alone.
	#[beet_core::test]
	fn moves_only_what_was_lost() {
		let (mut app, _) = page(list(&["one", "two"]));
		after(&mut app, "one-remove", remove("two"))
			.xpect_eq(Some("one-remove".into()));
		after(&mut app, "one-remove", |app| {
			let focused = find(app, "one-remove");
			app.world_mut().entity_mut(focused).remove::<Focus>();
			step(app);
			remove("one")(app);
		})
		.xpect_none();

		let (mut app, _) = page(list(&["one", "two"]));
		let list = find(&mut app, "list");
		app.world_mut().entity_mut(list).insert(FocusMoves {
			lost: false,
			..default()
		});
		after(&mut app, "one-remove", remove("one")).xpect_none();
	}

	/// What is shown in place of what had it takes it, else what is before.
	#[beet_core::test]
	fn a_part_drawn_in_its_place_takes_it() {
		let content = || {
			rsx! {
				<main>
					<h1 id="heading">"Our week"</h1>
					<a id="home" href="/">"Home"</a>
					<div>
						<form id="visitor" hidden=true>
							<input id="handle"/>
						</form>
						<span id="user"><button id="out">"Sign out"</button></span>
					</div>
					<button id="add">"Add"</button>
				</main>
			}
		};
		let set_hidden = |app: &mut App, id: &str, hidden: bool| {
			let entity = find(app, id);
			app.world_mut()
				.with_state::<ElementQueryMut, _>(|mut elements| {
					let mut element = elements.get_mut(entity).unwrap();
					match hidden {
						true => {
							element.set_attribute("hidden", "");
						}
						false => {
							element.remove_attribute("hidden");
						}
					}
				});
			app.world_mut().flush();
		};
		let (mut app, _) = page(content());
		after(&mut app, "out", |app| {
			set_hidden(app, "user", true);
			set_hidden(app, "visitor", false);
		})
		.xpect_eq(Some("handle".into()));

		// a `Show` swapping its branch is no list losing a row
		let (mut app, _) = page(rsx! {
			<main>
				<a id="home" href="/">"Home"</a>
				<div {Show::default()}>
					<p id="user" {ReactiveChild}>
						<button id="out">"Sign out"</button>
					</p>
				</div>
				<button id="add">"Add"</button>
			</main>
		});
		after(&mut app, "out", |app| {
			let user = find(app, "user");
			let world = app.world_mut();
			let show = world.get::<ChildOf>(user).unwrap().parent();
			world.entity_mut(user).despawn();
			world.spawn((
				ChildOf(show),
				ReactiveChild,
				rsx! { <p><input id="handle"/></p> },
			));
		})
		.xpect_eq(Some("handle".into()));

		let (mut app, _) = page(content());
		after(&mut app, "out", |app| set_hidden(app, "user", true))
			.xpect_eq(Some("home".into()));
	}

	/// With no control left the heading says where its user is.
	#[beet_core::test]
	fn nothing_left_gives_it_to_the_heading() {
		let (mut app, _) = page(rsx! {
			<main>
				<h1 id="heading">"Our week"</h1>
				<p id="part"><button id="only">"Only"</button></p>
			</main>
		});
		after(&mut app, "only", remove("part"))
			.xpect_eq(Some("heading".into()));
	}

	/// What is said over the page gives it back to where it came from.
	#[beet_core::test]
	fn a_toast_gives_it_back() {
		let (mut app, surface) = page(list(&["one"]));
		let home = find(&mut app, "home");
		app.world_mut().trigger(RequestFocus { entity: home });
		step(&mut app);
		app.world_mut().spawn((
			ChildOf(surface),
			rsx! { <button id="undo">"Undo"</button> },
		));
		after(&mut app, "undo", remove("undo")).xpect_eq(Some("home".into()));
	}

	/// A page shown in place of another starts as it is opened.
	#[beet_core::test]
	fn another_page_keeps_nothing() {
		let (mut app, surface) = page(list(&["one"]));
		after(&mut app, "one-remove", move |app| {
			let world = app.world_mut();
			let old = world.get::<SurfaceRefs>(surface).unwrap().page();
			world
				.spawn((SurfaceRef(surface), rsx! { <a id="next">"Next"</a> }));
			world.entity_mut(old).despawn();
		})
		.xpect_none();
	}
}
