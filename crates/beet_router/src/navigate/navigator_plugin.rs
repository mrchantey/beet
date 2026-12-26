use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "surface_input")]
use beet_ui::prelude::*;

#[derive(Default)]
pub struct NavigatorPlugin;

impl Plugin for NavigatorPlugin {
	fn build(&self, app: &mut App) {
		// link click handling (internal nav vs external open) lives in
		// OpenLinkPlugin, which classifies a clicked `<a>` and routes it.
		app.install_types::<OpenLinkPlugin>();
		// finalize a terminal session's last page-view dwell when its navigator is
		// removed (the session closes); a no-op without an analytics observer.
		app.add_observer(finalize_page_view_on_remove);
		// keyboard history shortcuts (alt+left/right) ride the surface input
		// layer, a terminal's and a window's. The message registration is
		// idempotent and makes the shortcut system validate even when no input
		// plugin is composed in. Stepping between sibling cards (`card_nav`)
		// lives in `CardStackPlugin`, opt-in via a `CardDeck` router marker so
		// the docs TUI keeps its plain-arrow scroll.
		#[cfg(feature = "surface_input")]
		app.add_message::<bevy::input::keyboard::KeyboardInput>()
			.add_systems(Update, nav_shortcuts);
		// the `TuiServer` registers its own boot (`StartRunning<Request>`) and teardown
		// observers in its `on_add` hook, so there is no central registry to
		// populate here; `beet_net` stays ignorant of the TUI.
	}
}

/// System: alt+left / alt+right drive the navigator back / forward, the browser's
/// history shortcuts, scoped per surface so each session navigates its own history.
///
/// The scroll input ignores alt+arrows, so plain arrows still scroll.
#[cfg(feature = "surface_input")]
fn nav_shortcuts(
	mut keys: SurfaceKeys,
	navigators: Query<(), With<Navigator>>,
	mut commands: Commands,
) {
	use bevy::input::keyboard::KeyCode;
	// the last history step pressed on each surface this frame
	let mut steps = HashMap::<Entity, KeyCode>::default();
	for (key, modifiers) in keys.pressed() {
		if modifiers.contains(Modifiers::ALT)
			&& matches!(key.key_code, KeyCode::ArrowLeft | KeyCode::ArrowRight)
		{
			steps.insert(key.window, key.key_code);
		}
	}
	// the navigator is co-located on its surface, so the key's `window` (the
	// surface entity) is the navigator; ignore a surface with none.
	for (surface, step) in steps {
		if !navigators.contains(surface) {
			continue;
		}
		match step {
			KeyCode::ArrowLeft => {
				commands.entity(surface).queue_async(Navigator::back)
			}
			_ => commands.entity(surface).queue_async(Navigator::forward),
		};
	}
}

#[cfg(all(test, feature = "surface_input"))]
mod test {
	use super::*;
	use bevy::input::ButtonState;
	use bevy::input::keyboard::Key;
	use bevy::input::keyboard::KeyCode;
	use bevy::input::keyboard::KeyboardInput;

	/// A window's alt is down frames before the arrow it makes history of, even
	/// in a deck, whose plain arrows step a card of their own surface alone.
	#[beet_core::test]
	async fn alt_held_steps_history() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, RouterPlugin, NavigatorPlugin));
		let card = |path: &'static str| {
			(
				render_action::fixed_func_route(path, move || {
					rsx! { <p>{path}</p> }
				}),
				PageRoute,
			)
		};
		let router = app
			.world_mut()
			.spawn((Router::with_defaults(), CardDeck, children![
				card(""),
				card("one"),
				card("two"),
			]))
			.flush();
		let [surface, other] = [(); 2].map(|_| {
			app.world_mut()
				.spawn(Navigator::in_world(router, "/"))
				.flush()
		});
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		for navigator in [surface, other] {
			app.world_mut()
				.run_async_local_then(async move |world| {
					Navigator::navigate_to(
						world.entity(navigator),
						Url::from("/two"),
					)
					.await
				})
				.await
				.unwrap();
		}

		let key = async |app: &mut App,
		                 window: Entity,
		                 key_code: KeyCode,
		                 state: ButtonState| {
			app.world_mut().write_message(KeyboardInput {
				key_code,
				logical_key: Key::Alt,
				state,
				text: None,
				repeat: false,
				window,
			});
			app.update();
			AsyncRunner::settle_async_tasks(app.world_mut()).await;
		};
		let path = |app: &App, navigator: Entity| {
			app.world()
				.get::<Navigator>(navigator)
				.unwrap()
				.current_url()
				.path_and_query()
		};
		use ButtonState::*;
		key(&mut app, surface, KeyCode::AltLeft, Pressed).await;
		key(&mut app, surface, KeyCode::ArrowLeft, Pressed).await;
		path(&app, surface).xpect_eq("/");
		key(&mut app, surface, KeyCode::ArrowRight, Pressed).await;
		path(&app, surface).xpect_eq("/two");
		key(&mut app, surface, KeyCode::AltLeft, Released).await;
		key(&mut app, surface, KeyCode::ArrowLeft, Pressed).await;
		path(&app, surface).xpect_eq("/one");
		path(&app, other).xpect_eq("/two");
	}
}
