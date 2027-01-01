//! [`ThreadTabs`]: the server's side of a thread shown in a browser tab.
use super::thread_wire::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::PageCaller;
use beet_net::sockets::*;
use beet_router::prelude::*;
use beet_ui::prelude::SurfaceCaller;
use beet_ui::prelude::SurfaceQuery;
// explicit: `sockets::Message` must win over bevy's `Message` trait
use beet_net::sockets::Message;

/// Lets browser tabs take part in the thread of a page: declared on a route
/// building a page with a [`PageWindow`], whose tab runs a [`TabWindow`] for
/// it, over the entry's [`ClientIoRoute`].
///
/// Who reads it there is who reads it on the page, by the `read` of the folder
/// keeping the thread ([`ThreadReaders`]), asked of whoever a middleware proved
/// the channel's request to be as it opened ([`PageCaller::of`]), ie the
/// operator by an [`OperatorLogin`]. Who posts is [`admits`](Self::admits): anyone else who reads is
/// shown the thread as it goes on and takes no part in it
/// ([`FollowsThreads`]), no behavior started for them.
///
/// A tab names the page it shows and nothing else. The server opens that page
/// for it as it does for an ssh session, painting nothing
/// ([`PageHost::open_unpainted`]), for as long as the tab is connected, so the
/// page's window decides the thread and its composer the actor. The tab is
/// sent the window's posts as shown, a reply as it grows, the next once it has
/// drawn the last, and asks what a person there asks ([`ThreadRequest`]).
///
/// ```bsx
/// <Route path="chat" {(PrefabPage, MountThreadStore{path:"chat"}, ThreadTabs)}>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ThreadTabs {
	/// Whose tabs take part, of those who may read it.
	#[reflect(default)]
	pub admits: TabAdmits,
}

/// Whose tabs a [`ThreadTabs`] admits to post.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum TabAdmits {
	/// The person running the process, by the [`OperatorLogin`] above the
	/// route, asked again at each thing they ask or are sent, so signing out
	/// ends an open tab.
	#[default]
	Operator,
	/// Anyone on this machine ([`SameOrigin::is_from_this_machine`]).
	Local,
}

impl TabAdmits {
	/// Refuse a `client` of a route declaring this, `logins` finding the
	/// login above it.
	fn check(
		self,
		logins: &AncestorQuery<&OperatorLogin>,
		client: &ClientIoClient,
	) -> Result {
		let admitted = match self {
			Self::Operator => logins
				.get(client.route)
				.map_err(|_| {
					bevyhow!("no `OperatorLogin` is declared above this route")
				})?
				.knows(&client.request)?,
			Self::Local => client.is_from_this_machine,
		};
		match (admitted, self) {
			(true, _) => Ok(()),
			(false, Self::Operator) => {
				bevybail!("this browser is not signed in")
			}
			(false, Self::Local) => {
				bevybail!("this page takes posts from its own machine alone")
			}
		}
	}
}

/// A client showing a thread, beside its socket.
#[derive(Debug, Component)]
pub(super) struct ServedTab {
	admits: TabAdmits,
	/// Whether it was admitted to post as it joined.
	posts: bool,
	/// Who its page was opened for.
	caller: PageCaller,
	/// The window of the page held for it.
	window: Entity,
	/// The composer beside that window, where the page has one.
	composer: Option<Entity>,
	/// The thread it was last sent some of and the revision of the window's
	/// records then, which start again on another thread.
	sent: Option<(ThreadId, Revision)>,
	/// Whether it has yet to draw what it was last sent.
	drawing: bool,
}

/// Marks a client whose page is opening or open, since it shows one.
#[derive(Debug, Component)]
pub(super) struct JoiningTab;

/// Something a tab asked, awaiting its [`ThreadAnswer`], under its socket.
#[derive(Debug, Component)]
pub(super) struct AskedByTab(u32);

/// Observer: open the page a client asks to show.
pub(super) fn join_tab(
	ev: On<JoinThread>,
	clients: Query<&ClientIoClient, Without<JoiningTab>>,
	mut commands: AsyncCommands,
) {
	let socket = ev.target();
	let Ok(client) = clients.get(socket).cloned() else {
		debug!("the client {socket} may not join a thread, or did already");
		return;
	};
	commands.commands.entity(socket).try_insert(JoiningTab);
	let path = ev.event().path.clone();
	commands.run_local(async move |world: AsyncWorld| -> Result {
		let entity = world.entity(socket);
		match ServedTab::open(&entity, client, path).await {
			// the tab left meanwhile, its page with it
			_ if !entity.is_alive().await => Ok(()),
			Ok(tab) => entity.insert(tab).await,
			Err(err) => {
				let refused = JoinRefused {
					reason: BevyhowError::unlocated(&err.to_string())
						.trim()
						.into(),
				};
				entity.trigger_target(ClientIoSend::new(&refused)?).await
			}
		}
	});
}

impl ServedTab {
	/// Who `client` is now: who they proved to be as they joined, one signed in
	/// as the operator for as long as `logins` know them.
	fn caller(
		logins: &AncestorQuery<&OperatorLogin>,
		client: &ClientIoClient,
	) -> PageCaller {
		let is_signed_out = client.caller == PageCaller::PACKAGE
			&& logins.get(client.route).is_ok_and(|login| {
				!login.knows(&client.request).unwrap_or_default()
			});
		match is_signed_out {
			true => PageCaller::ANYONE,
			false => client.caller.clone(),
		}
	}

	/// Open the page at `path` for the client at `socket`, a surface under it.
	async fn open(
		socket: &AsyncEntity,
		client: ClientIoClient,
		path: String,
	) -> Result<Self> {
		let world = socket.world();
		let url = Url::parse(&path)?;
		let node = LivePage::find_route(
			&world.entity(client.route),
			url.path().clone(),
		)
		.await?
		.ok_or_else(|| bevyhow!("no page is served at `{path}`"))?;
		let admits = world
			.entity(node.entity)
			.get_cloned::<ThreadTabs>()
			.await
			.map_err(|_| bevyhow!("the page at `{path}` takes no tabs"))?
			.admits;
		let (parent, route) = (socket.id(), client.route);
		let (caller, posts) = world
			.with(move |world: &mut World| {
				world.with_state::<AncestorQuery<&OperatorLogin>, _>(|logins| {
					(
						Self::caller(&logins, &client),
						admits.check(&logins, &client).is_ok(),
					)
				})
			})
			.await;
		let reads_as = SurfaceCaller((*caller).clone());
		let surface = world
			.with(move |world: &mut World| -> Result<Entity> {
				let router = world
					.with_state::<(Query<&ChildOf>, Query<(), With<RouteTree>>), _>(
						|(parents, trees)| {
							parents
								.iter_ancestors_inclusive(route)
								.find(|entity| trees.contains(*entity))
						},
					)
					.ok_or_else(|| {
						bevyhow!("the channel's route is under no router")
					})?;
				world.get_entity(parent)?;
				let surface = world
					.spawn((
						ChildOf(parent),
						PageHost::open_unpainted(router, url),
						reads_as,
					))
					.id();
				if !posts && let Ok(mut surface) = world.get_entity_mut(surface)
				{
					surface.insert(FollowsThreads);
				}
				surface.xok()
			})
			.await?;
		let shown = async {
			PageHost::bound_page(&world.entity(surface)).await?;
			world
				.with(move |world: &mut World| {
					Self::on_page(world, surface, &path)
				})
				.await
		}
		.await;
		let (window, composer) = match shown {
			Ok(shown) => shown,
			Err(err) => {
				// a page whose tab is refused is nobody's
				world
					.with(move |world: &mut World| {
						world.try_despawn(surface).ok();
					})
					.await;
				return Err(err);
			}
		};
		Self {
			admits,
			posts,
			caller,
			window,
			composer,
			sent: None,
			drawing: false,
		}
		.xok()
	}

	/// The window of the page `surface` shows, and the composer beside it.
	///
	/// ## Errors
	///
	/// Errors where the page has other than one window, and where whoever it
	/// was opened for may not read its thread, saying no more than the page
	/// does.
	fn on_page(
		world: &mut World,
		surface: Entity,
		path: &str,
	) -> Result<(Entity, Option<Entity>)> {
		let windows = world
			.with_state::<(Query<Entity, With<PageWindow>>, SurfaceQuery), _>(
				|(windows, surfaces)| {
					windows
						.iter()
						.filter(|window| {
							surfaces.surface_of(*window) == Some(surface)
						})
						.collect::<Vec<_>>()
				},
			);
		let [window] = windows[..] else {
			bevybail!(
				"the page at `{path}` has {} windows onto a thread, and a tab shows one",
				windows.len()
			);
		};
		world.with_state::<ThreadReaders, _>(|readers| {
			readers.assert_may_read(window, window)
		})?;
		let composer = world
			.query_filtered::<(Entity, &ThreadRef), With<CreatePostForm>>()
			.iter(world)
			.find(|(_, thread)| thread.thread() == window)
			.map(|(entity, _)| entity);
		(window, composer).xok()
	}
}

/// System: send each tab what changed in its window since it was last sent
/// some, once it has drawn that, so a slow one is owed one message however
/// long the reply. Whoever the tab is is judged again first, so an operator
/// signed out, or an account that may no longer read the thread, is sent
/// nothing and closed. An account signed out elsewhere keeps its tab until the
/// tab closes, since nothing of its request says so.
pub(super) fn send_tab_posts(
	mut tabs: Query<(Entity, &mut ServedTab, &ClientIoClient)>,
	windows: Query<(&Thread, &ThreadRecords)>,
	logins: AncestorQuery<&OperatorLogin>,
	readers: ThreadReaders,
	mut commands: Commands,
) -> Result {
	for (socket, mut tab, client) in tabs.iter_mut() {
		let mut close = || {
			commands
				.entity(socket)
				.remove::<ServedTab>()
				.trigger_target(MessageSend(Message::Close(None)));
		};
		let Ok((thread, records)) = windows.get(tab.window) else {
			// its page went, ie the entry reloaded: closed, it joins afresh
			close();
			continue;
		};
		let revision = (thread.id(), records.revision());
		if tab.drawing || tab.sent == Some(revision) {
			continue;
		}
		// closed, it joins afresh as whoever it now is
		if tab.posts
			&& let Err(err) = tab.admits.check(&logins, client)
		{
			debug!("a tab is closed: {err}");
			close();
			continue;
		}
		match readers.may_read(tab.window, tab.window) {
			MayRead::Yes
				if ServedTab::caller(&logins, client) == tab.caller => {}
			MayRead::Asking => continue,
			_ => {
				debug!("a tab is closed: who it is may not read its thread");
				close();
				continue;
			}
		}
		let since = tab
			.sent
			.filter(|(sent, _)| *sent == thread.id())
			.map(|(_, revision)| revision);
		let posts = ThreadPosts::since(thread.id(), records, since);
		tab.sent = Some(revision);
		tab.drawing = true;
		commands
			.entity(socket)
			.trigger_target(ClientIoSend::new(&posts)?);
	}
	Ok(())
}

/// Observer: a tab drew what it was sent.
pub(super) fn tab_drew(ev: On<GotPosts>, mut tabs: Query<&mut ServedTab>) {
	if let Ok(mut tab) = tabs.get_mut(ev.target()) {
		tab.drawing = false;
	}
}

/// Observer: ask what a tab asks of the window held for it, as its composer's
/// actor, whoever the tab is judged again first: to read older posts as one who
/// reads, and for anything else as one who posts.
pub(super) fn tab_asked(
	ev: On<TabAsk>,
	tabs: Query<(&ServedTab, &ClientIoClient)>,
	composers: Query<&CreatePostForm>,
	logins: AncestorQuery<&OperatorLogin>,
	readers: ThreadReaders,
	mut commands: Commands,
) -> Result {
	let socket = ev.target();
	let TabAsk { number, request } = ev.event().clone();
	let Ok((tab, client)) = tabs.get(socket) else {
		commands.entity(socket).trigger_target(ClientIoSend::new(
			&TabAnswer {
				number,
				refused: Some("this tab has joined no thread".into()),
			},
		)?);
		return Ok(());
	};
	let is_same = ServedTab::caller(&logins, client) == tab.caller;
	// one still being asked of tries again, its tab left open
	let is_refused =
		!is_same || readers.may_read(tab.window, tab.window) == MayRead::No;
	let may_read = match is_same {
		true => readers.assert_may_read(tab.window, tab.window),
		false => Err(bevyhow!("{}", ThreadReaders::CLOSED)),
	};
	let admitted = match request {
		ThreadRequest::ReadOlder => Ok(()),
		_ => tab.admits.check(&logins, client),
	};
	// whoever could and no longer can is somebody else now, so joins afresh
	let is_closed = is_refused || (admitted.is_err() && tab.posts);
	if let Err(err) = admitted.and(may_read) {
		commands.entity(socket).trigger_target(ClientIoSend::new(
			&TabAnswer {
				number,
				refused: Some(
					BevyhowError::unlocated(&err.to_string()).trim().into(),
				),
			},
		)?);
		if is_closed {
			commands
				.entity(socket)
				.remove::<ServedTab>()
				.trigger_target(MessageSend(Message::Close(None)));
		}
		return Ok(());
	}
	let window = tab.window;
	let actor = tab
		.composer
		.and_then(|composer| composers.get(composer).ok())
		.map(|composer| composer.actor.clone());
	commands.queue(move |world: &mut World| {
		if world.get_entity(socket).is_err() {
			return;
		}
		let asker = world.spawn((ChildOf(socket), AskedByTab(number))).id();
		let ask = AskThread {
			window,
			asker,
			actor: actor.clone().flatten(),
			request,
		};
		// a page that draws no composer offers nothing to write
		match actor.is_some() || ask.request == ThreadRequest::ReadOlder {
			true => world.trigger(ask),
			false => world
				.trigger(ask.answer(Err(bevyhow!("this page takes no posts")))),
		}
	});
	Ok(())
}

/// Observer: tell a tab what became of what it asked.
pub(super) fn answer_tab(
	ev: On<ThreadAnswer>,
	asked: Query<(&AskedByTab, &ChildOf)>,
	mut commands: Commands,
) -> Result {
	let Ok((AskedByTab(number), socket)) = asked.get(ev.asker) else {
		return Ok(());
	};
	let answer = ClientIoSend::new(&TabAnswer {
		number: *number,
		refused: ev.refused.clone(),
	})?;
	commands.entity(socket.parent()).trigger_target(answer);
	commands.entity(ev.asker).try_despawn();
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::types::hold_thread::held_test::*;
	use crate::types::page_window::page_test::*;
	use crate::ui::tab_window::TabConnection;
	use crate::ui::test_ext::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	// explicit: `sockets::Message` must win over the preludes'
	use beet_net::sockets::Message;
	use bevy::math::UVec2;

	/// A server's pages, each taking the tabs of its own machine, and the
	/// router a browser runs for the same ones, in one world.
	struct Tabs {
		app: App,
		server: Entity,
		browser: Entity,
		/// Who a client is known as where no login is declared.
		caller: PageCaller,
	}

	/// One tab: its window and connection in the browser and its client in
	/// the server, with the frames the server sent it.
	#[derive(Clone)]
	struct Tab {
		window: Entity,
		connection: Entity,
		client: Entity,
		frames: Store<Vec<String>>,
		/// Whether what the browser sends reaches the server.
		heard: Store<bool>,
	}

	/// The request a tab's socket opens with, holding one header.
	fn opened_with(header: &str, value: &str) -> RequestParts {
		Request::get(ClientIo::PATH)
			.with_header_raw(header, value)
			.parts()
			.clone()
	}

	impl Tabs {
		async fn new() -> Self {
			let (mut app, server, _) = pages().await;
			let routes = app
				.world_mut()
				.query_filtered::<Entity, With<MountThreadStore>>()
				.iter(app.world())
				.collect::<Vec<_>>();
			for route in routes {
				app.world_mut().entity_mut(route).insert(ThreadTabs {
					admits: TabAdmits::Local,
				});
			}
			let page = |path: &str, actor: &str| {
				format!(
					r#"<Route path="{path}" {{PrefabPage}}><template>
	<Thread bx:ref="{path}" {{TabWindow{{server:"http://127.0.0.1:1"}}}}/>
	<ThreadView {{ThreadRef($entity:{path})}}/>
	<CreatePostForm {actor} {{ThreadRef($entity:{path})}}/>
</template></Route>"#
				)
				.replace("stream\"", "stream/:topic\"")
				.replace("bx:ref=\"stream/:topic\"", "bx:ref=\"stream\"")
			};
			let routes = [
				page("ann", r#"actor="ann""#),
				page("bob", r#"actor="bob""#),
				page("pair", r#"actor="bob""#),
				page("stream", ""),
			]
			.join("\n");
			let body = BsxParser::body(
				app.world(),
				&format!("<Router>{routes}</Router>"),
			)
			.unwrap();
			let browser = app.world_mut().spawn_template(body).unwrap().id();
			Self {
				app,
				server,
				browser,
				caller: PageCaller::PACKAGE,
			}
		}

		/// Say whose tabs every page takes posts from.
		fn admit(&mut self, admits: TabAdmits) {
			for mut tabs in self
				.app
				.world_mut()
				.query::<&mut ThreadTabs>()
				.iter_mut(self.app.world_mut())
			{
				tabs.admits = admits;
			}
		}

		/// Open a tab at `path`, joined to its server as a socket opening
		/// does, its request saying it came from this machine.
		async fn open(&mut self, path: &str) -> Tab {
			let tab = self.connect(path).await;
			let connection = tab.connection;
			pump_until_yielding(&mut self.app, "joined", |world| {
				world.get::<TabConnection>(connection).unwrap().joined()
			})
			.await;
			tab
		}

		/// As [`Self::open`], whatever the server answers.
		async fn connect(&mut self, path: &str) -> Tab {
			let known = self.connections();
			open_surface(&mut self.app, self.browser, path, UVec2::new(48, 16));
			pump_until_yielding(&mut self.app, "built", |world| {
				world
					.query_filtered::<Entity, With<TabConnection>>()
					.iter(world)
					.any(|entity| !known.contains(&entity))
			})
			.await;
			let connection = self
				.connections()
				.into_iter()
				.find(|entity| !known.contains(entity))
				.unwrap();
			let window = self
				.app
				.world()
				.get::<ChildOf>(connection)
				.unwrap()
				.parent();
			let request = opened_with("host", "localhost:1");
			self.dial(window, connection, request)
		}

		fn connections(&mut self) -> Vec<Entity> {
			self.app
				.world_mut()
				.query_filtered::<Entity, With<TabConnection>>()
				.iter(self.app.world())
				.collect()
		}

		/// Join `connection` to a client of the server opened by `request`.
		fn dial(
			&mut self,
			window: Entity,
			connection: Entity,
			request: RequestParts,
		) -> Tab {
			let route = self.server;
			let world = self.app.world_mut();
			// as the login's middleware proves one
			let caller = match world
				.get::<OperatorLogin>(route)
				.map(|login| login.knows(&request).unwrap())
			{
				Some(true) => PageCaller::PACKAGE,
				Some(false) => PageCaller::ANYONE,
				None => self.caller.clone(),
			};
			let channel = world.spawn(ClientIo).id();
			let client = world
				.spawn((ChildOf(channel), ClientIoClient {
					request,
					is_from_this_machine: true,
					caller,
					route,
				}))
				.id();
			let frames = Store::<Vec<String>>::default();
			let heard = Store::new(true);
			let (sent, hears) = (frames.clone(), heard.clone());
			world.entity_mut(client).observe_any(
				move |ev: On<MessageSend>, mut commands: Commands| {
					if let Message::Text(text) = ev.event().inner() {
						sent.push(text.to_string());
					}
					commands.entity(connection).trigger_target(MessageRecv(
						ev.event().inner().clone(),
					));
				},
			);
			world.entity_mut(connection).observe_any(
				move |ev: On<MessageSend>, mut commands: Commands| {
					if hears.get() {
						commands.entity(client).trigger_target(MessageRecv(
							ev.event().inner().clone(),
						));
					}
				},
			);
			world.entity_mut(connection).trigger_target(SocketReady);
			world.flush();
			Tab {
				window,
				connection,
				client,
				frames,
				heard,
			}
		}

		/// Pump until `tab` shows `text`.
		async fn shows(&mut self, tab: &Tab, text: &str) {
			let window = tab.window;
			pump_until_yielding(&mut self.app, text, |world| {
				window_texts(world, window)
					.iter()
					.any(|shown| shown == text)
			})
			.await;
		}

		/// Submit `text` on the composer of `window`.
		fn submit(&mut self, window: Entity, text: &str) -> Entity {
			let form = self
				.app
				.world_mut()
				.query_filtered::<(Entity, &ThreadRef), With<CreatePostForm>>()
				.iter(self.app.world())
				.find(|(_, thread)| thread.thread() == window)
				.unwrap()
				.0;
			submit_on(&mut self.app, form, text);
			form
		}

		/// What the server answers `request`, sent by `tab` with no composer.
		async fn asked(
			&mut self,
			tab: &Tab,
			request: ThreadRequest,
		) -> Option<String> {
			let before = tab.frames.get().len();
			let ask = ClientIoSend::new(&TabAsk {
				number: 7_000,
				request,
			})
			.unwrap();
			self.app
				.world_mut()
				.entity_mut(tab.connection)
				.trigger_target(ask);
			let frames = tab.frames.clone();
			let answer = move || {
				frames.get().into_iter().skip(before).find_map(|frame| {
					Value::parse_json(&frame)
						.ok()?
						.into_serde::<TabAnswer>()
						.ok()
						.filter(|answer| answer.number == 7_000)
				})
			};
			let answered = answer.clone();
			pump_until_yielding(&mut self.app, "answered", move |_| {
				answered().is_some()
			})
			.await;
			answer().unwrap().refused
		}
	}

	/// Two tabs and a terminal on one thread each see what the others post,
	/// each posting as its page's composer says.
	#[beet_core::test]
	async fn tabs_and_a_terminal_share_a_thread() {
		let mut tabs = Tabs::new().await;
		let server = tabs.server;
		let terminal = open_page(&mut tabs.app, server, "ann").await;
		let terminal = window_of(tabs.app.world_mut(), terminal);
		let ann = tabs.open("ann").await;
		let bob = tabs.open("bob").await;
		tabs.submit(terminal, "from the terminal");
		tabs.shows(&ann, "from the terminal").await;
		tabs.shows(&bob, "from the terminal").await;
		tabs.submit(bob.window, "from a tab");
		tabs.shows(&ann, "from a tab").await;
		tabs.shows(&bob, "from a tab").await;
		let records = tabs.app.world().get::<ThreadRecords>(terminal).unwrap();
		records
			.posts()
			.iter()
			.find(|post| post.text() == Some("from a tab"))
			.unwrap()
			.author()
			.clone()
			.xpect_eq(actor_id!("bob"));
	}

	/// A tab speaks as the actor of its page's composer, never as whoever the
	/// thread names first.
	#[beet_core::test]
	async fn a_tab_speaks_as_its_composer_says() {
		let mut tabs = Tabs::new().await;
		let pair = tabs.open("pair").await;
		tabs.submit(pair.window, "from Bob");
		tabs.shows(&pair, "from Bob").await;
		tabs.app
			.world()
			.get::<ThreadRecords>(pair.window)
			.unwrap()
			.authored_posts()
			.find(|view| view.post.text() == Some("from Bob"))
			.unwrap()
			.actor
			.name()
			.xpect_eq("Bob");
	}

	/// A reply grows in a tab as it streams, and the thread stops being held
	/// once its last tab leaves.
	#[beet_core::test]
	async fn a_reply_grows_in_a_tab() {
		let mut tabs = Tabs::new().await;
		let tab = tabs.open("stream/rust").await;
		let window = tab.window;
		pump_until_yielding(&mut tabs.app, "streamed", |world| {
			world.get::<ThreadRecords>(window).is_some()
				&& streams(world, window, "thinking")
		})
		.await;
		tabs.app.world_mut().entity_mut(tab.client).despawn();
		pump_until_yielding(&mut tabs.app, "torn down", |world| {
			held(world).is_empty()
		})
		.await;
	}

	/// A tab that has yet to draw what it was sent is sent no more, then all
	/// it missed at once.
	#[beet_core::test]
	async fn a_slow_tab_is_owed_one_frame() {
		let mut tabs = Tabs::new().await;
		let server = tabs.server;
		let terminal = open_page(&mut tabs.app, server, "ann").await;
		let terminal = window_of(tabs.app.world_mut(), terminal);
		let tab = tabs.open("bob").await;
		tabs.submit(terminal, "first");
		tabs.shows(&tab, "first").await;
		pump_for(&mut tabs.app, Duration::from_millis(20));
		tab.heard.set(false);
		let before = tab.frames.get().len();
		for text in ["second", "third", "fourth"] {
			tabs.submit(terminal, text);
			pump_for(&mut tabs.app, Duration::from_millis(20));
		}
		(tab.frames.get().len() - before).xpect_eq(1);
		tab.heard.set(true);
		let drew = ClientIoSend::new(&GotPosts {}).unwrap();
		tabs.app
			.world_mut()
			.entity_mut(tab.connection)
			.trigger_target(drew);
		tabs.shows(&tab, "fourth").await;
		(tab.frames.get().len() - before).xpect_eq(2);
	}

	/// What was deleted or edited away is in nothing sent to a tab joining
	/// after.
	#[beet_core::test]
	async fn a_tab_is_sent_what_is_shown() {
		let mut tabs = Tabs::new().await;
		let first = tabs.open("ann").await;
		tabs.submit(first.window, "a secret");
		tabs.shows(&first, "a secret").await;
		tabs.submit(first.window, "a mistake");
		tabs.shows(&first, "a mistake").await;
		let id = |tabs: &Tabs, text: &str| {
			tabs.app
				.world()
				.get::<ThreadRecords>(first.window)
				.unwrap()
				.posts()
				.iter()
				.find(|post| post.text() == Some(text))
				.unwrap()
				.id()
		};
		let (secret, mistake) = (id(&tabs, "a secret"), id(&tabs, "a mistake"));
		tabs.asked(&first, ThreadRequest::Delete { post: secret })
			.await
			.xpect_none();
		tabs.asked(&first, ThreadRequest::Edit {
			post: mistake,
			text: "corrected".into(),
		})
		.await
		.xpect_none();
		tabs.shows(&first, "corrected").await;
		let second = tabs.open("bob").await;
		tabs.shows(&second, "corrected").await;
		let frames = second.frames.get().join("\n");
		frames.contains("a secret").xpect_false();
		frames.contains("a mistake").xpect_false();
	}

	/// The server refuses what the page does not offer, whatever the tab
	/// sends, and changes nothing.
	#[beet_core::test]
	async fn refuses_what_the_page_does_not_offer() {
		let mut tabs = Tabs::new().await;
		let ann = tabs.open("ann").await;
		let bob = tabs.open("bob").await;
		tabs.submit(ann.window, "mine");
		tabs.shows(&bob, "mine").await;
		let records = |tabs: &Tabs| {
			tabs.app
				.world()
				.get::<ThreadRecords>(bob.window)
				.unwrap()
				.posts()
				.to_vec()
		};
		let before = records(&tabs);
		let post = before
			.iter()
			.find(|post| post.text() == Some("mine"))
			.unwrap()
			.id();
		for (request, why) in [
			(
				ThreadRequest::Edit {
					post,
					text: "yours".into(),
				},
				"only its author",
			),
			(ThreadRequest::Delete { post }, "only its author"),
			(
				ThreadRequest::Choose {
					choice: post,
					option: "allow_once".into(),
				},
				"is no choice",
			),
			(ThreadRequest::Post { text: " ".into() }, "says something"),
			(
				ThreadRequest::Post {
					text: "long".repeat(ThreadRequest::MAX_TEXT),
				},
				"at most 64 KB",
			),
		] {
			tabs.asked(&bob, request).await.unwrap().xpect_contains(why);
		}
		records(&tabs).xpect_eq(before);
		// a refusal is shown beneath the composer, which keeps the text
		let form =
			tabs.submit(bob.window, &"long".repeat(ThreadRequest::MAX_TEXT));
		pump_until_yielding(&mut tabs.app, "refused", |world| {
			world
				.query_filtered::<&ChildOf, With<ComposerRefusal>>()
				.iter(world)
				.any(|parent| parent.parent() == form)
		})
		.await;
	}

	/// A page declaring no tabs, and one for the operator alone, refuse a
	/// stranger's, and one that knew its operator hears nothing more of them
	/// once they sign out.
	#[beet_core::test]
	async fn admits_whom_the_page_says() {
		let mut tabs = Tabs::new().await;
		let temp = TempDir::new().unwrap();
		let login = OperatorLogin {
			path: temp.join("operator.json").to_string().into(),
			..default()
		};
		let server = tabs.server;
		let link = login.link().unwrap();
		tabs.app.world_mut().entity_mut(server).insert(login);
		tabs.app.world_mut().spawn((ChildOf(server), children![
			OperatorSignIn,
			(PathPartial::new("operator/sign-out"), OperatorSignOut)
		]));
		let routes = tabs
			.app
			.world_mut()
			.query_filtered::<Entity, With<ThreadTabs>>()
			.iter(tabs.app.world())
			.collect::<Vec<_>>();
		for route in &routes {
			tabs.app
				.world_mut()
				.entity_mut(*route)
				.insert(ThreadTabs::default());
		}
		let refused = |tab: &Tab| tab.frames.get().join("\n");
		let stranger = tabs.connect("ann").await;
		let frames = stranger.frames.clone();
		pump_until_yielding(&mut tabs.app, "refused", move |_| {
			!frames.get().is_empty()
		})
		.await;
		refused(&stranger)
			.as_str()
			.xpect_contains(ThreadReaders::CLOSED);

		let signed_in = tabs
			.app
			.world_mut()
			.entity_mut(server)
			.exchange(Request::post(link.path_and_query()))
			.await;
		let cookie = signed_in
			.headers()
			.first_raw("set-cookie")
			.and_then(|cookie| cookie.split(';').next())
			.unwrap()
			.to_string();
		let request = opened_with("cookie", &cookie);
		let known = tabs.dial(stranger.window, stranger.connection, request);
		tabs.asked_once_joined(&known, "signed in").await;
		tabs.app
			.world_mut()
			.entity_mut(server)
			.exchange(Operator::stamp(Request::get("operator/sign-out")))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		tabs.asked(&known, ThreadRequest::Post {
			text: "signed out".into(),
		})
		.await
		.unwrap()
		.xpect_contains("not signed in");
	}

	/// A tab that may read and not post is sent the thread as it goes on and
	/// its older posts, and takes no part in it: no join is posted for it, and
	/// nothing it asks is done.
	#[beet_core::test]
	async fn a_reader_who_may_not_post_follows() {
		let mut tabs = Tabs::new().await;
		let bob = tabs.open("bob").await;
		set_read(&mut tabs.app, "people", "anyone");
		tabs.admit(TabAdmits::Operator);
		tabs.caller = PageCaller::ANYONE;
		let reader = tabs.open("ann").await;
		tabs.submit(bob.window, "said since");
		tabs.shows(&reader, "said since").await;
		tabs.asked(&reader, ThreadRequest::ReadOlder)
			.await
			.xpect_none();
		tabs.asked(&reader, ThreadRequest::Post {
			text: "from a reader".into(),
		})
		.await
		.xpect_some();
		tabs.submit(bob.window, "and after");
		tabs.shows(&reader, "and after").await;
		let client = reader.client;
		let held = tabs.app.world().get::<ServedTab>(client).unwrap().window;
		let records =
			tabs.app.world().get::<ThreadRecords>(held).unwrap().clone();
		records
			.posts()
			.iter()
			.any(|post| post.author() == &actor_id!("ann"))
			.xpect_false();
	}

	/// A tab following a thread nobody has begun begins none, and shows it
	/// once somebody does.
	#[beet_core::test]
	async fn a_reader_follows_a_thread_as_it_begins() {
		let mut tabs = Tabs::new().await;
		set_read(&mut tabs.app, "people", "anyone");
		tabs.admit(TabAdmits::Operator);
		tabs.caller = PageCaller::ANYONE;
		let reader = tabs.open("ann").await;
		let held = |tabs: &Tabs| {
			tabs.app
				.world()
				.get::<ServedTab>(reader.client)
				.unwrap()
				.window
		};
		tabs.app
			.world()
			.get::<ThreadStore>(held(&tabs))
			.xpect_none();
		let server = tabs.server;
		let bob = open_page(&mut tabs.app, server, "bob").await;
		let form = composer_of(&mut tabs.app, bob);
		submit_on(&mut tabs.app, form, "first");
		tabs.shows(&reader, "first").await;
	}

	/// A tab whose page is for somebody its thread is closed to is told so in
	/// the words the page says, sent nothing of it, and told the same where
	/// there is none.
	#[beet_core::test]
	async fn a_closed_thread_is_not_told_of() {
		let mut tabs = Tabs::new().await;
		tabs.caller = PageCaller::ANYONE;
		let mut answers = Vec::new();
		for _ in 0..2 {
			let tab = tabs.connect("ann").await;
			let frames = tab.frames.clone();
			pump_until_yielding(&mut tabs.app, "refused", move |_| {
				!frames.get().is_empty()
			})
			.await;
			answers.push(tab.frames.get());
			// and the page opened for it is gone
			tabs.app
				.world_mut()
				.query::<(&ChildOf, &Navigator)>()
				.iter(tabs.app.world())
				.filter(|(child_of, _)| child_of.parent() == tab.client)
				.count()
				.xpect_eq(0);
			// a thread there is, for the second
			tabs.caller = PageCaller::PACKAGE;
			let bob = tabs.open("bob").await;
			tabs.submit(bob.window, "Periwinkle");
			tabs.shows(&bob, "Periwinkle").await;
			tabs.caller = PageCaller::ANYONE;
		}
		answers[0].xpect_eq(answers[1].clone());
		answers[0].len().xpect_eq(1);
		answers[0][0].as_str().xpect_contains(ThreadReaders::CLOSED);
	}

	/// REGRESSION: a tab signed out went on receiving its thread until it next
	/// asked something, and one tunneled from elsewhere to a page for this
	/// machine alone was admitted by the `Host` it sent.
	#[beet_core::test]
	async fn a_tab_no_longer_admitted_hears_nothing() {
		let mut tabs = Tabs::new().await;
		let tab = tabs.open("ann").await;
		let bob = tabs.open("bob").await;
		tabs.submit(bob.window, "before");
		tabs.shows(&tab, "before").await;
		let client = tab.client;
		tabs.app
			.world_mut()
			.get_mut::<ClientIoClient>(client)
			.unwrap()
			.is_from_this_machine = false;
		tabs.submit(bob.window, "after");
		tabs.shows(&bob, "after").await;
		pump_until_yielding(&mut tabs.app, "closed", |world| {
			world.get::<ServedTab>(client).is_none()
		})
		.await;
		tab.frames.get().join("\n").contains("after").xpect_false();
	}

	/// REGRESSION: a composer submitted again before the server answered
	/// posted its text twice.
	#[beet_core::test]
	async fn a_repeated_submit_posts_once() {
		let mut tabs = Tabs::new().await;
		let tab = tabs.open("ann").await;
		tabs.submit(tab.window, "once");
		tabs.submit(tab.window, "once");
		tabs.submit(tab.window, "another");
		tabs.shows(&tab, "another").await;
		window_texts(tabs.app.world(), tab.window)
			.xpect_eq(["once", "another"].map(String::from).to_vec());
		// answered, the same words are said again
		tabs.submit(tab.window, "once");
		pump_until_yielding(&mut tabs.app, "said again", |world| {
			window_texts(world, tab.window).len() == 3
		})
		.await;
	}

	impl Tabs {
		/// Post `text` from `tab` once its thread has landed.
		async fn asked_once_joined(&mut self, tab: &Tab, text: &str) {
			let client = tab.client;
			pump_until_yielding(&mut self.app, "joined", |world| {
				world.get::<ServedTab>(client).is_some()
			})
			.await;
			self.asked(tab, ThreadRequest::Post { text: text.into() })
				.await
				.xpect_none();
			self.shows(tab, text).await;
		}
	}

	/// A tab whose connection closes refuses what is asked, keeping its text,
	/// and joins afresh with nothing shown twice once redialed.
	#[beet_core::test]
	async fn a_redialed_tab_joins_afresh() {
		let mut tabs = Tabs::new().await;
		let tab = tabs.open("ann").await;
		tabs.submit(tab.window, "before");
		tabs.shows(&tab, "before").await;
		// the socket is gone at both ends, so nothing more crosses it
		tab.heard.set(false);
		let world = tabs.app.world_mut();
		world.entity_mut(tab.client).despawn();
		world
			.entity_mut(tab.connection)
			.trigger_target(SocketClosed);
		world.flush();
		let form = tabs.submit(tab.window, "while away");
		tabs.app.update();
		tabs.app
			.world_mut()
			.query_filtered::<&ChildOf, With<ComposerRefusal>>()
			.iter(tabs.app.world())
			.any(|parent| parent.parent() == form)
			.xpect_true();
		let request = opened_with("host", "localhost:1");
		let again = tabs.dial(tab.window, tab.connection, request);
		tabs.asked_once_joined(&again, "after").await;
		window_texts(tabs.app.world(), tab.window)
			.xpect_eq(["before", "after"].map(String::from).to_vec());
	}
}
