//! The default BSX event handlers.
//!
//! Core rewrites `bx:event:<event>` to a `<script {OnEvent}>` child and knows no
//! concrete event, and no way to evaluate a script, so neither bevy picking nor a JS
//! engine enters it. This plugin runs the `click` handlers, so every
//! `bx:event:click="await target.set_field('count', 1)"` works. A runtime that wants
//! another trigger adds its own observer beside this one.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Runs the default BSX event handlers, and registers the widget set by name
/// so a `<Head/>`/`<Sidebar/>` tag resolves.
///
/// Builds on [`ScenePlugin`]. With the `scripting` feature it also runs `click`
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
			CargoFeature::<ClickScriptPlugin>::new("scripting")
				.with_behavior_of::<OnEvent>(),
		);
	}
}

/// Runs an element's `bx:event:click` scripts.
#[cfg(feature = "scripting")]
#[derive(Default)]
pub struct ClickScriptPlugin;

#[cfg(feature = "scripting")]
impl Plugin for ClickScriptPlugin {
	fn build(&self, app: &mut App) {
		// every `world` call an event script makes is served at the async
		// sync point, so the seat has to exist before one can fire.
		app.install_types::<AsyncPlugin>()
			.add_observer(super::event_script::run_click_scripts);
	}
}
