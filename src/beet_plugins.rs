use crate::prelude::*;
use bevy::app::PluginGroupBuilder;

/// The default plugin set for a beet runtime, the trusted way to get sensible
/// defaults. It selects the runner (a real winit window with the `winit` feature,
/// or with `window` where the launch opens a page in one, the winit-less browser
/// render runner on wasm, else the resting headless [`WakeRunnerPlugin`]), installs beet's tracing [`LogPlugin`] and the async/exit runtime, and
/// links the router/scene/server capabilities a served or presented site needs,
/// each gated on the relevant feature.
///
/// It is a [`PluginGroup`], so any inner plugin can be reconfigured, eg
/// `BeetPlugins.set(LogPlugin::new(Level::TRACE))`. With the `extra` feature it
/// also adds `BeetExtraPlugin` (from `beet_extra`) for the example capabilities,
/// each self-selected by a `beet_extra` sub-feature.
///
/// ## Window (`winit` feature)
/// The render stack links as a capability, not a window: no primary window opens
/// and the loop survives with none (`ExitCondition::DontExit`). The window is data,
/// spawned by the loaded scene (a `Window` entity, eg `<Window/>`), so one binary
/// runs a windowed scene `.bsx` and a headless server `.bsx` from the same build.
/// The loop updates continuously while a window exists and rests while none
/// does ([`WinitPacingPlugin`]). The window lifecycle (escape/close-to-exit, the
/// screenshot harness) is the binary's concern, added on top of this group (eg
/// beet-cli's `render_window_plugin` under its own `winit` feature).
///
/// ## A page's window (`window` feature)
/// A launch naming `--server=window` runs the same event loop over the part of
/// the render stack a page takes ([`SurfaceRenderPlugins`]); any other launch of
/// that binary runs headless and starts no renderer. With `winit` too the whole
/// stack is linked and a page's window opens in it like any other.
pub struct BeetPlugins;

impl PluginGroup for BeetPlugins {
	fn build(self) -> PluginGroupBuilder {
		#[allow(unused_mut)]
		let mut builder = PluginGroupBuilder::start::<Self>();

		// first, so a developer's `.env` is loaded before any plugin reads the
		// environment (the log level, the display probe, the process config).
		builder = builder.add(BootstrapPlugin);

		// the runner. winit owns the OS event loop + main thread; without it the
		// resting wake runner paces headless servers/tools instead of busy-spinning.
		// winit still needs a display server to build its event loop, so on a headless
		// host (WSL, CI, bare SSH) with no display we fall back to the schedule loop
		// rather than panicking: a server/tool `.bsx` runs anywhere, target-agnostic.
		// With `winit` compiled, that fallback keeps the render capabilities linked but
		// GPU-less (see [`headless_render_runner`]) so scene systems never panic.
		// A browser tab is neither native branch (winit assumes it owns the loop, and
		// a tab always "has a display"), so wasm takes its own render runner.
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "winit"))] {
				builder = builder.add_group(wasm_render_runner());
			} else if #[cfg(feature = "winit")] {
				if env_ext::has_display() {
					builder = builder
						.add_group(winit_default_plugins())
						.add(WinitPacingPlugin::new(FRAME));
				} else {
					builder = builder.add_group(headless_render_runner());
				}
			} else if #[cfg(all(feature = "window", not(target_arch = "wasm32")))] {
				builder = match opens_page_window() {
					true => builder.add_group(page_window_runner()),
					false => builder.add_group(headless_runner()),
				};
			} else {
				builder = builder.add_group(headless_runner());
			}
		}

		// beet's tracing-subscriber `LogPlugin` (drop-in for bevy's, which the winit
		// branch disables), then the error handler + async/exit runtime.
		builder = builder
			.add(LogPlugin::new(Level::DEBUG))
			.add(beet_runtime_plugin)
			// the tick/entity-count diagnostics, so any entry can ask for a periodic
			// performance report with a `<PerfLog/>`. Inert without one.
			.add(PerfLogPlugin);

		// the beet_ui widget library, registered as an inert capability: it registers
		// the `<Button>`/`<Form>`/`<Header>`/`<Sidebar>`/… widget templates by name and
		// the default `bx:` event/verb vocabulary (`increment`/`decrement`/…), so a
		// markup-only site that uses live widgets or reactive verbs resolves them.
		#[cfg(feature = "ui")]
		{
			builder = builder.add(BsxDefaultsPlugin);
		}

		// documents instantiated in one another, present wherever a router is
		// (which installs it too, absent)
		#[cfg(feature = "scene")]
		{
			builder = builder.add(beet_scene::prelude::SceneStorePlugin);
		}

		// the global palette and rule set a presented/served site renders
		// with, before the router, which installs it too, absent
		cfg_if! {
			if #[cfg(feature = "style")] {
				builder = builder.add(material::MaterialStylePlugin::default());
			}
		}
		// the route tree / document / server / navigation observers plus scene
		// management.
		cfg_if! {
			if #[cfg(any(feature = "router", feature = "router_render"))] {
				builder = builder.add(router_plugin);
			}
		}
		// the live terminal target the `TuiServer` boots into.
		cfg_if! {
			if #[cfg(all(not(target_arch = "wasm32"), feature = "tui_server"))] {
				builder = builder.add(tui_server_plugin);
			}
		}
		// the live window target the `WindowServer` boots into, on a runner with
		// an event loop: a headless one opens no window.
		cfg_if! {
			if #[cfg(all(not(target_arch = "wasm32"), feature = "window"))] {
				if env_ext::has_display()
					&& (cfg!(feature = "winit") || opens_page_window())
				{
					builder = builder.add(page_window_plugin);
				}
			}
		}
		// the multi-tenant SSH-TUI server's per-connection behavior.
		cfg_if! {
			if #[cfg(all(not(target_arch = "wasm32"), feature = "ssh_tui"))] {
				builder = builder.add(SshTuiPlugin);
			}
		}
		// the websocket socket-server backend (the tungstenite accept loop) so a
		// markup `{SocketServer}` boots, eg the perceive-act agent. Opt-in via the
		// `tungstenite` feature so a plain server build never links it.
		cfg_if! {
			if #[cfg(all(not(target_arch = "wasm32"), feature = "tungstenite"))] {
				builder = builder.add(beet_net::sockets::SocketServerPlugin::default());
			}
		}
		// the agent-thread runtime (+ its chat UI under `ui`): beet_thread's own
		// capability, linked by the `thread` feature independent of the example
		// wiring, so a `<Thread>` entry runs without `extra`.
		#[cfg(feature = "thread")]
		{
			builder =
				builder.add(beet_thread::prelude::ThreadPlugin::default());
		}
		#[cfg(all(feature = "thread", feature = "ui"))]
		{
			builder = builder.add(beet_thread::prelude::ThreadUiPlugin);
		}
		// the audio, video and speech declarations and actions, ie
		// `<MockSpeechSynth>`, `<AudioLoopback>`
		#[cfg(feature = "av")]
		{
			builder = builder.add(beet_av::prelude::AvPlugin);
		}
		// the typed shapes, and how each value a timeline changes is
		// interpolated
		#[cfg(feature = "vector")]
		{
			builder =
				builder.add(|app: &mut App| {
					app.install(CargoFeature::<
						beet_vector::prelude::VectorPlugin,
					>::new("shapes"));
				});
		}
		// a browser extension's declarations, its page functions and its build
		#[cfg(feature = "extension")]
		{
			builder = builder.add(beet_browser::prelude::ExtensionPlugin);
		}
		// the infra deploy block/action type registrations, so a deploy entry
		// resolves every compiled deploy type by tag independent of the example
		// templates (`extra`).
		#[cfg(feature = "infra")]
		{
			builder = builder.add(beet_infra::prelude::InfraPlugin);
		}
		// the example capabilities (the spatial/render scenes, the example
		// tools/templates, the cloudflare/aws deploy example templates), each
		// self-selected by a `beet_extra` sub-feature. A regular `Plugin`, so it
		// nests in this group; its inner plugins are idempotent (`install_types`),
		// safe under a double-add.
		#[cfg(feature = "extra")]
		{
			builder = builder.add(beet_extra::prelude::BeetExtraPlugin);
		}
		// the factory's inbox widgets, ie `<OpenReviews/>`
		#[cfg(feature = "factory")]
		{
			builder = builder.add(beet_factory::prelude::FactoryPlugin);
		}
		builder
	}
}

/// The shortest gap between woken updates of a resting runner, the headless
/// [`WakeRunnerPlugin`] or the windowless [`WinitPacingPlugin`]. A browser
/// with the render stack runs neither, so has none.
#[cfg(any(not(feature = "winit"), not(target_arch = "wasm32")))]
const FRAME: Duration = Duration::from_millis(1000 / 30);

/// The headless runner. Used when the `winit` feature is off, so the
/// render/asset stack is never linked and bare `MinimalPlugins` suffice.
/// Natively the [`WakeRunnerPlugin`], which spends the frame gap polling woken
/// tasks rather than asleep, so a task's sequential awaits cost what their
/// work costs and not a frame each; wasm keeps bevy's `setTimeout` loop.
#[cfg(not(feature = "winit"))]
fn headless_runner() -> PluginGroupBuilder {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			MinimalPlugins
				.set(ScheduleRunnerPlugin::run_loop(FRAME))
				.build()
		} else {
			MinimalPlugins
				.build()
				.disable::<ScheduleRunnerPlugin>()
				.add(WakeRunnerPlugin::new(FRAME))
		}
	}
}

/// Whether this launch opens a page in a window: it names the server that does,
/// and there is a display to open it on. Without one the headless runner runs
/// and the server says what it lacks.
#[cfg(all(not(target_arch = "wasm32"), feature = "window"))]
fn opens_page_window() -> bool {
	env_ext::has_display()
		&& BootstrapConfig::get()
			.server
			.as_ref()
			.is_some_and(|server| server.passes(WindowServer::LABEL))
}

/// The runner of a launch whose pages are in windows: winit's event loop, paced
/// by what the pages have to show ([`WinitPacingPlugin`]), over the part of the
/// render stack they take.
#[cfg(all(
	not(target_arch = "wasm32"),
	feature = "window",
	not(feature = "winit")
))]
fn page_window_runner() -> PluginGroupBuilder {
	MinimalPlugins
		.build()
		.disable::<bevy::app::ScheduleRunnerPlugin>()
		.add_group(SurfaceRenderPlugins)
		.add(bevy::a11y::AccessibilityPlugin)
		.add(bevy::winit::WinitPlugin::default())
		.add(WinitPacingPlugin::new(FRAME))
}

/// The window the `WindowServer` boots a page into, plus live-page repaint.
#[cfg(all(not(target_arch = "wasm32"), feature = "window"))]
fn page_window_plugin(app: &mut App) {
	app.install_types::<(WindowSurfacePlugin, NavigatorPlugin, PageHostPlugin)>(
	)
	.init_resource::<OpensWindows>();
}

/// The winit-compiled fallback when no display server is reachable (headless WSL,
/// CI, bare SSH). Keeps the render/asset `DefaultPlugins` stack that
/// `--all-features` links, so every render resource, event and asset type still
/// exists and no scene system panics on a missing `WindowResized`/camera/asset, but:
/// - swaps winit's OS event loop (which needs a display and panics building it) for
///   the headless schedule loop,
/// - runs the render stack GPU-less (`WgpuSettings::backends = None`), so wgpu is
///   never initialized on the displayless host (adapter creation would error), and
/// - leaves out the plugins holding a device open, audio output, gamepads and the
///   display's clipboard, each a thread waking many times a second for nothing.
///
/// So a CLI/server/TUI `.bsx` runs headless anywhere; a `<Window/>`/3d scene simply
/// cannot render, rather than crashing the whole binary.
#[cfg(all(not(target_arch = "wasm32"), feature = "winit"))]
fn headless_render_runner() -> PluginGroupBuilder {
	use bevy::render::RenderPlugin;
	use bevy::render::settings::RenderCreation;
	use bevy::render::settings::WgpuSettings;
	winit_default_plugins()
		.disable::<bevy::winit::WinitPlugin>()
		.disable::<bevy::audio::AudioPlugin>()
		.disable::<bevy::gilrs::GilrsPlugin>()
		.disable::<bevy::clipboard::ClipboardPlugin>()
		.add(WakeRunnerPlugin::new(FRAME))
		.set(RenderPlugin {
			render_creation: RenderCreation::Automatic(Box::new(
				WgpuSettings {
					backends: None,
					..default()
				},
			)),
			..default()
		})
}

/// The browser runner: a tab is neither native branch of the display dichotomy.
/// winit's web event loop assumes it owns the thread (never returning to the
/// awaited wasm `start`), while the schedule loop alone would strip the render
/// stack the compiled features expect. So: the full render/asset
/// `DefaultPlugins` minus `WinitPlugin`, driven by the awaited `run_async` loop
/// like every wasm beet runtime.
///
/// GPU through WebGPU when the host granted an adapter: the wasm entry awaits
/// [`js_runtime::probe_webgpu`] once before building the `App`, and this reads
/// the cached answer. Otherwise GPU-less like [`headless_render_runner`]:
/// WebGL2 can never back this boot, since its adapter only exists on a
/// canvas-backed surface and beet boots windowless. On the WebGPU boot a
/// scene-spawned `<Window/>` presents into the page: [`WasmCanvasPlugin`]
/// (`beet_core::web_utils::wasm_canvas`) resolves or creates a `#beet-canvas`
/// and inserts the `RawHandleWrapper` the render stack surfaces from, standing
/// in for winit as the window backend. The GPU-less boot stays surfaceless, cameras drawing
/// only to texture targets. The window *lifecycle* (close-to-exit, the
/// screenshot harness) remains the binary's concern, as on native, and a tab
/// needs none of it, since the browser owns pacing and teardown.
#[cfg(all(target_arch = "wasm32", feature = "winit"))]
fn wasm_render_runner() -> PluginGroupBuilder {
	use bevy::render::RenderPlugin;
	use bevy::render::settings::Backends;
	use bevy::render::settings::RenderCreation;
	use bevy::render::settings::WgpuSettings;
	winit_default_plugins()
		.disable::<bevy::winit::WinitPlugin>()
		.set(RenderPlugin {
			render_creation: RenderCreation::Automatic(Box::new(
				WgpuSettings {
					backends: js_runtime::has_webgpu()
						.then_some(Backends::BROWSER_WEBGPU),
					..default()
				},
			)),
			..default()
		})
		.add(WasmCanvasPlugin)
}

/// The [`AssetPlugin`] shared by every render-capable runner: skips `.meta`
/// lookups (beet sites ship no sidecars) and roots the assets per target. A
/// native binary reads its package store ([`PackageAssets`](crate::package_assets::PackageAssets),
/// added before it, where the binary links a store at all, else the workspace
/// root's `assets/`); a browser has no filesystem, so bevy's http reader
/// fetches the origin-rooted `/assets` url the serving site mounts (eg
/// `<Route path="assets" {AssetsFolder{src:"assets"}}/>`).
#[cfg(feature = "winit")]
fn asset_plugin() -> AssetPlugin {
	use bevy::asset::AssetMetaCheck;
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let file_path = "/assets".to_string();
		} else {
			let file_path = fs_ext::workspace_root()
				.join("assets")
				.to_string_lossy()
				.into_owned();
		}
	}
	AssetPlugin {
		meta_check: AssetMetaCheck::Never,
		file_path,
		..default()
	}
}

/// The configured bevy `DefaultPlugins` for a windowed beet runtime: skip asset meta
/// lookups (beet sites ship no `.meta` sidecars) and disable bevy's `LogPlugin` so
/// beet's tracing one replaces it.
///
/// Critically it links the render stack as a *capability*, not a window: no primary
/// window opens (`primary_window: None`) and `ExitCondition::DontExit` keeps the
/// loop alive with no window. The window comes from the loaded scene, which spawns
/// a `Window` entity (eg `<Window/>`), so one render-built binary serves both a
/// windowed scene `.bsx` and a headless server `.bsx`. The consuming binary then
/// owns the window lifecycle (escape/close-to-exit).
#[cfg(feature = "winit")]
fn winit_default_plugins() -> PluginGroupBuilder {
	use bevy::window::ExitCondition;
	use bevy::window::WindowPlugin;
	let plugins = bevy::DefaultPlugins.set(asset_plugin());
	#[cfg(all(feature = "net", not(target_arch = "wasm32")))]
	let plugins = plugins.add_before::<AssetPlugin>(
		crate::package_assets::PackageAssets::default(),
	);
	plugins
		.set(WindowPlugin {
			primary_window: None,
			exit_condition: ExitCondition::DontExit,
			..default()
		})
		.disable::<bevy::log::LogPlugin>()
}

/// The async command runtime, app-exit handling, the process config assignment,
/// the crate feature check, and the fallback error handler. Adds each by type so
/// it composes with plugins that pull these in themselves.
///
/// ## The fallback handler splits by build and runtime
///
/// Only errors raised where a `Result` cannot be returned reach it: a component
/// hook, a command, a detached async task. A route failure flows back as a
/// response and sets the exit status on that path instead.
///
/// A **debug** build panics on an error, so a misconfiguration surfaces the
/// instant it is introduced and a dev run cannot quietly carry on wrong. A
/// **release** build logs and keeps running, because the release build is the
/// deployed server: a detached analytics write that cannot reach its table
/// must not take the site down with it. The loud-once latch on
/// `AnalyticsStore::record` is what keeps that from becoming a log per event.
/// A **visitor's** runtime, a browser tab or its service worker, logs in
/// either build: a refusal there is the user's to see where the page asked,
/// never the end of their tab.
///
/// Both log what is raised below an error at its own level, ie one record
/// failing as a warning. Bevy catches a panicking system, observer or command
/// and hands it to this handler as an error carrying its payload, which every
/// handler resumes, see [`release_error_handler`].
fn beet_runtime_plugin(app: &mut App) {
	app.install_types::<(
		AsyncPlugin,
		AppExitPlugin,
		BootstrapPlugin,
		CrateCheckPlugin,
	)>();
	if app.get_error_handler().is_none() {
		app.set_error_handler(match cfg!(debug_assertions) && !browser() {
			true => debug_error_handler,
			false => release_error_handler,
		});
	}
}

/// Whether this runtime is a browser's, a tab or its service worker.
fn browser() -> bool {
	cfg_if! {
		if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
			js_runtime::environment().is_browser()
		} else {
			false
		}
	}
}

/// The debug fallback error handler: panics on an error or a caught panic,
/// logs everything below an error at its own level.
fn debug_error_handler(error: BevyError, cx: bevy::ecs::error::ErrorContext) {
	match error.severity() {
		Severity::Panic | Severity::Error => bevy::ecs::error::panic(error, cx),
		_ => bevy::ecs::error::match_severity(error, cx),
	}
}

/// The release fallback error handler: resumes a caught panic, logs everything
/// else at its own level, an error assigned no severity (bevy's default,
/// [`Severity::Panic`] with no payload) as an error.
///
/// A panic is a bug, so the process crashes and a supervisor restarts it rather
/// than running on with broken invariants; a returned error is a recoverable
/// failure and must not take a deployed server down.
#[allow(unused_mut, reason = "the payload is taken with std alone")]
fn release_error_handler(
	mut error: BevyError,
	cx: bevy::ecs::error::ErrorContext,
) {
	// bevy hands a caught panic over as an error carrying its payload
	#[cfg(feature = "std")]
	if let Some(payload) = error.take_payload() {
		std::panic::resume_unwind(payload);
	}
	match error.severity() {
		Severity::Panic => bevy::ecs::error::error(error, cx),
		_ => bevy::ecs::error::match_severity(error, cx),
	}
}

/// The route tree, document sync, server exchange and navigation observers (the
/// former `ClientAppPlugin`), plus the scene-server meta-routes and the dormant
/// card-stack machinery.
///
/// The page lifecycle (`PageHostPlugin`) rides here rather than the terminal
/// stack alone: the browser's `DomServer` binds pages to its host through the
/// same navigator on every target the router builds for.
#[cfg(any(feature = "router", feature = "router_render"))]
fn router_plugin(app: &mut App) {
	app.install_types::<(
		RecordPlugin,
		RouterPlugin,
		ServerPlugin,
		NavigatorPlugin,
		PageHostPlugin,
	)>();
	// the scene-server meta-routes and the host push commands load and save
	// scenes through world serde, so they are only available with `scene`.
	#[cfg(feature = "scene")]
	app.add_plugins(SceneManagementPlugin);
}

/// The navigable charcell host the `TuiServer` boots into, plus live-page repaint.
#[cfg(all(not(target_arch = "wasm32"), feature = "tui_server"))]
fn tui_server_plugin(app: &mut App) {
	app.install_types::<(CharcellTuiPlugin, NavigatorPlugin, PageHostPlugin)>();
}
