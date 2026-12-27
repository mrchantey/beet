//! The keyboard half of the focus model: the terminal's keys written into
//! controls, and typing into the focused entity, or the draft of a focused
//! table cell ([`CellEdit`]).
//!
//! Each key is a [`Control`] of its surface named for it ([`write_key_controls`]),
//! so `Tab`, `Shift+Tab` and `Enter` mean what the cascade binds them to:
//! by default focus next and previous on the page, and activate on the
//! focused element ([`install_key_bindings`]). Typing edits the focused
//! [`Value`] ([`write_focus_input`]). All of it reads bevy's
//! [`KeyboardInput`] stream, which is why it sits behind the `keyboard`
//! feature: a browser's native controls own their text, caret and IME, so
//! the web composes the [`focus`](super::focus) model without this half.
//!
//! A paste is one press of [`KeyCode::Paste`] whose text is the whole of it,
//! its lines ended by `\n`, so it keeps its place among the keys typed around
//! it and its line breaks press no `Enter`.
//!
//! Text entry knows nothing about [`Record`](beet_core::prelude::Record)
//! or [`FieldRef`](beet_core::prelude::FieldRef): it only writes
//! `Changed<Value>` on the focused entity. The bidi sync chain carries that
//! change into the document.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::message::MessageCursor;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;

/// A keyboard's default bindings, the rules a board ships at
/// [`RuleOrigin::UserAgent`]: on the page root `Tab` and `Shift+Tab` step
/// focus, and the focused element activates on [`PrimaryInput`], bound to
/// `Enter` beside [`SecondaryInput`] on `Shift+Enter`.
pub(super) fn install_key_bindings(app: &mut App) {
	let mut rule_set = app.world_mut().global_mut().get_or_init::<RuleSet>();
	rule_set.default_rule_mut().push_declarations(
		Rule::new()
			.with_value(FocusNext, ControlBinding::new("Tab"))
			.with_value(
				FocusPrevious,
				ControlBinding::new("Tab").with_held(vec!["Shift".into()]),
			),
	);
	rule_set
		.default_rule_mut()
		.push_declarations(KeyShortcuts::bindings());
	rule_set.extend_rules([Rule::new()
		.with_selector(Selector::state(ElementState::Focused))
		.with_origin(RuleOrigin::UserAgent)
		.with_token(Activate, PrimaryInput)
		.expect("both tokens hold a binding")]);
}

/// System: gives each key to whoever's turn it is, leaving the page's in the
/// stream and each press of those a [`SurfaceKey`]: the subject of a focused
/// view holding the lease takes its own. What is held on a surface is tracked
/// in the same turn, so a key read with the release of a modifier is not held
/// with it, whoever took either.
///
/// A claimed press may move focus, ie `Tab`, and what is claimed resolves once
/// a frame, so the next press on its surface waits for the next frame and what
/// follows waits behind it: an `Enter` typed close behind a `Tab` activates
/// what the `Tab` reached. After a press a view's own document claims, ie
/// [`LeaveView`], releases wait too, as the claim is of the keys held with it.
/// So does a claimed key pressed again before the page heard it let go, which
/// is no new press until then. A held key's repeat is never owed, so one that
/// would wait is dropped.
pub(crate) fn take_turns(
	mut keys: ResMut<Messages<KeyboardInput>>,
	mut key_cursor: Local<MessageCursor<KeyboardInput>>,
	mut waiting: Local<Vec<KeyboardInput>>,
	mut frames: MessageWriter<RequestFrame>,
	mut modifiers: ResMut<SurfaceModifiers>,
	mut pressed: MessageWriter<SurfaceKey>,
	#[cfg(feature = "views")] mut views: InputViews,
	#[cfg_attr(not(feature = "views"), expect(unused_mut))]
	mut controls: ControlRouter,
) {
	// what waited goes ahead of what came since
	let mut queue = core::mem::take(&mut *waiting);
	let mut changed = !queue.is_empty();
	queue.extend(key_cursor.read(&keys).cloned());
	// the surfaces whose page claimed a press, and those whose keys now wait
	let mut claimed = HashSet::<Entity>::default();
	let mut stopped = HashSet::<Entity>::default();
	// the claimed keys let go, which the page is yet to hear of
	let mut let_go = HashSet::<(Entity, KeyCode)>::default();
	let mut left = Vec::new();
	for key in queue {
		let window = key.window;
		let is_press = key.state == ButtonState::Pressed;
		let waits = claimed.contains(&window)
			|| let_go.contains(&(window, key.key_code));
		if stopped.contains(&window) || is_press && waits {
			changed = true;
			if !key.repeat {
				stopped.insert(window);
				waiting.push(key);
			}
			continue;
		}
		modifiers.track(&key);
		#[cfg(feature = "views")]
		let taken = views.take_key(&key, &mut controls, modifiers.held(window));
		#[cfg(feature = "views")]
		if taken == KeyTaken::Subject {
			changed = true;
			continue;
		}
		if is_press {
			pressed.write(SurfaceKey {
				key: key.clone(),
				modifiers: modifiers.chord(window),
			});
		}
		#[cfg(feature = "views")]
		if taken == KeyTaken::Document {
			stopped.insert(window);
			left.push(key);
			continue;
		}
		if controls
			.named(window, &key_control_name(key.key_code))
			.is_some()
		{
			if !is_press {
				let_go.insert((window, key.key_code));
			} else if !SurfaceModifiers::is_modifier(&key) {
				// a modifier changes only what is pressed with it
				claimed.insert(window);
			}
		}
		left.push(key);
	}
	if changed {
		keys.clear();
		keys.write_batch(left);
	}
	if !waiting.is_empty() {
		frames.write(RequestFrame);
	}
	*key_cursor = keys.get_cursor_current();
}

/// System: writes each key into the [`Control`] of its surface named for
/// it, in the order the keys came, so a press and its release in one frame
/// are both edges. A key no claim names has no control and is skipped.
///
/// A press of a key already down, a held key's repeat, is a release and a
/// press, so a held `Tab` walks focus as a browser's does.
pub(super) fn write_key_controls(
	mut keys: MessageReader<KeyboardInput>,
	controls: ControlRouter,
	mut commands: Commands,
) {
	for key in keys.read() {
		let name = key_control_name(key.key_code);
		let Some(control) = controls.named(key.window, &name) else {
			continue;
		};
		match key.state {
			ButtonState::Pressed => {
				if key.repeat || controls.value(control) != 0. {
					commands.trigger(ControlInput::new(control, 0.));
				}
				commands.trigger(ControlInput::new(control, 1.));
			}
			ButtonState::Released => {
				commands.trigger(ControlInput::new(control, 0.));
			}
		}
	}
}

/// The control a key is: a modifier's either side alike, ie `Shift`,
/// `Control`, `Alt` and `Super`, else its code's name, ie `Enter`, `KeyZ`.
pub(crate) fn key_control_name(code: KeyCode) -> SmolStr {
	match code {
		KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift".into(),
		KeyCode::ControlLeft | KeyCode::ControlRight => "Control".into(),
		KeyCode::AltLeft | KeyCode::AltRight => "Alt".into(),
		KeyCode::SuperLeft | KeyCode::SuperRight => "Super".into(),
		other => format!("{other:?}").into(),
	}
}

/// System: a key pressed with ctrl, alt or meta held raises a [`KeyChord`]
/// on the focused element of its surface, else on the page the surface shows.
///
pub(super) fn emit_key_chords(
	mut keys: MessageReader<SurfaceKey>,
	focused: Query<Entity, With<Focus>>,
	pages: Query<&SurfaceRefs>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) {
	for SurfaceKey { key, modifiers } in keys.read() {
		if !modifiers.intersects(Modifiers::CTRL | Modifiers::ALT) {
			continue;
		}
		let Some(chord_key) = chord_key(key.key_code) else {
			continue;
		};
		let target = focused
			.iter()
			.find(|entity| surfaces.matches(*entity, key.window))
			.or_else(|| pages.get(key.window).ok().map(SurfaceRefs::page));
		if let Some(target) = target {
			commands
				.entity(target)
				.trigger(KeyChord::new(chord_key, *modifiers));
		}
	}
}

/// The key a chord names for a physical `code`, a letter or a digit, ie
/// `z` for [`KeyCode::KeyZ`], `None` for any other.
fn chord_key(code: KeyCode) -> Option<SmolStr> {
	let name = format!("{code:?}");
	name.strip_prefix("Key")
		.or_else(|| name.strip_prefix("Digit"))
		.filter(|key| key.len() == 1)
		.map(|key| SmolStr::new(key.to_lowercase()))
}

/// The press and release of a paste of `text` into the surface `window`.
#[cfg(any(feature = "tui", feature = "window"))]
pub(crate) fn paste_inputs(text: &str, window: Entity) -> [KeyboardInput; 2] {
	[ButtonState::Pressed, ButtonState::Released].map(|state| KeyboardInput {
		key_code: KeyCode::Paste,
		logical_key: Key::Paste,
		state,
		text: Some(text.into()),
		repeat: false,
		window,
	})
}

/// The text `key` pastes, `None` for any other key, a keyboard's own paste key
/// among them, which holds no text.
pub(crate) fn pasted_text(key: &KeyboardInput) -> Option<&str> {
	(key.key_code == KeyCode::Paste)
		.then_some(key.text.as_deref())
		.flatten()
}

/// Turns buffered key presses, a paste among them, into text edits on the focused
/// entity's [`Value`], scoped per surface so each session types into its own focused field.
///
/// Only acts on a press (repeats flow through so held keys repeat), never on a
/// [`NoTextEntry`] focusable, whose keys are its own, and never on a character
/// of a chord, ie the `z` of ctrl+z. With no focused entity, no `Value`, or no editing keys this turn,
/// it is a no-op and never marks `Changed`. A key's edits reach the focused
/// element whose surface matches the key's `window`. `pub` so consumers can
/// order against it (eg form submit runs after, so a one-frame input batch's
/// chars land before its Enter gathers them).
pub(crate) fn write_focus_input(
	mut keys: MessageReader<SurfaceKey>,
	mut focused: Query<
		(Entity, &mut Value, Option<&Element>, Option<&NumberDraft>),
		(With<Focus>, Without<NoTextEntry>),
	>,
	cells: Query<(Entity, &CellEdit), With<Focus>>,
	mut drafts: Query<&mut Value, Without<Focus>>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) {
	// collect editing keys grouped by their source surface (window).
	let mut edits_by_window = HashMap::<Entity, Vec<KeyEdit>>::default();
	for SurfaceKey { key, modifiers } in keys.read() {
		let edit = match &key.logical_key {
			// a chord's character, which a window names as it does typing
			Key::Character(_) if !modifiers.types_text() => None,
			// normal typing, terminals also map space to a ' ' character
			Key::Character(chars) => Some(KeyEdit::Insert(chars.to_string())),
			// some backends send space distinctly
			Key::Space => Some(KeyEdit::Insert(" ".to_string())),
			Key::Backspace => Some(KeyEdit::Backspace),
			// forward delete: drops the first character in this append-at-end model
			Key::Delete => Some(KeyEdit::Delete),
			Key::Paste => {
				pasted_text(key).map(|text| KeyEdit::Paste(text.to_string()))
			}
			// Enter, arrows, Tab, Escape, etc belong to navigation/shortcuts
			_ => None,
		};
		if let Some(edit) = edit {
			edits_by_window.entry(key.window).or_default().push(edit);
		}
	}
	if edits_by_window.is_empty() {
		return;
	}

	// apply each surface's edits to its own focused element. A `<select>`'s
	// value is a chosen option, never typed text: typing on one refines its
	// dropdown instead (the charcell `SelectPlugin`).
	let edits_of = |entity: Entity| {
		edits_by_window
			.iter()
			.filter(|(window, _)| surfaces.matches(entity, **window))
			.flat_map(|(_, edits)| edits.iter().cloned())
			.collect::<Vec<_>>()
	};
	// a table cell's draft is its text node's value, not its own
	for (cell, edit) in cells.iter() {
		let edits = edits_of(cell);
		if !edits.is_empty()
			&& let Ok(draft) = drafts.get_mut(edit.text())
		{
			apply_text_edits(draft, edits, false);
		}
	}
	for (entity, value, element, draft) in focused.iter_mut() {
		if element.is_some_and(|element| element.tag() == "select") {
			continue;
		}
		let edits = edits_of(entity);
		if edits.is_empty() {
			continue;
		}
		if !matches!(*value, Value::Int(_) | Value::Uint(_) | Value::Float(_)) {
			let multiline =
				element.is_some_and(|element| element.tag() == "textarea");
			apply_text_edits(value, edits, multiline);
			continue;
		}
		match apply_number_edits(value, draft.cloned(), edits) {
			Some(draft) => {
				commands.entity(entity).try_insert(draft);
			}
			None if draft.is_some() => {
				commands.entity(entity).try_remove::<NumberDraft>();
			}
			None => {}
		}
	}
}

/// Apply text `edits` to a focused [`Value`] through change-detection bypass, so a
/// non-text sink or no-op never dirties `Changed`; flags `Changed` once if an edit
/// actually landed. A paste keeps its line breaks where the field is `multiline`
/// and drops them where it is not, as a browser's does.
fn apply_text_edits(
	mut value: Mut<Value>,
	edits: Vec<KeyEdit>,
	multiline: bool,
) {
	let bypass = value.bypass_change_detection();
	let changed = edits.into_iter().fold(false, |changed, edit| {
		let did_edit = bypass
			.edit_text(|text| edit.apply(text, multiline))
			// what holds no text, ie a bool, is not edited
			.unwrap_or(false);
		changed || did_edit
	});
	if changed {
		value.set_changed();
	}
}

/// Apply `edits` to the number a focused field holds, returning what is typed
/// over it where the number does not spell it. An edit that starts no number,
/// ie a letter, is refused, and the value is marked changed only as it changes.
fn apply_number_edits(
	mut value: Mut<Value>,
	mut draft: Option<NumberDraft>,
	edits: Vec<KeyEdit>,
) -> Option<NumberDraft> {
	for edit in edits {
		if let Some((number, next)) =
			NumberDraft::edit(&value, draft.as_ref(), |text| {
				edit.apply(text, false)
			}) {
			value.set_if_neq(number);
			draft = next;
		}
	}
	draft
}

/// A single resolved keyboard edit applied to the focused text.
#[derive(Clone)]
enum KeyEdit {
	/// Append the given characters at the end.
	Insert(String),
	/// Append pasted text at the end.
	Paste(String),
	/// Remove the last character.
	Backspace,
	/// Remove the first character (forward delete).
	Delete,
}

impl KeyEdit {
	/// Make the edit to `text`, a paste keeping its line breaks only where
	/// the field is `multiline`.
	fn apply(self, text: &mut String, multiline: bool) {
		match self {
			Self::Insert(chars) => text.push_str(&chars),
			Self::Paste(pasted) if multiline => text.push_str(&pasted),
			Self::Paste(pasted) => {
				text.extend(pasted.chars().filter(|ch| *ch != '\n'))
			}
			Self::Backspace => {
				text.pop();
			}
			Self::Delete => {
				if !text.is_empty() {
					text.remove(0);
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::SurfaceRef;
	use bevy::input::InputPlugin;

	/// Builds an [`App`] with the focus and input messaging wired up.
	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((InputPlugin, FocusPlugin));
		app
	}

	/// A pressed [`KeyboardInput`] for `key`, tagged with its source
	/// `window`, with the code a terminal's bridge pairs it with.
	fn press(window: Entity, key: Key) -> KeyboardInput {
		key_input(window, key, ButtonState::Pressed)
	}

	/// A [`KeyboardInput`] for `key` in `state` from `window`.
	fn key_input(
		window: Entity,
		key: Key,
		state: ButtonState,
	) -> KeyboardInput {
		let key_code = match &key {
			Key::Tab => KeyCode::Tab,
			Key::Enter => KeyCode::Enter,
			Key::Shift => KeyCode::ShiftLeft,
			_ => KeyCode::KeyA,
		};
		KeyboardInput {
			key_code,
			logical_key: key,
			state,
			text: None,
			repeat: false,
			window,
		}
	}

	/// Sends each `key` as a press and release from `window`, as a
	/// terminal's bridge does, and runs one frame.
	fn type_keys(
		app: &mut App,
		window: Entity,
		keys: impl IntoIterator<Item = Key>,
	) {
		for key in keys {
			app.world_mut().write_message(press(window, key.clone()));
			app.world_mut().write_message(key_input(
				window,
				key,
				ButtonState::Released,
			));
		}
		app.update();
	}

	/// Spawn `bundle` as a focusable scoped to a fresh one-surface window,
	/// returning `(window, entity)`. The pure-mechanism focus tests have no page
	/// tree, so they tag the focusable with its own [`SurfaceRef`] to receive
	/// that window's scoped input.
	fn on_surface(app: &mut App, bundle: impl Bundle) -> (Entity, Entity) {
		let window = app.world_mut().spawn_empty().id();
		let entity = app.world_mut().spawn((bundle, SurfaceRef(window))).id();
		(window, entity)
	}

	fn char_key(text: &str) -> Key { Key::Character(text.into()) }

	/// Clones the [`Value`] currently on `entity`.
	fn value_of(app: &App, entity: Entity) -> Value {
		app.world().entity(entity).get::<Value>().unwrap().clone()
	}

	/// Counts entities whose [`Value`] is flagged `Changed` this frame.
	fn changed_count(app: &mut App) -> usize {
		app.world_mut()
			.query_filtered::<Entity, Changed<Value>>()
			.iter(app.world())
			.count()
	}

	/// Whether `entity` currently holds [`Focus`].
	fn is_focused(app: &App, entity: Entity) -> bool {
		app.world().entity(entity).contains::<Focus>()
	}

	/// A key pressed with ctrl held raises a chord on the focused element,
	/// typing nothing, and shift held across frames joins it.
	#[beet_core::test]
	fn a_modified_key_raises_a_chord() {
		#[derive(Resource, Default)]
		struct Chords(Vec<String>);
		let mut app = app();
		app.init_resource::<Chords>();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("")));
		app.world_mut().entity_mut(entity).observe(
			|ev: On<KeyChord>, mut chords: ResMut<Chords>| {
				let chord = ev.event();
				chords
					.0
					.push(format!("{:?}+{}", chord.modifiers, chord.key));
			},
		);
		let key = |code: KeyCode, state: ButtonState| KeyboardInput {
			key_code: code,
			// a window names the character whatever is held with it
			logical_key: match code {
				KeyCode::KeyZ => char_key("z"),
				_ => Key::Control,
			},
			state,
			text: None,
			repeat: false,
			window,
		};
		for input in [
			key(KeyCode::ControlLeft, ButtonState::Pressed),
			key(KeyCode::KeyZ, ButtonState::Pressed),
			key(KeyCode::KeyZ, ButtonState::Released),
			key(KeyCode::ShiftLeft, ButtonState::Pressed),
		] {
			app.world_mut().write_message(input);
		}
		app.update();
		app.world_mut()
			.write_message(key(KeyCode::KeyZ, ButtonState::Pressed));
		app.update();
		app.world().resource::<Chords>().0.clone().xpect_eq(vec![
			"Modifiers(CTRL)+z".to_string(),
			"Modifiers(CTRL | SHIFT)+z".to_string(),
		]);
		value_of(&app, entity).xpect_eq(Value::str(""));
	}

	#[beet_core::test]
	fn typing_appends() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("")));
		type_keys(&mut app, window, [char_key("h"), char_key("i")]);
		value_of(&app, entity).xpect_eq(Value::str("hi"));
	}

	/// Two surfaces type independently: a key from surface A's window edits
	/// only A's field, never B's (the multi-tenant typing invariant).
	#[beet_core::test]
	fn typing_routes_to_its_own_surface() {
		let mut app = app();
		// two surfaces (windows), each a SurfaceRef page root with a field.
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
		// focus both: on different surfaces, so both keep Focus.
		app.world_mut().entity_mut(field_a).insert(Focus);
		app.world_mut().entity_mut(field_b).insert(Focus);
		app.update();
		is_focused(&app, field_a).xpect_true();
		is_focused(&app, field_b).xpect_true();

		// type into surface A only
		app.world_mut().write_message(KeyboardInput {
			key_code: bevy::input::keyboard::KeyCode::KeyX,
			logical_key: char_key("x"),
			state: ButtonState::Pressed,
			text: None,
			repeat: false,
			window: window_a,
		});
		app.update();
		value_of(&app, field_a).xpect_eq(Value::str("x"));
		value_of(&app, field_b).xpect_eq(Value::str(""));
	}

	#[beet_core::test]
	fn backspace_pops() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("hi")));
		type_keys(&mut app, window, [Key::Backspace]);
		value_of(&app, entity).xpect_eq(Value::str("h"));
		// backspace on empty stays Str(""), does not revert to Null
		type_keys(&mut app, window, [Key::Backspace, Key::Backspace]);
		value_of(&app, entity).xpect_eq(Value::str(""));
	}

	#[beet_core::test]
	fn null_coercion() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Null));
		type_keys(&mut app, window, [char_key("x")]);
		value_of(&app, entity).xpect_eq(Value::str("x"));
	}

	#[beet_core::test]
	fn typing_digit_into_number() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Int(5)));
		// number fields stringify, edit, and parse back, preserving the variant
		type_keys(&mut app, window, [char_key("3")]);
		value_of(&app, entity).xpect_eq(Value::Int(53));
	}

	#[beet_core::test]
	fn invalid_number_edit_rejected() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Int(5)));
		app.update(); // clear the spawn-time Changed tick
		// a non-numeric key leaves the number untouched and unmarked
		type_keys(&mut app, window, [char_key("x")]);
		value_of(&app, entity).xpect_eq(Value::Int(5));
		changed_count(&mut app).xpect_eq(0);
	}

	/// A number field is emptied and typed afresh, its value the last number
	/// typed throughout.
	#[beet_core::test]
	fn number_is_emptied_then_retyped() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Int(5)));
		let typed = |app: &App| {
			let value = value_of(app, entity);
			app.world()
				.get::<NumberDraft>(entity)
				.and_then(|draft| draft.over(&value).cloned())
		};
		type_keys(&mut app, window, [Key::Backspace]);
		value_of(&app, entity).xpect_eq(Value::Int(5));
		typed(&app).xpect_eq(Some(Value::str("")));
		type_keys(&mut app, window, [char_key("-")]);
		value_of(&app, entity).xpect_eq(Value::Int(5));
		type_keys(&mut app, window, [char_key("7")]);
		value_of(&app, entity).xpect_eq(Value::Int(-7));
		typed(&app).xpect_none();

		// left empty, it shows its number again
		type_keys(&mut app, window, [Key::Backspace, Key::Backspace]);
		typed(&app).xpect_eq(Some(Value::str("")));
		app.world_mut().entity_mut(entity).remove::<Focus>();
		app.update();
		app.world().get::<NumberDraft>(entity).xpect_none();
	}

	/// A decimal point typed on its way to a fraction is kept.
	#[beet_core::test]
	fn fraction_is_typed() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Float(3.)));
		type_keys(&mut app, window, [char_key("."), char_key("5")]);
		value_of(&app, entity).xpect_eq(Value::Float(3.5));
	}

	/// A number pasted with its line's end lands in a number field, and words
	/// do not.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn number_is_pasted() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Int(5)));
		let mut paste = |text: &str| {
			for input in paste_inputs(text, window) {
				app.world_mut().write_message(input);
			}
			app.update();
			value_of(&app, entity)
		};
		paste("12\n").xpect_eq(Value::Int(512));
		paste("beets").xpect_eq(Value::Int(512));
	}

	#[beet_core::test]
	fn delete_drops_first() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("hi")));
		type_keys(&mut app, window, [Key::Delete]);
		value_of(&app, entity).xpect_eq(Value::str("i"));
		// delete on empty stays Str(""), does not panic
		type_keys(&mut app, window, [Key::Delete, Key::Delete]);
		value_of(&app, entity).xpect_eq(Value::str(""));
	}

	#[beet_core::test]
	fn no_value_is_noop() {
		let mut app = app();
		app.world_mut().spawn(Focus);
		// typing without a Value on the focused entity must not panic
		type_keys(&mut app, Entity::PLACEHOLDER, [char_key("x")]);
	}

	#[beet_core::test]
	fn no_focus_is_noop() {
		let mut app = app();
		app.world_mut().spawn(Value::str(""));
		// typing with nothing focused must not panic
		type_keys(&mut app, Entity::PLACEHOLDER, [char_key("x")]);
	}

	#[beet_core::test]
	fn ignored_keys_dont_dirty() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("hi")));
		app.update(); // clear the spawn-time Changed tick
		type_keys(&mut app, window, [Key::ArrowLeft]);
		value_of(&app, entity).xpect_eq(Value::str("hi"));
		changed_count(&mut app).xpect_eq(0);
	}

	/// `Tab` cycles focus forward through focusables in document order, `Shift+Tab`
	/// back, wrapping at the ends, by the keyboard's default bindings.
	#[beet_core::test]
	fn tab_cycles_focus() {
		let mut app = app();
		// focusables in a tree so document order is the children order (not entity
		// id order), matching a real page. The tree root carries the surface, so tab
		// traversal scopes to this window.
		let first = app.world_mut().spawn(Focusable).id();
		let second = app.world_mut().spawn(Focusable).id();
		let window = app.world_mut().spawn_empty().id();
		app.world_mut()
			.spawn(SurfaceRef(window))
			.add_children(&[first, second]);
		app.update();

		// no focus yet: Tab focuses the first
		type_keys(&mut app, window, [Key::Tab]);
		is_focused(&app, first).xpect_true();
		// Tab again: second
		type_keys(&mut app, window, [Key::Tab]);
		is_focused(&app, second).xpect_true();
		// Tab wraps back to first
		type_keys(&mut app, window, [Key::Tab]);
		is_focused(&app, first).xpect_true();
		// Shift+Tab goes back, wrapping to the last, the terminal bridging it
		// as Shift held about the Tab
		for (key, state) in [
			(Key::Shift, ButtonState::Pressed),
			(Key::Tab, ButtonState::Pressed),
			(Key::Tab, ButtonState::Released),
			(Key::Shift, ButtonState::Released),
		] {
			app.world_mut().write_message(key_input(window, key, state));
		}
		app.update();
		is_focused(&app, second).xpect_true();
	}

	/// `Enter` activates the focused element through the click path, by
	/// the keyboard's default bindings.
	#[beet_core::test]
	fn enter_activates_the_focused_element() {
		#[derive(Resource, Default)]
		struct Activated(Vec<Entity>);
		let mut app = app();
		app.init_resource::<Activated>().add_observer(
			|ev: On<PointerUp>, mut activated: ResMut<Activated>| {
				activated.0.push(ev.event_target());
			},
		);
		let first = app.world_mut().spawn(Element::new("button")).id();
		let second = app.world_mut().spawn(Element::new("button")).id();
		let window = app.world_mut().spawn_empty().id();
		app.world_mut()
			.spawn(SurfaceRef(window))
			.add_children(&[first, second]);
		app.update();

		type_keys(&mut app, window, [Key::Tab]);
		is_focused(&app, first).xpect_true();
		type_keys(&mut app, window, [Key::Enter]);
		let activated =
			core::mem::take(&mut app.world_mut().resource_mut::<Activated>().0);
		activated.contains(&first).xpect_true();
		activated.contains(&second).xpect_false();
	}

	/// `Shift+Enter` activates the element aliasing [`SecondaryInput`]
	/// wherever focus is, as the counter's subtract button claims it.
	#[beet_core::test]
	fn shift_enter_activates_the_secondary_claim() {
		#[derive(Resource, Default)]
		struct Activated(Vec<Entity>);
		let mut app = app();
		app.init_resource::<Activated>().add_observer(
			|ev: On<PointerUp>, mut activated: ResMut<Activated>| {
				activated.0.push(ev.event_target());
			},
		);
		let add = app.world_mut().spawn((Element::new("button"), Focus)).id();
		let subtract = app
			.world_mut()
			.spawn((
				Element::new("button"),
				InlineTokens::default()
					.with(Activate, SecondaryInput)
					.unwrap(),
			))
			.id();
		let window = app.world_mut().spawn_empty().id();
		app.world_mut()
			.spawn(SurfaceRef(window))
			.add_children(&[add, subtract]);
		app.update();

		for (key, state) in [
			(Key::Shift, ButtonState::Pressed),
			(Key::Enter, ButtonState::Pressed),
			(Key::Enter, ButtonState::Released),
			(Key::Shift, ButtonState::Released),
		] {
			app.world_mut().write_message(key_input(window, key, state));
		}
		app.update();
		let activated =
			core::mem::take(&mut app.world_mut().resource_mut::<Activated>().0);
		activated.contains(&subtract).xpect_true();
		activated.contains(&add).xpect_false();
	}

	/// A subtree removed from layout (a `hidden` link's `display: none`) takes
	/// no focus: Tab steps over it, and over everything beneath it.
	#[cfg(feature = "style")]
	#[beet_core::test]
	fn tab_skips_removed_subtrees() {
		use crate::style::Display;
		use crate::style::LayoutStyle;
		let mut app = app();
		let first = app.world_mut().spawn(Focusable).id();
		let removed = app
			.world_mut()
			.spawn(LayoutStyle {
				display: Display::None,
				..LayoutStyle::DEFAULT
			})
			.with_child(Focusable)
			.id();
		let last = app.world_mut().spawn(Focusable).id();
		let window = app.world_mut().spawn_empty().id();
		app.world_mut()
			.spawn(SurfaceRef(window))
			.add_children(&[first, removed, last]);
		app.update();

		type_keys(&mut app, window, [Key::Tab]);
		is_focused(&app, first).xpect_true();
		type_keys(&mut app, window, [Key::Tab]);
		is_focused(&app, last).xpect_true();
	}
}
