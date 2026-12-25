//! Minimal [`World`](beet_core::prelude::World) constructors for UI templates.
use crate::prelude::*;
use beet_core::prelude::*;

/// A [`World`] wired with the minimal plugins required to `spawn_template` and
/// render, see [`ui_app`]. Insert any required resources before spawning.
pub fn ui_world() -> World { core::mem::take(ui_app().world_mut()) }

/// The [`App`] a [`ui_world`] is taken from, for a caller adding its own
/// templates first (`ui_app().install_types::<Badge>()`): the substrate's
/// [`TemplatePlugin`], the [`RecordPlugin`] templates lean on, the built-in
/// doc parsers and doc renderers ([`ParsePlugin`], [`RenderPlugin`]) and, with
/// `scene`, the widgets and click scripts a document names
/// ([`BsxDefaultsPlugin`]).
pub fn ui_app() -> App {
	let mut app = App::new();
	app.add_plugins((TemplatePlugin, RecordPlugin, ParsePlugin, RenderPlugin));
	#[cfg(feature = "scene")]
	app.install_types::<BsxDefaultsPlugin>();
	app
}
