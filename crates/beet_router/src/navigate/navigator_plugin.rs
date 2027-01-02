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
		app.add_observer(finalize_page_view_on_remove)
			// a field a reloaded page has only later takes what was typed in it
			.add_systems(Update, CarriedText::place_appeared);
		// a surface Beet paints has no history buttons of its own, as a browser
		// does. Stepping between sibling cards lives in `CardStackPlugin`.
		#[cfg(feature = "surface_input")]
		{
			app.install_types::<(FocusPlugin, HistoryBack, HistoryForward)>()
				.add_observer(step_history);
			KeyBindings::declare(app.world_mut(), history_bindings());
		}
		// the `TuiServer` registers its own boot (`StartRunning<Request>`) and teardown
		// observers in its `on_add` hook, so there is no central registry to
		// populate here; `beet_net` stays ignorant of the TUI.
	}
}

#[cfg(feature = "surface_input")]
beet_ui::intent!(
	/// Goes back a page in the history of the claimant's surface.
	HistoryBack,
	"history-back"
);
#[cfg(feature = "surface_input")]
beet_ui::intent!(
	/// Goes forward a page in the history of the claimant's surface.
	HistoryForward,
	"history-forward"
);

/// The browser's own history shortcuts, alt+left and alt+right.
#[cfg(feature = "surface_input")]
fn history_bindings() -> Rule {
	let alt =
		|key: &str| ControlBinding::new(key).with_held(vec!["Alt".into()]);
	Rule::new()
		.with_value(HistoryBack, alt("ArrowLeft"))
		.with_value(HistoryForward, alt("ArrowRight"))
}

/// Observer: [`HistoryBack`] and [`HistoryForward`] drive the navigator of
/// their claimant's surface, so each session navigates its own history.
#[cfg(feature = "surface_input")]
fn step_history(
	ev: On<IntentEdge>,
	surfaces: SurfaceQuery,
	navigators: Query<(), With<Navigator>>,
	mut commands: Commands,
) {
	// the navigator is on the surface it navigates
	let Some(surface) = surfaces
		.surface_of(ev.entity)
		.filter(|surface| ev.pressed && navigators.contains(*surface))
	else {
		return;
	};
	if ev.is::<HistoryBack>() {
		commands.entity(surface).queue_async(Navigator::back);
	} else if ev.is::<HistoryForward>() {
		commands.entity(surface).queue_async(Navigator::forward);
	}
}

#[cfg(all(test, feature = "surface_input"))]
mod test {
	use super::*;
	use bevy::input::ButtonState;
	use bevy::input::keyboard::Key;
	use bevy::input::keyboard::KeyCode;
	use bevy::input::keyboard::KeyboardInput;
	use bevy::math::UVec2;

	/// A window's alt is down frames before the arrow it makes history of, even
	/// in a deck, whose plain arrows step a card of their own surface alone.
	#[beet_core::test]
	async fn alt_held_steps_history() {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			PageHostPlugin,
			NavigatorPlugin,
		));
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
				.spawn((
					PageHost::bundle(DoubleBuffer::new(UVec2::new(10, 4))),
					Navigator::in_world(router, "/"),
					Keyboard,
				))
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

		// a rule binds both to other keys, which the arrow then leaves alone
		app.world_mut()
			.entity_mut(router)
			.get_mut_or_default::<RuleSet>()
			.default_rule_mut()
			.push_declarations(
				Rule::new()
					.with_value(
						HistoryBack,
						Binding::parse("BrowserBack").unwrap(),
					)
					.with_value(CardPrevious, Binding::parse("KeyP").unwrap()),
			);
		key(&mut app, other, KeyCode::ArrowLeft, Pressed).await;
		path(&app, other).xpect_eq("/two");
		key(&mut app, other, KeyCode::KeyP, Pressed).await;
		path(&app, other).xpect_eq("/one");
		key(&mut app, other, KeyCode::BrowserBack, Pressed).await;
		path(&app, other).xpect_eq("/two");
	}
}
