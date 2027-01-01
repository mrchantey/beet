//! [`SceneHistory`]: the open scene's undo and redo, as buttons and keys.
use super::SceneEditorRoot;
use super::SceneQuery;
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Undo and redo of the open scene's edits, its [`EditHistory`]: two
/// buttons, each disabled at its end of the history, and the editor's
/// [`Undo`] and [`Redo`], by default ctrl+z and ctrl+shift+z or ctrl+y. The
/// editor claims them, so a browser's own undo of a focused input never runs
/// too. One undo reverts one edit whole, however many fields it wrote.
#[template]
pub fn SceneHistory() -> impl Bundle {
	rsx! {
		<div {Classes::new([SCENE_HISTORY])}>
			<Button
				action=true
				variant={ButtonVariant::Text}
				{HistoryAction::Undo}
			>"Undo"</Button>
			<Button
				action=true
				variant={ButtonVariant::Text}
				{HistoryAction::Redo}
			>"Redo"</Button>
		</div>
	}
}

crate::intent_table! {
	/// The intents stepping an editor's history. A mac's command is `Super`, and
	/// a terminal sends ctrl+shift+z as ctrl+z, so `KeyY` redoes too.
	pub(super) HistoryIntents: HistoryAction {
		/// Reverts the last edit of the claimant.
		Undo, "undo", HistoryAction::Undo, "Control+KeyZ, Super+KeyZ";
		/// Applies the edit after the one the claimant shows.
		Redo, "redo", HistoryAction::Redo, "Control+Shift+KeyZ, Super+Shift+KeyZ, Control+KeyY, Super+KeyY";
	}
}

/// A step along the open scene's [`EditHistory`], what a [`SceneHistory`]
/// button and the editor's keys ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(step_on_activate))]
pub(super) enum HistoryAction {
	/// Revert the last edit shown.
	Undo,
	/// Apply the edit after the one shown.
	Redo,
}

impl HistoryAction {
	/// Whether `history` has a step this way to take.
	fn can(self, history: &EditHistory) -> bool {
		match self {
			Self::Undo => history.can_undo(),
			Self::Redo => history.can_redo(),
		}
	}

	/// Take this step along the history of the scene open on `host`, where
	/// one is open.
	fn step(self, world: &mut World, host: Entity) {
		if !world.entity(host).contains::<EditHistory>() {
			return;
		}
		let stepped = match self {
			Self::Undo => SceneDocument::undo(world, host),
			Self::Redo => SceneDocument::redo(world, host),
		};
		if let Err(err) = stepped {
			world.handle_command_error::<SceneDocument>(err);
		}
	}
}

/// Observer: a [`SceneHistory`] button steps its editor's open scene.
fn step_on_activate(
	ev: On<PointerUp>,
	actions: Query<&HistoryAction>,
	scene: SceneQuery,
	mut commands: Commands,
) {
	let button = ev.event_target();
	let (Ok(action), Some(host)) = (actions.get(button), scene.host(button))
	else {
		return;
	};
	let action = *action;
	commands.queue(move |world: &mut World| action.step(world, host));
}

/// The keys of [`HistoryIntents`] in an editor.
pub(super) fn history_bindings() -> Rule {
	HistoryIntents::bind(
		Rule::new()
			.with_selector(Selector::class(SCENE_EDITOR))
			.with_origin(RuleOrigin::UserAgent),
	)
}

/// Observer: [`Undo`] and [`Redo`] step the open scene of the editor claiming
/// them, or of the one previewing it.
pub(super) fn step_on_intent(
	ev: On<IntentEdge>,
	editors: Query<&RecordRef, With<SceneEditorRoot>>,
	previewed: AncestorQuery<(), With<Previewed>>,
	tree: RenderTreeQuery,
	mut commands: Commands,
) {
	if ev.pressed
		&& let Some(action) = HistoryIntents::asked(&ev)
		&& let Some(record) = tree
			.iter_ancestors_inclusive(ev.entity)
			.filter(|entity| !previewed.contains(*entity))
			.find_map(|entity| editors.get(entity).ok())
	{
		let host = record.record();
		commands.queue(move |world: &mut World| action.step(world, host));
	}
}

/// System: each [`SceneHistory`] button disabled at its end of its open
/// scene's history, the `disabled` attribute a browser reads and the
/// [`ElementState::Disabled`] the style rules match.
pub(super) fn disable_history_ends(
	buttons: Query<(Entity, &HistoryAction)>,
	scene: SceneQuery,
	histories: Query<&EditHistory>,
	mut elements: ElementQueryMut,
	mut states: Query<&mut ElementStateMap>,
	mut commands: Commands,
) {
	for (button, action) in buttons.iter() {
		let enabled = scene
			.host(button)
			.and_then(|host| histories.get(host).ok())
			.is_some_and(|history| action.can(history));
		let Ok(mut element) = elements.get_mut(button) else {
			continue;
		};
		match (enabled, element.contains_attribute("disabled")) {
			(true, true) => {
				element.remove_attribute("disabled");
			}
			(false, false) => {
				element.set_attribute("disabled", true);
			}
			_ => {}
		}
		match states.get_mut(button) {
			Ok(mut states) => {
				let disabled = states.contains(&ElementState::Disabled);
				if enabled && disabled {
					states.remove(&ElementState::Disabled);
				} else if !enabled && !disabled {
					states.insert(ElementState::Disabled);
				}
			}
			Err(_) if !enabled => {
				commands
					.entity(button)
					.insert(ElementStateMap::with(ElementState::Disabled));
			}
			Err(_) => {}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::widgets::scene_editor::test_ext;

	/// The heading's text node `garden` set to `text` from outside the
	/// editor, then settled, one edit of the open scene.
	async fn rename(
		world: &mut World,
		host: Entity,
		garden: &EntityKey,
		text: &'static str,
	) {
		let garden = garden.clone();
		test_ext::edit(world, host, move |scene| {
			SceneEntities::of_mut(scene)
				.unwrap()
				.insert_component(garden, &DefId::of::<Value>(), text)
				.unwrap();
		});
		test_ext::settle(world).await;
	}

	/// An editor whose page's heading was renamed twice, `Orchard` then
	/// `Meadow`: `(world, host, garden, text)`, `garden` the key of the
	/// heading's text node and `text` its live entity.
	#[cfg(feature = "keyboard")]
	async fn renamed_twice() -> (World, Entity, EntityKey, Entity) {
		let (mut world, host) = test_ext::editor().await;
		let garden = test_ext::key(&world, host, "\"Garden\"");
		let text = test_ext::live(&mut world, &garden);
		rename(&mut world, host, &garden, "Orchard").await;
		rename(&mut world, host, &garden, "Meadow").await;
		(world, host, garden, text)
	}

	/// The text the live heading shows.
	fn heading(world: &World, heading: Entity) -> String {
		world
			.get::<Value>(heading)
			.unwrap()
			.as_str()
			.unwrap()
			.to_string()
	}

	/// The [`SceneHistory`] button for `action`.
	fn button(world: &mut World, action: HistoryAction) -> Entity {
		world
			.query::<(Entity, &HistoryAction)>()
			.iter(world)
			.find(|(_, found)| **found == action)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// Whether the button for `action` is disabled, as the browser and the
	/// style rules each read it.
	fn disabled(world: &mut World, action: HistoryAction) -> bool {
		let button = button(world, action);
		world
			.run_system_once(move |elements: ElementQuery| {
				let element = elements.get(button).unwrap();
				let by_attribute = element.attribute("disabled").is_some();
				let by_state = element.contains_state(&ElementState::Disabled);
				by_attribute.xpect_eq(by_state);
				by_state
			})
			.unwrap()
	}

	/// Press `action`'s button, then settle.
	async fn press(world: &mut World, action: HistoryAction) {
		let button = button(world, action);
		test_ext::click_world(world, button);
		test_ext::settle(world).await;
	}

	/// The buttons undo and redo one edit each, each disabled at its end of
	/// the history.
	#[beet_core::test]
	async fn buttons_step_along_the_history() {
		let (mut world, host) = test_ext::editor().await;
		disabled(&mut world, HistoryAction::Undo).xpect_true();
		disabled(&mut world, HistoryAction::Redo).xpect_true();
		test_ext::render_html(&mut world).xpect_contains("disabled");
		let garden = test_ext::key(&world, host, "\"Garden\"");
		let text = test_ext::live(&mut world, &garden);
		rename(&mut world, host, &garden, "Orchard").await;
		rename(&mut world, host, &garden, "Meadow").await;
		disabled(&mut world, HistoryAction::Undo).xpect_false();
		disabled(&mut world, HistoryAction::Redo).xpect_true();

		press(&mut world, HistoryAction::Undo).await;
		heading(&world, text).xpect_eq("Orchard");
		disabled(&mut world, HistoryAction::Redo).xpect_false();
		press(&mut world, HistoryAction::Undo).await;
		heading(&world, text).xpect_eq("Garden");
		disabled(&mut world, HistoryAction::Undo).xpect_true();
		press(&mut world, HistoryAction::Redo).await;
		heading(&world, text).xpect_eq("Orchard");
		// the tree follows the step too
		test_ext::render_charcell(&mut world).xpect_contains("\"Orchard\"");
	}

	/// A press and release on `window` of a key named `code` with those of
	/// `held` down, then a settle.
	#[cfg(feature = "keyboard")]
	async fn press_key(
		world: &mut World,
		window: Entity,
		held: &[bevy::input::keyboard::KeyCode],
		code: bevy::input::keyboard::KeyCode,
	) {
		use bevy::input::ButtonState;
		use bevy::input::keyboard::Key;
		use bevy::input::keyboard::KeyboardInput;
		use bevy::input::keyboard::NativeKey;
		let mut key = |key_code, state| {
			world.write_message(KeyboardInput {
				key_code,
				logical_key: Key::Unidentified(NativeKey::Unidentified),
				state,
				text: None,
				repeat: false,
				window,
			});
		};
		held.iter()
			.for_each(|held| key(*held, ButtonState::Pressed));
		key(code, ButtonState::Pressed);
		key(code, ButtonState::Released);
		held.iter()
			.for_each(|held| key(*held, ButtonState::Released));
		test_ext::settle(world).await;
	}

	/// The editor's root shown on a surface of its own.
	#[cfg(feature = "keyboard")]
	async fn on_a_surface(world: &mut World) -> Entity {
		let window = world.spawn(Keyboard).id();
		let editor = test_ext::editor_root(world);
		world.entity_mut(editor).insert(SurfaceRef(window));
		test_ext::settle(world).await;
		window
	}

	/// The keys reach the editor on the surface they were pressed on, with
	/// nothing focused: ctrl+z undoes, ctrl+y and ctrl+shift+z redo.
	#[cfg(feature = "keyboard")]
	#[beet_core::test]
	async fn keys_step_along_the_history() {
		use bevy::input::keyboard::KeyCode::AltLeft;
		use bevy::input::keyboard::KeyCode::ControlLeft;
		use bevy::input::keyboard::KeyCode::KeyY;
		use bevy::input::keyboard::KeyCode::KeyZ;
		use bevy::input::keyboard::KeyCode::ShiftLeft;
		let (mut world, _, _, text) = renamed_twice().await;
		let window = on_a_surface(&mut world).await;
		for (held, code, shown) in [
			([ControlLeft].as_slice(), KeyZ, "Orchard"),
			(&[ControlLeft], KeyZ, "Garden"),
			(&[ControlLeft, ShiftLeft], KeyZ, "Orchard"),
			(&[ControlLeft], KeyY, "Meadow"),
			// keys the editor binds nothing to
			(&[AltLeft], KeyZ, "Meadow"),
		] {
			press_key(&mut world, window, held, code).await;
			heading(&world, text).xpect_eq(shown);
		}
	}

	/// A rule binds the editor's undo to another key, which its own no longer
	/// means.
	#[cfg(feature = "keyboard")]
	#[beet_core::test]
	async fn a_rule_rebinds_undo() {
		use bevy::input::keyboard::KeyCode::AltLeft;
		use bevy::input::keyboard::KeyCode::ControlLeft;
		use bevy::input::keyboard::KeyCode::KeyU;
		use bevy::input::keyboard::KeyCode::KeyZ;
		let (mut world, _, _, text) = renamed_twice().await;
		world.global_mut().get_or_init::<RuleSet>().insert_rule(
			Rule::new()
				.with_selector(Selector::class(SCENE_EDITOR))
				.with_value(Undo, Binding::parse("Alt+KeyU").unwrap()),
		);
		let window = on_a_surface(&mut world).await;
		press_key(&mut world, window, &[ControlLeft], KeyZ).await;
		heading(&world, text).xpect_eq("Meadow");
		press_key(&mut world, window, &[AltLeft], KeyU).await;
		heading(&world, text).xpect_eq("Orchard");
	}

	/// The page recompiled from outside the editor reopens it, its history
	/// begun again at what the package now shows.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_recompile_from_outside_restarts_the_history() {
		let (mut world, host, source) = test_ext::editor_compiling().await;
		let garden = test_ext::key(&world, host, "\"Garden\"");
		rename(&mut world, host, &garden, "Orchard").await;
		world
			.get::<EditHistory>(host)
			.unwrap()
			.can_undo()
			.xpect_true();
		source
			.insert(
				&test_ext::PAGE_PATH,
				"<main><h1>Garden</h1></main>".to_string(),
			)
			.await
			.unwrap();
		test_ext::settle(&mut world).await;
		test_ext::settle(&mut world).await;
		let editor = test_ext::editor_root(&mut world);
		let host = world.get::<RecordRef>(editor).unwrap().record();
		// the paragraph the source no longer holds is gone, the edit kept
		test_ext::render_charcell(&mut world)
			.xpect_contains("\"Orchard\"")
			.xnot()
			.xpect_contains("#0/p.0");
		let history = world.get::<EditHistory>(host).unwrap();
		history.can_undo().xpect_false();
		history.can_redo().xpect_false();
	}

	/// A character typed at any frame of a reload, so held by its field and not
	/// yet by the scene as the reload lands, is kept or said to be dropped.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_character_typed_at_a_reload_is_kept_or_told() {
		for frame in 0..8 {
			let (mut world, host, source) = test_ext::editor_compiling().await;
			let garden = test_ext::key(&world, host, "\"Garden\"");
			test_ext::select(&mut world, &garden);
			let field = world
				.query::<(Entity, &Element, &Value)>()
				.iter(&world)
				.find(|(_, element, value)| {
					matches!(element.tag(), "input" | "textarea")
						&& **value == Value::str("Garden")
				})
				.map(|(entity, ..)| entity)
				.unwrap();
			let frames = Store::<usize>::default();
			let typed = Store::<bool>::default();
			let (count, has_typed) = (frames.clone(), typed.clone());
			world.resource_mut::<Schedules>().add_systems(
				Last,
				move |mut values: Query<&mut Value>| {
					if count.get() == frame
						&& let Ok(mut value) = values.get_mut(field)
					{
						*value = Value::str("Gardens");
						has_typed.set(true);
					}
					count.set(count.get() + 1);
				},
			);
			source
				.insert(
					&test_ext::PAGE_PATH,
					"<main><h1>Garden</h1><h2>Beds</h2></main>".to_string(),
				)
				.await
				.unwrap();
			for _ in 0..4 {
				test_ext::settle(&mut world).await;
			}
			let shown = test_ext::render_charcell(&mut world);
			shown.as_str().xpect_contains("\"Beds\"");
			let is_kept =
				shown.contains("\"Gardens\"") || shown.contains("not kept");
			(frame, is_kept).xpect_eq((frame, typed.get()));
			// the editor had opened again before a later frame
			if frame == 0 {
				typed.get().xpect_true();
			}
		}
	}
}
