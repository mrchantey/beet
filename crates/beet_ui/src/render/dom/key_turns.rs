//! [`KeyTurns`]: the keys pressed behind one the page took, held until the world
//! has answered it, as a terminal's wait their turn.
//!
//! A page's key is heard within the browser's dispatch and answered in the next
//! frame, which may move the focus, ie `Alt+O` to a menu. A key pressed before
//! then, or before the page had a runtime at all, would be the browser's,
//! answered at the focus the page was leaving. So it is taken, and pressed again
//! once the page has answered. The browser gives a key pressed by a script none of
//! its own answers, so what a page is typed with is answered here: stepping the
//! focus, activating a control and writing text.
use beet_core::exports::SendWrapper;
use beet_core::prelude::*;
use core::cell::Cell;
use core::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen::JsCast;

/// The keys of a mount root waiting their turn.
#[derive(Default)]
pub(super) struct KeyTurns {
	/// Whether the page took a key the world is yet to answer.
	is_taken: Cell<bool>,
	/// Whether a key that waited is being pressed again.
	is_pressing: Cell<bool>,
	/// The keys waiting, in the order they were pressed.
	waiting: RefCell<VecDeque<web_sys::KeyboardEvent>>,
}

/// A mount root's [`KeyTurns`] and what holds its keys.
#[derive(Component)]
pub(super) struct DomKeyTurns(SendWrapper<(Rc<KeyTurns>, HtmlEventHandler)>);

impl DomKeyTurns {
	/// Holds the keys pressed in `target` that wait their turn, before anything
	/// within it hears them.
	pub fn listen(target: &web_sys::Element) -> Self {
		let turns = Rc::<KeyTurns>::default();
		let held = turns.clone();
		// what the last key was pressed at
		let pressed_at = RefCell::new(None::<web_sys::EventTarget>);
		let holds = HtmlEventHandler::new_capture(
			"keydown",
			target.clone(),
			move |ev: web_sys::Event| {
				let Ok(key) = ev.dyn_into::<web_sys::KeyboardEvent>() else {
					return;
				};
				if !key.repeat() {
					pressed_at.replace(key.target());
				} else if matches!(key.key().as_str(), "Enter" | " ")
					&& *pressed_at.borrow() != key.target()
				{
					// a key still held as the focus moves activates nothing
					// more, ie a row removed then the next one's button
					key.prevent_default();
					key.stop_immediate_propagation();
					return;
				}
				if held.is_waited(&key) {
					key.prevent_default();
					key.stop_immediate_propagation();
					held.wait(key);
				}
			},
		);
		Self(SendWrapper::new((turns, holds)))
	}

	/// The keys held.
	pub fn turns(&self) -> &Rc<KeyTurns> { &self.0.0 }
}

impl KeyTurns {
	/// The page took a key, so those behind it wait.
	pub fn take(&self) { self.is_taken.set(true); }

	/// Has `key` wait behind what already does. A held key's repeat is never
	/// owed.
	pub fn wait(&self, key: web_sys::KeyboardEvent) {
		if !key.repeat() {
			self.waiting.borrow_mut().push_back(key);
		}
	}

	/// Whether `key` waits: none of a modifier alone, nor of the browser's own
	/// chords, ie reloading the page.
	fn is_waited(&self, key: &web_sys::KeyboardEvent) -> bool {
		let is_behind =
			self.is_taken.get() || !self.waiting.borrow().is_empty();
		is_behind
			&& !self.is_pressing.get()
			&& !key.ctrl_key()
			&& !key.meta_key()
			&& !matches!(
				key.key().as_str(),
				"Control" | "Alt" | "Shift" | "Meta"
			)
	}

	/// The key the page took is answered: presses those that waited, in `root`
	/// where nothing has the focus, up to the next the page takes.
	fn press_next(&self, root: &web_sys::Element) {
		self.is_taken.set(false);
		self.is_pressing.set(true);
		while !self.is_taken.get()
			&& let Some(key) = self.next()
		{
			press_again(&key, root);
		}
		self.is_pressing.set(false);
	}

	fn next(&self) -> Option<web_sys::KeyboardEvent> {
		self.waiting.borrow_mut().pop_front()
	}
}

/// System: presses the keys behind each one a root's page has answered, at what
/// the frame painted.
pub(super) fn press_waiting_keys(
	roots: Query<(&super::DomNode, &DomKeyTurns)>,
) {
	for (node, turns) in roots.iter() {
		if let Some(root) = node.element() {
			turns.turns().press_next(root);
		}
	}
}

/// Presses `key` at what has the focus, answering it as the browser would where
/// nothing on the page takes it.
fn press_again(key: &web_sys::KeyboardEvent, root: &web_sys::Element) {
	let focused = focused_element();
	let target = focused.as_ref().unwrap_or(root);
	let init = web_sys::KeyboardEventInit::new();
	init.set_key(&key.key());
	init.set_code(&key.code());
	init.set_ctrl_key(key.ctrl_key());
	init.set_alt_key(key.alt_key());
	init.set_shift_key(key.shift_key());
	init.set_meta_key(key.meta_key());
	init.set_bubbles(true);
	init.set_cancelable(true);
	init.set_composed(true);
	let is_browsers =
		web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(
			&key.type_(),
			&init,
		)
		.and_then(|again| target.dispatch_event(&again))
		.unwrap_or_default();
	if !is_browsers || key.ctrl_key() || key.alt_key() || key.meta_key() {
		return;
	}
	match key.key().as_str() {
		"Tab" => step_focus(root, focused.as_ref(), key.shift_key()),
		pressed => {
			if let Some(focused) = focused {
				type_at(&focused, pressed);
			}
		}
	}
}

/// What has the document's focus, within the shadow tree that has it, `None`
/// where nothing does.
fn focused_element() -> Option<web_sys::Element> {
	let document = document_ext::document();
	let mut focused = document.active_element()?;
	if document.body().is_some_and(|body| focused == *body) {
		return None;
	}
	while let Some(within) = focused
		.shadow_root()
		.and_then(|shadow| shadow.active_element())
	{
		focused = within;
	}
	Some(focused)
}

/// Moves the focus to the next element of `root` in document order that a step
/// reaches, or the one before, wrapping at the ends.
fn step_focus(
	root: &web_sys::Element,
	focused: Option<&web_sys::Element>,
	is_back: bool,
) {
	let Ok(elements) = root.query_selector_all("*") else {
		return;
	};
	// one within a shadow tree is that of its host
	let is_current = |element: &web_sys::HtmlElement| {
		focused.is_some_and(|focused| {
			**element == *focused
				|| element.shadow_root().is_some_and(|shadow| {
					shadow.contains(Some(focused.as_ref()))
				})
		})
	};
	let steps = (0..elements.length())
		.filter_map(|i| elements.item(i))
		.filter_map(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
		.filter(|element| {
			is_current(element)
				|| element.tab_index() >= 0
					&& element.get_client_rects().length() > 0
					&& !element.matches(":disabled").unwrap_or_default()
		})
		.collect::<Vec<_>>();
	let current = steps.iter().position(is_current);
	let next = match (current, is_back) {
		(Some(current), false) => (current + 1) % steps.len(),
		(Some(current), true) => (current + steps.len() - 1) % steps.len(),
		(None, false) => 0,
		(None, true) => steps.len().saturating_sub(1),
	};
	if let Some(next) = steps.get(next) {
		next.focus().ok();
	}
}

/// What the browser does with `pressed`, a key held with no modifier but shift,
/// at `focused`: writes it in a text control, sends the form of a single line,
/// or activates any other control.
fn type_at(focused: &web_sys::Element, pressed: &str) {
	let input = focused.dyn_ref::<web_sys::HtmlInputElement>();
	let is_line = input.is_some_and(|input| {
		!matches!(
			input.type_().as_str(),
			"button" | "checkbox" | "radio" | "range" | "reset" | "submit"
		)
	});
	let is_text = is_line
		|| focused.matches("textarea").unwrap_or_default()
		|| focused
			.dyn_ref::<web_sys::HtmlElement>()
			.is_some_and(web_sys::HtmlElement::is_content_editable);
	let command = |name: &str, text: &str| {
		document_ext::document()
			.dyn_into::<web_sys::HtmlDocument>()
			.and_then(|document| {
				document
					.exec_command_with_show_ui_and_value(name, false, text)
					.map_err(|_| document.into())
			})
			.ok();
	};
	match pressed {
		"Enter" if is_line => {
			if let Some(form) = input.and_then(|input| input.form()) {
				form.request_submit().ok();
			}
		}
		"Enter" if is_text => command("insertLineBreak", ""),
		"Backspace" if is_text => command("delete", ""),
		text if is_text && text.chars().count() == 1 => {
			command("insertText", text);
		}
		"Enter" | " " if !is_text => {
			if let Some(control) = focused.dyn_ref::<web_sys::HtmlElement>() {
				control.click();
			}
		}
		_ => {}
	}
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use super::*;
	use crate::prelude::*;

	crate::intent!(
		/// Goes to the page's menu.
		OpenMenu, "open-menu"
	);

	/// On the first button of the page's menu.
	#[derive(Component)]
	struct Menu;

	/// The value of each button pressed.
	#[derive(Default, Resource)]
	struct Pressed(Vec<String>);

	/// A page claiming `Alt+O`, which focuses its first button, and its host.
	fn menu_page() -> (App, Entity) {
		release_focus();
		let mut app = dom_app();
		app.install_types::<OpenMenu>().init_resource::<Pressed>();
		app.add_observer(
			|ev: On<IntentEdge>,
			 menu: Single<Entity, With<Menu>>,
			 mut commands: Commands| {
				if ev.pressed && ev.is::<OpenMenu>() {
					commands.trigger(RequestFocus { entity: *menu });
				}
			},
		)
		.add_observer(
			|ev: On<PointerDown>,
			 children: Query<&Children>,
			 values: Query<&Value>,
			 mut pressed: ResMut<Pressed>| {
				if ev.event_target() == ev.original_event_target() {
					pressed.0.extend(
						children
							.iter_descendants(ev.event_target())
							.filter_map(|child| values.get(child).ok())
							.map(|value| value.to_string()),
					);
				}
			},
		);
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([Rule::class("beet")
				.with_value(OpenMenu, Binding::parse("Alt+KeyO").unwrap())]);
		let host = build(&mut app, rsx! {
			<div class="beet">
				<button {Menu}>"plant"</button>
				<button disabled=true>"rest"</button>
				<button>"harvest"</button>
				<input type="text"/>
			</div>
		});
		let page = element(app.world_mut(), "div");
		app.world_mut().entity_mut(page).insert(SurfaceRef(host));
		(app, host)
	}

	/// Presses `Alt+O` in `target` then, within one frame, `behind`, none of
	/// which the browser hears.
	fn press_behind(target: &web_sys::Element, behind: &[&str]) {
		let page = target.query_selector("div").unwrap().unwrap();
		fire(&page, &alt_keydown("KeyO")).xpect_false();
		for key in behind {
			fire(&page, &keydown(key)).xpect_false();
		}
	}

	/// Answers every key pressed in `target`, which goes with its test: a key
	/// pressed where nothing has the focus is claimed by the whole document.
	fn answer(app: &mut App, target: &web_sys::Element) {
		// one a key, and one for what the last clicked
		for _ in 0..4 {
			app.update();
		}
		target.remove();
	}

	/// Keys pressed behind one that moves the focus land where it leaves it,
	/// each behind one the page takes itself waiting for that too.
	#[beet_core::test(browser)]
	fn a_key_waits_for_the_one_before() {
		let (mut app, host) = menu_page();
		let target = paint(&mut app, host);
		app.update();
		press_behind(&target, &["Tab", "Enter"]);
		answer(&mut app, &target);
		app.world()
			.resource::<Pressed>()
			.0
			.xpect_eq(vec!["harvest"]);
		// the browser's own from there
		let page = target.query_selector("div").unwrap().unwrap();
		fire(&page, &keydown("Tab")).xpect_true();
	}

	/// Text pressed behind such a key is written in the control it reaches.
	#[beet_core::test(browser)]
	fn text_waits_for_the_one_before() {
		let (mut app, host) = menu_page();
		let target = paint(&mut app, host);
		app.update();
		press_behind(&target, &["Tab", "Tab", "b", "e", "x", "Backspace"]);
		answer(&mut app, &target);
		target
			.query_selector("input")
			.unwrap()
			.unwrap()
			.unchecked_into::<web_sys::HtmlInputElement>()
			.value()
			.xpect_eq("be");
	}

	/// A key the served page claims, and those behind it, are answered once the
	/// runtime has painted it.
	#[beet_core::test(browser)]
	fn keys_before_the_runtime_wait_for_it() {
		let (mut app, host) = menu_page();
		app.world_mut().entity_mut(host).insert(AwaitsRuntime);
		let target = serve(&mut app, host);
		install_pre_boot();
		press_behind(&target, &["Tab", "Enter"]);
		adopt(&mut app, host, &target);
		answer(&mut app, &target);
		app.world()
			.resource::<Pressed>()
			.0
			.xpect_eq(vec!["harvest"]);
	}
}
