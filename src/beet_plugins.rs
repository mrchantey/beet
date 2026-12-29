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
						.add(WinitPacingPlugin::new(FRAME))
						.add(WinitExitPlugin);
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
	use crate::ui::prelude::ScrollPosition;
	use bevy::asset::RenderAssetUsages;
	use bevy::camera::Camera;
	use bevy::camera::RenderTarget;
	use bevy::image::Image;
	use bevy::input::ButtonState;
	use bevy::input::keyboard::Key;
	use bevy::input::keyboard::KeyboardInput;
	use bevy::input::mouse::MouseButton;
	use bevy::input::mouse::MouseScrollUnit;
	use bevy::input::mouse::MouseWheel;
	use bevy::math::UVec2;
	use bevy::render::render_resource::TextureFormat;
	use bevy::render::render_resource::TextureUsages;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::render::view::screenshot::ScreenshotCaptured;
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

	/// Drives the page of `surface` as a person would, by the messages a window
	/// writes.
	struct Driver {
		world: AsyncWorld,
		surface: Entity,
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
			let surface = Self::until(&world, "showed a page", |world| {
				world
					.query::<(Entity, &SurfacePresenter, &SurfaceRefs)>()
					.iter(world)
					.find(|(_, presenter, _)| presenter.frame_count() > 0)
					.map(|(entity, ..)| entity)
			})
			.await?;
			Self {
				world,
				surface,
				title,
				scale,
			}
			.xok()
		}

		/// Read the world until `func` answers.
		async fn until<Out: 'static + Send + Sync>(
			world: &AsyncWorld,
			waiting: &str,
			func: impl 'static + Send + Clone + Fn(&mut World) -> Option<Out>,
		) -> Result<Out> {
			async_ext::timeout(Duration::from_secs(20), async {
				loop {
					if let Some(out) = world.with(func.clone()).await {
						return out;
					}
					time_ext::sleep_millis(10).await;
				}
			})
			.await
			.map_err(|_| bevyhow!("the page never {waiting}"))
		}

		/// Write what a window's own events would, waking its loop as they do.
		async fn input(
			&self,
			func: impl 'static + Send + FnOnce(&mut World, Entity),
		) {
			let surface = self.surface;
			self.world
				.with(move |world: &mut World| {
					func(world, surface);
					world.resource::<FrameWaker>().wake();
				})
				.await;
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
			Self::until(&self.world, "listed the png", move |world| {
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
			let captured = Store::<Option<Vec<u8>>>::default();
			self.input(move |world, surface| {
				let screenshot = match world.get::<RenderTarget>(surface) {
					Some(RenderTarget::Image(target)) => {
						Screenshot::image(target.handle.clone())
					}
					_ => Screenshot::window(surface),
				};
				world.spawn(screenshot).observe(
					move |ev: On<ScreenshotCaptured>| {
						captured.set(Some(
							ev.image
								.clone()
								.try_into_dynamic()
								.unwrap()
								.to_rgba8()
								.into_raw(),
						));
					},
				);
			})
			.await;
			Self::until(&self.world, "took a screenshot", move |world| {
				let shown = captured.get()?;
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
		async fn point(&self, tag: &'static str) -> Result {
			let position =
				Self::until(&self.world, "laid out an element", move |world| {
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
			let scale = self.scale;
			self.input(move |world, window| {
				world.with_state::<PointerWriter, _>(|mut writer| {
					writer.moved(window, position / scale);
				});
			})
			.await;
			Ok(())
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
			Self::until(&self.world, "resized", move |world| {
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
			Self::until(&self.world, "rescaled", move |world| {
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
			self.point("input").await?;
			self.input(|world, window| {
				world.with_state::<PointerWriter, _>(|mut writer| {
					for state in [ButtonState::Pressed, ButtonState::Released] {
						writer.button(window, MouseButton::Left, state);
					}
				});
			})
			.await;
			Self::until(&self.world, "focused its field", |world| {
				world.query_filtered::<(), With<Focus>>().iter(world).next()
			})
			.await?;
			self.input(|world, window| {
				world.write_message(KeyboardInput {
					key_code: KeyCode::KeyZ,
					logical_key: Key::Character("z".into()),
					state: ButtonState::Pressed,
					text: Some("z".into()),
					repeat: false,
					window,
				});
			})
			.await;
			observed.typed = Self::until(&self.world, "took a key", |world| {
				world
					.query_filtered::<&Value, With<Focus>>()
					.iter(world)
					.map(|value| value.to_string())
					.find(|value| value.contains('z'))
			})
			.await?;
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
				self.input(|world, window| {
					Clipboard::copy_if_any(
						&mut world.commands(),
						window,
						"copied",
					);
					world.flush();
					for (key_code, key, state) in [
						(
							KeyCode::ControlLeft,
							Key::Control,
							ButtonState::Pressed,
						),
						(
							KeyCode::KeyV,
							Key::Character("v".into()),
							ButtonState::Pressed,
						),
						(
							KeyCode::ControlLeft,
							Key::Control,
							ButtonState::Released,
						),
					] {
						world.write_message(KeyboardInput {
							key_code,
							logical_key: key,
							state,
							text: None,
							repeat: false,
							window,
						});
					}
				})
				.await;
				Self::until(&self.world, "pasted", |world| {
					world
						.query_filtered::<&Value, With<Focus>>()
						.iter(world)
						.map(|value| value.to_string())
						.find(|value| value.contains("copied"))
				})
				.await?
				.xmap(|text| observed.pasted = Some(text));
				// the toast saying so, which would draw as it leaves
				Self::until(&self.world, "put its toast away", |world| {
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
			self.point("li").await?;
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
			observed.scrolled = Self::until(&self.world, "scrolled", |world| {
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
			Self::until(&self.world, "changed its painter", move |world| {
				(is_rastered(world) != before).then_some(())
			})
			.await?;
			observed.shown.push(self.shows_painted().await?);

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
			self.shown.clone().xpect_eq(vec![true; 7]);
			self.typed.xpect_eq("seedz");
			self.scrolled.xpect_greater_than(0);
			self.idle.1.xpect_eq(0);
		}
	}

	/// Run `app` over a server of [`page`], its surface at `scale` opened by
	/// `open` on a server and its router, until the page was driven.
	///
	/// The app is without `beet_runtime_plugin`, whose `AppExitPlugin` would end
	/// the process before anything is asserted.
	fn observe(
		mut app: App,
		scale: f32,
		open: impl 'static + Send + Sync + Fn(&mut World, Entity, Entity),
	) -> Observed {
		let outcome = Store::<Option<Result<Observed, String>>>::default();
		app.add_plugins((
			BsxDefaultsPlugin,
			material::MaterialStylePlugin::default(),
			RouterPlugin,
			page_window_plugin,
		))
		.init_resource::<Updates>()
		.add_systems(First, |mut updates: ResMut<Updates>| updates.0 += 1)
		.add_systems(Startup, move |world: &mut World| {
			let title = Store::new("Seeded");
			let router = world
				.spawn((Router::with_defaults(), children![
					render_action::fixed_func_route("", move || page(
						title.get()
					))
				]))
				.id();
			let server = world.spawn_empty().add_child(router).id();
			open(world, server, router);
			world.run_async(async move |world: AsyncWorld| {
				let observed = async {
					Driver::new(world.clone(), title, scale)
						.await?
						.drive()
						.await
				}
				.await;
				outcome.set(Some(
					observed.map_err(|err: BevyError| err.to_string()),
				));
				world.write_message(AppExit::Success).await;
			});
		})
		.run();
		outcome.get().unwrap().unwrap()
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
		let mut image = Image::new_target_texture(
			size.x,
			size.y,
			TextureFormat::Bgra8UnormSrgb,
			None,
		);
		image.asset_usage = RenderAssetUsages::RENDER_WORLD;
		image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
		let image = world.resource_mut::<Assets<Image>>().add(image);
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

	/// Shows a few cells of a terminal's in `entity`, their subject its child.
	fn show_cells(entity: &mut EntityWorldMut) {
		let view = entity.id();
		let mut grid =
			CellGrid::new(UVec2::new(12, 2)).with_cursor(Some(UVec2::ONE));
		for (index, ch) in (0..).zip("$ beet ├中".chars()) {
			let style = VisualStyle {
				foreground: Some(Color::srgb_u8(200, index as u8 * 25, 90)),
				background: Some(Color::srgb_u8(20, 40, index as u8 * 20)),
				..default()
			};
			let cell = Cell::new(ch.to_string(), style, view);
			grid.buffer_mut().set(UVec2::new(index, 0), cell);
		}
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
	use bevy::camera::Camera;
	use bevy::camera::Camera3d;
	use bevy::input::ButtonState;
	use bevy::input::keyboard::Key;
	use bevy::input::keyboard::KeyboardInput;
	use bevy::input::mouse::MouseButton;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::render::view::screenshot::ScreenshotCaptured;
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

	/// Reads the world until `func` answers.
	async fn until<Out: 'static + Send + Sync>(
		world: &AsyncWorld,
		waiting: &str,
		func: impl 'static + Send + Clone + Fn(&mut World) -> Option<Out>,
	) -> Result<Out> {
		async_ext::timeout(Duration::from_secs(20), async {
			loop {
				if let Some(out) = world.with(func.clone()).await {
					return out;
				}
				time_ext::sleep_millis(10).await;
			}
		})
		.await
		.map_err(|_| bevyhow!("the plane never {waiting}"))
	}

	/// The window, and where in it `along` the page is, from its top left at
	/// zero to its bottom right at one.
	fn place_of(world: &mut World, along: Vec2) -> Option<(Entity, Vec2)> {
		let window = world
			.query_filtered::<Entity, With<Window>>()
			.single(world)
			.ok()?;
		let (plane, presenter, transform) = world
			.query::<(&SurfacePlane, &SurfacePresenter, &GlobalTransform)>()
			.single(world)
			.ok()?;
		let point = (presenter.frame_count() > 0).then(|| {
			transform
				.transform_point(plane.point_at(plane.size.as_vec2() * along))
		})?;
		let (camera, transform) = world
			.query_filtered::<(&Camera, &GlobalTransform), With<Camera3d>>()
			.single(world)
			.ok()?;
		Some((window, camera.world_to_viewport(transform, point).ok()?))
	}

	/// The middle of the page's field, once it is laid out.
	fn field_of(world: &mut World) -> Option<(Entity, Vec2)> {
		let rect = world
			.query::<(&Element, &LayoutRect)>()
			.iter(world)
			.find(|(element, rect)| {
				element.tag() == "input" && rect.0.width() > 0
			})
			.map(|(_, rect)| rect.0)?;
		let size = world.query::<&SurfacePlane>().single(world).ok()?.size;
		place_of(world, rect.center().as_vec2() / size.as_vec2())
	}

	/// The value of the field typed into.
	fn typed(world: &mut World) -> Option<String> {
		world
			.query_filtered::<&Value, With<Focus>>()
			.iter(world)
			.map(|value| value.to_string())
			.next()
	}

	fn write_key(
		world: &mut World,
		window: Entity,
		key_code: KeyCode,
		logical_key: Key,
		text: Option<&str>,
		state: ButtonState,
	) {
		let key = KeyboardInput {
			key_code,
			logical_key,
			state,
			text: text.map(Into::into),
			repeat: false,
			window,
		};
		world.write_message(bevy::window::WindowEvent::from(key.clone()));
		world.write_message(key);
	}

	/// What the field held once typed into and once pasted into, and the window
	/// as it was shown at a blank place of the page and beside the plane.
	async fn drive(
		world: AsyncWorld,
	) -> Result<(String, String, [[u8; 4]; 2])> {
		let (window, _) = until(&world, "was shown", field_of).await?;
		let captured = Store::<Option<Vec<[u8; 4]>>>::default();
		let shown = captured.clone();
		world
			.with(move |world: &mut World| {
				let places = [Vec2::splat(0.8), Vec2::splat(-0.1)]
					.map(|along| place_of(world, along).unwrap().1);
				world.spawn(Screenshot::window(window)).observe(
					move |ev: On<ScreenshotCaptured>| {
						let image = ev
							.image
							.clone()
							.try_into_dynamic()
							.unwrap()
							.to_rgba8();
						shown.set(Some(
							places
								.iter()
								.map(|place| {
									image
										.get_pixel(
											place.x as u32,
											place.y as u32,
										)
										.0
								})
								.collect(),
						));
					},
				);
			})
			.await;
		let shown =
			until(&world, "had a screenshot", move |_| captured.get()).await?;

		world
			.with(move |world: &mut World| {
				let (window, place) = field_of(world).unwrap();
				world.with_state::<PointerWriter, _>(|mut writer| {
					writer
						.moved(window, place)
						.button(window, MouseButton::Left, ButtonState::Pressed)
						.button(
							window,
							MouseButton::Left,
							ButtonState::Released,
						);
				});
			})
			.await;
		until(&world, "focused its field", |world| {
			world.query_filtered::<(), With<Focus>>().iter(world).next()
		})
		.await?;
		world
			.with(move |world: &mut World| {
				write_key(
					world,
					window,
					KeyCode::KeyZ,
					Key::Character("z".into()),
					Some("z"),
					ButtonState::Pressed,
				);
			})
			.await;
		let first = until(&world, "took a key", |world| {
			typed(world).filter(|text| text.contains('z'))
		})
		.await?;

		world
			.with(move |world: &mut World| {
				let plane = world
					.query_filtered::<Entity, With<SurfacePlane>>()
					.single(world)
					.unwrap();
				Clipboard::copy_if_any(&mut world.commands(), plane, "copied");
				world.flush();
				for (key_code, key, state) in [
					(KeyCode::ControlLeft, Key::Control, ButtonState::Pressed),
					(
						KeyCode::KeyV,
						Key::Character("v".into()),
						ButtonState::Pressed,
					),
					(KeyCode::ControlLeft, Key::Control, ButtonState::Released),
				] {
					write_key(world, window, key_code, key, None, state);
				}
			})
			.await;
		let pasted = until(&world, "pasted", |world| {
			typed(world).filter(|text| text.contains("copied"))
		})
		.await?;
		Ok((first, pasted, [shown[0], shown[1]]))
	}

	#[test]
	#[ignore = "needs a display and a gpu adapter: `just test-window`"]
	fn a_plane_is_typed_on_through_its_window() {
		let outcome = Store::<Option<Result<_, String>>>::default();
		App::new()
			.add_plugins((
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
			.add_systems(Startup, move |world: &mut World| -> Result {
				let scene = BsxParser::body(world, SCENE)?;
				world.spawn_empty().insert_template(scene)?;
				world.run_async(async move |world: AsyncWorld| {
					outcome.set(Some(
						drive(world.clone())
							.await
							.map_err(|err: BevyError| err.to_string()),
					));
					world.write_message(AppExit::Success).await;
				});
				OK
			})
			.run();
		let (typed, pasted, [page, beside]) = outcome.get().unwrap().unwrap();
		typed.xpect_eq("seedz");
		pasted.xpect_eq("seedzcopied");
		(page == beside).xpect_false();
	}
}
