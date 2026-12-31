//! The default BSX event handlers.
//!
//! Core rewrites `bx:event:<event>` to a `<script {OnEvent}>` child and knows no
//! concrete event, and no way to evaluate a script, so neither bevy picking nor a JS
//! engine enters it. This plugin runs the `click` and `submit` handlers, so every
//! `bx:event:click="target.set_field('count', 1)"` works. A runtime that wants
//! another trigger adds its own observer beside these.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Runs the default BSX event handlers, and registers the widget set by name
/// so a `<Head/>`/`<Sidebar/>` tag resolves.
///
/// Builds on [`ScenePlugin`]. With the `scripting` feature it also runs event
/// handlers and installs the [`AsyncPlugin`] their evaluations resolve
/// against; without it a `bx:event:<event>` directive still builds, its handler
/// inert.
#[derive(Default)]
pub struct BsxDefaultsPlugin;

impl Plugin for BsxDefaultsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<ScenePlugin>()
			.add_plugins(widget_plugin);
		#[cfg(feature = "scripting")]
		app.install(
			CargoFeature::<EventScriptPlugin>::new("scripting")
				.with_behavior_of::<OnEvent>(),
		);
	}
}

/// Runs an element's `bx:event:click` scripts, and a form's `bx:event:submit`.
#[cfg(feature = "scripting")]
#[derive(Default)]
pub struct EventScriptPlugin;

#[cfg(feature = "scripting")]
impl Plugin for EventScriptPlugin {
	fn build(&self, app: &mut App) {
		// every `world` call an event script makes is served at the async
		// sync point, so the seat has to exist before one can fire.
		app.install_types::<AsyncPlugin>()
			.add_observer(super::event_script::run_click_scripts)
			.add_observer(super::event_script::run_submit_scripts);
	}
}
