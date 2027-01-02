//! The keyboard half of the focus model: the terminal's keys written into
//! controls, and typing into the focused entity, or the draft of a focused
//! table cell ([`CellEdit`]).
//!
//! Each key is a [`Control`] of its surface named for it ([`write_key_controls`]),
//! so it means what the cascade binds it to, by default what a surface's
//! [`Keyboard`] ships ([`KeyBindings`]). Typing edits the focused [`Value`]
//! where its [`TextCaret`] is ([`write_focus_input`]). All of it reads bevy's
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
use super::field_text::FieldText;
use super::field_text::KeyEdit;
use crate::prelude::*;
use crate::render::layout::TextWraps;
use beet_core::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;

/// On a surface worked by a keyboard, whose pages then read its
/// [`KeyBindings`], ie a terminal or a window.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = Self::ship_bindings)]
pub struct Keyboard;

impl Keyboard {
	/// Has the pages of the surface read what a keyboard binds, unless it
	/// ships rules of its own.
	fn ship_bindings(mut world: DeferredWorld, cx: HookContext) {
		let surface = cx.entity;
		world.commands().queue(move |world: &mut World| {
			let bindings = world.get_resource_or_init::<KeyBindings>().0;
			if let Ok(mut surface) = world.get_entity_mut(surface) {
				surface.insert_if_new(SurfaceRules(bindings));
			}
		});
	}
}

/// What a [`Keyboard`]'s keys mean by default: the one [`RuleSet`] every
/// surface with a keyboard reads ([`SurfaceRules`]), its rules in the
/// [`UserAgent`](RuleOrigin::UserAgent) origin, so a document, and above it a
/// user, binds any of them otherwise.
///
/// A plugin adding an intent worked by a key declares its keys here, or in a
/// rule selecting the widget it belongs to where only that widget has it.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// beet_ui::intent!(
/// 	/// Jumps the player.
/// 	Jump,
/// 	"jump"
/// );
/// let mut app = App::new();
/// app.install_types::<Jump>();
/// KeyBindings::declare(
/// 	app.world_mut(),
/// 	Rule::new().with_value(Jump, ControlBinding::new("Space")),
/// );
/// ```
#[derive(Debug, Resource)]
pub struct KeyBindings(Entity);

impl FromWorld for KeyBindings {
	fn from_world(world: &mut World) -> Self {
		Self(world.spawn(RuleSet::default()).id())
	}
}

impl KeyBindings {
	/// Binds the intents `root` declares wherever a page is, with nothing
	/// focused included.
	pub fn declare(world: &mut World, root: Rule) {
		Self::rule_set_mut(world)
			.default_rule_mut()
			.push_declarations(root);
	}

	/// Binds the intents `rule` declares on the elements it selects.
	pub fn insert_rule(world: &mut World, rule: Rule) {
		Self::rule_set_mut(world)
			.insert_rule(rule.with_origin(RuleOrigin::UserAgent));
	}

	/// The rule set every keyboard ships.
	pub fn rule_set_mut(world: &mut World) -> Mut<'_, RuleSet> {
		let bindings = world.get_resource_or_init::<Self>().0;
		world
			.get_mut::<RuleSet>(bindings)
			.expect("the bindings of a keyboard live as long as its world")
	}
}

/// The bindings every page with focus has: on the page root `Tab` and
/// `Shift+Tab` step focus and `Escape` dismisses, and the focused element
/// activates on [`PrimaryInput`], bound to `Enter`, and to `Space` on a control
/// that is pressed, beside [`SecondaryInput`] on `Shift+Enter`.
pub(super) fn install_key_bindings(app: &mut App) {
	let world = app.world_mut();
	KeyBindings::declare(
		world,
		KeyShortcuts::bindings()
			.with_value(FocusNext, ControlBinding::new("Tab"))
			.with_value(
				FocusPrevious,
				ControlBinding::new("Tab").with_held(vec!["Shift".into()]),
			)
			.with_value(Dismiss, ControlBinding::new("Escape")),
	);
	KeyBindings::insert_rule(world, PrimaryInput::activates_focused());
	KeyBindings::insert_rule(world, PrimaryInput::pressed_by_space());
}

/// The text controls focused on each surface, whose typing keys are their own.
#[derive(SystemParam)]
pub(crate) struct FocusedText<'w, 's> {
	focused: Query<'w, 's, Entity, (With<Focus>, Without<NoTextEntry>)>,
	elements: ElementQuery<'w, 's>,
	surfaces: SurfaceQuery<'w, 's>,
	wraps: TextWraps<'w, 's>,
}

impl FocusedText<'_, '_> {
	/// Whether `key` pressed with `modifiers` edits or moves the caret in the
	/// text control focused on its surface, so means nothing else there.
	fn takes(&self, key: &KeyboardInput, modifiers: Modifiers) -> bool {
		KeyEdit::of(key, modifiers).is_some_and(|edit| {
			self.focused.iter().any(|entity| {
				self.surfaces.matches(entity, key.window)
					&& self
						.elements
						.get(entity)
						.is_ok_and(|view| super::is_text_control(&view))
					&& (!edit.needs_rows() || self.wraps.has_rows(entity))
			})
		})
	}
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
/// is no new press until then. A key the focused text control types is no
/// claimed press, and a held key's repeat is never owed, so one that would wait
/// is dropped.
pub(crate) fn take_turns(
	mut keys: UnroutedInput<KeyboardInput>,
	mut waiting: Local<Vec<KeyboardInput>>,
	mut frames: MessageWriter<RequestFrame>,
	mut modifiers: ResMut<SurfaceModifiers>,
	mut pressed: MessageWriter<SurfaceKey>,
	#[cfg(feature = "views")] mut views: InputViews,
	#[cfg_attr(not(feature = "views"), expect(unused_mut))]
	mut controls: ControlRouter,
	text: FocusedText,
) {
	// what waited goes ahead of what came since
	let mut queue = core::mem::take(&mut *waiting);
	queue.extend(keys.read());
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
			|| let_go.contains(&(window, key.key_code))
				&& !text.takes(&key, modifiers.held(window));
		if stopped.contains(&window) || is_press && waits {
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
		if controls.named(window, &key_control_name(&key)).is_some() {
			if !is_press {
				let_go.insert((window, key.key_code));
			} else if !SurfaceModifiers::is_modifier(&key)
				&& !text.takes(&key, modifiers.held(window))
			{
				// a modifier changes only what is pressed with it
				claimed.insert(window);
			}
		}
		left.push(key);
	}
	keys.replace(left);
	if !waiting.is_empty() {
		frames.write(RequestFrame);
	}
}

/// System: writes each key into the [`Control`] of its surface named for
/// it, in the order the keys came, so a press and its release in one frame
/// are both edges. A key no claim names has no control and is skipped, as is
/// one the focused text control types.
///
/// A press of a key already down, a held key's repeat, is a release and a
/// press, so a held `Tab` walks focus as a browser's does.
pub(super) fn write_key_controls(
	mut keys: MessageReader<KeyboardInput>,
	controls: ControlRouter,
	text: FocusedText,
	entities: Query<Entity>,
	mut modifiers: Local<SurfaceModifiers>,
	mut commands: Commands,
) {
	modifiers.retain_open(&entities);
	for key in keys.read() {
		modifiers.track(key);
		let Some(control) = controls.named(key.window, &key_control_name(key))
		else {
			continue;
		};
		match key.state {
			ButtonState::Pressed => {
				if text.takes(key, modifiers.held(key.window)) {
					continue;
				}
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

/// The control `key` is: a modifier's either side alike, ie `Shift`,
/// `Control`, `Alt` and `Super`, a letter the one it types, wherever a
/// keyboard's layout puts it, ie `KeyZ`, else its code's name, ie `Enter`.
pub(crate) fn key_control_name(key: &KeyboardInput) -> SmolStr {
	if let Key::Character(text) = &key.logical_key
		&& let Some(name) = KeyShortcuts::letter_control(text)
	{
		return name;
	}
	match key.key_code {
		KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift".into(),
		KeyCode::ControlLeft | KeyCode::ControlRight => "Control".into(),
		KeyCode::AltLeft | KeyCode::AltRight => "Alt".into(),
		KeyCode::SuperLeft | KeyCode::SuperRight => "Super".into(),
		other => format!("{other:?}").into(),
	}
}

/// The press and release of a paste of `text` into the surface `window`, each
/// line ending in a `\n` however whatever it was copied from ends its own.
#[cfg(any(
	feature = "tui",
	feature = "window",
	all(target_arch = "wasm32", feature = "surface_input")
))]
pub(crate) fn paste_inputs(text: &str, window: Entity) -> [KeyboardInput; 2] {
	let text = text.replace("\r\n", "\n").replace('\r', "\n");
	[ButtonState::Pressed, ButtonState::Released].map(|state| KeyboardInput {
		key_code: KeyCode::Paste,
		logical_key: Key::Paste,
		state,
		text: Some(text.as_str().into()),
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

/// Turns buffered key presses, a paste among them, into edits of the focused
/// entity's [`Value`] where its [`TextCaret`] is, and moves of that caret,
/// scoped per surface so each session types into its own focused field.
///
/// Only acts on a press (repeats flow through so held keys repeat), never on a
/// [`NoTextEntry`] focusable, whose keys are its own, and never on a key that
/// means nothing in a text field ([`KeyEdit::of`]), ie the `z` of ctrl+z. With no
/// focused entity, no `Value`, or no editing keys this turn, it is a no-op and
/// never marks `Changed`. A key's edits reach the focused element whose surface
/// matches the key's `window`. `pub` so consumers can order against it (eg form
/// submit runs after, so a one-frame input batch's chars land before its Enter
/// gathers them).
pub(crate) fn write_focus_input(
	mut keys: MessageReader<SurfaceKey>,
	// a wrap reads the values the fields and drafts write
	mut params: ParamSet<(
		TextWraps,
		Query<
			(Entity, &mut Value, Option<&Element>, Option<&NumberDraft>),
			(With<Focus>, Without<NoTextEntry>),
		>,
		Query<&mut Value, Without<Focus>>,
	)>,
	focused: Query<Entity, (With<Focus>, Without<NoTextEntry>)>,
	cells: Query<(Entity, &CellEdit), With<Focus>>,
	carets: Query<&TextCaret>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) {
	// collect editing keys grouped by their source surface (window).
	let mut edits_by_window = HashMap::<Entity, Vec<KeyEdit>>::default();
	for SurfaceKey { key, modifiers } in keys.read() {
		if let Some(edit) = KeyEdit::of(key, *modifiers) {
			edits_by_window.entry(key.window).or_default().push(edit);
		}
	}
	if edits_by_window.is_empty() {
		return;
	}
	let edits_of = |entity: Entity| {
		edits_by_window
			.iter()
			.filter(|(window, _)| surfaces.matches(entity, **window))
			.flat_map(|(_, edits)| edits.iter().cloned())
			.collect::<Vec<_>>()
	};
	let caret_of =
		|entity: Entity| carets.get(entity).copied().unwrap_or_default();

	// a table cell's draft is its text node's value, not its own
	for (cell, edit) in cells.iter() {
		let edits = edits_of(cell);
		if !edits.is_empty()
			&& let Ok(draft) = params.p2().get_mut(edit.text())
			&& let Some(text) = typed_text(&draft)
		{
			let field = FieldText {
				text,
				caret: caret_of(cell),
				wrap: default(),
				multiline: false,
			};
			if let Some(caret) = edit_text(draft, field, edits) {
				commands.entity(cell).try_insert(caret);
			}
		}
	}

	let wraps = focused
		.iter()
		.map(|entity| (entity, params.p0().of(entity)))
		.collect::<HashMap<_, _>>();
	for (entity, mut value, element, draft) in params.p1().iter_mut() {
		// a `<select>`'s value is a chosen option, never typed text: typing on
		// one refines its dropdown instead (the charcell `SelectPlugin`).
		let tag = element.map(|element| element.tag());
		let edits = edits_of(entity);
		if tag == Some("select") || edits.is_empty() {
			continue;
		}
		let shown = draft.and_then(|draft| draft.over(&value));
		let Some(text) = typed_text(shown.unwrap_or(&value)) else {
			continue;
		};
		let field = FieldText {
			text,
			caret: caret_of(entity),
			wrap: wraps.get(&entity).copied().unwrap_or_default(),
			multiline: tag == Some("textarea"),
		};
		let mut entity = commands.entity(entity);
		if matches!(*value, Value::Str(_) | Value::Null) {
			let before = field.text.clone();
			if let Some(caret) = edit_text(value.reborrow(), field, edits) {
				entity.try_insert(caret);
			}
			// a caret only moved leaves nothing typed for a reload to keep
			if typed_text(&value).as_ref() != Some(&before) {
				entity.try_insert(TypedIn);
			}
			continue;
		}
		entity.try_insert(TypedIn);
		let (caret, next) = edit_number(value, draft.cloned(), field, edits);
		if let Some(caret) = caret {
			entity.try_insert(caret);
		}
		match next {
			Some(draft) => {
				entity.try_insert(draft);
			}
			None if draft.is_some() => {
				entity.try_remove::<NumberDraft>();
			}
			None => {}
		}
	}
}

/// What a field of `value` shows as typed, `None` for what holds no text, ie a
/// bool, which is not edited.
fn typed_text(value: &Value) -> Option<String> {
	match value {
		Value::Null => Some(String::new()),
		Value::Str(_) | Value::Int(_) | Value::Uint(_) | Value::Float(_) => {
			Some(value.to_string())
		}
		_ => None,
	}
}

/// Makes `edits` to `field`, the text of `value`, which is marked changed only
/// as its text is, returning where the caret then is, `None` where they did
/// nothing.
fn edit_text(
	mut value: Mut<Value>,
	mut field: FieldText,
	edits: Vec<KeyEdit>,
) -> Option<TextCaret> {
	let before = field.clone();
	field.apply_all(&edits);
	let caret = field.caret_since(&before);
	if field.text != before.text {
		*value = Value::str(field.text);
	}
	caret
}

/// Makes `edits` to `field`, the text of the number `value` with `draft` typed
/// over it, returning where the caret then is, `None` where they did nothing,
/// and what is typed over the number where it does not spell it. An edit that
/// starts no number, ie a letter, is refused, and the value is marked changed
/// only as it changes.
fn edit_number(
	mut value: Mut<Value>,
	mut draft: Option<NumberDraft>,
	mut field: FieldText,
	edits: Vec<KeyEdit>,
) -> (Option<TextCaret>, Option<NumberDraft>) {
	let before = field.clone();
	for edit in &edits {
		let mut next = field.clone();
		next.apply(edit);
		if next.text != field.text {
			let Some((number, typed)) =
				NumberDraft::edit(&value, draft.as_ref(), |text| {
					*text = next.text.clone()
				})
			else {
				continue;
			};
			value.set_if_neq(number);
			draft = typed;
		}
		field = next;
	}
	(field.caret_since(&before), draft)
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
			Key::Space => KeyCode::Space,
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
		let window = app.world_mut().spawn(Keyboard).id();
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

	crate::intent!(
		/// Asked of the text being typed in.
		Asked,
		"test-asked"
	);

	/// Records the [`Asked`] edges pressed.
	#[derive(Default, Resource)]
	struct Asks(Vec<Entity>);

	/// An app whose keyboard binds [`Asked`] to `keys`.
	fn asked_by(keys: &str) -> App {
		let mut app = app();
		app.install_types::<Asked>()
			.init_resource::<Asks>()
			.add_observer(|ev: On<IntentEdge>, mut asks: ResMut<Asks>| {
				if ev.pressed && ev.is::<Asked>() {
					asks.0.push(ev.entity);
				}
			});
		KeyBindings::declare(
			app.world_mut(),
			Rule::new().with_value(Asked, Binding::parse(keys).unwrap()),
		);
		app
	}

	/// An edge of the key `code`, a window naming the character whatever is
	/// held with it.
	fn edge(
		window: Entity,
		code: KeyCode,
		state: ButtonState,
	) -> KeyboardInput {
		KeyboardInput {
			key_code: code,
			logical_key: match code {
				KeyCode::KeyU => char_key("u"),
				KeyCode::KeyW => char_key("w"),
				KeyCode::KeyZ => char_key("z"),
				KeyCode::Backspace => Key::Backspace,
				KeyCode::ShiftLeft => Key::Shift,
				_ => Key::Control,
			},
			state,
			text: None,
			repeat: false,
			window,
		}
	}

	/// A key pressed with ctrl held in a text control means what is bound to
	/// it, typing nothing, and a shift held across frames joins it.
	#[beet_core::test]
	fn a_modified_key_means_its_binding() {
		let mut app = asked_by("Control+Shift+KeyZ");
		let (window, input) = on_surface(
			&mut app,
			(Element::new("input"), Focus, Value::str("")),
		);
		app.update();
		use ButtonState::*;
		for (code, state) in [
			(KeyCode::ControlLeft, Pressed),
			(KeyCode::KeyZ, Pressed),
			(KeyCode::KeyZ, Released),
			(KeyCode::ShiftLeft, Pressed),
		] {
			app.world_mut().write_message(edge(window, code, state));
		}
		app.update();
		app.world().resource::<Asks>().0.len().xpect_eq(0);
		app.world_mut()
			.write_message(edge(window, KeyCode::KeyZ, Pressed));
		app.update();
		app.world().resource::<Asks>().0.len().xpect_eq(1);
		value_of(&app, input).xpect_eq(Value::str(""));
	}

	/// A bare key bound on the page is typed in a focused text control, and
	/// means its binding with a button focused instead.
	#[beet_core::test]
	fn a_text_control_types_a_bound_key() {
		let mut app = asked_by("KeyZ");
		let (window, input) = on_surface(
			&mut app,
			(Element::new("input"), Focus, Value::str("")),
		);
		app.update();
		// twice in the one frame, owing nothing to the page's bindings
		type_keys(&mut app, window, [char_key("z"), char_key("z")]);
		value_of(&app, input).xpect_eq(Value::str("zz"));
		app.world().resource::<Asks>().0.len().xpect_eq(0);

		let (window, _) = on_surface(&mut app, (Element::new("button"), Focus));
		app.update();
		type_keys(&mut app, window, [char_key("z")]);
		app.world().resource::<Asks>().0.len().xpect_eq(1);
	}

	/// A surface with no keyboard ships no keys, so nothing is bound on its
	/// page though another surface's is.
	#[beet_core::test]
	fn binds_the_surfaces_with_a_keyboard_alone() {
		let mut app = asked_by("KeyZ");
		let [with, without] = [true, false].map(|has_keyboard| {
			let window = app.world_mut().spawn_empty().id();
			if has_keyboard {
				app.world_mut().entity_mut(window).insert(Keyboard);
			}
			app.world_mut()
				.spawn((Element::new("main"), SurfaceRef(window)));
			window
		});
		app.update();
		type_keys(&mut app, without, [char_key("z")]);
		app.world().resource::<Asks>().0.len().xpect_eq(0);
		type_keys(&mut app, with, [char_key("z")]);
		app.world().resource::<Asks>().0.len().xpect_eq(1);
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
		let window_a = app.world_mut().spawn(Keyboard).id();
		let window_b = app.world_mut().spawn(Keyboard).id();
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

	/// One backspace takes the whole of what one key typed.
	#[beet_core::test]
	fn backspace_takes_a_whole_emoji() {
		let mut app = app();
		let (window, entity) =
			on_surface(&mut app, (Focus, Value::str("hi👍🏽")));
		type_keys(&mut app, window, [Key::Backspace]);
		value_of(&app, entity).xpect_eq(Value::str("hi"));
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

	/// A paste's lines end one way, however what it was copied from ends its
	/// own.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn pasted_lines_end_one_way() {
		paste_inputs("fn peel()\r\n\tgrate\rboil\n", Entity::PLACEHOLDER)[0]
			.xref()
			.xmap(pasted_text)
			.xpect_eq(Some("fn peel()\n\tgrate\nboil\n"));
	}

	/// A line break pasted into a field of one line parts its words.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn pasted_lines_are_parted_in_one() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("to ")));
		for input in paste_inputs("peel\nand boil\n", window) {
			app.world_mut().write_message(input);
		}
		app.update();
		value_of(&app, entity).xpect_eq(Value::str("to peel and boil"));
	}

	/// The caret starts past the last letter, where there is nothing to take.
	#[beet_core::test]
	fn delete_takes_nothing_before_the_caret() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("hi")));
		type_keys(&mut app, window, [Key::Delete]);
		value_of(&app, entity).xpect_eq(Value::str("hi"));
	}

	/// A key acts where the caret is, and moves of it alone are no change to
	/// the value.
	#[beet_core::test]
	fn edits_where_the_caret_is() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::str("mik")));
		app.update(); // clear the spawn-time Changed tick
		type_keys(&mut app, window, [Key::ArrowLeft]);
		changed_count(&mut app).xpect_eq(0);
		type_keys(&mut app, window, [char_key("l")]);
		value_of(&app, entity).xpect_eq(Value::str("milk"));
		type_keys(&mut app, window, [Key::Home, char_key("a"), Key::Space]);
		value_of(&app, entity).xpect_eq(Value::str("a milk"));
		type_keys(&mut app, window, [Key::Delete, Key::End, char_key("s")]);
		value_of(&app, entity).xpect_eq(Value::str("a ilks"));
		// what the focus left is at its end again
		type_keys(&mut app, window, [Key::Home]);
		app.world_mut().entity_mut(entity).remove::<Focus>();
		app.update();
		app.world_mut().entity_mut(entity).insert(Focus);
		type_keys(&mut app, window, [char_key("!")]);
		value_of(&app, entity).xpect_eq(Value::str("a ilks!"));
	}

	/// The chords a shell takes a word and a line by, `Ctrl+Backspace` beside
	/// them, take no letter of their own.
	#[beet_core::test]
	fn chords_take_a_word_and_a_line() {
		let mut app = app();
		let (window, entity) =
			on_surface(&mut app, (Focus, Value::str("two red apples")));
		let mut chord = |key: KeyCode| {
			for (code, state) in [
				(KeyCode::ControlLeft, ButtonState::Pressed),
				(key, ButtonState::Pressed),
				(key, ButtonState::Released),
				(KeyCode::ControlLeft, ButtonState::Released),
			] {
				app.world_mut().write_message(edge(window, code, state));
			}
			app.update();
			value_of(&app, entity)
		};
		chord(KeyCode::KeyW).xpect_eq(Value::str("two red "));
		chord(KeyCode::Backspace).xpect_eq(Value::str("two "));
		chord(KeyCode::KeyU).xpect_eq(Value::str(""));
	}

	/// A value written by anything else leaves the caret within it.
	#[beet_core::test]
	fn a_value_set_elsewhere_keeps_the_caret_within() {
		let mut app = app();
		let (window, entity) =
			on_surface(&mut app, (Focus, Value::str("apples")));
		// five bytes in, past the end of the first, and part way through what
		// the second shows as one letter
		for (text, typed) in [("fig", "figs"), ("a👍🏽", "as👍🏽"), ("", "s")]
		{
			app.world_mut()
				.entity_mut(entity)
				.insert((TextCaret::new("apples", 5), Value::str(text)));
			type_keys(&mut app, window, [char_key("s")]);
			value_of(&app, entity).xpect_eq(Value::str(typed));
		}
	}

	/// A number is typed in where the caret is, what makes none refused there.
	#[beet_core::test]
	fn a_number_is_typed_in_within() {
		let mut app = app();
		let (window, entity) = on_surface(&mut app, (Focus, Value::Int(13)));
		type_keys(&mut app, window, [
			Key::ArrowLeft,
			char_key("x"),
			char_key("2"),
		]);
		value_of(&app, entity).xpect_eq(Value::Int(123));
		type_keys(&mut app, window, [Key::Delete, Key::Home, char_key("-")]);
		value_of(&app, entity).xpect_eq(Value::Int(-12));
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
		let window = app.world_mut().spawn(Keyboard).id();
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
		let window = app.world_mut().spawn(Keyboard).id();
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

	/// `Space` presses a focused button or box, as in a browser, and never
	/// follows a link.
	#[beet_core::test]
	fn space_presses_what_is_pressed() {
		#[derive(Resource, Default)]
		struct Activated(Vec<Entity>);
		let mut app = app();
		app.init_resource::<Activated>().add_observer(
			|ev: On<PointerUp>, mut activated: ResMut<Activated>| {
				activated.0.push(ev.event_target());
			},
		);
		let button = app.world_mut().spawn(Element::new("button")).id();
		let checkbox = app
			.world_mut()
			.spawn((
				Element::new("input"),
				Attribute::bundle("type", "checkbox"),
			))
			.id();
		let link = app.world_mut().spawn(Element::new("a")).id();
		let window = app.world_mut().spawn(Keyboard).id();
		app.world_mut()
			.spawn(SurfaceRef(window))
			.add_children(&[button, checkbox, link]);
		app.update();

		for entity in [button, checkbox, link] {
			type_keys(&mut app, window, [Key::Tab]);
			is_focused(&app, entity).xpect_true();
			type_keys(&mut app, window, [Key::Space]);
		}
		let activated =
			core::mem::take(&mut app.world_mut().resource_mut::<Activated>().0);
		activated.contains(&button).xpect_true();
		activated.contains(&checkbox).xpect_true();
		activated.contains(&link).xpect_false();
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
		let window = app.world_mut().spawn(Keyboard).id();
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
		let window = app.world_mut().spawn(Keyboard).id();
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
