//! [`SceneHistory`]: the open scene's undo and redo, as buttons and keys.
use super::SceneEditorRoot;
use super::SceneQuery;
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Undo and redo of the open scene's edits, its [`EditHistory`]: two
/// buttons, each disabled at its end of the history, and the editor's keys,
/// ctrl+z to undo and ctrl+shift+z or ctrl+y to redo, on either surface
/// ([`KeyChord`]), the editor claiming them so a browser's own undo of a
/// focused input never runs too. One undo reverts one edit whole, however many fields it
/// wrote.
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
	/// The editor's keys and the step each asks for.
	const KEYS: [(&'static str, Self); 3] = [
		("ctrl+z", Self::Undo),
		("ctrl+shift+z", Self::Redo),
		("ctrl+y", Self::Redo),
	];

	/// The editor's keys as its root claims them ([`KeyChord::CLAIMS`]), so a
	/// browser's own undo never runs beside the editor's.
	pub(super) fn claims() -> String {
		Self::KEYS
			.into_iter()
			.map(|(keys, _)| keys)
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// The step a chord asks for, if any.
	fn of(chord: &KeyChord) -> Option<Self> {
		Self::KEYS
			.into_iter()
			.find(|(keys, _)| chord.is(keys))
			.map(|(_, action)| action)
	}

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

/// Observer: the editor's keys step the open scene of every editor on the
/// surface the chord was pressed on, wherever within it the focus is.
pub(super) fn step_on_key(
	ev: On<KeyChord>,
	editors: Query<(Entity, &RecordRef), With<SceneEditorRoot>>,
	previewed: AncestorQuery<(), With<Previewed>>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) {
	// once per chord, at its target, never at each ancestor it bubbles to
	let pressed = ev.original_event_target();
	if ev.event_target() != pressed {
		return;
	}
	let Some(action) = HistoryAction::of(ev.event()) else {
		return;
	};
	let surface = surfaces.surface_of(pressed);
	for (_, record) in editors.iter().filter(|(editor, _)| {
		!previewed.contains(*editor) && surfaces.surface_of(*editor) == surface
	}) {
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
		test_ext::render_html(&mut world)
			.xpect_contains("disabled")
			// the browser's own undo never runs beside the editor's
			.xpect_contains(r#"data-key-chords="ctrl+z ctrl+shift+z ctrl+y""#);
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

	/// The browser raises a chord on the element pressed on, or the page:
	/// ctrl+z undoes and ctrl+shift+z or ctrl+y redoes.
	#[beet_core::test]
	async fn keys_step_along_the_history_in_the_browser() {
		let (mut world, _, _, text) = renamed_twice().await;
		let chord = async |world: &mut World, key: &str, keys: Modifiers| {
			let editor = test_ext::editor_root(world);
			world.entity_mut(editor).trigger(KeyChord::new(key, keys));
			test_ext::settle(world).await;
		};
		chord(&mut world, "z", Modifiers::CTRL).await;
		heading(&world, text).xpect_eq("Orchard");
		chord(&mut world, "z", Modifiers::CTRL).await;
		heading(&world, text).xpect_eq("Garden");
		chord(&mut world, "z", Modifiers::CTRL | Modifiers::SHIFT).await;
		heading(&world, text).xpect_eq("Orchard");
		chord(&mut world, "y", Modifiers::CTRL).await;
		heading(&world, text).xpect_eq("Meadow");
		// a chord the editor has no step for does nothing
		chord(&mut world, "z", Modifiers::ALT).await;
		heading(&world, text).xpect_eq("Meadow");
	}

	/// The terminal's keys reach the editor on the surface they were pressed
	/// on, with nothing focused: ctrl+z undoes and ctrl+y redoes. The keys
	/// are read only with the `keyboard` feature.
	#[cfg(feature = "keyboard")]
	#[beet_core::test]
	async fn keys_step_along_the_history_in_the_terminal() {
		use bevy::input::ButtonState;
		use bevy::input::keyboard::Key;
		use bevy::input::keyboard::KeyCode;
		use bevy::input::keyboard::KeyboardInput;

		let (mut world, _, _, text) = renamed_twice().await;
		let window = world.spawn_empty().id();
		let editor = test_ext::editor_root(&mut world);
		world.entity_mut(editor).insert(SurfaceRef(window));
		let key = |code: KeyCode, state: ButtonState| KeyboardInput {
			key_code: code,
			logical_key: Key::Unidentified(
				bevy::input::keyboard::NativeKey::Unidentified,
			),
			state,
			text: None,
			repeat: false,
			window,
		};
		let press = async |world: &mut World, code: KeyCode| {
			for input in [
				key(KeyCode::ControlLeft, ButtonState::Pressed),
				key(code, ButtonState::Pressed),
				key(code, ButtonState::Released),
				key(KeyCode::ControlLeft, ButtonState::Released),
			] {
				world.write_message(input);
			}
			test_ext::settle(world).await;
		};
		press(&mut world, KeyCode::KeyZ).await;
		heading(&world, text).xpect_eq("Orchard");
		press(&mut world, KeyCode::KeyY).await;
		heading(&world, text).xpect_eq("Meadow");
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
}
