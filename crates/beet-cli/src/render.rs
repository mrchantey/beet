//! The winit render-path runtime: window lifecycle plus an env-var screenshot
//! hook for headless verification. The binary adds [`render_window_plugin`] on top
//! of `BeetPlugins` when the `winit` or `window` feature links a render stack.
//!
//! Deliberately native-only, none of it target-agnostic: a browser tab owns its
//! own pacing, close affordance and teardown, so the wasm runner's window concern
//! is only the surface (the facade's `wasm_canvas` module), and headless browser
//! verification captures through the webdriver rather than this harness.
use beet::exports::bevy;
use beet::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::render::view::screenshot::Screenshot;
use bevy::render::view::screenshot::ScreenshotCaptured;
use bevy::render::view::screenshot::save_to_disk;

/// The binary's part of a window's life, `BeetPlugins` opening none by itself,
/// pacing its event loop and ending as the last window is closed: this exits on
/// the escape key in a scene's window, a page's own (`WindowServer`) keeping the
/// key for the page.
///
/// It also installs the inert [`screenshot_verify_plugin`].
pub fn render_window_plugin(app: &mut App) {
	// `BeetPlugins` chose the headless runner, where no window can open: no
	// display server (headless WSL/CI/SSH), or a launch opening none.
	if !app.is_plugin_added::<WinitPacingPlugin>() {
		return;
	}
	app.add_plugins(screenshot_verify_plugin)
		.add_systems(Update, exit_on_esc);
}

/// Escape in a scene's window ends the runtime, the conventional close
/// affordance for a windowed example. A page takes the key itself, ie to close
/// a dialog, in a window of its own or on a plane of a scene.
fn exit_on_esc(
	mut keys: MessageReader<KeyboardInput>,
	scenes: Query<(), (With<Window>, Without<PageHost>)>,
	mut exit: MessageWriter<AppExit>,
) {
	if keys.read().any(|key| {
		key.key_code == KeyCode::Escape
			&& key.state == ButtonState::Pressed
			&& scenes.contains(key.window)
	}) {
		exit.write(AppExit::Success);
	}
}

/// A screenshot verification hook, inert unless `--screenshot` / `BEET_SCREENSHOT`
/// names an output PNG. When set, it captures the first window's contents on frame
/// `--screenshot-frame` / `BEET_SCREENSHOT_FRAME` (default 30), saves the PNG, and
/// exits once written. So any windowed beet scene is verifiable headlessly:
/// `BEET_SCREENSHOT=/tmp/x.png beet --entry=scene.bsx`.
///
/// The arming is a [`PreStartup`] system, not work done in `build`: a plugin
/// registers systems, it does not read config and conditionally insert resources.
/// The capture systems then run only while armed.
fn screenshot_verify_plugin(app: &mut App) {
	app.add_systems(PreStartup, arm_screenshot_verify)
		.add_systems(
			Update,
			(capture_screenshot, screenshot_timeout)
				.run_if(resource_exists::<ScreenshotVerify>),
		);
}

/// Insert [`ScreenshotVerify`] when the process config names an output PNG,
/// leaving the harness inert otherwise.
fn arm_screenshot_verify(mut commands: Commands) {
	let config = BootstrapConfig::get();
	let Some(path) = config.screenshot.as_ref() else {
		return;
	};
	let path = path.to_string();
	let frame = config.screenshot_frame.unwrap_or(30);
	info!("screenshot harness armed: path={path}, capture frame={frame}");
	commands.insert_resource(ScreenshotVerify { path, frame });
}

// safety net: exit a few seconds past the target frame even if the capture never
// completes, so a run always terminates (and flushes logs) instead of hanging.
fn screenshot_timeout(
	mut frame: Local<u32>,
	config: Res<ScreenshotVerify>,
	mut frames: MessageWriter<RequestFrame>,
	mut exit: MessageWriter<AppExit>,
) {
	*frame += 1;
	// a page's window updates only as it changes, which the count waits on
	frames.write_default();
	if *frame > config.frame + 240 {
		warn!(
			"screenshot harness: timed out at frame {} with no capture, exiting",
			*frame
		);
		exit.write(AppExit::Success);
	}
}

#[derive(Resource)]
struct ScreenshotVerify {
	path: String,
	frame: u32,
}

// Spawn the capture once, on the first frame >= target where a window exists (the
// scene's `<Window/>` arrives a few frames in, after the async entry build).
// `save_to_disk` writes the PNG synchronously when `ScreenshotCaptured` fires; the
// sibling observer queues `AppExit`, processed after the write completes.
fn capture_screenshot(
	mut frame: Local<u32>,
	mut done: Local<bool>,
	config: Res<ScreenshotVerify>,
	windows: Query<Entity, With<Window>>,
	mut commands: Commands,
) {
	*frame += 1;
	if *done || *frame < config.frame {
		return;
	}
	let Some(window) = windows.iter().next() else {
		return;
	};
	*done = true;
	info!("screenshot harness: capturing -> {}", config.path);
	commands
		.spawn(Screenshot::window(window))
		.observe(save_to_disk(config.path.clone()))
		.observe(
			|_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
				info!("screenshot harness: captured, exiting");
				exit.write(AppExit::Success);
			},
		);
}
