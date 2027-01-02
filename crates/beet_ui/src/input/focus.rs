//! The focus model, renderer-agnostic.
//!
//! [`Focus`] marks the single focused entity per surface; [`Focusable`] marks
//! elements that can take focus (`<input>`/`<button>`/`<a>`/`<textarea>`,
//! inferred from the tag). Clicking a focusable focuses it
//! ([`focus_on_click`]) and the focused entity carries the
//! [`Focused`](crate::prelude::ElementState::Focused) state so
//! `:focus`/`:focus-visible` rules apply.
//!
//! Which input drives it is the renderer's. A control bound to
//! [`FocusNext`](crate::prelude::FocusNext) or
//! [`FocusPrevious`](crate::prelude::FocusPrevious) steps focus through the
//! focusables in document order, and the terminal writes its keys into
//! controls through the `keyboard` half (`input/keyboard.rs`, with text
//! entry into the focused [`Value`]), while the browser's native controls
//! own their keys and the DOM input mirrors the document's focus into this
//! model (`focusin` inserts, `focusout` removes).
use crate::prelude::ElementState;
use crate::prelude::ElementStateMap;
use crate::prelude::PointerDown;
use crate::prelude::RenderTreeQuery;
#[cfg(feature = "template")]
use crate::prelude::Submit;
use crate::prelude::SurfaceQuery;
use beet_core::prelude::*;

/// Marker for the focused entity that receives keyboard input on a surface.
///
/// At most one entity carries `Focus` *per surface* (per
/// [`SurfaceRef`](crate::prelude::SurfaceRef)), or per page while the page is
/// bound to none, ie still being built: the `on_add` hook clears `Focus` from
/// every other entity of the same [render root](SurfaceQuery::render_root), so
/// each session (one per SSH connection) keeps its own focused element. Having no
/// focused entity is a valid steady state.
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component)]
#[component(on_add = Self::on_add)]
pub struct Focus;

impl Focus {
	/// Clears `Focus` from other entities of the same render root so only the
	/// newest one keeps it, leaving other surfaces' and pages' focus untouched.
	///
	/// A [`DeferredWorld`] cannot run an arbitrary query inline, so the
	/// full-world work is queued as a command closure.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let added = cx.entity;
		world.commands().queue(move |world: &mut World| {
			let stale = world
				.with_state::<(Query<Entity, With<Focus>>, SurfaceQuery), _>(
					|(focused, surfaces)| {
						focused
							.iter()
							.filter(|entity| *entity != added)
							.filter(|entity| {
								surfaces.share_root(*entity, added)
							})
							.collect::<Vec<_>>()
					},
				);
			for entity in stale {
				world.entity_mut(entity).remove::<Focus>();
			}
		});
	}
}

/// Asks the surface showing `entity` to focus it, as the surface moves its focus:
/// a terminal's is [`Focus`], and a browser's its document's, which [`Focus`]
/// mirrors.
#[derive(Debug, Clone, EntityEvent)]
pub struct RequestFocus {
	/// What to focus, whether or not it is a [`Focusable`] a step reaches.
	pub entity: Entity,
}

/// On what the focus was moved to for its user rather than by them: the key that
/// moved it may be held still, which a terminal says only by pressing it again, so
/// a press of it activates nothing until it has been let go a while.
#[derive(Debug, Clone, Component)]
pub(crate) struct FocusArrival {
	/// When it arrived, or was last pressed in vain since.
	since: Instant,
	/// Whether the press now down was in vain, so its release is too.
	is_taken: bool,
}

impl FocusArrival {
	/// Longer than a keyboard waits before it repeats a key held.
	const PAUSE: Duration = Duration::from_millis(600);

	/// Move the focus to `entity` for its user.
	pub fn send(commands: &mut Commands, entity: Entity) {
		commands.entity(entity).try_insert(Self {
			since: Instant::now(),
			is_taken: false,
		});
		commands.trigger(RequestFocus { entity });
	}

	/// Whether an activation's press, else its release, is in vain.
	pub fn takes(&mut self, pressed: bool) -> bool {
		if !pressed {
			return core::mem::take(&mut self.is_taken);
		}
		self.is_taken = self.since.elapsed() < Self::PAUSE;
		if self.is_taken {
			self.since = Instant::now();
		}
		self.is_taken
	}
}

/// Where the next step of focus starts while nothing on the surface is
/// focused, ie the element a user left, so stepping goes on past it rather
/// than from the top. Gone once anything is focused.
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component)]
pub struct FocusStart;

/// Marks a focusable whose [`Value`] is never typed text: the keyboard edits
/// it some other way, ie a [`Slider`](crate::prelude::Slider)'s arrow keys
/// step it, so a typed character never lands in it as text.
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component, Default)]
pub struct NoTextEntry;

/// Marker that focuses its element the moment it is added.
///
/// The declarative form of "this element should start focused": its `on_add`
/// inserts [`Focus`] (whose own `on_add` enforces one-focus-per-surface), so
/// markup or a constructor can request initial focus without an observer that
/// re-fires on scene reload. Insert it where the page is built (eg a chat
/// composer's `<input>`).
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component)]
#[component(on_add = Self::on_add)]
pub struct FocusOnAdd;

impl FocusOnAdd {
	/// A [`DeferredWorld`] hook may insert a component (it queues via
	/// `commands()`), exactly as [`Focus::on_add`] does.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		world.commands().entity(cx.entity).insert(Focus);
	}
}

/// Marks a `<form>` whose `<input>`/`<textarea>` values clear when it submits,
/// so the next entry starts empty.
///
/// Generic form behavior, sat beside [`Focus`]: the submitted value is already
/// gathered into the `Submit` event before the clearing observer fires, so
/// clearing never drops it. Knows nothing of any specific composer.
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component)]
pub struct ClearOnSubmit;

/// Observer: on [`Submit`], clear every `<input>`/`<textarea>` [`Value`] inside
/// the submitted form's own subtree.
///
/// Gated solely on the submitted form carrying [`ClearOnSubmit`] (no ancestor
/// walk). The target entities are collected before the `&mut Value` loop because
/// the descendant walk borrows immutably while the write borrows mutably. The
/// descendant walk reads `Children`/`Element` rather than
/// [`ElementQuery`](crate::prelude::ElementQuery), so the read and the
/// `&mut Value` write stay disjoint queries.
#[cfg(feature = "template")]
fn clear_on_submit(
	ev: On<Submit>,
	forms: Query<(), With<ClearOnSubmit>>,
	children: Query<&Children>,
	elements: Query<&Element>,
	mut values: Query<&mut Value>,
) {
	if !forms.contains(ev.form) {
		return;
	}
	let inputs = children
		.iter_descendants_inclusive::<Children>(ev.form)
		.filter(|entity| {
			elements
				.get(*entity)
				.map(|element| matches!(element.tag(), "input" | "textarea"))
				.unwrap_or(false)
		})
		.collect::<Vec<_>>();
	for input in inputs {
		if let Ok(mut value) = values.get_mut(input) {
			*value = Value::str("");
		}
	}
}

/// Marks an element that can receive keyboard [`Focus`].
///
/// Auto-inferred from the tag (`<input>`/`<button>`/`<a>`/`<textarea>`) by
/// [`infer_focusable`], or inserted directly. [`FocusNext`] and
/// [`FocusPrevious`] cycle focus through focusables in document (tree) order.
///
/// [`FocusNext`]: crate::prelude::FocusNext
/// [`FocusPrevious`]: crate::prelude::FocusPrevious
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component)]
pub struct Focusable;

/// Tags that are focusable by default, mirroring the browser's sequential focus
/// navigation order.
///
/// `summary` is in the list for the same reason a browser puts it there: it is
/// the control half of a `<details>`, so a disclosure a mouse can open is one
/// Tab can reach. Its [`Activate`](crate::prelude::Activate) synthesizes the
/// `PointerUp` its toggle listens for, so Enter opens it with nothing else.
pub(super) const FOCUSABLE_TAGS: &[&str] =
	&["input", "button", "a", "textarea", "select", "summary"];

/// Registers the focus model: focusable inference, click-to-focus, the
/// `:focus` state sync and the focus steps of [`FocusNext`] and
/// [`FocusPrevious`], plus under `keyboard` the keyboard half: its keys
/// written into controls, their default bindings (`Tab`, `Shift+Tab`,
/// `Enter` on the focused element) and text entry into the focused
/// [`Value`].
///
/// Backend-agnostic: whoever assembles the runtime adds this alongside the
/// renderer plugins. The input systems run in `Update`, after each backend's
/// input collection has buffered its keys and [`PointerDown`]s, and the
/// focus state syncs before the claims resolve, so a focus move rebinds what
/// the focused element claims.
///
/// [`FocusNext`]: crate::prelude::FocusNext
/// [`FocusPrevious`]: crate::prelude::FocusPrevious
#[derive(Default)]
pub struct FocusPlugin;

impl Plugin for FocusPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<Focus>()
			.register_type::<FocusOnAdd>()
			.register_type::<Focusable>()
			.register_type::<FocusStart>()
			.register_type::<NoTextEntry>()
			.register_type::<super::FocusMoves>()
			.register_type::<ClearOnSubmit>()
			.add_observer(infer_focusable)
			.add_observer(clear_focus_start)
			.add_observer(focus_on_click)
			.add_observer(focus_on_request);
		// ahead of the cascade, so the frame a key moves focus in paints it
		// there: a resting runner has no next one until the next key
		cfg_if! {
			if #[cfg(feature = "style")] {
				app.add_systems(
					PostParseTree,
					sync_focus_state.before(crate::style::ResolveStylesSet),
				);
			} else {
				app.add_systems(PostUpdate, sync_focus_state);
			}
		}
		// ahead of both, so what takes a gone focus is painted with it too
		#[cfg(feature = "serde")]
		app.add_message::<RequestFrame>().add_systems(
			PostParseTree,
			(super::FocusPlace::follow, super::FocusPlace::hold)
				.chain()
				.before(sync_focus_state),
		);
		// `clear_on_submit` reads the `Submit` event, which lives in the
		// `template`-gated form widgets.
		#[cfg(feature = "template")]
		app.add_observer(clear_on_submit);
		// the focused element's claims resolve before the frame's input routes,
		// so the focus state syncs ahead of them too
		#[cfg(feature = "serde")]
		app.install_types::<crate::prelude::IntentPlugin>()
			.add_observer(step_focus)
			.add_systems(
				Update,
				super::CarriedText::place_appeared
					.run_if(super::CarriedText::is_awaited),
			)
			.add_systems(
				PreUpdate,
				sync_focus_state.before(crate::prelude::ResolveClaimsSet),
			);
		#[cfg(feature = "keyboard")]
		{
			super::keyboard::install_key_bindings(app);
			#[cfg(feature = "views")]
			app.install_types::<crate::prelude::ViewInputPlugin>();
			app.install_types::<crate::prelude::SurfaceKeyPlugin>()
				.add_observer(super::NumberDraft::drop_on_blur)
				.add_observer(super::TextCaret::drop_on_blur)
				.add_systems(
					Update,
					(
						super::keyboard::write_focus_input,
						// what was typed before an `Enter` is in its field by then
						super::keyboard::write_key_controls,
					)
						.chain(),
				);
		}
	}
}

/// Observer: infer [`Focusable`] from a newly-added element's tag.
fn infer_focusable(
	ev: On<Add<Element>>,
	elements: Query<&Element>,
	mut commands: Commands,
) {
	if let Ok(element) = elements.get(ev.entity) {
		if FOCUSABLE_TAGS.contains(&element.tag()) {
			commands.entity(ev.entity).insert(Focusable);
		}
	}
}

/// Observer: a click focuses the innermost [`Focusable`] around what was
/// clicked (the `on_add` hook clears focus from others), through each
/// [`Portal`](crate::prelude::Portal), so the text of a page shown in a pane focuses the pane.
fn focus_on_click(
	ev: On<PointerDown>,
	focusables: Query<(), With<Focusable>>,
	tree: RenderTreeQuery,
	mut commands: Commands,
) {
	// once a press, whatever it bubbles through
	let clicked = ev.original_event_target();
	if ev.event_target() != clicked {
		return;
	}
	if let Some(focusable) = tree
		.iter_ancestors_inclusive(clicked)
		.find(|entity| focusables.contains(*entity))
	{
		commands.entity(focusable).try_insert(Focus);
	}
}

/// Observer: moves [`Focus`] as asked and a browser's document's with it, or once
/// the element is there to take it.
fn focus_on_request(
	ev: On<RequestFocus>,
	#[cfg(target_arch = "wasm32")] nodes: Query<&crate::prelude::DomNode>,
	mut commands: Commands,
) {
	#[cfg(target_arch = "wasm32")]
	if let Ok(node) = nodes.get(ev.entity)
		&& !node.focus()
	{
		commands
			.entity(ev.entity)
			.try_insert(crate::prelude::AwaitsFocus);
	}
	commands.entity(ev.entity).try_insert(Focus);
}

/// Observer: a surface with focus has no [`FocusStart`].
fn clear_focus_start(
	ev: On<Add<Focus>>,
	starts: Query<Entity, With<FocusStart>>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) {
	for start in starts
		.iter()
		.filter(|start| surfaces.share_root(*start, ev.entity))
	{
		commands.entity(start).try_remove::<FocusStart>();
	}
}

/// Observer: a [`FocusNext`] or [`FocusPrevious`] press moves [`Focus`] to
/// the next or previous [`Focusable`] of its claimant's surface in document
/// order, wrapping at the ends, the first where nothing is focused.
///
/// [`FocusNext`]: crate::prelude::FocusNext
/// [`FocusPrevious`]: crate::prelude::FocusPrevious
#[cfg(feature = "serde")]
fn step_focus(
	ev: On<crate::prelude::IntentEdge>,
	focusables: Query<Entity, With<Focusable>>,
	tree: RenderTreeQuery,
	layouts: LayoutQuery,
	surfaces: SurfaceQuery,
	focused: Query<Entity, With<Focus>>,
	starts: Query<Entity, With<FocusStart>>,
	mut commands: Commands,
) {
	let direction = match ev.pressed {
		true if ev.is::<crate::prelude::FocusNext>() => 1,
		true if ev.is::<crate::prelude::FocusPrevious>() => -1,
		_ => return,
	};
	let Some(surface) = surfaces.surface_of(ev.entity) else {
		return;
	};
	let current = focused
		.iter()
		.chain(starts.iter())
		.find(|entity| surfaces.matches(*entity, surface));
	// what has the focus is stepped from whether or not a step reaches it
	let shown = focusables
		.iter()
		.filter(|entity| surfaces.matches(*entity, surface))
		.chain(current)
		.collect();
	let order = focusables_in_order(shown, surface, &tree, &layouts);
	if order.is_empty() {
		return;
	}
	let current = current
		.and_then(|current| order.iter().position(|entity| *entity == current));
	let next = match current {
		// wrap forward/back around the focusable ring
		Some(index) => {
			let stepped = (index as i32 + direction)
				.rem_euclid(order.len() as i32) as usize;
			let shown = |entity| shown_in(entity, surface, &tree, &layouts);
			match shown(order[index]) {
				// scrolled away from, so the step is to what the user looks at
				Some((container, false)) => {
					let mut in_view = (0..order.len()).filter(|index| {
						shown(order[*index]) == Some((container, true))
					});
					match direction > 0 {
						true => in_view.next(),
						false => in_view.next_back(),
					}
					.unwrap_or(stepped)
				}
				_ => stepped,
			}
		}
		// nothing focused yet: start at the first
		None => 0,
	};
	commands.entity(order[next]).insert(Focus);
}

cfg_if! {
	if #[cfg(feature = "style")] {
		/// The resolved layouts a focus walk prunes by, and the views whose
		/// children are not laid out while their subject is here.
		#[cfg(feature = "serde")]
		pub(super) type LayoutQuery<'w, 's> = (
			Query<'w, 's, &'static crate::style::LayoutStyle>,
			Query<'w, 's, (), With<crate::prelude::SubjectRef>>,
			crate::render::layout::LayoutNodeQuery<'w, 's>,
			crate::prelude::SurfaceContexts<'w, 's>,
		);
		/// The container of `surface` that `entity` scrolls in, beside whether
		/// what it shows now holds any of `entity`. `None` where nothing it is
		/// in scrolls.
		#[cfg(feature = "serde")]
		fn shown_in(
			entity: Entity,
			surface: Entity,
			tree: &RenderTreeQuery,
			(_, _, nodes, contexts): &LayoutQuery,
		) -> Option<(Entity, bool)> {
			crate::render::layout::shown_in(
				entity,
				tree,
				nodes,
				contexts.get(surface)?,
			)
		}
		/// Whether `entity` is removed from layout (`display: none`, ie a
		/// `hidden` element), taking its subtree with it.
		#[cfg(feature = "serde")]
		pub(super) fn is_removed(
			layouts: &LayoutQuery,
			entity: Entity,
		) -> bool {
			layouts.0.get(entity).is_ok_and(|layout| {
				layout.display == crate::style::Display::None
			})
		}
		/// Whether the children of `entity` are removed from layout, ie what
		/// a view shows while its subject is gone.
		#[cfg(feature = "serde")]
		fn hides_children(layouts: &LayoutQuery, entity: Entity) -> bool {
			layouts.1.contains(entity)
		}
	} else {
		/// Without the style pipeline nothing resolves a display.
		#[cfg(feature = "serde")]
		pub(super) type LayoutQuery<'w, 's> = ();
		#[cfg(feature = "serde")]
		pub(super) fn is_removed(
			_layouts: &LayoutQuery,
			_entity: Entity,
		) -> bool {
			false
		}
		#[cfg(feature = "serde")]
		fn shown_in(
			_entity: Entity,
			_surface: Entity,
			_tree: &RenderTreeQuery,
			_layouts: &LayoutQuery,
		) -> Option<(Entity, bool)> {
			None
		}
		#[cfg(feature = "serde")]
		fn hides_children(_layouts: &LayoutQuery, _entity: Entity) -> bool {
			false
		}
	}
}

/// `focusables`, each of `surface`, in the order they are rendered: a page shown
/// in another by a [`Portal`](crate::prelude::Portal) where it is shown. A subtree
/// removed from layout is skipped whole: it has no rect, so focus there would be
/// invisible and activating it would press an element nobody can see.
#[cfg(feature = "serde")]
fn focusables_in_order(
	focusables: HashSet<Entity>,
	surface: Entity,
	tree: &RenderTreeQuery,
	layouts: &LayoutQuery,
) -> Vec<Entity> {
	// the top of each focusable's tree, which is the surface where it is in it
	let mut roots = focusables
		.iter()
		.map(|entity| {
			let mut root = *entity;
			while root != surface
				&& let Some(parent) = tree.visual_parent(root)
			{
				root = parent;
			}
			root
		})
		.collect::<HashSet<_>>()
		.into_iter()
		.collect::<Vec<_>>();
	// by entity, so the order of trees of their own is the same each step
	roots.sort();

	let mut order = Vec::new();
	for root in roots {
		let mut stack = vec![root];
		while let Some(entity) = stack.pop() {
			if is_removed(layouts, entity) {
				continue;
			}
			if focusables.contains(&entity) {
				order.push(entity);
			}
			if !hides_children(layouts, entity) {
				stack.extend(tree.children(entity).rev());
			}
		}
	}
	order
}

/// System: keep the focused entity's [`ElementStateMap`] carrying
/// [`Focused`](ElementState::Focused), so `:focus`/`:focus-visible` rules apply,
/// and clear it from unfocused elements.
///
/// Touches a map only when its `Focused` membership actually changes, so the
/// style cascade re-resolves on focus change but not every frame.
fn sync_focus_state(
	focused: Query<Entity, With<Focus>>,
	mut states: Query<(Entity, &mut ElementStateMap)>,
	without_map: Query<Entity, (With<Focus>, Without<ElementStateMap>)>,
	mut commands: Commands,
) {
	// every focused element (one per surface) carries the `Focused` state.
	let focus = focused.iter().collect::<HashSet<_>>();
	for (entity, mut map) in states.iter_mut() {
		let should = focus.contains(&entity);
		if should && !map.contains(&ElementState::Focused) {
			map.insert(ElementState::Focused);
		} else if !should && map.contains(&ElementState::Focused) {
			map.remove(&ElementState::Focused);
		}
	}
	// the focused entity may not have a state map yet; give it one.
	for entity in without_map.iter() {
		commands
			.entity(entity)
			.insert(ElementStateMap::with(ElementState::Focused));
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::Portal;
	use crate::prelude::SurfaceRef;

	/// Builds an [`App`] with the focus model wired up.
	fn app() -> App {
		let mut app = App::new();
		app.add_plugins(FocusPlugin);
		app
	}

	/// Clones the [`Value`] currently on `entity`.
	fn value_of(app: &App, entity: Entity) -> Value {
		app.world().entity(entity).get::<Value>().unwrap().clone()
	}

	/// Whether `entity` currently holds [`Focus`].
	fn is_focused(app: &App, entity: Entity) -> bool {
		app.world().entity(entity).contains::<Focus>()
	}

	#[beet_core::test]
	fn single_focus_invariant() {
		let mut app = app();
		let page = app.world_mut().spawn_empty().id();
		let first = app.world_mut().spawn((ChildOf(page), Focus)).id();
		let second = app.world_mut().spawn((ChildOf(page), Focus)).id();
		app.update(); // flush the queued on_add command
		app.world().entity(first).contains::<Focus>().xpect_false();
		app.world().entity(second).contains::<Focus>().xpect_true();
	}

	/// Two surfaces keep their own focused field (the per-surface single-focus
	/// invariant).
	#[beet_core::test]
	fn focus_is_per_surface() {
		let mut app = app();
		let window_a = app.world_mut().spawn_empty().id();
		let window_b = app.world_mut().spawn_empty().id();
		let field_a = app.world_mut().spawn((Focusable, Value::str(""))).id();
		let field_b = app.world_mut().spawn((Focusable, Value::str(""))).id();
		app.world_mut()
			.spawn(SurfaceRef(window_a))
			.add_child(field_a);
		app.world_mut()
			.spawn(SurfaceRef(window_b))
			.add_child(field_b);
		app.world_mut().entity_mut(field_a).insert(Focus);
		app.world_mut().entity_mut(field_b).insert(Focus);
		app.update();
		is_focused(&app, field_a).xpect_true();
		is_focused(&app, field_b).xpect_true();
	}

	/// Two pages built at once, neither bound to its surface yet, each keep
	/// their own focused field and the place a step of focus starts from.
	#[beet_core::test]
	fn focus_is_per_unbound_page() {
		let mut app = app();
		let [first, second] = [(); 2].map(|_| {
			let page = app.world_mut().spawn_empty().id();
			app.world_mut().spawn((ChildOf(page), FocusOnAdd)).id()
		});
		app.update();
		is_focused(&app, first).xpect_true();
		is_focused(&app, second).xpect_true();

		app.world_mut()
			.entity_mut(first)
			.remove::<Focus>()
			.insert(FocusStart);
		app.world_mut()
			.entity_mut(second)
			.remove::<Focus>()
			.insert(Focus);
		app.update();
		app.world().get::<FocusStart>(first).xpect_some();
	}

	/// A click focuses the innermost [`Focusable`] around it and none further
	/// out, whether they hold it as a child or show it by a [`Portal`].
	#[beet_core::test]
	fn click_focuses_the_innermost() {
		let mut app = app();
		let surface = app.world_mut().spawn_empty().id();
		let text = app.world_mut().spawn(Value::str("text")).id();
		let control = app.world_mut().spawn(Focusable).add_child(text).id();
		let words = app.world_mut().spawn(Value::str("words")).id();
		let page = app.world_mut().spawn_empty().add_child(words).id();
		let slot = app.world_mut().spawn(Portal::new(page)).id();
		let pane = app
			.world_mut()
			.spawn((Focusable, SurfaceRef(surface)))
			.add_children(&[control, slot])
			.id();
		app.update();
		let mut click = |target: Entity| {
			app.world_mut()
				.entity_mut(target)
				.trigger(PointerDown::new(surface));
			app.update();
			[control, pane].map(|entity| is_focused(&app, entity))
		};
		click(text).xpect_eq([true, false]);
		click(words).xpect_eq([false, true]);
	}

	/// A page shown in another is stepped through where it is shown, whichever
	/// was built first.
	#[cfg(feature = "serde")]
	#[beet_core::test]
	fn steps_through_a_page_where_it_is_shown() {
		let mut app = app();
		let surface = app.world_mut().spawn_empty().id();
		let within = app.world_mut().spawn(Focusable).id();
		let inner = app.world_mut().spawn_empty().add_child(within).id();
		let slot = app.world_mut().spawn(Portal::new(inner)).id();
		let [before, after] =
			[(); 2].map(|_| app.world_mut().spawn(Focusable).id());
		app.world_mut()
			.spawn(SurfaceRef(surface))
			.add_children(&[before, slot, after]);
		app.update();
		app.world_mut()
			.with_state::<(RenderTreeQuery, LayoutQuery), _>(
				|(tree, layouts)| {
					focusables_in_order(
						[after, within, before].into(),
						surface,
						&tree,
						&layouts,
					)
				},
			)
			.xpect_eq(vec![before, within, after]);
	}

	/// `<input>`/`<button>`/`<a>` infer [`Focusable`]; a `<span>` does not.
	#[beet_core::test]
	fn infers_focusable_from_tag() {
		let mut app = app();
		let input = app.world_mut().spawn(Element::new("input")).id();
		let span = app.world_mut().spawn(Element::new("span")).id();
		app.update();
		app.world()
			.entity(input)
			.contains::<Focusable>()
			.xpect_true();
		app.world()
			.entity(span)
			.contains::<Focusable>()
			.xpect_false();
	}

	/// Clicking a focusable focuses it.
	#[beet_core::test]
	fn click_focuses() {
		let mut app = app();
		let input = app.world_mut().spawn((Element::new("input"),)).id();
		app.update(); // infer Focusable
		let pointer = app.world_mut().spawn_empty().id();
		app.world_mut()
			.entity_mut(input)
			.trigger(PointerDown::new(pointer));
		app.update();
		is_focused(&app, input).xpect_true();
	}

	/// The focused entity carries the `Focused` state (for `:focus`), and it
	/// clears when focus moves away.
	#[beet_core::test]
	fn focus_sets_focused_state() {
		let mut app = app();
		let page = app.world_mut().spawn_empty().id();
		let a = app
			.world_mut()
			.spawn((ChildOf(page), Focusable, Focus))
			.id();
		let b = app.world_mut().spawn((ChildOf(page), Focusable)).id();
		app.update();
		app.world()
			.entity(a)
			.get::<ElementStateMap>()
			.is_some_and(|map| map.contains(&ElementState::Focused))
			.xpect_true();
		// move focus to b; a's Focused state clears, b's sets
		app.world_mut().entity_mut(b).insert(Focus);
		app.update();
		app.world()
			.entity(a)
			.get::<ElementStateMap>()
			.is_some_and(|map| map.contains(&ElementState::Focused))
			.xpect_false();
		app.world()
			.entity(b)
			.get::<ElementStateMap>()
			.is_some_and(|map| map.contains(&ElementState::Focused))
			.xpect_true();
	}

	/// A `:focus` rule resolves on the focused element (the `:focus-visible` style
	/// hook), changing its resolved style; clearing focus reverts it.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn focus_visible_style_applies() {
		use crate::prelude::*;
		use crate::style::*;
		let mut app = App::new();
		// RealtimeParsePlugin runs the style cascade (PostParseTree) each frame.
		app.add_plugins((
			MinimalPlugins,
			CharcellPlugin,
			RealtimeParsePlugin,
			FocusPlugin,
		));
		let ring = Color::srgb(0.1, 0.4, 0.9);
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				// `input:focus { border-color: <ring> }`, the focus-visible ring.
				Rule::new()
					.with_selector(Selector::AllOf(vec![
						Selector::tag("input"),
						Selector::state(ElementState::Focused),
					]))
					.with_value(style::properties::BorderColorProp, ring),
			]);
		let input = app
			.world_mut()
			.spawn((Element::new("input"), FlexBuffer::new(20)))
			.id();
		// settle: resolve the unfocused style (the focus ring rule does not apply)
		app.update();
		app.update();
		let border_top = |app: &App| {
			app.world()
				.get::<BoxStyle>(input)
				.and_then(|box_style| box_style.border_top)
		};
		let unfocused = border_top(&app);
		// focus it: a couple of frames let the Focused state propagate into the
		// cascade, so the `:focus` rule resolves and recolors the border.
		app.world_mut().entity_mut(input).insert(Focus);
		app.update();
		app.update();
		let focused = border_top(&app);
		focused.xpect_eq(Some(ring));
		(focused != unfocused).xpect_true();
	}

	/// The frame a key moves focus in is the frame showing it there, on a
	/// button by its ring and on a link by its fill: a resting runner has no
	/// next frame until the next key, which would act on what was never marked.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn a_step_is_painted_in_its_own_frame() {
		use crate::prelude::*;
		use crate::render::charcell::test_host::TestHost;
		let mut host = TestHost::new();
		host.app
			.install_types::<crate::style::material::MaterialStylePlugin>();
		host.spawn_content(rsx! {
			<div>
				<button class="btn">"one"</button>
				<a href="/two">"two"</a>
			</div>
		});
		host.step();
		host.step();
		host.frame_plain()
			.xpect_contains("one")
			.xnot()
			.xpect_contains("[");
		host.send_input(b"\t");
		host.step();
		host.frame_plain().xpect_contains("[");
		host.send_input(b"\t");
		host.step();
		host.frame_plain().xnot().xpect_contains("[");
		host.app
			.world_mut()
			.query_filtered::<&VisualStyle, With<Focus>>()
			.single(host.app.world())
			.unwrap()
			.background
			.xpect_some();
	}

	/// A step after the page was scrolled away from the focus lands in what
	/// it shows, from either end, rather than pulling it back.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn steps_to_what_is_in_view() {
		use crate::prelude::*;
		use crate::render::charcell::test_host::TestHost;
		use crate::style::Length;
		use crate::style::Overflow;
		let mut host = TestHost::new();
		let rows = (0..40)
			.map(
				|index| rsx! { <div><a href="/row">{format!("row {index}")}</a></div> },
			)
			.collect::<Vec<_>>();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([Rule::class("page")
				.with_value(style::properties::Height, Length::Rem(12.))
				.with_value(
					style::properties::OverflowYProp,
					Overflow::Scroll,
				)]);
		host.spawn_content(rsx! { <div class="page">{rows}</div> });
		host.step();
		let focused = |host: &mut TestHost| {
			let world = host.app.world_mut();
			let link = world
				.query_filtered::<Entity, With<Focus>>()
				.single(world)
				.unwrap();
			world.with_state::<ElementQuery, _>(|elements| {
				elements
					.get(link)
					.unwrap()
					.inner_text
					.unwrap()
					.1
					.to_string()
			})
		};
		let mut press = |keys: &[u8]| {
			host.send_input(keys);
			host.step();
			host.step();
			focused(&mut host)
		};
		press(b"\t").xpect_eq("row 0");
		// a page down shows the rows from the tenth, then a step is from there
		press(b"\x1b[6~").xpect_eq("row 0");
		press(b"\t").xpect_eq("row 10");
		press(b"\t").xpect_eq("row 11");
		press(b"\x1b[1~").xpect_eq("row 11");
		// back from beyond what is shown is to the last of it
		press(b"\x1b[4~").xpect_eq("row 11");
		press(b"\x1b[Z").xpect_eq("row 39");
	}

	/// [`FocusOnAdd`] focuses its element the moment it is added.
	#[beet_core::test]
	fn focus_on_add_focuses() {
		let mut app = app();
		let entity = app.world_mut().spawn(FocusOnAdd).id();
		// the on_add hook inserts Focus via a command, settled on the next update.
		app.update();
		is_focused(&app, entity).xpect_true();
	}

	/// [`SurfaceQuery`] resolves an element to its surface through an extra
	/// wrapper element between it and the [`SurfaceRef`] host: the walk follows
	/// `ChildOf` to the host regardless of depth.
	#[beet_core::test]
	fn surface_resolves_through_wrapper() {
		let mut app = app();
		let window = app.world_mut().spawn_empty().id();
		// host(SurfaceRef) > div wrapper > element, so the element is two hops
		// below the surface, not directly on it.
		let element = app.world_mut().spawn(Element::new("input")).id();
		let wrapper = app
			.world_mut()
			.spawn(Element::new("div"))
			.add_child(element)
			.id();
		app.world_mut().spawn(SurfaceRef(window)).add_child(wrapper);
		app.world_mut()
			.with_state::<SurfaceQuery, _>(|surfaces| {
				surfaces.surface_of(element)
			})
			.xpect_eq(Some(window));
	}

	/// [`ClearOnSubmit`] empties a plain form's `<input>`/`<textarea>` values on
	/// submit, no thread/composer involved, proving the marker is generic.
	#[cfg(feature = "template")]
	#[beet_core::test]
	fn clear_on_submit_empties_plain_form() {
		let mut app = app();
		// a bare form carrying ClearOnSubmit, with a filled input and textarea.
		let input = app
			.world_mut()
			.spawn((Element::new("input"), Value::str("typed")))
			.id();
		let area = app
			.world_mut()
			.spawn((Element::new("textarea"), Value::str("note")))
			.id();
		let form = app
			.world_mut()
			.spawn((Element::new("form"), ClearOnSubmit))
			.add_children(&[input, area])
			.id();
		app.update();

		// submitting the form clears both fields (the value is already gathered
		// into Submit before the observer fires).
		app.world_mut().trigger(Submit {
			form,
			values: Value::Null,
		});
		app.update();
		value_of(&app, input).xpect_eq(Value::str(""));
		value_of(&app, area).xpect_eq(Value::str(""));
	}

	/// [`ClearOnSubmit`] only touches a form that carries it: a submit on a form
	/// without the marker leaves its fields untouched.
	#[cfg(feature = "template")]
	#[beet_core::test]
	fn clear_on_submit_ignores_unmarked_form() {
		let mut app = app();
		let input = app
			.world_mut()
			.spawn((Element::new("input"), Value::str("typed")))
			.id();
		let form = app
			.world_mut()
			.spawn(Element::new("form"))
			.add_child(input)
			.id();
		app.update();
		app.world_mut().trigger(Submit {
			form,
			values: Value::Null,
		});
		app.update();
		value_of(&app, input).xpect_eq(Value::str("typed"));
	}
}
