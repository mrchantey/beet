//! [`TabWindow`]: a thread shown in a browser tab, held by the server the
//! page came from.
use super::thread_wire::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::sockets::*;
use beet_router::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// A `<Thread>` in a page a browser runs, shown from its server's
/// ([`ThreadTabs`]) over a connection of its own: the thread of the page at the
/// same path there, its posts as they come and what a person asks sent back
/// ([`ThreadRequest`]).
///
/// The page stays as served until the first posts land, so a reader sees them
/// throughout, and stays so where the server refuses the tab. A connection
/// that closes is redialed and joins afresh, and what is asked meanwhile is
/// refused, the composer keeping its text.
///
/// ```bsx
/// <Thread bx:ref="chat" {TabWindow}/>
/// <ThreadView {ThreadRef($entity:chat)}/>
/// <CreatePostForm {ThreadRef($entity:chat)}/>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ThreadRecords, RemoteThread)]
#[component(on_add = TabWindow::on_add)]
pub struct TabWindow {
	/// The origin of the server, the page's own where empty.
	#[reflect(default)]
	pub server: SmolStr,
}

/// The connection of a [`TabWindow`], its child.
#[derive(Component)]
pub(super) struct TabConnection {
	window: Entity,
	/// The page shown.
	path: String,
	/// What keeps the served page up, until the first posts land.
	pending: Option<PendingGuard>,
	/// Whether the server has joined it to its thread, which hears what is
	/// asked from then until it closes.
	joined: bool,
	/// What was asked and not yet answered, by its number.
	asked: HashMap<u32, AskThread>,
	/// The number of the next ask.
	next: u32,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
impl TabConnection {
	/// Whether the server has joined it to its thread.
	pub fn joined(&self) -> bool { self.joined }
}

impl TabWindow {
	/// Hold the page while it builds, then connect.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let window = cx.entity;
		let path = world
			.get_resource::<RequestContextStack>()
			.and_then(RequestContextStack::try_current)
			.map(|request| request.parts().url().clone());
		let root = TemplateBuildRoot::resolve(&world, window);
		world.commands().queue(move |world: &mut World| -> Result {
			if world.get_entity(window).is_err() || Prefab::holds(world, window)
			{
				return Ok(());
			}
			let path = path.ok_or_else(|| {
				bevyhow!("the `TabWindow` {window} is built outside a page")
			})?;
			let origin = Self::origin(world, window)?;
			let pending = TemplatePending::park_on(
				world,
				root,
				PendingKind::Passive,
				"a tab's thread",
			);
			world.spawn((
				ChildOf(window),
				TabConnection {
					window,
					path: path.path_and_query(),
					pending: Some(pending),
					joined: false,
					asked: default(),
					next: 0,
				},
				ClientIo::connect(ClientIo::url(&origin)),
			));
			Ok(())
		});
	}

	/// The origin of the server of the window at `window`.
	fn origin(world: &World, window: Entity) -> Result<Url> {
		let server = world
			.get::<Self>(window)
			.map(|window| window.server.clone())
			.unwrap_or_default();
		if !server.is_empty() {
			return Url::parse(&server);
		}
		#[cfg(target_arch = "wasm32")]
		return Url::parse(document_ext::origin()?);
		#[cfg(not(target_arch = "wasm32"))]
		bevybail!("a `TabWindow` outside a browser names its server")
	}
}

/// Observer: an opened connection asks for its page's thread, the first time
/// and each time it is redialed.
pub(super) fn join_on_open(
	ev: On<SocketReady>,
	connections: Query<&TabConnection>,
	mut commands: Commands,
) -> Result {
	let Ok(connection) = connections.get(ev.target()) else {
		return Ok(());
	};
	let join = JoinThread {
		path: connection.path.clone(),
	};
	commands
		.entity(ev.target())
		.trigger_target(ClientIoSend::new(&join)?);
	Ok(())
}

/// Observer: a closed connection answers what it had yet to, which the server
/// may have done.
pub(super) fn refuse_on_close(
	ev: On<SocketClosed>,
	mut connections: Query<&mut TabConnection>,
	mut commands: Commands,
) {
	let Ok(mut connection) = connections.get_mut(ev.target()) else {
		return;
	};
	connection.joined = false;
	for (_, ask) in connection.asked.drain() {
		commands.trigger(ask.answer(Err(bevyhow!(
			"the connection closed before this was answered, so look whether it was done before asking again"
		))));
	}
}

/// Observer: take the posts sent, ask for the next, and let the page show.
pub(super) fn take_posts(
	ev: On<ThreadPosts>,
	mut connections: Query<&mut TabConnection>,
	mut windows: Query<(&mut Thread, &mut ThreadRecords)>,
	mut commands: Commands,
) -> Result {
	let Ok(mut connection) = connections.get_mut(ev.target()) else {
		return Ok(());
	};
	connection.joined = true;
	let (mut thread, mut records) = windows.get_mut(connection.window)?;
	if thread.id() != ev.event().thread() {
		thread.set_id(ev.event().thread());
	}
	ev.event().clone().apply(&mut records);
	commands
		.entity(ev.target())
		.trigger_target(ClientIoSend::new(&GotPosts {})?);
	if let Some(pending) = connection.pending.take() {
		let window = connection.window;
		commands.queue(move |world: &mut World| {
			ThreadView::draw_views_of(world, window);
			pending.resolve(world);
		});
	}
	Ok(())
}

/// Observer: a tab refused its thread leaves the page as it was served.
pub(super) fn hear_refusal(ev: On<JoinRefused>) {
	warn!("this page is read only here: {}", ev.event().reason);
}

/// Observer: send what is asked of a tab's window to its server.
pub(super) fn send_ask(
	ev: On<AskThread>,
	windows: Query<&Children, With<TabWindow>>,
	mut connections: Query<&mut TabConnection>,
	mut commands: Commands,
) -> Result {
	let Ok(children) = windows.get(ev.window) else {
		return Ok(());
	};
	let socket = children
		.iter()
		.find(|child| connections.contains(*child))
		.ok_or_else(|| bevyhow!("the tab's window has no connection"))?;
	let mut connection = connections.get_mut(socket)?;
	let ask = ev.event().clone();
	if !connection.joined {
		commands.trigger(
			ask.answer(Err(bevyhow!("not connected, try again in a moment"))),
		);
		return Ok(());
	}
	let number = connection.next;
	connection.next = number.wrapping_add(1);
	let send = ClientIoSend::new(&TabAsk {
		number,
		request: ask.request.clone(),
	})?;
	connection.asked.insert(number, ask);
	commands.entity(socket).trigger_target(send);
	Ok(())
}

/// Observer: tell who asked what the server answered.
pub(super) fn hear_answer(
	ev: On<TabAnswer>,
	mut connections: Query<&mut TabConnection>,
	mut commands: Commands,
) {
	let TabAnswer { number, refused } = ev.event().clone();
	if let Some(ask) = connections
		.get_mut(ev.target())
		.ok()
		.and_then(|mut connection| connection.asked.remove(&number))
	{
		commands.trigger(ThreadAnswer {
			refused,
			..ask.answer(Ok(()))
		});
	}
}
