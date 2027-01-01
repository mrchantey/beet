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
/// does ([`WinitPacingPlugin`]), and ends as the last window is closed
/// ([`WinitExitPlugin`]). The escape key and the screenshot harness are the
/// binary's concern, added on top of this group (eg beet-cli's
/// `render_window_plugin`).
///
/// ## A page's window (`window` feature)
/// A launch naming `--server=window` runs the same event loop over the part of
/// the render stack a page takes ([`SurfaceRenderPlugins`]); any other launch of
/// that binary runs headless and starts no renderer. With `winit` too the whole
/// stack is linked and a page's window opens in it like any other.
pub struct BeetPlugins;

impl PluginGroup for BeetPlugins {
	fn build(self) -> PluginGroupBuilder {
		Self::build_on::<Self>(env_ext::has_display())
			.add_after::<BootstrapPlugin>(AppExitPlugin)
	}
}

/// [`BeetPlugins`] for an `App` run beside another of its process, on a thread
/// of its own (`LaunchApp`): it opens no window, whatever display the machine
/// has, since an event loop takes the main thread, and it ending ends its thread
/// and not the process.
pub struct SecondAppPlugins;

impl PluginGroup for SecondAppPlugins {
	fn build(self) -> PluginGroupBuilder {
		BeetPlugins::build_on::<Self>(false)
	}
}

impl BeetPlugins {
	/// The plugins both groups share, `has_display` where one may open a
	/// window.
	#[allow(unused_variables, reason = "a build with no window asks nothing")]
	fn build_on<Group: PluginGroup>(has_display: bool) -> PluginGroupBuilder {
		#[allow(unused_mut)]
		let mut builder = PluginGroupBuilder::start::<Group>();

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
				if has_display {
					builder = builder
						.add_group(winit_default_plugins())
						.add(WinitPacingPlugin::new(FRAME))
						.add(WinitExitPlugin);
				} else {
					builder = builder.add_group(headless_render_runner());
				}
			} else if #[cfg(all(feature = "window", not(target_arch = "wasm32")))] {
				builder = match has_display && opens_page_window() {
					true => builder.add_group(page_window_runner()),
					false => builder.add_group(headless_runner()),
				};
			} else {
				builder = builder.add_group(headless_runner());
			}
		}

		// beet's tracing-subscriber `LogPlugin` (drop-in for bevy's, which the winit
		// branch disables) at the level of its build, then the error handler + async/exit runtime.
		builder = builder
			.add(LogPlugin::default())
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
				if has_display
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
		// capability, linked by the `thread_view` feature independent of the example
		// wiring, so a `<Thread>` entry runs without `extra`.
		#[cfg(feature = "thread_view")]
		{
			builder =
				builder.add(beet_thread::prelude::ThreadPlugin::default());
		}
		#[cfg(all(feature = "thread_view", feature = "ui"))]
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
		// a project's issues, ie an `[Issue]` table
		#[cfg(feature = "project")]
		{
			builder = builder.add(beet_project::prelude::ProjectPlugin);
		}
		// the factory's inbox widgets, ie `<OpenReviews/>`, after a
		// project's, which it installs where absent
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

/// Whether this launch opens a page in a window: it names the server that does.
/// Without a display to open it on the headless runner runs and the server says
/// what it lacks.
#[cfg(all(not(target_arch = "wasm32"), feature = "window"))]
fn opens_page_window() -> bool {
	BootstrapConfig::get()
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
		.add(WinitExitPlugin)
}

/// The window the `WindowServer` boots a page into, plus live-page repaint, and
/// the planes of a scene in another.
#[cfg(all(not(target_arch = "wasm32"), feature = "window"))]
fn page_window_plugin(app: &mut App) {
	app.install_types::<(WindowSurfacePlugin, NavigatorPlugin, PageHostPlugin)>(
	)
	.init_resource::<OpensWindows>();
	#[cfg(feature = "plane")]
	app.install_types::<SurfacePlanePlugin>();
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
/// windowed scene `.bsx` and a headless server `.bsx`. The consuming runtime ends
/// as the last of them is closed ([`WinitExitPlugin`]).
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

/// The async command runtime, the process config assignment, the crate feature
/// check, and the fallback error handler. Adds each by type so
/// it composes with plugins that pull these in themselves.
///
/// ## The fallback handler splits by build and runtime
///
/// Only errors raised where a `Result` cannot be returned reach it: a component
/// hook, a command, a detached async task. A route failure flows back as a
/// response and sets the exit status on that path instead.
///
/// A **debug** build panics on an error, so a misconfiguration surfaces the
/// instant it is introduced and a dev run cannot quietly carry on wrong. In a
/// task that panic ends the task alone, logged, and in the launch it ends the
/// process. A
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
	app.install_types::<(AsyncPlugin, BootstrapPlugin, CrateCheckPlugin)>();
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
	// whoever reads it, a person or an agent, is told what went wrong first:
	// the system or command it was raised in is a type name of beet's, said
	// where the error itself names no place
	#[cfg(not(target_arch = "wasm32"))]
	{
		let raised = format!("raised in {} `{}`", cx.kind(), cx.name());
		let message = error.to_string();
		let is_located =
			BevyhowError::unlocated(&message) != message.trim_end();
		let told = PrettyTracing::told(&message);
		let told = match is_located || PrettyTracing::is_interactive() {
			true => {
				debug!("{raised}");
				told
			}
			false => format!("{told}\n  {raised}"),
		};
		match error.severity() {
			Severity::Panic | Severity::Error => error!("{told}"),
			Severity::Warning => warn!("{told}"),
			_ => bevy::ecs::error::match_severity(error, cx),
		}
	}
	#[cfg(target_arch = "wasm32")]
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
/// same navigator on every target the router builds for. A link leaving the
/// runtime opens in the system browser (`SystemBrowserPlugin`).
#[cfg(any(feature = "router", feature = "router_render"))]
fn router_plugin(app: &mut App) {
	app.install_types::<(
		RecordPlugin,
		RouterPlugin,
		ServerPlugin,
		NavigatorPlugin,
		PageHostPlugin,
		SystemBrowserPlugin,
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

#[cfg(all(test, feature = "testing", not(target_arch = "wasm32")))]
mod second_app_test {
	use super::*;

	/// An `App` beside another ends by itself, where the first's end is the
	/// process's.
	#[beet_core::test]
	fn a_second_app_ends_no_process() {
		SecondAppPlugins
			.build()
			.contains::<AppExitPlugin>()
			.xpect_false();
		BeetPlugins.build().contains::<AppExitPlugin>().xpect_true();
	}
}

/// A page presented as a window presents it, driven by the messages a window
/// writes: in a real window of winit's own event loop, on whatever display the
/// environment names, and offscreen on an image.
#[cfg(all(
	test,
	not(target_arch = "wasm32"),
	feature = "window",
	feature = "testing",
	not(feature = "winit")
))]
mod test {
	use super::*;
	use crate::net::prelude::*;
	use crate::surface_driver::SurfaceDriver;
	use crate::ui::prelude::ScrollPosition;
	use bevy::camera::Camera;
	use bevy::camera::RenderTarget;
	use bevy::image::Image;
	use bevy::input::mouse::MouseScrollUnit;
	use bevy::input::mouse::MouseWheel;
	use bevy::math::UVec2;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::window::Window;

	/// How many updates the loop has run.
	#[derive(Default, Resource)]
	struct Updates(u64);

	/// What the page's driver saw, read once the loop has ended.
	#[derive(Debug, Default, Clone)]
	struct Observed {
		/// Whether the page's list came to rasterize as the png renderer's
		/// picture, in turn as it opened, was resized, rescaled and reloaded
		/// with a new title.
		listed_as_png: Vec<bool>,
		/// Whether the surface showed what was painted, in turn after each of
		/// those, typed into, scrolled and handed to its other painter.
		shown: Vec<bool>,
		typed: String,
		/// The field after a copy from the page was pasted into it, in a window.
		pasted: Option<String>,
		scrolled: i32,
		/// The updates run and the frames shown over a second of rest.
		idle: (u64, u64),
	}

	/// Works the page through all it does.
	#[derive(Deref)]
	struct Driver {
		#[deref]
		driver: SurfaceDriver,
		/// The title the page is built with.
		title: Store<&'static str>,
		/// The device pixels to a css px.
		scale: f32,
	}

	impl Driver {
		/// The most updates of a second at rest, the reads themselves running one
		/// each.
		const IDLE_UPDATES: u64 = 2;

		/// Drives the first surface shown.
		async fn new(
			world: AsyncWorld,
			title: Store<&'static str>,
			scale: f32,
		) -> Result<Self> {
			let driver = SurfaceDriver::new(world, |world| {
				world
					.query::<(Entity, &SurfacePresenter, &SurfaceRefs)>()
					.iter(world)
					.find(|(_, presenter, _)| presenter.frame_count() > 0)
					.map(|(entity, ..)| entity)
			})
			.await?;
			Self {
				driver,
				title,
				scale,
			}
			.xok()
		}

		/// Whether the page's list, its grid of cells among it, comes to rasterize
		/// as the png renderer's picture at this size, scale and title.
		async fn lists_png(&self) -> bool {
			let (surface, scale) = (self.surface, self.scale);
			let title = self.title.get();
			let expected = self
				.world
				.with(move |world: &mut World| {
					world.get::<PixelBuffer>(surface).unwrap().size()
				})
				.await
				.xmap(|size| png(size, scale, title));
			self.until("listed the png", move |world| {
				let buffer = world.get::<PixelBuffer>(surface)?;
				buffer.display_list()?.paints().find(|paint| {
					matches!(paint.primitive, Primitive::Cells(_))
				})?;
				(buffer.to_rgba() == expected).then_some(())
			})
			.await
			.is_ok()
		}

		/// Whether the surface shows the page as painted, to the pixel where its
		/// bytes are shown and as closely as two painters agree where a gpu
		/// painted it.
		async fn shows_painted(&self) -> Result<bool> {
			let surface = self.surface;
			let screenshot = self
				.world
				.with(move |world: &mut World| {
					match world.get::<RenderTarget>(surface) {
						Some(RenderTarget::Image(target)) => {
							Screenshot::image(target.handle.clone())
						}
						_ => Screenshot::window(surface),
					}
				})
				.await;
			let shown = self.capture(screenshot).await?;
			self.until("was painted", move |world| {
				let buffer = world.get::<PixelBuffer>(surface)?;
				let painted = buffer.to_rgba();
				let agrees = shown == painted
					|| !buffer.is_rastered() && {
						let raster = |pixels: &[u8]| {
							Raster::from_rgba(buffer.size(), pixels).unwrap()
						};
						SurfacePainter::differences(buffer, &shown).is_empty()
							&& raster(&shown)
								.agreement(&raster(&painted))
								.unwrap()
								.agrees_as_shapes()
					};
				// a page of one color would agree with a blank surface
				let is_blank =
					shown.chunks_exact(4).all(|pixel| pixel == &shown[..4]);
				Some(agrees && !is_blank)
			})
			.await
		}

		/// Move the pointer onto the first element of `tag`.
		async fn point_at(&self, tag: &'static str) -> Result {
			let position = self
				.until("laid out an element", move |world| {
					world.with_state::<Query<(&Element, &LayoutRect)>, _>(
						|rects| {
							rects
								.iter()
								.filter(|(element, rect)| {
									element.tag() == tag && rect.0.width() > 0
								})
								.map(|(_, rect)| rect.0)
								.min_by_key(|rect| rect.min.y)
								.map(|rect| rect.center().as_vec2())
						},
					)
				})
				.await?;
			self.point(position / self.scale).await;
			OK
		}

		/// Show the [`terminal`] of `size` at `line` where the page's grid was.
		async fn show_terminal(&self, size: UVec2, line: u32) -> Result {
			self.input(move |world, _| {
				let grid = world
					.query_filtered::<Entity, With<CellGrid>>()
					.single(world)
					.unwrap();
				world.entity_mut(grid).insert(terminal(size, line));
			})
			.await;
			let surface = self.surface;
			self.until("listed its terminal", move |world| {
				let first = terminal(size, line).buffer().cells()[0].clone();
				world
					.get::<PixelBuffer>(surface)?
					.display_list()?
					.paints()
					.find_map(|paint| match &paint.primitive {
						Primitive::Cells(sheet) if sheet.size() == size => {
							sheet.rows().next()?.first()
						}
						_ => None,
					})
					.filter(|cell| cell.symbol == first.symbol)
					.map(|_| ())
			})
			.await
		}

		async fn drive(mut self) -> Result<Observed> {
			let mut observed = Observed::default();
			let surface = self.surface;
			observed.listed_as_png.push(self.lists_png().await);
			observed.shown.push(self.shows_painted().await?);

			// resize
			self.input(|world, surface| resize(world, surface, (700, 520)))
				.await;
			// a window takes a size asked of it later than its page does
			self.until("resized", move |world| {
				let size = UVec2::new(700, 520);
				(world.get::<PixelBuffer>(surface)?.size() == size
					&& world.get::<Camera>(surface)?.physical_target_size()
						== Some(size))
				.then_some(())
			})
			.await?;
			observed.listed_as_png.push(self.lists_png().await);
			observed.shown.push(self.shows_painted().await?);

			// moved to a screen of another scale
			self.scale = 3. - self.scale;
			let scale = self.scale;
			self.input(move |world, surface| {
				match world.get_mut::<Window>(surface) {
					Some(mut window) => {
						window.resolution.set_scale_factor_override(Some(scale))
					}
					None => {
						world
							.entity_mut(surface)
							.insert(PixelBuffer::metrics(scale));
					}
				}
			})
			.await;
			self.until("rescaled", move |world| {
				(world.get::<SurfaceMetrics>(surface)?
					== &PixelBuffer::metrics(scale))
					.then_some(())
			})
			.await?;
			observed.listed_as_png.push(self.lists_png().await);
			observed.shown.push(self.shows_painted().await?);

			// reload, the page built with another title since
			self.title.set("Edited");
			Navigator::reload(self.world.entity(surface)).await?;
			observed.listed_as_png.push(self.lists_png().await);
			observed.shown.push(self.shows_painted().await?);

			// click the text field and type
			self.point_at("input").await?;
			self.click_to_focus().await?;
			observed.typed = self.type_letter(KeyCode::KeyZ, "z").await?;
			observed.shown.push(self.shows_painted().await?);

			// copy from the page and paste into the field, where the surface
			// has a desktop
			let has_desktop = self
				.world
				.with(move |world: &mut World| {
					world.get::<Window>(surface).is_some()
				})
				.await;
			if has_desktop {
				observed.pasted =
					Some(self.copy_and_paste(surface, "copied").await?);
				// the toast saying so, which would draw as it leaves
				self.until("put its toast away", |world| {
					world
						.query_filtered::<(), With<Toast>>()
						.iter(world)
						.next()
						.is_none()
						.then_some(())
				})
				.await?;
			}

			// scroll the list
			self.point_at("li").await?;
			self.input(|world, window| {
				world.with_state::<PointerWriter, _>(|mut writer| {
					writer.wheel(MouseWheel {
						unit: MouseScrollUnit::Line,
						x: 0.,
						y: -2.,
						window,
						phase: bevy::input::touch::TouchPhase::Moved,
					});
				});
			})
			.await;
			observed.scrolled = self
				.until("scrolled", |world| {
					world
						.query::<&ScrollPosition>()
						.iter(world)
						.map(|scroll| scroll.offset.y)
						.find(|offset| *offset > 0)
				})
				.await?;
			observed.shown.push(self.shows_painted().await?);

			// painted by the other painter
			let is_rastered = move |world: &mut World| {
				world.get::<PixelBuffer>(surface).unwrap().is_rastered()
			};
			let before = self.world.with(is_rastered).await;
			self.input(move |world, surface| {
				world.entity_mut(surface).insert(match before {
					true => SurfacePainter::Gpu,
					false => SurfacePainter::Cpu,
				});
			})
			.await;
			self.until("changed its painter", move |world| {
				(is_rastered(world) != before).then_some(())
			})
			.await?;
			observed.shown.push(self.shows_painted().await?);

			// a terminal of either size, then scrolled a line, its cursor gone
			for (size, line) in [
				(UVec2::new(80, 24), 0),
				(UVec2::new(80, 24), 1),
				(UVec2::new(160, 50), 0),
				(UVec2::new(160, 50), 1),
			] {
				self.show_terminal(size, line).await?;
				observed.shown.push(self.shows_painted().await?);
			}

			// rest
			let counts = move |world: &mut World| {
				(
					world.resource::<Updates>().0,
					world
						.get::<SurfacePresenter>(surface)
						.unwrap()
						.frame_count(),
				)
			};
			// a busy machine is a while coming to it, and only a window's runner
			// rests between updates
			for _ in 0..10 {
				time_ext::sleep_millis(500).await;
				let before = self.world.with(counts).await;
				time_ext::sleep_millis(1000).await;
				let after = self.world.with(counts).await;
				observed.idle = (after.0 - before.0, after.1 - before.1);
				if observed.idle.1 == 0
					&& (!has_desktop || observed.idle.0 <= Self::IDLE_UPDATES)
				{
					break;
				}
			}
			observed.xok()
		}
	}

	impl Observed {
		/// Assert the page listed the png renderer's own picture and showed
		/// what it listed throughout, and drew nothing at rest.
		fn assert_shown(&self) {
			self.listed_as_png.clone().xpect_eq(vec![true; 4]);
			self.shown.clone().xpect_eq(vec![true; 11]);
			self.typed.xpect_eq("seedz");
			self.scrolled.xpect_greater_than(0);
			self.idle.1.xpect_eq(0);
		}
	}

	/// Run `app` over a server of [`page`], its surface at `scale` opened by
	/// `open` on a server and its router, until the page was driven.
	fn observe(
		mut app: App,
		scale: f32,
		open: impl 'static + Send + Sync + Fn(&mut World, Entity, Entity),
	) -> Observed {
		let title = Store::new("Seeded");
		app.add_plugins((
			BsxDefaultsPlugin,
			material::MaterialStylePlugin::default(),
			RouterPlugin,
			page_window_plugin,
		))
		.init_resource::<Updates>()
		.add_systems(First, |mut updates: ResMut<Updates>| updates.0 += 1)
		.add_systems(Startup, move |world: &mut World| {
			let router = world
				.spawn((Router::with_defaults(), children![
					render_action::fixed_func_route("", move || page(
						title.get()
					))
				]))
				.id();
			let server = world.spawn_empty().add_child(router).id();
			open(world, server, router);
		});
		SurfaceDriver::run(app, async move |world| {
			Driver::new(world, title, scale).await?.drive().await
		})
	}

	#[test]
	#[ignore = "needs a display and a gpu adapter: `just test-window`"]
	fn a_page_lives_in_a_window() {
		let mut app = App::new();
		app.add_plugins(page_window_runner().set(bevy::winit::WinitPlugin {
			run_on_any_thread: true,
		}));
		let observed = observe(app, 1., |world, server, _| {
			world
				.entity_mut(server)
				.insert(WindowServer)
				.call_with(
					Request::from_cli_str("--server=window"),
					OutHandler::<Response>::new(|_, out| out.map(|_| ())),
				)
				.unwrap();
		});
		observed.assert_shown();
		observed.pasted.as_deref().xpect_eq(Some("seedzcopied"));
		observed.idle.0.xpect_less_or_equal_to(Driver::IDLE_UPDATES);
	}

	#[test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_page_lives_offscreen() {
		use SurfacePainter::*;
		for (painter, scale) in [(Cpu, 1.), (Cpu, 2.), (Gpu, 1.), (Gpu, 2.)] {
			let mut app = App::new();
			app.add_plugins((MinimalPlugins, SurfaceRenderPlugins));
			observe(app, scale, move |world, _, router| {
				let size = UVec2::new(1280, 720);
				let surface = world
					.spawn((
						PageHost::bundle(PixelBuffer::new(
							size,
							PixelFormat::Bgra8888,
						)),
						PixelBuffer::metrics(scale),
						SurfacePresenter::default(),
						painter,
						SessionTheme::surface(default()),
						Navigator::in_world(router, "/"),
					))
					.id();
				resize(world, surface, size);
			})
			.assert_shown();
		}
	}

	/// Resize `surface` as its window or its image would be.
	fn resize(world: &mut World, surface: Entity, size: impl Into<UVec2>) {
		let size = size.into();
		if let Some(mut window) = world.get_mut::<Window>(surface) {
			window.resolution.set_physical_resolution(size.x, size.y);
			return;
		}
		let image = world
			.resource_mut::<Assets<Image>>()
			.add(ImageScreen::image(size));
		let mut surface = world.entity_mut(surface);
		surface.insert(RenderTarget::Image(image.into()));
		surface.get_mut::<PixelBuffer>().unwrap().resize(size);
	}

	/// The png renderer's own picture of the page, in rgba.
	fn png(size: UVec2, scale: f32, title: &'static str) -> Vec<u8> {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PixelPlugin,
			ParsePlugin,
			DocumentUiPlugin,
			BsxDefaultsPlugin,
			material::MaterialStylePlugin::default(),
		));
		let entity = app.world_mut().spawn(page(title)).id();
		let request = RequestParts::get("/")
			.with_param("pixel-width", size.x.to_string())
			.with_param("pixel-height", size.y.to_string())
			.with_param("pixel-scale", scale.to_string());
		PixelParams::paint(app.world_mut(), entity, &request)
			.unwrap()
			.to_rgba()
	}

	/// A terminal `size` large, scrolled to `line`, its cursor shown until it
	/// is scrolled: words, a line drawn, a wide character and one with a mark,
	/// each in colors of its own.
	fn terminal(size: UVec2, line: u32) -> CellGrid {
		const SYMBOLS: [&str; 11] =
			["$", " ", "b", "e", "e", "t", " ", "├", "中", "", "e\u{301}"];
		let mut grid =
			CellGrid::new(size).with_cursor((line == 0).then_some(UVec2::ONE));
		for index in 0..size.element_product() {
			let position = UVec2::new(index % size.x, index / size.x);
			let row = position.y + line;
			let symbol =
				SYMBOLS[(position.x + row * 3) as usize % SYMBOLS.len()];
			// the second half of the wide one before it
			if symbol.is_empty() && position.x > 0 {
				continue;
			}
			let shade = |step: u32| ((position.x + row) * step % 256) as u8;
			let style = VisualStyle {
				foreground: Some(Color::srgb_u8(200, shade(25), 90)),
				background: Some(Color::srgb_u8(20, 40, shade(20))),
				..default()
			};
			let cell = Cell::new(symbol, style, Entity::PLACEHOLDER);
			grid.buffer_mut().set(position, cell);
		}
		grid
	}

	/// Shows a small terminal in `entity`, its subject its child.
	fn show_cells(entity: &mut EntityWorldMut) {
		let view = entity.id();
		let grid = terminal(UVec2::new(12, 2), 0);
		entity.world_scope(|world| {
			let subject = world.spawn((grid, ChildOf(view))).id();
			let shown = <SubjectRef as Relationship>::from(subject);
			world.entity_mut(view).insert(shown);
		});
	}

	/// Nested flex, a text field, a list scrolled in its own box and a grid of
	/// cells, all of it within the smallest window here at the largest scale.
	fn page(title: &'static str) -> impl Bundle {
		let row =
			|| inline_class![(style::properties::DisplayProp, Display::Flex)];
		let rows = (0..60)
			.map(|index| rsx! { <li>{format!("row {index}")}</li> })
			.collect::<Vec<_>>();
		rsx! {
			<main>
				<h1>{title}</h1>
				<div {row()}>
					<div {row()}><span>"Field"</span><input value="seed"/></div>
					<button>"Press"</button>
				</div>
				<ul {inline_class![
					(style::properties::MaxHeight, Length::Rem(5.)),
					(style::properties::OverflowYProp, Overflow::Auto),
				]}>{rows}</ul>
				<div {OnSpawn::new(show_cells)}/>
			</main>
		}
	}
}

/// A page on a plane of a scene, authored in markup and worked through the real
/// window the scene is shown in, on whatever display the environment names.
#[cfg(all(
	test,
	not(target_arch = "wasm32"),
	feature = "plane",
	feature = "spatial",
	feature = "testing"
))]
mod plane_test {
	use super::*;
	use crate::scene::prelude::*;
	use crate::surface_driver::SurfaceDriver;
	use bevy::camera::Camera3d;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::window::Window;

	const SCENE: &str = r#"
<Scene3d>
	<MainWindow/>
	<Camera3dLookAt z=4.0/>
	<SurfacePlane
		size={x:400, y:200}
		{Transform{translation:{x:0.4, y:0.2, z:0.}, scale:{x:1.2, y:1.2, z:1.}}}
	>
		<main><input value="seed"/></main>
	</SurfacePlane>
</Scene3d>
"#;

	/// The camera, the plane and its size, once it is shown.
	fn plane_of(world: &mut World) -> Option<(Entity, Entity, Vec2)> {
		let camera = world
			.query_filtered::<Entity, With<Camera3d>>()
			.single(world)
			.ok()?;
		world
			.query::<(Entity, &SurfacePlane, &SurfacePresenter)>()
			.single(world)
			.ok()
			.filter(|(.., presenter)| presenter.frame_count() > 0)
			.map(|(plane, surface, _)| (camera, plane, surface.size.as_vec2()))
	}

	/// Where in the window `along` the page is, from its top left at zero to its
	/// bottom right at one.
	fn place_of(world: &mut World, along: Vec2) -> Option<Vec2> {
		let (camera, plane, size) = plane_of(world)?;
		SurfacePlane::viewport_position(world, camera, plane, size * along)
	}

	/// The middle of the page's field in the window, once it is laid out.
	fn field_of(world: &mut World) -> Option<Vec2> {
		let rect = world
			.query::<(&Element, &LayoutRect)>()
			.iter(world)
			.find(|(element, rect)| {
				element.tag() == "input" && rect.0.width() > 0
			})
			.map(|(_, rect)| rect.0)?;
		let (camera, plane, _) = plane_of(world)?;
		SurfacePlane::viewport_position(
			world,
			camera,
			plane,
			rect.center().as_vec2(),
		)
	}

	/// Waits for the plane to be drawn, ie for a blank place of its page to look
	/// otherwise than beside it. Its page is painted before that, since bevy
	/// leaves a mesh out of its frames until its pipeline is compiled.
	async fn wait_for_plane(window: &SurfaceDriver) -> Result {
		let surface = window.surface;
		async_ext::timeout(Duration::from_secs(20), async {
			loop {
				let shown = window.capture(Screenshot::window(surface)).await?;
				let is_drawn = window
					.until("was shown", move |world| {
						let width = world
							.get::<Window>(surface)?
							.physical_width() as usize;
						let pixel_at = |place: Vec2| {
							let start = (place.y as usize * width
								+ place.x as usize) * 4;
							shown[start..start + 4].to_vec()
						};
						let page = place_of(world, Vec2::splat(0.8))?;
						let beside = place_of(world, Vec2::splat(-0.1))?;
						Some(pixel_at(page) != pixel_at(beside))
					})
					.await?;
				if is_drawn {
					return OK;
				}
			}
		})
		.await
		.map_err(|_| bevyhow!("the plane was never drawn"))?
	}

	/// What the field held once typed into and once pasted into.
	async fn drive(world: AsyncWorld) -> Result<(String, String)> {
		let window = SurfaceDriver::new(world, |world| {
			field_of(world)?;
			world
				.query_filtered::<Entity, With<Window>>()
				.single(world)
				.ok()
		})
		.await?;
		wait_for_plane(&window).await?;
		let (field, plane) = window
			.until("was laid out", |world| {
				Some((field_of(world)?, plane_of(world)?.1))
			})
			.await?;
		window.point(field).await;
		window.click_to_focus().await?;
		let typed = window.type_letter(KeyCode::KeyZ, "z").await?;
		let pasted = window.copy_and_paste(plane, "copied").await?;
		(typed, pasted).xok()
	}

	#[test]
	#[ignore = "needs a display and a gpu adapter: `just test-window`"]
	fn a_plane_is_typed_on_through_its_window() {
		let mut app = App::new();
		app.add_plugins((
			winit_default_plugins()
				.set(bevy::winit::WinitPlugin {
					run_on_any_thread: true,
				})
				.add(WinitPacingPlugin::new(FRAME)),
			BsxDefaultsPlugin,
			material::MaterialStylePlugin::default(),
			RouterPlugin,
			page_window_plugin,
			crate::spatial::prelude::BeetSpatialPlugins,
		))
		.add_systems(Startup, |world: &mut World| -> Result {
			let scene = BsxParser::body(world, SCENE)?;
			world.spawn_empty().insert_template(scene)?;
			OK
		});
		let (typed, pasted) = SurfaceDriver::run(app, drive);
		typed.xpect_eq("seedz");
		pasted.xpect_eq("seedzcopied");
	}
}
