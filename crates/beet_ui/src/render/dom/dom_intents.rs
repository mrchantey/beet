//! The [`Intent`]s a page claims by its keys, answered in a browser: the keys of
//! each claimant are written on its element, so a key's default is prevented
//! within the browser's own dispatch, and a press goes through the
//! [`Control`]s of its surface, as a terminal's does.
//!
//! What a browser does itself is left to it: stepping focus, and activating the
//! focused element, whose claims are its [`KeyShortcuts`].
use crate::prelude::*;
use beet_core::prelude::*;
use wasm_bindgen::JsCast;

/// The attribute an element's keys are written as, each its modifiers then its
/// key's code joined by `+`, separated by spaces, ie
/// `data-key-intents="Alt+ArrowLeft Alt+KeyW"`.
const KEY_INTENTS: &str = "data-key-intents";

/// Each modifier a key event holds and the [`Control`] it is.
const MODIFIERS: [&str; 4] = ["Control", "Alt", "Shift", "Super"];

/// System: writes the keys of each element whose [`Claims`] moved, or which a
/// claimant was just painted as.
pub(super) fn sync_key_intents(
	claimed: Query<
		(&DomNode, &Claims),
		Or<(Changed<Claims>, Changed<DomNode>)>,
	>,
	mut unclaimed: RemovedComponents<Claims>,
	nodes: Query<&DomNode, Without<Claims>>,
	controls: Query<&Control>,
) {
	let own = [
		TokenKey::of::<Activate>(),
		TokenKey::of::<FocusNext>(),
		TokenKey::of::<FocusPrevious>(),
	];
	let name = |control: Entity| {
		controls.get(control).ok().map(|control| control.name())
	};
	for (node, claims) in claimed.iter() {
		let keys = claims
			.iter()
			.filter(|claim| !own.contains(&claim.intent))
			.filter_map(|claim| {
				let held = claim
					.held
					.iter()
					.map(|control| name(*control))
					.collect::<Option<Vec<_>>>()?;
				let is_held = |modifier: &str| {
					held.iter().any(|name| name.as_str() == modifier)
				};
				spell(is_held, name(claim.control)?.as_str()).xsome()
			})
			.collect::<Vec<_>>()
			.join(" ");
		write_keys(node, &keys);
	}
	for node in unclaimed.read().filter_map(|entity| nodes.get(entity).ok()) {
		write_keys(node, "");
	}
}

/// Writes `keys` on the element of `node`, or none.
fn write_keys(node: &DomNode, keys: &str) {
	let Some(element) = node.element() else {
		return;
	};
	match keys.is_empty() {
		true => element.remove_attribute(KEY_INTENTS).ok(),
		false => element.set_attribute(KEY_INTENTS, keys).ok(),
	};
}

/// A key's code and the modifiers held with it, in one order.
fn spell(is_held: impl Fn(&str) -> bool, code: &str) -> String {
	MODIFIERS
		.into_iter()
		.filter(|modifier| is_held(modifier))
		.chain([code])
		.collect::<Vec<_>>()
		.join("+")
}

/// The modifiers `key` holds.
fn held_by(key: &web_sys::KeyboardEvent) -> Vec<&'static str> {
	let held = [
		key.ctrl_key(),
		key.alt_key(),
		key.shift_key(),
		key.meta_key(),
	];
	MODIFIERS
		.into_iter()
		.zip(held)
		.filter_map(|(modifier, is_held)| is_held.then_some(modifier))
		.collect()
}

/// The control the key of `ev` is, as [`KeyShortcuts::letter_control`] names a
/// letter, else by its code.
fn control_of(key: &web_sys::KeyboardEvent) -> SmolStr {
	KeyShortcuts::letter_control(&key.key())
		.unwrap_or_else(|| key.code().into())
}

/// Whether a person types into `element`, so its editing keys are its own.
fn is_typed_in(element: &web_sys::Element) -> bool {
	element.matches("input,textarea").unwrap_or_default()
		|| element
			.dyn_ref::<web_sys::HtmlElement>()
			.is_some_and(web_sys::HtmlElement::is_content_editable)
}

/// The nearest element around where `ev` was pressed claiming its key, else the
/// first of the page. A bare key pressed in a control typing it, or activated
/// by it, is the control's, as is one pressed with ctrl or meta in a text
/// control, ie the browser's own undo, unless an element around it claims it.
pub(super) fn key_claimant(ev: &web_sys::Event) -> Option<web_sys::Element> {
	let key = ev.dyn_ref::<web_sys::KeyboardEvent>()?;
	let target = ev.target()?.dyn_into::<web_sys::Element>().ok()?;
	let held = held_by(key);
	let is_bare = held.iter().all(|modifier| *modifier == "Shift");
	if is_bare && super::dom_input::owns_its_keys(&target) {
		return None;
	}
	let keys = spell(|modifier| held.contains(&modifier), &control_of(key));
	// a code is a name, so one that would end the selector is no key's
	if keys.contains(['"', '\\']) {
		return None;
	}
	let claims = format!("[{KEY_INTENTS}~=\"{keys}\"]");
	if let Some(around) = target.closest(&claims).ok().flatten() {
		return Some(around);
	}
	let is_edit = held
		.iter()
		.any(|modifier| matches!(*modifier, "Control" | "Super"));
	if is_edit && is_typed_in(&target) {
		return None;
	}
	target
		.owner_document()?
		.query_selector(&claims)
		.ok()
		.flatten()
}

/// Presses and releases the controls `ev` holds on the surface showing
/// `claimant`, its key last, so the claim winning it hears one press.
pub(super) fn press_key_intent(
	world: &mut World,
	claimant: Entity,
	ev: &web_sys::Event,
) {
	let Some(key) = ev.dyn_ref::<web_sys::KeyboardEvent>() else {
		return;
	};
	let controls = world.with_state::<(SurfaceQuery, ControlRouter), _>(
		|(surfaces, router)| {
			let Some(surface) = surfaces.surface_of(claimant) else {
				return Vec::new();
			};
			held_by(key)
				.into_iter()
				.map(SmolStr::new_static)
				.chain([control_of(key)])
				.filter_map(|name| router.named(surface, &name))
				.collect()
		},
	);
	for control in controls.iter() {
		world.trigger(ControlInput::new(*control, 1.));
	}
	for control in controls.iter().rev() {
		world.trigger(ControlInput::new(*control, 0.));
	}
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use super::super::*;
	use super::*;
	use beet_core::exports::SendWrapper;

	crate::intent!(
		/// The intent the page claims.
		Peel, "peel"
	);

	/// How many times the intent was pressed.
	#[derive(Default, Resource)]
	struct Peeled(usize);

	/// A page whose `<div>` claims `Alt+P`, counting each press of it, and its
	/// host, the page on no surface yet.
	fn peeling_page() -> (App, Entity, Entity) {
		let mut app = dom_app();
		app.install_types::<Peel>().init_resource::<Peeled>();
		app.add_observer(|ev: On<IntentEdge>, mut peeled: ResMut<Peeled>| {
			peeled.0 += (ev.pressed && ev.is::<Peel>()) as usize;
		});
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([Rule::class("beet")
				.with_value(Peel, Binding::parse("Alt+KeyP").unwrap())]);
		let host = build(&mut app, rsx! {
			<div class="beet"><p>"beet"</p></div>
		});
		let page = element(app.world_mut(), "div");
		(app, host, page)
	}

	/// Presses `code` with alt on the `<p>` in `target`, answering whether the
	/// page took it from the browser.
	fn press(target: &web_sys::Element, code: &str) -> bool {
		let init = web_sys::KeyboardEventInit::new();
		init.set_bubbles(true);
		init.set_cancelable(true);
		init.set_code(code);
		init.set_alt_key(true);
		let ev = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(
			"keydown", &init,
		)
		.unwrap();
		target
			.query_selector("p")
			.unwrap()
			.unwrap()
			.dispatch_event(&ev)
			.unwrap();
		ev.default_prevented()
	}

	/// A key a page claims is its intent wherever it is pressed, its default
	/// prevented, and any other is the browser's. The mount root is the page's
	/// surface and on none itself.
	#[beet_core::test(browser)]
	fn a_claimed_key_is_its_intent() {
		let (mut app, host, page) = peeling_page();
		app.world_mut().entity_mut(page).insert(SurfaceRef(host));
		let target = paint(&mut app, host);
		app.update();
		press(&target, "KeyP").xpect_true();
		press(&target, "KeyQ").xpect_false();
		app.update();
		app.world().resource::<Peeled>().0.xpect_eq(1);
		// released with it, so it is pressed again
		press(&target, "KeyP").xpect_true();
		app.update();
		app.world().resource::<Peeled>().0.xpect_eq(2);
	}

	/// A page that lands on its surface and is painted within one frame hears
	/// a key the browser delivers as that frame ends.
	#[beet_core::test(browser)]
	fn a_key_is_heard_from_the_first_paint() {
		let (mut app, host, page) = peeling_page();
		app.update();
		let target = container();
		let body = SendWrapper::new(target.clone());
		app.add_systems(Update, move |mut commands: Commands| {
			commands.entity(page).insert_if_new(SurfaceRef(host));
		})
		.add_systems(
			PostUpdate,
			(move |world: &mut World| {
				DomRenderer::mount(world, host, (*body).clone());
			})
			.run_if(run_once)
			.after(DomRenderSet)
			.before(DomInputSet),
		);
		app.update();
		press(&target, "KeyP").xpect_true();
		app.update();
		app.world().resource::<Peeled>().0.xpect_eq(1);
	}

	/// REGRESSION: a tab hears every key since its last frame in one, where the
	/// second was asked of the pane the first was leaving.
	#[beet_core::test(browser)]
	fn a_key_acts_on_the_pane_the_last_went_to() {
		let mut app = dom_app();
		app.add_plugins((
			crate::style::material::MaterialStylePlugin,
			crate::style::StylePlugin,
		))
		.install_types::<PanesPlugin>();
		let pane = |column| Pane {
			column,
			..default()
		};
		let host = build(&mut app, rsx! {
			<div {Panes}>
				<div {pane(0)}><p>"echo"</p></div>
				<div {pane(1)}><p>"pattern"</p></div>
				<div {pane(2)}><p>"notes"</p></div>
			</div>
		});
		let page = element(app.world_mut(), "div");
		app.world_mut().entity_mut(page).insert(SurfaceRef(host));
		let target = paint(&mut app, host);
		app.update();
		press(&target, "ArrowRight").xpect_true();
		press(&target, "ArrowRight").xpect_true();
		// the document's focus is the world's a frame later
		app.update();
		app.update();
		target
			.query_selector(".current-pane")
			.unwrap()
			.unwrap()
			.text_content()
			.unwrap()
			.xpect_eq("notes");
	}
}
