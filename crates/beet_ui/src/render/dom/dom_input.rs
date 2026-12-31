//! The DOM input path: the document's events, delivered to the world as the
//! renderer-agnostic events the terminal bridge emits.
use super::*;
use crate::prelude::*;
use beet_core::exports::SendWrapper;
use beet_core::prelude::*;
// pin the agnostic pointer events to beet_ui's own: bevy's same-named picking
// events arrive through `beet_core::prelude` under `bevy_default`.
use crate::prelude::PointerOut;
use crate::prelude::PointerOver;
use std::rc::Rc;
use wasm_bindgen::JsCast;

/// Delivers the browser's input to the world through the events the widgets
/// already react to, so a page in the browser behaves as the same page does on
/// the terminal.
///
/// A mount root (an entity [`DomRenderer::mount`] bound to a document element
/// it did not paint, the twin of a terminal surface) installs one set of
/// delegated listeners on that element ([`DomListeners`]), and every frame
/// drains what they queued, in the order it fired:
///
/// - `click` is the activation: [`PointerDown`] then [`PointerUp`] on the
///   target's entity, the press and release the terminal's hit test fires. The
///   composed event rather than the pointer pair, so a native control the
///   keyboard activates (Enter on a `<button>`, Space on a checkbox) and a
///   programmatic `click()` reach the world exactly as a mouse does. A plain
///   click on an internal link (same origin, a path with no file extension,
///   no `target`, no `download`, no modifier key) has its page load prevented
///   as it is dispatched and activates under [`InWorldLink`], so the world's
///   navigator follows it with no page load; every other link keeps the
///   browser's behavior.
/// - `pointerover`/`pointerout` are [`PointerOver`]/[`PointerOut`].
/// - `input`/`change` on a control write its live value into the entity's
///   [`Value`], the direct write typing makes on the terminal, no change
///   flagged when the world already holds it. Native controls own text, caret
///   and IME, so no key ever reaches the world as text.
/// - `focusin`/`focusout` insert and remove [`Focus`]: the world mirrors the
///   document's focus, and moves it by [`RequestFocus`], or by painting what it
///   has focused already.
/// - In a table cell being typed in ([`CellEdit`]) `input` mirrors the text the
///   browser edits into its draft, and the keys it claims ([`CellIntents`]) end
///   or reset the line; its focus shows its source as it is dispatched, so the
///   first key is typed into it.
/// - Enter or Space on a focusable with no native activation (a tree row) is
///   the pointer pair, the twin of the terminal's Enter activation; its default
///   (Space scrolling the page) is prevented.
/// - A key an element claims an [`Intent`] by is that intent, its default
///   prevented, and pressed through the surface's [`Control`]s as a terminal's
///   key is.
/// - `submit` is prevented at dispatch and lands [`Submit`] with the form's
///   world values, however the document submitted it: a button's click, Enter
///   in a field, a page script's `requestSubmit(button)`. The mount root is
///   the pointer of a document submitting its own forms ([`NativeSubmit`]), so
///   a submit button's activation fires nothing of its own. A form no entity
///   painted, ie one a server island holds, is the browser's to send.
///
/// A mount root also takes what the page did before the world existed: the
/// element the document had focused takes [`Focus`], and the `click`s and
/// `submit`s the page's pre-boot script queued ([`PreBoot`]) are dispatched
/// through the same table against the nodes the mount just bound.
///
/// Composes the focus model, the hover state and the form behavior the
/// terminal composes, so the same observers serve both.
#[derive(Default)]
pub struct DomInputPlugin;

impl Plugin for DomInputPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(FocusPlugin, PointerStatePlugin)>()
			.add_observer(listen_on_mount)
			.add_observer(settle_left_cell)
			// the frame's first thing, so a control's write reaches its document
			// in this frame's sync pass rather than the next
			.add_systems(First, drain_dom_input)
			.configure_sets(PostUpdate, DomInputReadySet.after(DomRenderSet))
			.add_systems(
				PostUpdate,
				(
					focus_painted.in_set(DomInputReadySet),
					press_waiting_keys.after(DomInputReadySet),
				),
			);
		// a key is heard between frames, by what the last one painted, so its
		// claims are resolved again with the paint rather than the frame after
		#[cfg(all(feature = "style", feature = "serde"))]
		app.add_systems(
			PostUpdate,
			(
				crate::input::claims::resolve_claims,
				dom_intents::sync_key_intents,
			)
				.chain()
				.in_set(DomInputReadySet),
		);
		#[cfg(feature = "controls")]
		app.install_types::<FormPlugin>();
		#[cfg(all(
			feature = "views",
			feature = "style",
			feature = "surface_input"
		))]
		app.install_types::<DomViewPlugin>();
	}
}

/// The [`PostUpdate`] set giving what a frame painted the document's focus and
/// the keys it claims, for a first paint to order before: the browser delivers
/// input as the frame ends, and a key nothing painted claims yet is lost.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct DomInputReadySet;

/// The delegated listeners a mount root installs on its document element: one
/// queue for every event kind, so a frame drains them in the order they fired
/// (a checkbox's activation before the `change` reporting its new state).
#[derive(Component)]
pub(crate) struct DomListeners(SendWrapper<HtmlEventListener>);

impl DomListeners {
	/// Listen on `target` for everything the world maps, a key it takes having
	/// those behind it wait their turn.
	fn listen(target: web_sys::Element, turns: Rc<KeyTurns>) -> Self {
		HtmlEventListener::queue()
			.listen_filtered("click", target.clone(), |ev| {
				follow_in_world(ev);
				true
			})
			.listen("pointerover", target.clone())
			.listen("pointerout", target.clone())
			.listen("input", target.clone())
			.listen("change", target.clone())
			.listen_filtered("focusin", target.clone(), |ev| {
				if let Some(cell) = DomCell::of_event(ev) {
					cell.show_source();
				}
				// heard a frame on, it would undo where the world has gone since
				!DomNode::is_own_focus(ev)
			})
			.listen("focusout", target.clone())
			.listen_filtered("keydown", target.clone(), move |ev| {
				let is_taken = activates_without_native(ev)
					|| shortcut_pressed(ev)
					|| intent_pressed(ev);
				if is_taken {
					turns.take();
				}
				is_taken
			})
			.listen_filtered("submit", target, |ev| {
				// the world serves its own forms, the page never navigating
				let is_worlds = ev
					.target()
					.and_then(|form| form.dyn_into::<web_sys::Node>().ok())
					.is_some_and(|form| DomNode::painted_by(&form).is_some());
				if is_worlds {
					ev.prevent_default();
				}
				is_worlds
			})
			.xmap(SendWrapper::new)
			.xmap(Self)
	}

	/// The next queued event, if any.
	fn try_next(&mut self) -> Option<web_sys::Event> { self.0.try_next_event() }
}

/// The property a `click` the listener took from the browser carries, read
/// back as it is dispatched to the world.
const IN_WORLD_LINK: &str = "beetInWorldLink";

/// Within the browser's dispatch: a plain click on an internal link, judged
/// from the anchor alone, has its page load prevented and is marked to be
/// followed in world. A click a page script already prevented is left alone.
fn follow_in_world(ev: &web_sys::Event) {
	if ev.default_prevented() || !is_internal_link(ev) {
		return;
	}
	ev.prevent_default();
	js_sys::Reflect::set(ev, &IN_WORLD_LINK.into(), &true.into()).ok();
}

/// Whether `ev` is an unmodified primary click on an anchor the world painted
/// to another page of this origin: no `target` but `_self`, no `download`, a
/// path with no file extension, and not a fragment of the page already
/// shown. An anchor no entity owns (one a page script added) is the
/// browser's.
fn is_internal_link(ev: &web_sys::Event) -> bool {
	let Some(mouse) = ev.dyn_ref::<web_sys::MouseEvent>() else {
		return false;
	};
	if mouse.button() != 0
		|| mouse.ctrl_key()
		|| mouse.meta_key()
		|| mouse.shift_key()
		|| mouse.alt_key()
	{
		return false;
	}
	let Some(anchor) = ev
		.target()
		.and_then(|target| target.dyn_into::<web_sys::Element>().ok())
		.and_then(|element| element.closest("a[href]").ok().flatten())
		.and_then(|element| {
			element.dyn_into::<web_sys::HtmlAnchorElement>().ok()
		})
	else {
		return false;
	};
	let path = anchor.pathname();
	let file = path
		.rsplit('/')
		.next()
		.is_some_and(|segment| segment.contains('.'));
	let same_page = !anchor.hash().is_empty()
		&& path
			== document_ext::window()
				.location()
				.pathname()
				.unwrap_or_default()
		&& anchor.search()
			== document_ext::window()
				.location()
				.search()
				.unwrap_or_default();
	DomNode::painted_by(&anchor).is_some()
		&& matches!(anchor.target().as_str(), "" | "_self")
		&& !anchor.has_attribute("download")
		&& document_ext::origin().is_ok_and(|origin| anchor.origin() == origin)
		&& !file
		&& !same_page
}

/// Whether `element` takes a key as text, or activates by it, with no help of
/// the world's.
pub(super) fn owns_its_keys(element: &web_sys::Element) -> bool {
	element.matches(KeyShortcuts::OWNS_KEYS).unwrap_or_default()
		|| element
			.dyn_ref::<web_sys::HtmlElement>()
			.is_some_and(web_sys::HtmlElement::is_content_editable)
}

/// Whether a key event is the shortcut of an element of the page, the
/// browser's own action for it prevented.
#[cfg(feature = "style")]
fn shortcut_pressed(ev: &web_sys::Event) -> bool {
	let pressed = shortcut_claimant(ev).is_some();
	if pressed {
		ev.prevent_default();
	}
	pressed
}

/// With no style system no element claims a shortcut.
#[cfg(not(feature = "style"))]
fn shortcut_pressed(_ev: &web_sys::Event) -> bool { false }

/// Whether a key event is one an element of the page claims an intent by, the
/// browser's own action for it prevented.
fn intent_pressed(ev: &web_sys::Event) -> bool {
	#[cfg(all(feature = "style", feature = "serde"))]
	if dom_intents::key_claimant(ev).is_some() {
		ev.prevent_default();
		return true;
	}
	let _ = ev;
	false
}

/// The first element of the page whose [`KeyShortcuts::ATTRIBUTE`] names the
/// key pressed, `None` where the key is a native control's own, ie Enter on a
/// focused button, which the browser activates.
#[cfg(feature = "style")]
fn shortcut_claimant(ev: &web_sys::Event) -> Option<web_sys::Element> {
	let key = ev.dyn_ref::<web_sys::KeyboardEvent>()?;
	let target = ev.target()?.dyn_into::<web_sys::Element>().ok()?;
	if owns_its_keys(&target) {
		return None;
	}
	let held = [
		("Control", key.ctrl_key()),
		("Alt", key.alt_key()),
		("Shift", key.shift_key()),
		("Meta", key.meta_key()),
	]
	.into_iter()
	.filter_map(|(name, held)| held.then_some(name))
	.collect::<Vec<_>>();
	let claimants = target
		.owner_document()?
		.query_selector_all(&format!("[{}]", KeyShortcuts::ATTRIBUTE))
		.ok()?;
	(0..claimants.length())
		.filter_map(|i| claimants.item(i))
		.filter_map(|node| node.dyn_into::<web_sys::Element>().ok())
		.find(|element| {
			element.get_attribute(KeyShortcuts::ATTRIBUTE).is_some_and(
				|names| KeyShortcuts::names(&names, &key.key(), &held),
			)
		})
}

/// Whether a key event is Enter or Space on a focusable the browser does not
/// activate itself, the one case the world activates; its default is prevented
/// so Space never scrolls the page under a row.
fn activates_without_native(ev: &web_sys::Event) -> bool {
	let Some(key) = ev.dyn_ref::<web_sys::KeyboardEvent>() else {
		return false;
	};
	if !matches!(key.key().as_str(), "Enter" | " ") {
		return false;
	}
	let native = ev
		.target()
		.and_then(|target| target.dyn_into::<web_sys::Element>().ok())
		.is_none_or(|element| owns_its_keys(&element));
	if native {
		return false;
	}
	ev.prevent_default();
	true
}

/// Observer: a mount root, bound to a document element it did not paint (a
/// `<body>` entity paints as its own), listens for the page's input there,
/// then takes what happened before it could: the document's focus, and the
/// page's pre-boot queue.
fn listen_on_mount(
	ev: On<Insert<DomNode>>,
	roots: Query<&DomNode, (Without<Element>, Without<DomListeners>)>,
	mut commands: Commands,
) {
	let Ok(DomNode::Document(element)) = roots.get(ev.entity) else {
		return;
	};
	let root = ev.entity;
	let turns = DomKeyTurns::listen(element);
	commands.entity(root).insert((
		DomListeners::listen((**element).clone(), turns.turns().clone()),
		turns,
	));
	#[cfg(feature = "template")]
	commands.entity(root).insert(NativeSubmit);
	commands.queue(move |world: &mut World| replay_pre_boot(world, root));
}

/// What the page did before the world existed, now that the mount has bound
/// its nodes: the focused element's entity takes [`Focus`], since its
/// `focusin` fired with nobody listening, and every queued `click` and
/// `submit` ([`PreBoot`]) is dispatched as if it had just fired. A click on
/// a control that toggles on click is not replayed: its `checked` already
/// changed, and adoption read it. A queued key waits its turn, pressed again at
/// what the frame paints.
fn replay_pre_boot(world: &mut World, root: Entity) {
	// an element another world of the page painted names an entity of that one
	if let Some(element) = document_ext::document().active_element()
		&& let Some(focused) = DomNode::entity_of(&element)
		&& world
			.get::<DomNode>(focused)
			.is_some_and(|node| node.get().contains(Some(&element)))
	{
		world.entity_mut(focused).insert(Focus);
	}
	for ev in PreBoot::take_queue() {
		if let Some(key) = ev.dyn_ref::<web_sys::KeyboardEvent>() {
			if let Some(turns) = world.get::<DomKeyTurns>(root) {
				turns.turns().wait(key.clone());
			}
			continue;
		}
		let toggled = ev.type_() == "click"
			&& ev
				.target()
				.and_then(|target| {
					target.dyn_into::<web_sys::HtmlInputElement>().ok()
				})
				.is_some_and(|input| LiveValue::toggles_on_click(&input));
		if !toggled {
			dispatch(world, root, &ev);
		}
	}
}

/// On what a [`RequestFocus`] gave [`Focus`] while its element could take none
/// of the document's, being unpainted or not shown, until it does.
#[derive(Debug, Default, Clone, Copy, Component)]
pub(crate) struct AwaitsFocus;

/// System: what took [`Focus`] before it was painted or shown, ie a pane opened
/// and focused at once, takes the document's as it is.
fn focus_painted(
	painted: Populated<
		(Entity, &DomNode),
		(With<Focus>, Or<(Changed<DomNode>, With<AwaitsFocus>)>),
	>,
	mut commands: Commands,
) {
	for (entity, node) in painted.iter() {
		if node.is_active() || node.focus() {
			commands.entity(entity).try_remove::<AwaitsFocus>();
		}
	}
}

/// System: every event the mount roots queued since the last frame, dispatched
/// in order. Exclusive, so each lands before the next is read: the activation
/// a checkbox's `change` follows has toggled the world by the time the change
/// writes what the document holds.
pub(super) fn drain_dom_input(world: &mut World) {
	let roots: Vec<Entity> = world
		.query_filtered::<Entity, With<DomListeners>>()
		.iter(world)
		.collect();
	for root in roots {
		while let Some(ev) = world
			.get_mut::<DomListeners>(root)
			.and_then(|mut listeners| listeners.try_next())
		{
			dispatch(world, root, &ev);
		}
	}
}

/// One event onto the entity its target paints: the mount root stands in as
/// the pointer, as the terminal surface does.
fn dispatch(world: &mut World, root: Entity, ev: &web_sys::Event) {
	// a shortcut activates its claimant, wherever the key was pressed
	#[cfg(feature = "style")]
	if ev.type_() == "keydown"
		&& let Some(claimant) = shortcut_claimant(ev)
			.and_then(|element| DomNode::entity_of(&element))
			.filter(|claimant| world.get_entity(*claimant).is_ok())
	{
		return activate(world, root, claimant);
	}
	#[cfg(all(feature = "style", feature = "serde"))]
	if ev.type_() == "keydown"
		&& let Some(claimant) = dom_intents::key_claimant(ev)
			.and_then(|element| DomNode::entity_of(&element))
			.filter(|claimant| world.get_entity(*claimant).is_ok())
	{
		return dom_intents::press_key_intent(world, claimant, ev);
	}
	let Some(target) = ev
		.target()
		.and_then(|target| target.dyn_into::<web_sys::Node>().ok())
		.and_then(|node| DomNode::entity_of(&node))
		.filter(|target| world.get_entity(*target).is_ok())
	else {
		return;
	};
	match ev.type_().as_str() {
		"click"
			if js_sys::Reflect::get(ev, &IN_WORLD_LINK.into())
				.is_ok_and(|mark| mark.is_truthy()) =>
		{
			world.entity_mut(root).insert(InWorldLink);
			activate(world, root, target);
			if let Ok(mut root) = world.get_entity_mut(root) {
				root.remove::<InWorldLink>();
			}
		}
		"click" | "keydown" => activate(world, root, target),
		"pointerover" => {
			world.entity_mut(target).trigger(PointerOver::new(root));
		}
		"pointerout" => {
			world.entity_mut(target).trigger(PointerOut::new(root));
		}
		"input" | "change" => write_control_value(world, target, ev),
		"focusin" => {
			world.entity_mut(target).insert(Focus);
		}
		// one with the document's focus again left it only on the way back
		"focusout"
			if !world
				.get::<DomNode>(target)
				.is_some_and(DomNode::is_active) =>
		{
			world.entity_mut(target).remove::<Focus>();
		}
		#[cfg(feature = "template")]
		"submit" => {
			// the button pressed, whose name and value the form carries
			let submitter = ev
				.dyn_ref::<web_sys::SubmitEvent>()
				.and_then(web_sys::SubmitEvent::submitter)
				.and_then(|submitter| {
					DomNode::entity_of(
						submitter.unchecked_ref::<web_sys::Node>(),
					)
				});
			submit(world, target, submitter)
		}
		_ => {}
	}
}

/// The pointer pair on `target`: a click, or Enter/Space on a focusable the
/// browser does not activate.
///
/// The records are synced first, so a press read in the frame of the typing
/// before it acts on what that typing wrote, ie a create button reading the
/// name typed beside it, as on the terminal, where each key is a frame of its
/// own. What the press queued (a focus moving, the blur that releases a held
/// write) is flushed before the release, as the terminal's queued pair is
/// applied, so a release's handler on either surface reads the same world.
fn activate(world: &mut World, root: Entity, target: Entity) {
	RecordSync::settle(world);
	world.entity_mut(target).trigger(PointerDown::new(root));
	world.flush();
	// the press may have taken the target with it
	if world.get_entity(target).is_ok() {
		world.entity_mut(target).trigger(PointerUp::new(root));
	}
}

/// An `input`/`change`: the control's live value into its entity's [`Value`],
/// or a table cell's into its draft.
fn write_control_value(world: &mut World, target: Entity, ev: &web_sys::Event) {
	if let Some(cell) = DomCell::of_event(ev) {
		cell.mirror(world, target);
	} else if let Some(live) =
		ev.target().and_then(|target| LiveValue::read(&target))
	{
		live.write(world, target);
	}
}

/// A `submit`, its navigation already prevented at dispatch: [`Submit`] with
/// the form's world values and its `submitter`'s, whatever submitted it,
/// since the document owns its forms' submission ([`NativeSubmit`]).
#[cfg(feature = "template")]
fn submit(world: &mut World, form: Entity, submitter: Option<Entity>) {
	world
		.run_system_cached_with(
			|In((form, submitter)): In<(Entity, Option<Entity>)>,
			 elements: ElementQuery,
			 values: Query<&Value>,
			 mut commands: Commands| {
				crate::widgets::trigger_form_submit(
					form,
					submitter,
					&elements,
					&values,
					&mut commands,
				);
			},
			(form, submitter),
		)
		.ok();
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use wasm_bindgen::JsCast;

	/// The pointer events an entity observer saw: the kind, the original
	/// target (the event's `target` follows the propagation) and the pointer.
	#[derive(Default, Resource)]
	struct Hits(Vec<(&'static str, Entity, Entity)>);

	/// Record the pointer pair reaching `entity`.
	fn record_hits(app: &mut App, entity: Entity) {
		app.init_resource::<Hits>();
		app.world_mut()
			.entity_mut(entity)
			.observe(|ev: On<PointerDown>, mut hits: ResMut<Hits>| {
				hits.0
					.push(("down", ev.original_event_target(), ev.pointer));
			})
			.observe(|ev: On<PointerUp>, mut hits: ResMut<Hits>| {
				hits.0.push(("up", ev.original_event_target(), ev.pointer));
			});
	}

	fn hits(app: &App) -> Vec<(&'static str, Entity, Entity)> {
		app.world().resource::<Hits>().0.clone()
	}

	/// A click is the pointer pair on the entity under it, propagating to
	/// the button an observer sits on, the mount root standing in as the
	/// pointer.
	#[beet_core::test(browser)]
	fn a_click_reaches_pointer_up_through_a_nested_target() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <button><span>"go"</span></button> });
		paint(&mut app, host);
		let button = element(app.world_mut(), "button");
		let span = element(app.world_mut(), "span");
		record_hits(&mut app, button);
		html_element(app.world(), span).click();
		app.update();
		hits(&app).xpect_eq(vec![("down", span, host), ("up", span, host)]);
	}

	/// Typing into a control writes its value into the world, the document
	/// takes it in the same frame's sync, and the bound text follows on the
	/// next pass while the control itself, already holding the text, keeps
	/// its caret.
	#[beet_core::test(browser)]
	fn input_writes_the_value_and_the_bound_text_repaints() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<TextField field={FieldRef::new("name")}/>
			<p>{(Value::default(), FieldRef::new("name"))}</p>
		});
		set_document(&mut app, host, value!({ "name": "pete" }));
		app.update();
		let target = paint(&mut app, host);
		let input = element(app.world_mut(), "input");
		let input = html_element(app.world(), input)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		// the user typed: the control holds the text before its event fires
		input.set_value("peter");
		input.set_selection_range(5, 5).unwrap();
		fire(&input, &bubbling("input"));
		app.update();
		field(app.world(), host, "name").xpect_eq(Value::str("peter"));
		app.update();
		target
			.query_selector("p")
			.unwrap()
			.unwrap()
			.text_content()
			.unwrap()
			.xpect_eq("peter");
		input.selection_start().unwrap().xpect_eq(Some(5));
	}

	/// A guest's task text is inert when another member's page shows it: a
	/// bound field reaches an input's value and a text node, never parsed as
	/// html, on the live DOM and the string sink alike.
	#[beet_core::test(browser)]
	fn a_bound_field_is_never_parsed_as_markup() {
		// what a guest could store in a task's `title`
		for payload in [
			r#""><script>globalThis.__xss=1</script>"#,
			r#"" onfocus="globalThis.__xss=1" autofocus=""#,
			r#"<img src=x onerror="globalThis.__xss=1">"#,
			r#"</p><script>globalThis.__xss=1</script>"#,
		] {
			// the task list's own bindings: a field in an input's value and
			// in text
			let page = || {
				rsx! {
					<TextField field={FieldRef::new("title")}/>
					<p>{(Value::default(), FieldRef::new("title"))}</p>
				}
			};
			// the live DOM renderer, which sets attributes through the dom api
			let mut app = dom_app();
			let host = build(&mut app, page());
			set_document(&mut app, host, value!({ "title": payload }));
			app.update();
			let live = paint(&mut app, host);
			app.update();
			// the string sink, parsed by the browser as a served page is
			let mut ssr = dom_app();
			let ssr_host = build(&mut ssr, page());
			set_document(&mut ssr, ssr_host, value!({ "title": payload }));
			ssr.update();
			let served = serve(&mut ssr, ssr_host);

			for shown in [&live, &served] {
				// nothing the guest wrote became an element
				shown.query_selector("script").unwrap().xpect_none();
				shown.query_selector("img").unwrap().xpect_none();
				// it is the input's literal value, not markup
				shown
					.query_selector("input")
					.unwrap()
					.unwrap()
					.dyn_into::<web_sys::HtmlInputElement>()
					.unwrap()
					.value()
					.xpect_eq(payload);
				// and the literal text of the paragraph
				shown
					.query_selector("p")
					.unwrap()
					.unwrap()
					.text_content()
					.unwrap()
					.xpect_eq(payload);
			}
		}
	}

	/// REGRESSION: a click drained in the frame of the typing before it read
	/// the record before that typing's write-back, so the scene editor's
	/// create button named its document from a partly typed path.
	#[beet_core::test(browser)]
	fn a_click_reads_the_typing_before_it() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<TextField field={FieldRef::new("name")}/>
			<button>"go"</button>
		});
		set_document(&mut app, host, value!({ "name": "" }));
		app.update();
		paint(&mut app, host);
		let button = element(app.world_mut(), "button");
		app.init_resource::<Pressed>();
		app.world_mut().entity_mut(button).observe(
			move |_: On<PointerUp>,
			      records: Query<&Record>,
			      mut pressed: ResMut<Pressed>| {
				pressed.0 = records
					.get(host)
					.unwrap()
					.read_field::<Value>(&FieldPath::parse("name"))
					.unwrap_or_default();
			},
		);
		let input = element(app.world_mut(), "input");
		let input = html_element(app.world(), input)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		input.set_value("notes.md");
		fire(&input, &bubbling("input"));
		html_element(app.world(), button).click();
		app.update();
		app.world()
			.resource::<Pressed>()
			.0
			.clone()
			.xpect_eq(Value::str("notes.md"));
	}

	/// The field a press read, in [`a_click_reads_the_typing_before_it`].
	#[derive(Default, Resource)]
	struct Pressed(Value);

	/// A number field keeps its kind: a parseable edit lands as a number, an
	/// unparseable one (mid-edit) leaves the world's number alone.
	#[beet_core::test(browser)]
	fn a_number_field_keeps_its_kind() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<NumberField field={FieldRef::new("count")}/>
		});
		set_document(&mut app, host, value!({ "count": 5 }));
		app.update();
		paint(&mut app, host);
		let input = element(app.world_mut(), "input");
		let input = html_element(app.world(), input)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		input.set_value("53");
		fire(&input, &bubbling("input"));
		app.update();
		field(app.world(), host, "count").xpect_eq(Value::Int(53));
		// a browser reports an unparseable number field as empty
		input.set_value("");
		fire(&input, &bubbling("input"));
		app.update();
		field(app.world(), host, "count").xpect_eq(Value::Int(53));
	}

	/// A slider keeps its kind as a number field does: a drag reports text,
	/// which lands as the integer the field holds, and the world's value
	/// moves the browser's thumb.
	#[beet_core::test(browser)]
	fn a_slider_round_trips_its_number() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<Slider field={FieldRef::new("gap")} max=10.0/>
		});
		set_document(&mut app, host, value!({ "gap": 3 }));
		app.update();
		paint(&mut app, host);
		let slider = element(app.world_mut(), "input");
		let input = html_element(app.world(), slider)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		input.value().xpect_eq("3");
		input.set_value("7");
		fire(&input, &bubbling("input"));
		app.update();
		field(app.world(), host, "gap").xpect_eq(Value::Int(7));
		set_document(&mut app, host, value!({ "gap": 5 }));
		app.update();
		app.update();
		input.value().xpect_eq("5");
	}

	/// A color field's picker shows the `Color` the world holds as its hex,
	/// and a pick lands as a `Color`.
	#[beet_core::test(browser)]
	fn a_color_field_round_trips_its_color() {
		let color = |color: Color| Value::from_serde(color).unwrap();
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<ColorField field={FieldRef::new("primary")}/>
		});
		set_document(
			&mut app,
			host,
			value!({ "primary": color(Color::srgb_u8(0, 108, 79)) }),
		);
		app.update();
		app.update();
		paint(&mut app, host);
		let picker = element(app.world_mut(), "input");
		let input = html_element(app.world(), picker)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		input.value().xpect_eq("#006c4f");
		input.set_value("#ff0000");
		fire(&input, &bubbling("input"));
		app.update();
		field(app.world(), host, "primary")
			.xpect_eq(color(Color::srgb_u8(255, 0, 0)));
	}

	/// A checkbox click toggles once: the activation flips the world, and
	/// the `change` that follows reports the state the world already holds.
	#[beet_core::test(browser)]
	fn a_checkbox_click_toggles_once() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<Checkbox field={FieldRef::new("done")}/>
		});
		set_document(&mut app, host, value!({ "done": false }));
		app.update();
		app.update();
		paint(&mut app, host);
		let checkbox = element(app.world_mut(), "input");
		let input = html_element(app.world(), checkbox)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		input.click();
		app.update();
		input.checked().xpect_true();
		field(app.world(), host, "done").xpect_eq(Value::Bool(true));
		input.click();
		app.update();
		input.checked().xpect_false();
		field(app.world(), host, "done").xpect_eq(Value::Bool(false));
	}

	/// The world mirrors the document's focus: focusing a row inserts
	/// [`Focus`], blurring it removes it.
	#[beet_core::test(browser)]
	fn focusin_inserts_focus_and_focusout_removes_it() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<div tabindex="0">"row"</div>
			<TextField field={FieldRef::new("name")}/>
		});
		paint(&mut app, host);
		let row = element(app.world_mut(), "div");
		let input = element(app.world_mut(), "input");
		let row_node = html_element(app.world(), row);
		row_node.focus().unwrap();
		app.update();
		app.world().entity(row).contains::<Focus>().xpect_true();
		// focus moving on: the row loses it, the field takes it
		html_element(app.world(), input).focus().unwrap();
		app.update();
		app.world().entity(row).contains::<Focus>().xpect_false();
		app.world().entity(input).contains::<Focus>().xpect_true();
		html_element(app.world(), input).blur().unwrap();
		app.update();
		app.world().entity(input).contains::<Focus>().xpect_false();
	}

	/// What is focused before it is painted has the document's focus once it is,
	/// and a later request moves it.
	#[beet_core::test(browser)]
	fn focus_ahead_of_its_paint_is_the_documents() {
		// the cases share one document, and one before may leave its focus
		if let Some(left) = document_ext::document()
			.active_element()
			.and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
		{
			left.blur().unwrap();
		}
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<section>"pane"</section>
			<button>"go"</button>
		});
		let section = element(app.world_mut(), "section");
		let button = element(app.world_mut(), "button");
		app.world_mut().trigger(RequestFocus { entity: section });
		paint(&mut app, host);
		let focused = || {
			document_ext::document()
				.active_element()
				.and_then(|element| DomNode::entity_of(&element))
		};
		focused().xpect_eq(Some(section));
		app.world_mut().trigger(RequestFocus { entity: button });
		focused().xpect_eq(Some(button));
		html_element(app.world(), button).blur().unwrap();
	}

	/// What is focused in the frame it is shown again has the document's focus
	/// once that is painted, though a hidden element takes none.
	///
	/// REGRESSION: a closed pane shown again left its page's focus on nothing,
	/// and a page a link led to took it back from the view within it, the
	/// document telling of the page's focus a frame after the view was asked.
	#[beet_core::test(browser)]
	fn focus_ahead_of_its_showing_is_the_documents() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<button>"page"</button>
			<section hidden=true>"pane"</section>
		});
		paint(&mut app, host);
		let section = element(app.world_mut(), "section");
		let node = html_element(app.world(), section);
		let page = element(app.world_mut(), "button");
		app.world_mut().trigger(RequestFocus { entity: page });
		app.world_mut().flush();
		app.world_mut().trigger(RequestFocus { entity: section });
		app.world_mut().flush();
		app.world().entity(section).contains::<Focus>().xpect_true();
		let is_active = || {
			document_ext::document()
				.active_element()
				.and_then(|element| DomNode::entity_of(&element))
				== Some(section)
		};
		app.update();
		is_active().xpect_false();
		app.world().entity(section).contains::<Focus>().xpect_true();
		node.set_hidden(false);
		app.update();
		is_active().xpect_true();
		app.world()
			.entity(section)
			.contains::<AwaitsFocus>()
			.xpect_false();
		node.blur().unwrap();
	}

	/// A `Blur` control holds what is typed into it and lands it on
	/// `focusout`, and the browser's ordering puts that `focusout` before the
	/// `click` that took the focus: a real click on a button reads the
	/// document with the blurred edit already in it.
	#[beet_core::test(browser)]
	fn a_focusout_lands_the_held_edit_before_the_click() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<NumberField field={FieldRef::new("count")} write={WritePolicy::Blur}/>
			<button>"act"</button>
		});
		set_document(&mut app, host, value!({ "count": 1 }));
		app.update();
		paint(&mut app, host);
		let button = element(app.world_mut(), "button");
		let seen = Store::new(Value::Null);
		let read = seen.clone();
		app.world_mut().entity_mut(button).observe(
			move |ev: On<PointerUp>, mut docs: RecordQuery| -> Result {
				read.set(
					docs.field_value(ev.event_target(), &FieldRef::default())?,
				);
				OK
			},
		);
		let input = element(app.world_mut(), "input");
		let node = html_element(app.world(), input)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		node.focus().unwrap();
		node.set_value("2");
		fire(&node, &bubbling("input"));
		app.update();
		// held: the world's control has it, the document does not
		app.world()
			.entity(input)
			.get::<Value>()
			.cloned()
			.xpect_eq(Some(Value::Int(2)));
		field(app.world(), host, "count").xpect_eq(Value::Int(1));
		// a pointer's press moves the focus before its click; a synthetic
		// `click()` moves nothing, so the focus is moved as the press would
		let button_node = html_element(app.world(), button);
		button_node.focus().unwrap();
		button_node.click();
		app.update();
		seen.get().xpect_eq(value!({ "count": 2 }));
		field(app.world(), host, "count").xpect_eq(Value::Int(2));
	}

	/// Enter or Space on a focusable the browser does not activate fires the
	/// pointer pair and is prevented; a native control keeps its keys, and
	/// any other key is left alone.
	#[beet_core::test(browser)]
	fn enter_on_a_focused_row_fires_the_pointer_pair() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<div tabindex="0">"row"</div>
			<button>"go"</button>
		});
		paint(&mut app, host);
		let row = element(app.world_mut(), "div");
		let button = element(app.world_mut(), "button");
		record_hits(&mut app, row);
		record_hits(&mut app, button);
		let row_node = html_element(app.world(), row);
		// the browser clicks a button on Enter itself
		fire(&html_element(app.world(), button), &keydown("Enter"))
			.xpect_true();
		fire(&row_node, &keydown("a")).xpect_true();
		row_node.focus().unwrap();
		fire(&row_node, &keydown("Enter")).xpect_false();
		fire(&row_node, &keydown(" ")).xpect_false();
		// the second in its turn, then what it pressed
		app.update();
		app.update();
		hits(&app).xpect_eq(vec![
			("down", row, host),
			("up", row, host),
			("down", row, host),
			("up", row, host),
		]);
		row_node.blur().unwrap();
	}

	crate::intent!(
		/// Asked of the element claiming it.
		Asked,
		"test-asked-in-page"
	);

	/// A key held with ctrl in a text control is its claimant's where one is
	/// around the control, the browser's own action prevented, and the
	/// browser's where the claimant is elsewhere on the page.
	#[beet_core::test(browser)]
	fn a_claim_around_a_control_prevents_the_native_action() {
		let mut app = dom_app();
		app.install_types::<(
			crate::style::material::MaterialStylePlugin,
			Asked,
		)>()
		.init_resource::<Pressed>()
		.add_observer(|ev: On<IntentEdge>, mut pressed: ResMut<Pressed>| {
			if ev.pressed && ev.is::<Asked>() {
				pressed.0 = Value::Bool(true);
			}
		});
		let mut claim = InlineTokens::default();
		claim
			.insert_value(Asked, Binding::parse("Control+KeyZ").unwrap())
			.unwrap();
		let host = build(&mut app, rsx! {
			<div>
				<textarea></textarea>
				<div {claim}><input type="text"/></div>
			</div>
		});
		let page = element(app.world_mut(), "div");
		app.world_mut().entity_mut(page).insert(SurfaceRef(host));
		paint(&mut app, host);
		app.update();
		let node = |app: &mut App, tag: &str| {
			let entity = element(app.world_mut(), tag);
			html_element(app.world(), entity)
		};
		let outside = node(&mut app, "textarea");
		fire(&outside, &ctrl_keydown("z", false)).xpect_true();
		app.update();
		app.world()
			.resource::<Pressed>()
			.0
			.clone()
			.xpect_eq(Value::Null);
		let inside = node(&mut app, "input");
		// more held than the claim names is another key
		fire(&inside, &ctrl_keydown("Z", true)).xpect_true();
		fire(&inside, &ctrl_keydown("z", false)).xpect_false();
		app.update();
		app.world()
			.resource::<Pressed>()
			.0
			.clone()
			.xpect_eq(Value::Bool(true));
	}

	/// A claimed key pressed outside any control activates its claimant, and
	/// one pressed on a focused button is the browser's.
	#[beet_core::test(browser)]
	fn a_shortcut_activates_its_claimant() {
		let mut app = dom_app();
		app.install_types::<crate::style::material::MaterialStylePlugin>();
		app.init_resource::<Pressed>();
		let claim = InlineTokens::default()
			.with(Activate, SecondaryInput)
			.unwrap();
		let host = build(&mut app, rsx! {
			<div><p>"text"</p><button {claim}>"Less"</button></div>
		});
		paint(&mut app, host);
		let button = element(app.world_mut(), "button");
		app.world_mut().entity_mut(button).observe(
			|_: On<PointerUp>, mut pressed: ResMut<Pressed>| {
				pressed.0 = Value::Bool(true);
			},
		);
		let button_node = html_element(app.world(), button);
		button_node
			.get_attribute(KeyShortcuts::ATTRIBUTE)
			.xpect_eq(Some("Shift+Enter".to_string()));
		let shift_enter = || {
			let init = web_sys::KeyboardEventInit::new();
			init.set_bubbles(true);
			init.set_cancelable(true);
			init.set_key("Enter");
			init.set_shift_key(true);
			web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(
				"keydown", &init,
			)
			.unwrap()
		};
		// the button's own key is the browser's, its native action kept
		fire(&button_node, &shift_enter()).xpect_true();
		app.update();
		app.world().resource::<Pressed>().0.xpect_eq(Value::Null);
		// pressed on the page it is the button's, the native action prevented
		let text = element(app.world_mut(), "p");
		fire(&html_element(app.world(), text), &shift_enter()).xpect_false();
		app.update();
		app.world()
			.resource::<Pressed>()
			.0
			.xpect_eq(Value::Bool(true));
	}

	/// Hovering marks the element and its ancestors, leaving clears them.
	#[beet_core::test(browser)]
	fn pointer_over_marks_the_hovered_chain() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <div><span>"x"</span></div> });
		paint(&mut app, host);
		let div = element(app.world_mut(), "div");
		let span = element(app.world_mut(), "span");
		let hovered = |app: &App, entity: Entity| {
			app.world()
				.get::<ElementStateMap>(entity)
				.is_some_and(|states| states.contains(&ElementState::Hovered))
		};
		fire(&html_element(app.world(), span), &bubbling("pointerover"));
		app.update();
		hovered(&app, span).xpect_true();
		hovered(&app, div).xpect_true();
		fire(&html_element(app.world(), span), &bubbling("pointerout"));
		app.update();
		hovered(&app, span).xpect_false();
		hovered(&app, div).xpect_false();
	}

	/// A click before the world existed replays onto the entity the mount
	/// bound its target to, through the same table; a checkbox the browser
	/// ticked itself is read rather than replayed, so it toggles once; and
	/// the queue is gone once the world's own listeners have taken over.
	#[beet_core::test(browser)]
	fn a_pre_boot_click_replays_after_adoption() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<button><span>"go"</span></button>
			<Checkbox field={FieldRef::new("done")}/>
		});
		set_document(&mut app, host, value!({ "done": false }));
		app.update();
		app.update();
		let target = serve(&mut app, host);
		install_pre_boot();
		let span = target
			.query_selector("span")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlElement>()
			.unwrap();
		let checkbox = target
			.query_selector("input")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		span.click();
		checkbox.click();
		checkbox.checked().xpect_true();
		let button = element(app.world_mut(), "button");
		record_hits(&mut app, button);
		adopt(&mut app, host, &target);
		let span_entity = element(app.world_mut(), "span");
		hits(&app).xpect_eq(vec![
			("down", span_entity, host),
			("up", span_entity, host),
		]);
		field(app.world(), host, "done").xpect_eq(Value::Bool(true));
		checkbox.checked().xpect_true();
		js_sys::Reflect::has(&js_sys::global(), &PreBoot::GLOBAL.into())
			.unwrap()
			.xpect_false();
		// the world's listeners from here: one click, one pair
		span.click();
		app.update();
		hits(&app).len().xpect_eq(4);
	}

	/// The element the document focused before the world existed carries
	/// [`Focus`] once the mount has bound it.
	#[beet_core::test(browser)]
	fn a_pre_boot_focus_is_mirrored() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <div tabindex="0">"row"</div> });
		let target = serve(&mut app, host);
		let row = target
			.query_selector("div")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlElement>()
			.unwrap();
		row.focus().unwrap();
		adopt(&mut app, host, &target);
		let row_entity = element(app.world_mut(), "div");
		app.world()
			.entity(row_entity)
			.contains::<Focus>()
			.xpect_true();
		row.blur().unwrap();
	}

	/// The [`Submit`]s an observer saw, each with the form's values.
	#[derive(Default, Resource)]
	struct Submits(Vec<Value>);

	/// A submit is prevented and lands [`Submit`] with the form's world
	/// values however the document submitted it, a page script's
	/// `requestSubmit(button)` included, a click landing it once, and the page
	/// never navigates.
	#[beet_core::test(browser)]
	fn submit_is_prevented_and_lands_submit_with_the_forms_values() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<Form>
				<TextField name="who" field={FieldRef::new("who")}/>
				<Checkbox name="done" field={FieldRef::new("done")}/>
				<Button>"Send"</Button>
			</Form>
		});
		set_document(&mut app, host, value!({ "who": "pete", "done": true }));
		app.update();
		app.update();
		paint(&mut app, host);
		app.init_resource::<Submits>();
		app.world_mut().add_observer(
			|ev: On<Submit>, mut submits: ResMut<Submits>| {
				submits.0.push(ev.values.clone());
			},
		);
		let form = element(app.world_mut(), "form");
		let form = html_element(app.world(), form);
		let button = element(app.world_mut(), "button");
		let button = html_element(app.world(), button);
		// the form submitted itself: prevented, served by the world
		fire(&form, &submit(None)).xpect_false();
		app.update();
		app.world()
			.resource::<Submits>()
			.0
			.clone()
			.xpect_eq(vec![value!({ "who": "pete", "done": true })]);
		// a page script's `requestSubmit(button)` names the button, and no
		// click came before it
		form.unchecked_ref::<web_sys::HtmlFormElement>()
			.request_submit_with_submitter(Some(&button))
			.unwrap();
		app.update();
		app.world().resource::<Submits>().0.len().xpect_eq(2);
		// the real thing: one click, one submit, the test page still here
		button.click();
		app.update();
		app.world().resource::<Submits>().0.len().xpect_eq(3);
	}

	/// An element focused in another world's page gives nothing [`Focus`]
	/// here, though an entity of this world has its number.
	#[beet_core::test(browser)]
	fn another_worlds_focus_is_not_taken() {
		let page = || rsx! { <div tabindex="0">"row"</div> };
		let mut other = dom_app();
		let host = build(&mut other, page());
		paint(&mut other, host);
		let row = element(other.world_mut(), "div");
		html_element(other.world(), row).focus().unwrap();

		let mut app = dom_app();
		let host = build(&mut app, page());
		paint(&mut app, host);
		element(app.world_mut(), "div").xpect_eq(row);
		app.world().entity(row).contains::<Focus>().xpect_false();
	}

	/// A form a server island holds, which no entity painted, is the
	/// browser's to send, before the world exists and once it does.
	#[beet_core::test(browser)]
	fn an_islands_form_is_the_browsers() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<main>
				<beet-island name="ask" {ForeignChildren}/>
			</main>
		});
		let target = serve(&mut app, host);
		target
			.query_selector("beet-island")
			.unwrap()
			.unwrap()
			.set_inner_html(
				"<form method=\"post\" action=\"/answer\"><button>b)</button></form>",
			);
		install_pre_boot();
		app.init_resource::<Submits>();
		app.world_mut().add_observer(
			|ev: On<Submit>, mut submits: ResMut<Submits>| {
				submits.0.push(ev.values.clone());
			},
		);
		let form = target.query_selector("form").unwrap().unwrap();
		fire(&form, &submit(None)).xpect_true();
		adopt(&mut app, host, &target);
		fire(&form, &submit(None)).xpect_true();
		app.update();
		app.world().resource::<Submits>().0.len().xpect_eq(0);
	}

	/// A submit before the world existed is prevented by the pre-boot script
	/// and lands [`Submit`] on replay, the page still here.
	#[beet_core::test(browser)]
	fn a_pre_boot_submit_is_prevented_and_replayed() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<Form>
				<TextField name="who" field={FieldRef::new("who")}/>
			</Form>
		});
		set_document(&mut app, host, value!({ "who": "pete" }));
		app.update();
		let target = serve(&mut app, host);
		install_pre_boot();
		let form = target.query_selector("form").unwrap().unwrap();
		fire(&form, &submit(None)).xpect_false();
		app.init_resource::<Submits>();
		app.world_mut().add_observer(
			|ev: On<Submit>, mut submits: ResMut<Submits>| {
				submits.0.push(ev.values.clone());
			},
		);
		adopt(&mut app, host, &target);
		app.world()
			.resource::<Submits>()
			.0
			.clone()
			.xpect_eq(vec![value!({ "who": "pete" })]);
	}
}
