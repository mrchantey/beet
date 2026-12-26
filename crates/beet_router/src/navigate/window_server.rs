//! The window server entry: boots a page into a window of its own on a router
//! entity, painted in pixels.

#[cfg(feature = "window")]
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "window")]
use beet_ui::prelude::*;
#[cfg(feature = "window")]
use bevy::window::Window;

/// A page in a window: a facet on its entity's [`RunningSet`] whose
/// `--server=window` opens one and boots the router's pages into it, the
/// windowed twin of [`TuiServer`](crate::prelude::TuiServer).
///
/// The `Window` entity is the page's surface: a [`PageHost::bundle`] whose
/// `PixelBuffer` is kept the window's physical size and scale, shown by its
/// `SurfacePresenter` and moved by the window's own pointer and keys, with an
/// in-world [`Navigator`] started at the request path. Its theme is the
/// session's ([`SessionTheme`]), as a terminal's is. Closing the last such
/// window ends the runtime.
///
/// Registered on every target so an entry keeps its shape wherever it loads, but
/// it refuses to boot where the runtime opens no window (`OpensWindows`), as one
/// built without the `window` feature never does, and `default_boot` is off, so
/// a bare `beet` never opens one.
///
/// ```sh
/// beet --server=window --color-scheme=dark
/// ```
#[derive(Default, Component, Reflect)]
#[reflect(Default, Component)]
#[component(on_add = hook_ext::component_hook(WindowServer::add_facet))]
pub struct WindowServer {
	/// Whether a bare `beet` (no `--server`) boots this server. Off by default:
	/// a runtime links a renderer and an event loop for a window only where the
	/// launch names one.
	pub default_boot: bool,
}

/// The server a page's window was opened by, on the window. A window is a root,
/// never the server's child: bevy sends an event bubbling out of a window's
/// parents back to the window, forever.
#[cfg(feature = "window")]
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[relationship(relationship_target = PageWindows)]
pub struct PageWindowOf(#[entities] pub Entity);

/// The windows a server opened, despawned with it.
#[cfg(feature = "window")]
#[derive(Debug, Default, Component)]
#[relationship_target(relationship = PageWindowOf, linked_spawn)]
pub struct PageWindows(Vec<Entity>);

impl WindowServer {
	/// The facet name a launch selects this server by.
	pub const LABEL: &'static str = "window";

	/// This server's [`RunningSet`] facet: open the window, hold it until the
	/// shutdown signal, then despawn it.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let default_boot = self.default_boot;
		move |entity: &mut EntityCommands| {
			RunningSet::<Request, Response>::add(
				entity,
				Self::LABEL,
				move |request: &Request| {
					ServerFilter::selects(
						request.params(),
						Self::LABEL,
						default_boot,
					)
				},
				|entity, request, shutdown| {
					let parts = request.request_parts().clone();
					Box::pin(async move {
						entity
							.world()
							.with(|world: &mut World| Self::assert_opens(world))
							.await?;
						cfg_if! {
							if #[cfg(feature = "window")] {
								SurfaceServer::serve(
									entity,
									parts,
									shutdown,
									Self::spawn_window,
								)
								.await
							} else {
								let _ = (parts, shutdown);
								OK
							}
						}
					})
				},
			);
		}
	}

	/// ## Errors
	/// Errors where the runtime opens no window.
	#[cfg_attr(not(feature = "window"), allow(unused_variables))]
	fn assert_opens(world: &World) -> Result {
		#[cfg(feature = "window")]
		if world.contains_resource::<OpensWindows>() {
			return OK;
		}
		bevybail!(
			"`--server=window` opens a window, which this process cannot: it \
			 needs a display server (`WAYLAND_DISPLAY` or `DISPLAY`) and a \
			 runtime built with the `window` feature. `--server=tui` shows the \
			 same pages in a terminal"
		)
	}

	/// The window a page is shown in, titled by the runtime's package.
	#[cfg(feature = "window")]
	fn spawn_window(world: &mut World, server: Entity) -> Entity {
		let window = Window {
			title: world
				.get_resource::<RuntimeConfig>()
				.map(|config| config.title.to_string())
				.unwrap_or_else(|| Window::default().title),
			..default()
		};
		let metrics = PixelBuffer::metrics(window.scale_factor());
		let buffer =
			PixelBuffer::new(window.physical_size(), PixelFormat::Bgra8888);
		world
			.spawn((
				window,
				PageHost::bundle(buffer),
				metrics,
				SurfacePresenter::default(),
				PageWindowOf(server),
			))
			.id()
	}
}

#[cfg(all(test, feature = "window"))]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;
	use bevy::window::Window;

	/// A router of one page behind a window server, called with `args`.
	fn server(opens: bool, args: &str) -> (App, Entity, Store<Option<String>>) {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			NavigatorPlugin,
			PageHostPlugin,
			SurfaceInputPlugin,
			WindowSurfacePlugin,
		));
		if opens {
			app.init_resource::<OpensWindows>();
		}
		let server = app
			.world_mut()
			.spawn((WindowServer::default(), children![(
				Router::with_defaults(),
				children![render_action::fixed_func_route("", || {
					rsx! { <p>"Home page"</p> }
				})]
			)]))
			.id();
		let failure = Store::<Option<String>>::default();
		app.world_mut()
			.entity_mut(server)
			.call_with(
				Request::from_cli_str(args),
				OutHandler::<Response>::new(move |_, out| {
					failure.set(out.err().map(|err| err.to_string()));
					Ok(())
				}),
			)
			.unwrap();
		(app, server, failure)
	}

	/// The window is the page's surface, a root of the world, and goes with
	/// the server that opened it.
	#[beet_core::test]
	async fn opens_a_page_in_a_window() {
		let (mut app, server, _) = server(true, "--server=window");
		let window = loop {
			app.update();
			async_ext::yield_now().await;
			let bound = app
				.world_mut()
				.query_filtered::<Entity, (
					With<Window>,
					With<Navigator>,
					With<SurfaceRefs>,
				)>()
				.iter(app.world())
				.next();
			if let Some(window) = bound {
				break window;
			}
		};
		app.world().get::<ChildOf>(window).xpect_none();
		app.world()
			.get::<PixelBuffer>(window)
			.unwrap()
			.size()
			.xpect_eq(Window::default().physical_size());
		app.world_mut().entity_mut(server).despawn();
		app.world().get_entity(window).is_err().xpect_true();
	}

	/// A runtime with no event loop says so rather than parking on nothing.
	#[beet_core::test]
	async fn refuses_with_no_event_loop() {
		let (mut app, _, failure) = server(false, "--server=window");
		while failure.get().is_none() {
			app.update();
			async_ext::yield_now().await;
		}
		failure
			.get()
			.unwrap()
			.xpect_contains("needs a display server");
	}
}
