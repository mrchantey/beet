//! [`CliApp`]: the one `App` every launch of the `beet` binary runs.
use beet::prelude::*;

/// The `beet` binary's `App`, whatever drives it: the trusted defaults
/// ([`BeetPlugins`]), what only this binary supplies (its dev commands, its
/// own compiled feature surface, the windowed render path's window
/// lifecycle), and the driver a launch names.
///
/// The process launch (native, a browser tab) drives itself through its
/// entry loader ([`LaunchPlugin`]); a fetch host (a Cloudflare Worker, a
/// browser's service worker) drives a [`FetchWorld`] a request at a time
/// ([`FetchRuntimePlugin`]).
pub struct CliApp;

impl CliApp {
	/// What a document can name only in a build with a feature the defaults
	/// leave out, a line for each feature, then its names
	/// ([`CrateRegistration::with_names`]). Only a native build says what
	/// another has.
	#[cfg(not(target_arch = "wasm32"))]
	const FEATURE_NAMES: &str = include_str!("feature_names.txt");

	/// The `App` every launch of this binary builds, driven by `driver`.
	pub fn new<M>(driver: impl beet::exports::bevy::app::Plugins<M>) -> App {
		let mut app = App::new();
		Self::build(&mut app, driver);
		app
	}

	/// Add to `app` all a launch of this binary holds, driven by `driver`.
	fn build<M>(
		app: &mut App,
		driver: impl beet::exports::bevy::app::Plugins<M>,
	) {
		Self::build_over(app, BeetPlugins);
		app.add_plugins(driver);
		// what a runtime serving copies of a package launches each by
		app.insert_resource(LaunchApp::new(Self::second));
		// what the binary adds to the windows an entry opens: escape to leave a
		// scene and the `BEET_SCREENSHOT` capture. The facade's `BeetPlugins`
		// links the event loop, opens no window, and ends with the last.
		#[cfg(all(
			not(target_arch = "wasm32"),
			any(feature = "winit", feature = "window")
		))]
		app.add_plugins(crate::prelude::render_window_plugin);
	}

	/// An `App` run beside the one of this process, whose end is not the
	/// process's.
	fn second() -> App {
		let mut app = App::new();
		Self::build_over(&mut app, SecondAppPlugins);
		app
	}

	/// Add to `app` all every `App` of this binary holds, over the facade's
	/// `plugins`.
	fn build_over(app: &mut App, plugins: impl PluginGroup) {
		app.add_plugins((plugins, cli_plugins));
		// this binary's cargo features, spawned before the entry loads so its
		// `<RequireCfg/>` verifies against them, and its feature graph, which a
		// compile expands a declared runtime's features through. The primary
		// registration, ie the one an unprefixed requirement resolves to.
		let registration = crate_registration!().with_skip_prefix();
		#[cfg(not(target_arch = "wasm32"))]
		let registration =
			registration.with_names(SmolStr::new_static(Self::FEATURE_NAMES));
		app.world_mut().spawn(registration);
	}
}

/// The capabilities this binary links on top of the trusted defaults: the
/// native-only dev commands, inert until a `main.bsx` names them.
fn cli_plugins(app: &mut App) {
	#[cfg(not(target_arch = "wasm32"))]
	app.add_plugins(crate::prelude::CliCommandsPlugin);
	#[cfg(target_arch = "wasm32")]
	let _ = app;
}

#[cfg(test)]
mod test {
	use super::*;

	/// Where the types of each feature the defaults leave out are, by type
	/// path. What a feature registers of bevy's is no name of beet's to list.
	const FEATURE_TYPES: &[(&str, &[&str])] = &[
		("av", &["beet_av::action::audio_loopback::"]),
		("background", &[
			"beet_router::scene_routes::serve_background::",
		]),
		("environments", &["beet_infra::environment::"]),
		("factory", &["beet_factory::"]),
		("ml", &["beet_ml::", "beet_extra::scenes::ml::"]),
		("pds_host", &[
			"beet_net::atproto::hosted::",
			"beet_router::scene_routes::pds_pages::",
		]),
		("qrcode", &["beet_cli::commands::qrcode::"]),
		("winit", &[
			"beet_spatial::",
			"beet_extra::components::",
			"beet_extra::scenes::templates::",
			"beet_extra::perceive_act::wgpu_body::",
		]),
	];

	/// The names every plugin of this build registers, by the path of their
	/// type: on an empty registry, since with `winit` bevy fills a new one with
	/// every type linked, whether or not a plugin adds it.
	fn names() -> Vec<(String, String)> {
		let mut app = App::new();
		app.insert_resource(AppTypeRegistry::default());
		CliApp::build(&mut app, LaunchPlugin);
		let registry = app.world().resource::<AppTypeRegistry>().read();
		registry
			.iter()
			.filter(|registration| {
				registration.contains::<ReflectComponent>()
					|| registration.contains::<ReflectTemplate>()
			})
			.map(|registration| {
				let table = registration.type_info().type_path_table();
				(table.path().into(), table.short_path().into())
			})
			.collect()
	}

	/// A runtime that stops serving a copy ends that copy's `App`, and goes on
	/// itself.
	#[beet::test]
	fn a_second_app_ends_no_process() {
		// its plugins alone, since a process builds one event loop and
		// `lists_what_each_feature_has` builds it
		BeetPlugins.build().enabled::<AppExitPlugin>().xpect_true();
		CliApp::second()
			.is_plugin_added::<AppExitPlugin>()
			.xpect_false();
	}

	/// Each feature on lists exactly the names its types have, and none listed
	/// of a feature left out is known. Where this fails, `feature_names.txt`
	/// is what was expected.
	#[beet::test]
	fn lists_what_each_feature_has() {
		let build = crate_registration!();
		let registered = names();
		let listed = |feature: &str| {
			CliApp::FEATURE_NAMES
				.lines()
				.find(|line| line.split(' ').next() == Some(feature))
				.unwrap_or_default()
				.to_string()
		};
		let expected = FEATURE_TYPES
			.iter()
			.map(|(feature, paths)| {
				if !build.has_feature(feature) {
					let line = listed(feature);
					for name in line.split(' ').skip(1) {
						registered
							.iter()
							.find(|(_, known)| known == name)
							.xpect_none();
					}
					return line;
				}
				registered
					.iter()
					.filter(|(path, _)| {
						paths.iter().any(|start| path.starts_with(start))
					})
					.map(|(_, name)| name.as_str())
					// a document names no generic type
					.filter(|name| !name.contains('<'))
					.collect::<BTreeSet<_>>()
					.into_iter()
					.xmap(|names| core::iter::once(*feature).chain(names))
					.collect::<Vec<_>>()
					.join(" ")
			})
			.collect::<Vec<_>>()
			.join("\n");
		CliApp::FEATURE_NAMES.trim_end().xpect_eq(expected);
	}
}
