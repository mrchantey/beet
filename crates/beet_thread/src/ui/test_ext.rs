//! Harness for the ui tests: the live-TUI render stack minus the terminal,
//! a page bound to a host surface as `page_host`'s own tests bind one, and
//! the served stack with surfaces navigating a router, as `TuiServer` and
//! `SshTuiServer` open them.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::ChannelTerminal;
use beet_ui::prelude::CharcellPlugin;
use beet_ui::prelude::CharcellTuiPlugin;
use beet_ui::prelude::DoubleBuffer;
use beet_ui::prelude::ElementQuery;
use beet_ui::prelude::Portal;
use beet_ui::prelude::RealtimeParsePlugin;
use beet_ui::prelude::Submit;
use beet_ui::prelude::SurfaceQuery;
use beet_ui::prelude::SurfaceRef;
use beet_ui::prelude::TerminalConfig;
use bevy::math::UVec2;

/// An `App` with the live-TUI render stack, the thread plugins and their ui.
pub(crate) fn render_app() -> App {
	let mut app = App::new();
	app.add_plugins((
		MinimalPlugins,
		TemplatePlugin,
		RecordPlugin,
		CharcellPlugin,
		RealtimeParsePlugin,
		PageHostPlugin,
	))
	.install_types::<(ThreadPlugin, ThreadUiPlugin)>();
	app
}

/// Spawn `page` as the page of a fresh host `size` cells large, answering
/// the host whose buffer is painted and the page root.
pub(crate) fn mount_page(
	app: &mut App,
	size: UVec2,
	page: Snippet,
) -> (Entity, Entity) {
	let host = app
		.world_mut()
		.spawn(PageHost::bundle(DoubleBuffer::new(size)))
		.id();
	let page = app.world_mut().spawn_template(page).unwrap().id();
	// bind the page to the host surface (`bind_surface_page` is
	// router-internal; a fresh host has no outgoing page to clean up). The
	// slot is a descendant of the host, a grandchild as `PageHost::bundle`
	// spawns it.
	let slot = app
		.world_mut()
		.with_state::<Query<&Children>, _>(|children| {
			children.iter_descendants(host).collect::<Vec<_>>()
		})
		.into_iter()
		.find(|entity| app.world().get::<PageSlot>(*entity).is_some())
		.unwrap();
	app.world_mut().entity_mut(page).insert(SurfaceRef(host));
	app.world_mut().entity_mut(slot).insert(Portal::new(page));
	(host, page)
}

/// A few frames, enough for the rows, the document chain, a transcript's
/// follow of its tail and the paint to settle.
pub(crate) fn settle(app: &mut App) { (0..8).for_each(|_| app.update()); }

/// The host's painted frame as plain text.
pub(crate) fn frame(app: &App, host: Entity) -> String {
	app.world()
		.get::<DoubleBuffer>(host)
		.unwrap()
		.current_buffer()
		.render_plain()
}

/// The live-TUI stack a thread scene is served through, the in-process twin of
/// `beet --entry=examples/thread/chat.bsx`: the charcell render + input
/// pipeline, live navigation, and the thread plugins.
pub(crate) fn thread_app() -> App {
	let mut app = App::new();
	app.add_plugins((
		MinimalPlugins,
		RouterPlugin,
		NavigatorPlugin,
		PageHostPlugin,
		CharcellTuiPlugin,
	))
	.install_types::<(ThreadPlugin, ThreadUiPlugin)>();
	app
}

/// Open a surface onto `router` at `url` ([`PageHost::open`]) with a channel
/// terminal, exactly what `TuiServer` spawns for the local terminal and
/// `SshTuiServer` per connection, so despawning it is a client
/// disconnecting. The terminal is what the charcell stack paints a frame
/// for; a page binds without one.
pub(crate) fn open_surface(
	app: &mut App,
	router: Entity,
	url: &str,
	size: UVec2,
) -> Entity {
	let (channel, terminal) = ChannelTerminal::new(TerminalConfig::default());
	app.world_mut()
		.spawn((
			channel,
			terminal,
			PageHost::open(router, url, DoubleBuffer::new(size)),
		))
		.id()
}

/// The on-screen frame of `surface` as plain text (the front buffer, as the
/// live host paints to the back buffer then swaps), after one update.
pub(crate) fn surface_frame(app: &mut App, surface: Entity) -> String {
	app.update();
	app.world()
		.get::<DoubleBuffer>(surface)
		.map(|buffer| buffer.front_buffer().render_plain())
		.unwrap_or_default()
}

/// Drive the `App` until `surface`'s frame contains `needle`, returning the
/// frame it settles to: text is painted before its container has its size and
/// its scroll, by how many frames depending on how its page loaded.
pub(crate) fn drive_until(
	app: &mut App,
	surface: Entity,
	needle: &str,
) -> String {
	for _ in 0..200 {
		if !surface_frame(app, surface).contains(needle) {
			continue;
		}
		settle(app);
		let frame = surface_frame(app, surface);
		if frame.contains(needle) {
			return frame;
		}
	}
	panic!(
		"thread surface frame never contained '{needle}':\n{}",
		surface_frame(app, surface)
	);
}

/// Navigate `surface` to `url`, driving the `App` until the navigation lands,
/// so the next frame renders the new page.
///
/// [`Navigator::navigate_to`] is async, and [`drive_until`] cannot be the wait:
/// a re-navigation usually carries the same text, so its needle is already on
/// screen and the drive returns before the navigation has landed. Awaiting
/// the navigation itself is deterministic on any task pool, and waits on no
/// other task, ie a held thread's behavior, which never ends.
pub(crate) async fn navigate(app: &mut App, surface: Entity, url: &str) {
	let url = beet_core::prelude::Url::coerce(url);
	app.world_mut()
		.entity_mut(surface)
		.run_async_local_then(move |entity| Navigator::navigate_to(entity, url))
		.await
		.unwrap();
}

/// Reload the page `surface` shows, driving the `App` until it lands.
pub(crate) async fn reload(app: &mut App, surface: Entity) {
	app.world_mut()
		.entity_mut(surface)
		.run_async_local_then(Navigator::reload)
		.await
		.unwrap();
}

/// Open a surface onto `router` at `url`, as [`open_surface`], driving the
/// `App` until its first page is bound ([`PageHost::bound_page`]), panicking
/// with the [`NavigationError`] of a page that failed to load.
pub(crate) async fn open_page(
	app: &mut App,
	router: Entity,
	url: &str,
) -> Entity {
	let surface = open_surface(app, router, url, UVec2::new(48, 16));
	bound_page(app, surface).await;
	surface
}

/// Drive the `App` until `surface`'s first page is bound
/// ([`PageHost::bound_page`]), answering the page and panicking with the
/// [`NavigationError`] of one that failed to load. Only a bound page's
/// entities resolve to their surface, ie the window it holds.
pub(crate) async fn bound_page(app: &mut App, surface: Entity) -> Entity {
	let page = app
		.world_mut()
		.entity_mut(surface)
		.run_async_local_then(async |surface| {
			PageHost::bound_page(&surface).await
		})
		.await
		.unwrap();
	if let Some(NavigationError(message)) = app.world().get(page) {
		panic!("the page failed to load: {message}");
	}
	page
}

/// The composer of the page `surface` shows, its first by tree order.
pub(crate) fn composer_of(app: &mut App, surface: Entity) -> Entity {
	app.world_mut()
		.with_state::<(Query<Entity, With<CreatePostForm>>, SurfaceQuery), _>(
			|(forms, surfaces)| {
				forms
					.iter()
					.find(|form| surfaces.surface_of(*form) == Some(surface))
			},
		)
		.unwrap()
}

/// Submit `text` on the composer `form`.
pub(crate) fn submit_on(app: &mut App, form: Entity, text: &str) {
	let values = Value::Map(
		[("message".into(), Value::new(text))].into_iter().collect(),
	);
	app.world_mut().trigger(Submit { form, values });
}

/// A router serving `page` as its one persistent route, wrapped in the
/// [`PageShell`], the shape every thread example declares. `page` is the
/// route's `children!` bundle, so its members are the page's own top-level
/// nodes (a view and a composer, as siblings), never nested under a wrapper.
/// Returns the router entity, which surfaces browse.
pub(crate) fn spawn_router(app: &mut App, page: impl Bundle) -> Entity {
	app.world_mut()
		.spawn((Router, Layout::of::<PageShell>(), children![(
			route::new("", FixedPage),
			page
		)]))
		.flush()
}

/// Spawn `thread` and serve the page `page` makes of it, settled first so
/// the composer's store-backed template registration has landed. Returns
/// `(app, surface, thread)`.
pub(crate) async fn serve_thread_page<B: Bundle>(
	mut app: App,
	size: UVec2,
	thread: impl Bundle,
	page: impl FnOnce(Entity) -> B,
) -> (App, Entity, Entity) {
	AsyncRunner::settle_async_tasks(app.world_mut()).await;
	let thread = app.world_mut().spawn(thread).flush();
	let router = spawn_router(&mut app, page(thread));
	let surface = open_surface(&mut app, router, "", size);
	(app, surface, thread)
}

/// Spawn a thread and serve its view + composer, the shape every interactive
/// example declares. Returns `(app, surface, thread)`.
pub(crate) async fn serve_thread(
	size: UVec2,
	thread: impl Bundle,
) -> (App, Entity, Entity) {
	serve_thread_page(thread_app(), size, thread, |thread| {
		children![ThreadView::new(thread), CreatePostForm::new(thread)]
	})
	.await
}

/// Call `thread`'s turn, as a load verb would on `Ready`.
pub(crate) fn run_thread(app: &mut App, thread: Entity) {
	app.world_mut()
		.commands()
		.entity(thread)
		.call::<(), Outcome>((), OutHandler::default());
}

/// The first rendered element with `tag`, eg the composer's `<form>` or
/// `<input>`.
pub(crate) fn element_by_tag(app: &mut App, tag: &str) -> Option<Entity> {
	app.world_mut().with_state::<ElementQuery, _>(|elements| {
		elements
			.iter()
			.find(|view| view.tag() == tag)
			.map(|view| view.entity)
	})
}
