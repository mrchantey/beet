//! [`PageWindow`], a thread a page opens for its request, joined when a
//! surface holds the page.
use crate::prelude::*;
use crate::realtime::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// A `<Thread>` built with a page, opening the thread its request selects:
/// the reference for a window in a page. The words are the model's, defined
/// once in the [`table`](crate::table) module docs.
///
/// ```bsx
/// <Route path="coach/:claim" {(PrefabPage, MountThreadStore{path:"coach/{claim}"}, HoldThread{source:Document("templates/CoachSitting.bsx")})}>
///     <template>
///         <Thread bx:ref="sitting" {PageWindow}/>
///         <ThreadView {ThreadRef($entity:sitting)}/>
///         <CreatePostForm {ThreadRef($entity:sitting)}/>
///     </template>
/// </Route>
/// ```
///
/// As its page builds for a request it parks the page's first render
/// ([`TemplatePending::park_on`] the build root) on:
///
/// 1. the mount, its own [`MountThreadStore`] else its route's;
/// 2. whether whoever the page is for may read it, by the `read` of the
///    folder keeping its thread ([`ThreadReaders`]), before anything of it is
///    looked for. Where they may not, the page is answered without it, its
///    view saying so and nothing more ([`ThreadReaders::CLOSED`]), and is
///    opened if the page is later theirs who may;
/// 3. opening ([`Thread::resolve`] with the route as anchor, then
///    [`Thread::open`]), so an http `GET` reads the stored posts and changes
///    nothing;
/// 4. when the page is built for a surface ([`RequestContext::surface`]),
///    joining ([`ThreadJoins::join`]), through the route's [`HoldThread`]
///    when the mount was the route's: a held thread's behavior starts with
///    its first window and stops a linger after its last leaves, which is
///    this page despawning, ie navigated away from or its client gone. The
///    page is bound to its surface only once rendered, after this, so a
///    window joining is on none yet: its surface is the request's, and
///    `PageHost::bound_page` waits for the binding;
/// 5. when the request asks, by a `voice` param ([`VoiceParams`]), turning
///    voice on in the thread, its canonical window's state flipped through
///    the page's thread ([`VoiceState::set`]).
///
/// Each page has its own window, so the page each surface has its own of is
/// a [`PrefabPage`], every surface on a url sitting in its thread beside the
/// others, each with its own view and composer. A [`ScenePage`] document
/// holding one works the same way. A route mounting a store and holding no
/// behavior is a navigated group chat, each page's window declaring its own
/// actor, ie `<Thread {PageWindow}><Actor kind="Person" {DocMeta{title:"Ann"}}/></Thread>`.
/// A window mounting its own store joins it as such a chat, whatever its
/// route holds.
///
/// ## Errors
///
/// Fails its page naming the route when neither it nor its route mounts a
/// store, and when its scene holds behavior, which is its route's
/// [`HoldThread`] template's. Built outside a request and outside the
/// `<template>` a route holds, it is refused through the command error
/// handler.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = PageWindow::on_add)]
pub struct PageWindow;

/// What a page's window opens and joins with, read off its page and route
/// as the page builds.
#[derive(Clone)]
struct PageMount {
	/// The route the page is built by, the anchor its stores resolve from.
	route: Entity,
	/// The window's own mount, else its route's.
	mount: MountThreadStore,
	/// The route's hold, when the mount is the route's.
	hold: Option<(HoldThread, Entity)>,
	/// The page's request.
	entry: ThreadEntry,
	/// How long the window takes part.
	attendance: Attendance,
}

/// How a page's window takes part in its thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attendance {
	/// Not at all, its page rendered once.
	Once,
	/// Shown it as it goes on, on a [`FollowsThreads`] surface.
	Follows,
	/// A window of it, its page held by a surface.
	Joins,
}

/// On a surface whose pages show a thread as it goes on and take no part in it
/// ([`FollowedThread`]), ie a browser tab's that may not post.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct FollowsThreads;

/// On a [`PageWindow`] whoever its page is for may not read, with what it
/// would open.
#[derive(Component)]
pub(crate) struct ClosedWindow(PageMount);

impl PageWindow {
	/// Read the request and build root while the build holds them, then
	/// begin once the window's components are in place.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let window = cx.entity;
		let request = world
			.get_resource::<RequestContextStack>()
			.and_then(RequestContextStack::try_current)
			.cloned();
		let root = TemplateBuildRoot::resolve(&world, window);
		world.commands().queue(move |world: &mut World| {
			Self::begin(world, window, request, root)
		});
	}

	/// Park the page at `root` on opening, and joining, the window at
	/// `window` for `request`. The window is read in the task, which first
	/// runs once the whole page is built, since a clone flushes as it goes:
	/// its actors may not be cloned yet. The template a route holds is left
	/// inert.
	fn begin(
		world: &mut World,
		window: Entity,
		request: Option<RequestContext>,
		root: Entity,
	) {
		if world.get_entity(window).is_err() {
			return;
		}
		let Some(request) = request else {
			world.run_async_local(async move |world: AsyncWorld| {
				world
					.with(move |world: &mut World| {
						Self::refuse_unrequested(world, window)
					})
					.await;
			});
			return;
		};
		let guard = TemplatePending::park_on(
			world,
			root,
			PendingKind::Passive,
			"a page's window",
		);
		world.run_async_local(async move |world: AsyncWorld| {
			let opened = async {
				let mount = world
					.with(move |world: &mut World| {
						Self::mount(world, window, &request)
					})
					.await?;
				Self::open(&world, window, mount).await
			}
			.await;
			world
				.with(move |world: &mut World| {
					match opened {
						#[cfg(feature = "ui")]
						Ok(()) => ThreadView::draw_views_of(world, window),
						#[cfg(not(feature = "ui"))]
						Ok(()) => {}
						Err(err) => {
							if let Ok(mut root) =
								world.get_entity_mut(guard.root())
							{
								root.insert(TemplateError::new(err));
							}
						}
					}
					guard.resolve(world);
				})
				.await;
		});
	}

	/// Refuse the window at `window`, built for no request, unless it is of
	/// the `<template>` a route holds.
	fn refuse_unrequested(world: &mut World, window: Entity) {
		if world.get_entity(window).is_err() || Prefab::holds(world, window) {
			return;
		}
		world.handle_command_error::<PageWindow>(bevyhow!(
			"the `PageWindow` {window} is built outside a request: a window \
			 in a page opens the thread its page's request selects, so it is \
			 built by a page route, ie in a `PrefabPage`'s `<template>`"
		));
	}

	/// What the window at `window` opens with for `request`, its thread
	/// given an id of its own, since every page's clone carries its
	/// template's.
	///
	/// ## Errors
	///
	/// Errors naming the route when the window is no thread, holds
	/// behavior, or neither it nor its route mounts a store.
	fn mount(
		world: &mut World,
		window: Entity,
		request: &RequestContext,
	) -> Result<PageMount> {
		let route = request.route();
		let name = PathPattern::describe_route(world, route);
		let behavior = world.get::<ActionMeta>(window).is_some()
			|| world.with_state::<ThreadWindows, _>(|windows| {
				windows.holds_behavior(window)
			});
		if behavior {
			bevybail!(
				"the `PageWindow` of {} holds behavior: a window in a page \
				 is a view onto its thread, and the behavior is the route's \
				 `HoldThread` template's",
				name
			);
		}
		let (mount, hold) = match world.get::<MountThreadStore>(window) {
			Some(mount) => (mount.clone(), None),
			None => match world.get::<MountThreadStore>(route) {
				Some(mount) => (
					mount.clone(),
					world
						.get::<HoldThread>(route)
						.cloned()
						.map(|hold| (hold, route)),
				),
				None => bevybail!(
					"the `PageWindow` of {} mounts no store, nor does its \
					 route: declare a `MountThreadStore` on the route, ie \
					 `{{(PrefabPage, MountThreadStore{{path:\"..\"}})}}`",
					name
				),
			},
		};
		world
			.get_mut::<Thread>(window)
			.ok_or_else(|| {
				bevyhow!("the `PageWindow` of {} is no `<Thread>`", name)
			})?
			.remint();
		PageMount {
			route,
			mount,
			hold,
			entry: ThreadEntry::parse(request.parts().clone())?,
			attendance: match request.surface() {
				None => Attendance::Once,
				Some(surface)
					if world.get::<FollowsThreads>(surface).is_some() =>
				{
					Attendance::Follows
				}
				Some(_) => Attendance::Joins,
			},
		}
		.xok()
	}

	/// Open the window at `window` onto the thread `mount` selects and take
	/// part in it, where whoever its page is for may read it, asked by the
	/// thread's path alone. Where they may not it is left closed
	/// ([`ClosedWindow`]).
	async fn open(
		world: &AsyncWorld,
		window: Entity,
		mount: PageMount,
	) -> Result {
		let (caller, judged) = Self::judge(world, window, &mount).await?;
		let may_read = judged.is_some_and(|judged| judged.may_read);
		let closed = (!may_read).then(|| ClosedWindow(mount.clone()));
		if may_read {
			// neither open nor closed to them while it opens, whatever they
			// were told before
			let caller = caller.clone();
			world
				.with(move |world: &mut World| {
					JudgedReaders::forget(world, window, caller)
				})
				.await;
			Self::take_part(world, window, mount).await?;
		}
		world
			.with(move |world: &mut World| {
				JudgedReaders::write(world, window, caller, judged);
				if let Some(closed) = closed
					&& let Ok(mut window) = world.get_entity_mut(window)
				{
					window.insert(closed);
				}
			})
			.await;
		Ok(())
	}

	/// Open the window at `window` onto the thread `mount` selects, as its
	/// attendance says.
	async fn take_part(
		world: &AsyncWorld,
		window: Entity,
		mount: PageMount,
	) -> Result {
		let PageMount {
			route,
			mount,
			hold,
			entry,
			attendance,
		} = mount;
		let resolved =
			Thread::resolve(world, route, Some(&mount), &entry).await?;
		if attendance == Attendance::Follows {
			return Thread::follow(world, window, &resolved).await;
		}
		Thread::open(world, window, &resolved).await?;
		if attendance == Attendance::Joins {
			let parts = entry.parts().clone();
			ThreadJoins::join(world, window, resolved, hold).await?;
			world
				.with(move |world: &mut World| {
					VoiceState::enter(world, window, &parts)
				})
				.await?;
		}
		Ok(())
	}

	/// Whoever the page of `window` is for, and whether they may read what
	/// `mount` names.
	async fn judge(
		world: &AsyncWorld,
		window: Entity,
		mount: &PageMount,
	) -> Result<(Caller, Option<Judgement>)> {
		let documents =
			DocStoreQuery::resolve(&world.entity(mount.route)).await?;
		let store = mount.mount.build(&documents, &mount.entry)?;
		let caller = world
			.with(move |world: &mut World| {
				world.with_state::<PageReaderQuery, _>(|pages| {
					pages.caller(window)
				})
			})
			.await;
		let judged =
			ThreadReaders::judge(world, mount.route, &store, caller.clone())
				.await;
		(caller, judged).xok()
	}

	/// Open the closed window at `window` if whoever its page is for now may
	/// read it, one reopening at a time. One that fails is closed again, to be
	/// tried as its reader is next judged.
	///
	/// ## Errors
	///
	/// Errors where the thread cannot be opened or joined.
	pub(crate) async fn reopen(world: &AsyncWorld, window: Entity) -> Result {
		let closed = world
			.with(move |world: &mut World| {
				world.get_entity_mut(window).ok()?.take::<ClosedWindow>()
			})
			.await;
		let Some(ClosedWindow(mount)) = closed else {
			return Ok(());
		};
		let opened = Self::open(world, window, mount.clone()).await;
		if opened.is_err() {
			world
				.with(move |world: &mut World| {
					if let Ok(mut window) = world.get_entity_mut(window) {
						window.insert(ClosedWindow(mount));
					}
				})
				.await;
		}
		opened
	}
}

/// What the tests of a window in a page share, here and in the painted
/// suite: a url space of page routes, each page's window a view and a
/// composer onto it, served through the stack a surface navigates.
#[cfg(all(test, feature = "ui"))]
pub(crate) mod page_test {
	use crate::prelude::*;
	use crate::types::hold_thread::held_test::*;
	use crate::ui::test_ext::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A person and an agent echoing each of their posts, the person first.
	const ECHO: &str = r#"
<Thread {Sequence}>
	<Participant role="System"><PostText text="be brief"/></Participant>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer}/>
	</Sequence></Repeat>
</Thread>
"#;

	/// An agent streaming a reply held until its gate is released.
	const STREAM: &str = r#"
<Thread {Sequence}>
	<Participant role="System"><PostText text="be brief"/></Participant>
	<Actor kind="Agent" {MockPostStreamer{script:[Hold("thinking")]}}/>
</Thread>
"#;

	/// A thread whose seed is read from the slow route, so creating it takes
	/// as long as the test holds the route.
	const SEEDED: &str = r#"
<Thread {Sequence}>
	<Participant role="System"><RoutePost path="slow"/></Participant>
	<Actor kind="Agent" {MockPostStreamer{script:[Hold("thinking")]}}/>
</Thread>
"#;

	/// A spoken chat, the person first, its agent carrying a voice.
	const SPOKEN: &str = r#"
<Thread {Sequence}>
	<Participant role="System"><PostText text="be brief"/></Participant>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {(MockPostStreamer, RealtimeStreamer)}/>
	</Sequence></Repeat>
</Thread>
"#;

	/// A document page holding a window of its own person.
	const WINDOW: &str = r#"
<Entity>
	<Thread bx:ref="window" {PageWindow}><Actor kind="Person" {DocMeta{title:"Ann"}}/></Thread>
	<ThreadView {ThreadRef($entity:window)}/>
</Entity>
"#;

	const TEMPLATES: &[(&str, &str)] = &[
		("Echo.bsx", ECHO),
		("Stream.bsx", STREAM),
		("Seeded.bsx", SEEDED),
		("Window.bsx", WINDOW),
		("Spoken.bsx", SPOKEN),
	];

	/// A `PrefabPage` route at `path` mounting `mount`, `spread` beside it,
	/// its page `window`, its `bx:ref="window"`, with a view and a composer
	/// onto it, and a voice bar between them where `voice`. A ref names one
	/// entity of its document, so each page's is renamed for its path.
	fn page(
		path: &str,
		mount: &str,
		spread: &str,
		window: &str,
		voice: bool,
	) -> String {
		let mount = match mount {
			"" => String::new(),
			mount => format!(", MountThreadStore{{path:\"{mount}\"}}"),
		};
		let name = path
			.chars()
			.filter(char::is_ascii_alphanumeric)
			.collect::<String>();
		let voice = match voice {
			true => "<VoiceControls {ThreadRef($entity:window)}/>",
			false => "",
		};
		format!(
			r#"<Route path="{path}" {{(PrefabPage{mount}{spread})}}>
	<template>
		{window}
		<ThreadView {{ThreadRef($entity:window)}}/>
		{voice}
		<CreatePostForm {{ThreadRef($entity:window)}}/>
	</template>
</Route>"#
		)
		.replace("bx:ref=\"window\"", &format!("bx:ref=\"{name}\""))
		.replace("$entity:window", &format!("$entity:{name}"))
	}

	/// A page route holding `template` until it has been unattended for
	/// `linger`, ie `0s`, with a voice bar where `voice`.
	fn held(path: &str, template: &str, linger: &str, voice: bool) -> String {
		page(
			&format!("{path}/:topic"),
			&format!("{path}/{{topic}}"),
			&format!(
				", HoldThread{{source:Document(\"{template}\"), until:Unattended(\"{linger}\")}}"
			),
			r#"<Thread bx:ref="window" {PageWindow}/>"#,
			voice,
		)
	}

	/// A group chat page at `path`, its window `name`'s, all on `people`.
	fn person(path: &str, name: &str) -> String {
		page(
			path,
			"people",
			"",
			&format!(
				r#"<Thread bx:ref="window" {{PageWindow}}><Actor kind="Person" {{DocMeta{{title:"{name}"}}}}/></Thread>"#
			),
			false,
		)
		.replace(
			"<CreatePostForm {",
			&format!("<CreatePostForm actor=\"{}\" {{", name.to_lowercase()),
		)
	}

	/// The served stack over the page routes, with no page open: the `App`,
	/// its router and the store holding the templates and threads.
	pub async fn pages() -> (App, Entity, BlobStore) {
		let routes = [
			held("echo", "Echo.bsx", "0s", false),
			held("stream", "Stream.bsx", "0s", false),
			held("linger", "Stream.bsx", "10m", false),
			held("seeded", "Seeded.bsx", "0s", false),
			held("spoken", "Spoken.bsx", "0s", true),
			person("ann", "Ann"),
			person("bob", "Bob"),
			// Bob's composer beside a window whose scene names Ann first
			person("pair", "Ann")
				.replace("actor=\"ann\"", "actor=\"bob\"")
				.replace(
					"</Thread>",
					r#"<Actor kind="Person" {DocMeta{title:"Bob"}}/></Thread>"#,
				),
			page(
				"behaving",
				"behaving",
				"",
				r#"<Thread bx:ref="window" {PageWindow}><Actor kind="Person" {DocMeta{title:"P"}} {UserInput}/></Thread>"#,
				false,
			),
			page(
				"unmounted",
				"",
				"",
				r#"<Thread bx:ref="window" {PageWindow}/>"#,
				false,
			),
			r#"<Route path="elsewhere" {PrefabPage}><template><p>"elsewhere"</p></template></Route>"#.into(),
			r#"<Route path="document" {(ScenePage{document:"Window.bsx"}, MountThreadStore{path:"document"})}/>"#.into(),
		]
		.join("\n");
		url_space_in(thread_app(), TEMPLATES, &routes).await
	}

	/// The window of the page `surface` shows.
	pub fn window_of(world: &mut World, surface: Entity) -> Entity {
		world
			.with_state::<(Query<Entity, With<PageWindow>>, SurfaceQuery), _>(
				|(windows, surfaces)| {
					windows.iter().find(|window| {
						surfaces.surface_of(*window) == Some(surface)
					})
				},
			)
			.unwrap()
	}

	/// Every window in a page.
	pub fn page_windows(world: &mut World) -> Vec<Entity> {
		world
			.query_filtered::<Entity, With<PageWindow>>()
			.iter(world)
			.collect()
	}
}

#[cfg(all(test, feature = "ui"))]
mod test {
	use super::page_test::*;
	use crate::prelude::*;
	use crate::types::hold_thread::held_test::*;
	use crate::ui::test_ext::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_ui::prelude::Focus;
	use beet_ui::prelude::FocusOnAdd;
	use beet_ui::prelude::SurfaceQuery;
	use beet_ui::prelude::SurfaceRefs;
	use bevy::ecs::lifecycle::HookContext;
	use bevy::ecs::world::DeferredWorld;
	use bevy::math::UVec2;

	/// An http `GET` renders the stored posts, runs nothing, writes nothing
	/// and posts no join, drawing no composer and no row's `edit`; a thread
	/// not created yet renders empty.
	#[beet_core::test]
	async fn an_http_get_reads_and_changes_nothing() {
		let (mut app, router, store) = pages().await;
		// a thread not created yet renders empty, writing nothing once the
		// folder keeping it has opened
		get(&mut app, router, "echo/go").await;
		let opened = store.list().await.unwrap();
		let (status, html) = get(&mut app, router, "echo/go").await;
		status.xpect_eq(StatusCode::OK);
		html.as_str().xnot().xpect_contains("Send");
		store.list().await.unwrap().xpect_eq(opened);

		store_thread(&store, "echo/rust", &["hello from before"]).await;
		let (status, html) = get(&mut app, router, "echo/rust").await;
		status.xpect_eq(StatusCode::OK);
		html.as_str()
			.xpect_contains("hello from before")
			.xnot()
			.xpect_contains("Send")
			.xnot()
			.xpect_contains(">edit<");
		held(app.world_mut()).xpect_empty();
		let threads = stored(&store, "echo/rust").await;
		threads.len().xpect_eq(1);
		threads[0].1.len().xpect_eq(1);
		stored(&store, "echo/go").await.xpect_empty();
		// each page and its window was released with the render
		page_windows(app.world_mut()).xpect_empty();
	}

	/// A page's `voice` param turns voice on in its held thread, flipping
	/// the canonical window's state rather than its own, and the page's
	/// window turns it off again through its thread.
	#[beet_core::test]
	async fn a_page_turns_voice_on_in_its_held_thread() {
		let (mut app, router, _) = pages().await;
		app.world_mut()
			.entity_mut(router)
			.insert(MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Reply("hi".into()),
			]));
		let surface =
			open_page(&mut app, router, "spoken/rust?voice=true").await;
		let canonical = canonical(app.world_mut());
		let page = window_of(app.world_mut(), surface);
		pump_until(&mut app, "answered", |world| {
			window_texts(world, page).contains(&"hi".to_string())
		});
		window_texts(app.world(), canonical)
			.xpect_eq(["be brief", "hello", "hi"].map(String::from).to_vec());
		VoiceState::is_on(app.world(), canonical).xpect_true();
		app.world().get::<VoiceState>(page).xpect_none();
		app.world_mut().trigger(SetVoice {
			entity: page,
			on: false,
			actor: None,
		});
		pump_until(&mut app, "turned off", |world| {
			!VoiceState::is_on(world, canonical)
		});
		app.world()
			.get::<ThreadRecords>(page)
			.unwrap()
			.posts()
			.iter()
			.filter(|post| {
				(post.is::<VoiceOpened>() || post.is::<VoiceClosed>())
			})
			.map(|post| post.content_label().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"VoiceOpened".to_string(),
				"VoiceClosed".to_string(),
			]);
	}

	/// A reload, and a navigation to the same url, while the agent streams
	/// keep its turn running with a linger of zero: the incoming page's
	/// window joins before the outgoing one leaves.
	#[beet_core::test]
	async fn a_reload_keeps_the_turn() {
		let (mut app, router, _) = pages().await;
		let surface = open_page(&mut app, router, "stream/rust").await;
		let canonical = canonical(app.world_mut());
		pump_until(&mut app, "streamed", |world| {
			streams(world, canonical, "thinking")
		});
		let root = held(app.world_mut());
		let first = window_of(app.world_mut(), surface);
		reload(&mut app, surface).await;
		navigate(&mut app, surface, "/stream/rust").await;
		pump_for(&mut app, Duration::from_millis(50));
		held(app.world_mut()).xpect_eq(root);
		streams(app.world(), canonical, "thinking").xpect_true();
		let windows = page_windows(app.world_mut());
		windows.len().xpect_eq(1);
		(windows[0] != first).xpect_true();
	}

	/// A navigation to another url and back inside the linger keeps the turn
	/// running, and with a linger of zero interrupts it, the next visit
	/// starting afresh on the same thread.
	#[beet_core::test]
	async fn a_navigation_away_and_back() {
		let (mut app, router, store) = pages().await;
		let surface = open_page(&mut app, router, "linger/rust").await;
		let lingering = canonical(app.world_mut());
		pump_until(&mut app, "streamed", |world| {
			streams(world, lingering, "thinking")
		});
		let root = held(app.world_mut());
		navigate(&mut app, surface, "/elsewhere").await;
		navigate(&mut app, surface, "/linger/rust").await;
		held(app.world_mut()).xpect_eq(root.clone());
		streams(app.world(), lingering, "thinking").xpect_true();
		end_linger(app.world_mut(), root[0]);
		navigate(&mut app, surface, "/elsewhere").await;
		pump_until_yielding(&mut app, "torn down", |world| {
			held(world).is_empty()
		})
		.await;

		navigate(&mut app, surface, "/stream/rust").await;
		let canonical = canonical(app.world_mut());
		pump_until(&mut app, "streamed", |world| {
			streams(world, canonical, "thinking")
		});
		let root = held(app.world_mut());
		navigate(&mut app, surface, "/elsewhere").await;
		pump_until_yielding(&mut app, "torn down", |world| {
			held(world).is_empty()
		})
		.await;
		texts(&stored(&store, "stream/rust").await[0].1).xpect_eq(vec![
			"be brief".to_string(),
			"thinking (Interrupted)".to_string(),
		]);
		navigate(&mut app, surface, "/stream/rust").await;
		(held(app.world_mut()) != root).xpect_true();
		stored(&store, "stream/rust").await.len().xpect_eq(1);
	}

	/// A surface that paints nothing holds its page as a terminal's does: its
	/// window joins the held thread, hears the reply as it streams, and
	/// leaves as the surface goes.
	#[beet_core::test]
	async fn an_unpainted_surface_holds_its_page() {
		let (mut app, router, _) = pages().await;
		let surface = app
			.world_mut()
			.spawn(PageHost::open_unpainted(router, "stream/rust"))
			.id();
		bound_page(&mut app, surface).await;
		let window = window_of(app.world_mut(), surface);
		pump_until(&mut app, "streamed to its window", |world| {
			streams(world, window, "thinking")
		});
		app.world_mut().entity_mut(surface).despawn();
		pump_until_yielding(&mut app, "torn down", |world| {
			held(world).is_empty()
		})
		.await;
		page_windows(app.world_mut()).xpect_empty();
	}

	/// Parks the page it is built in until its [`PendingDependency`] is
	/// removed, as anything a page still waits on once its window has joined.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = park_page)]
	struct ParkPage;

	fn park_page(mut world: DeferredWorld, cx: HookContext) {
		let built = world
			.get_resource::<RequestContextStack>()
			.and_then(RequestContextStack::try_current)
			.is_some();
		// the template a route holds is no page
		if !built {
			return;
		}
		let entity = cx.entity;
		let root = TemplateBuildRoot::resolve(&world, entity);
		world.commands().queue(move |world: &mut World| {
			let guard = TemplatePending::park_on(
				world,
				root,
				PendingKind::Passive,
				"a parked page",
			);
			world
				.entity_mut(entity)
				.insert(PendingDependency::new(guard));
		});
	}

	/// The served stack over one page, `ann`, a window and its composer,
	/// parked until [`unpark`].
	async fn parked_pages() -> (App, Entity) {
		let mut app = thread_app();
		app.register_type::<ParkPage>();
		let (app, router, _) = url_space_in(
			app,
			&[],
			r#"<Route path="ann" {(PrefabPage, MountThreadStore{path:"people"})}>
				<template>
					<Thread bx:ref="ann" {PageWindow}><Actor kind="Person" {DocMeta{title:"Ann"}}/></Thread>
					<CreatePostForm {ThreadRef($entity:ann)}/>
					<p {ParkPage}/>
				</template>
			</Route>"#,
		)
		.await;
		(app, router)
	}

	/// Let every parked page be bound.
	fn unpark(app: &mut App) {
		let world = app.world_mut();
		let parked = world
			.query_filtered::<Entity, (With<ParkPage>, With<PendingDependency>)>(
			)
			.iter(world)
			.collect::<Vec<_>>();
		for entity in parked {
			world.entity_mut(entity).remove::<PendingDependency>();
		}
	}

	/// A window joins its thread while its page is still being built, on no
	/// surface until the page is bound to the one it was built for.
	#[beet_core::test]
	async fn a_window_joins_before_its_page_is_bound() {
		let (mut app, router) = parked_pages().await;
		let surface = app
			.world_mut()
			.spawn(PageHost::open_unpainted(router, "ann"))
			.id();
		pump_until_yielding(&mut app, "joined", |world| {
			page_windows(world)
				.iter()
				.any(|window| world.get::<PresentActors>(*window).is_some())
		})
		.await;
		let window = page_windows(app.world_mut())[0];
		app.world_mut()
			.with_state::<SurfaceQuery, _>(|surfaces| {
				surfaces.surface_of(window)
			})
			.xpect_none();
		app.world().get::<SurfaceRefs>(surface).xpect_none();

		unpark(&mut app);
		bound_page(&mut app, surface).await;
		window_of(app.world_mut(), surface).xpect_eq(window);
	}

	/// Two people opening a page at once each find their composer focused,
	/// neither page bound to its surface while the other is built.
	#[beet_core::test]
	async fn pages_built_at_once_each_keep_their_focus() {
		let (mut app, router) = parked_pages().await;
		let surfaces = [(); 2].map(|_| {
			open_surface(
				&mut app,
				router,
				"ann",
				bevy::math::UVec2::new(48, 16),
			)
		});
		let composers = |world: &mut World| {
			world
				.query_filtered::<Entity, With<FocusOnAdd>>()
				.iter(world)
				.collect::<Vec<_>>()
		};
		pump_until_yielding(&mut app, "both built", |world| {
			composers(world).len() == 2
		})
		.await;
		for surface in surfaces {
			app.world().get::<SurfaceRefs>(surface).xpect_none();
		}
		unpark(&mut app);
		for surface in surfaces {
			bound_page(&mut app, surface).await;
		}
		for input in composers(app.world_mut()) {
			app.world().get::<Focus>(input).xpect_some();
		}
	}

	/// A client disconnecting, its surface despawned as an ssh session's is,
	/// counts as its window leaving.
	#[beet_core::test]
	async fn a_disconnect_leaves_the_thread() {
		let (mut app, router, store) = pages().await;
		let surface = open_page(&mut app, router, "stream/rust").await;
		let canonical = canonical(app.world_mut());
		pump_until(&mut app, "streamed", |world| {
			streams(world, canonical, "thinking")
		});
		app.world_mut().entity_mut(surface).despawn();
		pump_until_yielding(&mut app, "torn down", |world| {
			held(world).is_empty()
		})
		.await;
		page_windows(app.world_mut()).xpect_empty();
		texts(&stored(&store, "stream/rust").await[0].1).xpect_eq(vec![
			"be brief".to_string(),
			"thinking (Interrupted)".to_string(),
		]);
	}

	/// A host despawning while its page builds, the held thread's seed still
	/// being read, leaves no window and, after the linger, no held thread.
	#[beet_core::test]
	async fn a_host_gone_mid_build_leaves_nothing() {
		let (mut app, router, _) = pages().await;
		let (gate, calls) = slow_seed(&mut app, router);
		let surface = open_surface(
			&mut app,
			router,
			"seeded/rust",
			bevy::math::UVec2::new(48, 16),
		);
		pump_until(&mut app, "seeding", |_| calls.get() > 0);
		app.world_mut().entity_mut(surface).despawn();
		gate.release();
		pump_until_yielding(&mut app, "torn down", |world| {
			held(world).is_empty() && page_windows(world).is_empty()
		})
		.await;
		app.world_mut()
			.query_filtered::<(), With<Thread>>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
	}

	/// A window holding behavior, and one that neither it nor its route
	/// mounts, fail their page naming the route; one built outside a request
	/// is refused through the error handler.
	#[beet_core::test]
	async fn refuses_a_misdeclared_window() {
		let (mut app, router, _) = pages().await;
		let (status, body) = get(&mut app, router, "behaving").await;
		status.is_server_error().xpect_true();
		body.as_str()
			.xpect_contains("`<Route path=\"behaving\">`")
			.xpect_contains("holds behavior");
		let (status, body) = get(&mut app, router, "unmounted").await;
		status.is_server_error().xpect_true();
		body.as_str()
			.xpect_contains("`<Route path=\"unmounted\">`")
			.xpect_contains("mounts no store");

		RaisedErrors::record(app.world_mut());
		app.world_mut().spawn((Thread::default(), PageWindow));
		pump_for(&mut app, Duration::from_millis(20));
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("built outside a request");
	}

	/// A window in a [`ScenePage`] document opens and joins as one in a
	/// prefab does.
	#[beet_core::test]
	async fn a_document_page_opens_and_joins() {
		let (mut app, router, store) = pages().await;
		store_thread(&store, "document", &["from the document"]).await;
		let (_, html) = get(&mut app, router, "document").await;
		html.as_str().xpect_contains("from the document");
		let surface = open_page(&mut app, router, "document").await;
		let window = window_of(app.world_mut(), surface);
		app.world().get::<ThreadStore>(window).xpect_some();
		window_texts(app.world(), window)
			.xpect_eq(vec!["from the document".to_string()]);
		// the window's own person joined the stored thread
		joins(&stored(&store, "document").await[0].1, "ann").xpect_eq(1);
	}

	/// Somebody connected from elsewhere is shown a thread while the account
	/// they signed in as may read it, and until then is told so, takes no part
	/// in it and has no composer.
	#[beet_core::test]
	async fn a_person_connected_reads_as_their_account() {
		let (mut app, router, store) = pages().await;
		set_read(&mut app, "people", "signed-in");
		store_thread(&store, "people", &["Periwinkle"]).await;
		let surface = open_surface(&mut app, router, "ann", UVec2::new(48, 16));
		app.world_mut().entity_mut(surface).insert(ConnectedUser);
		bound_page(&mut app, surface).await;
		drive_until(&mut app, surface, ThreadReaders::CLOSED)
			.xpect_contains("No thread")
			.xnot()
			.xpect_contains("Periwinkle")
			.xnot()
			.xpect_contains("Send");
		stored(&store, "people").await[0].1.len().xpect_eq(1);

		app.world_mut().entity_mut(surface).insert(UserAccount {
			did: Some(Did::parse("did:web:bea.example").unwrap()),
			..default()
		});
		pump_until_yielding(&mut app, "opened", |world| {
			page_windows(world)
				.iter()
				.any(|window| world.get::<ThreadRecords>(*window).is_some())
		})
		.await;
		drive_until(&mut app, surface, "Periwinkle").xpect_contains("Send");
		app.world_mut()
			.entity_mut(surface)
			.insert(UserAccount::default());
		drive_until(&mut app, surface, ThreadReaders::CLOSED)
			.xnot()
			.xpect_contains("Periwinkle")
			.xnot()
			.xpect_contains("Send");
		// and nothing of them is left taking part in it
		pump_until_yielding(&mut app, "left", |world| {
			page_windows(world).iter().all(|window| {
				world.get::<ThreadStore>(*window).is_none()
					&& world.get::<ThreadRecords>(*window).is_none()
			})
		})
		.await;
	}

	/// A page opens in place for the account it was closed to, however long
	/// its thread takes to join.
	#[beet_core::test]
	async fn a_page_opens_in_place_for_the_same_account() {
		let (mut app, router, _store) = pages().await;
		let (gate, calls) = slow_seed(&mut app, router);
		set_read(&mut app, "seeded", "nobody");
		let surface =
			open_surface(&mut app, router, "seeded/rust", UVec2::new(48, 16));
		app.world_mut().entity_mut(surface).insert((
			ConnectedUser,
			UserAccount {
				did: Some(Did::parse("did:web:bea.example").unwrap()),
				..default()
			},
		));
		bound_page(&mut app, surface).await;
		drive_until(&mut app, surface, ThreadReaders::CLOSED);
		let window = page_windows(app.world_mut())[0];
		set_read(&mut app, "seeded", "signed-in");
		app.world_mut().run_async_local(
			async move |world: AsyncWorld| -> Result {
				PageWindow::reopen(&world, window).await
			},
		);
		pump_until_yielding(&mut app, "joining", |world| {
			world.get::<OpenedThread>(window).is_some() && calls.get() > 0
		})
		.await;
		app.update();
		app.world()
			.get_entity(window)
			.unwrap()
			.contains::<LeavingWindow>()
			.xpect_false();
		gate.release();
		pump_until_yielding(&mut app, "joined", |world| {
			world.get::<ThreadStore>(window).is_some()
		})
		.await;
		page_windows(app.world_mut()).xpect_eq(vec![window]);
	}

	/// A closed window whose opening fails stays closed, and opens once it can.
	#[beet_core::test]
	async fn a_window_failing_to_open_is_tried_again() {
		let (mut app, router, store) = pages().await;
		set_read(&mut app, "people", "signed-in");
		store_thread(&store, "people", &["Periwinkle"]).await;
		let surface = open_surface(&mut app, router, "ann", UVec2::new(48, 16));
		app.world_mut().entity_mut(surface).insert(ConnectedUser);
		bound_page(&mut app, surface).await;
		let window = page_windows(app.world_mut())[0];
		let mount = app.world().get::<ClosedWindow>(window).unwrap().0.clone();
		// a route of no package has no documents
		let route = app.world_mut().spawn_empty().id();
		app.world_mut()
			.entity_mut(window)
			.insert(super::ClosedWindow(super::PageMount {
				route,
				..mount.clone()
			}));
		let reopen = async |app: &mut App| {
			app.world_mut()
				.run_async_local_then(async move |world| {
					PageWindow::reopen(&world, window).await
				})
				.await
		};
		// before anybody signs in, as `judge_readers` reopens it too once
		// somebody has
		reopen(&mut app).await.unwrap_err();
		app.world()
			.entity(window)
			.contains::<ClosedWindow>()
			.xpect_true();
		app.world_mut()
			.entity_mut(window)
			.insert(super::ClosedWindow(mount));
		app.world_mut().entity_mut(surface).insert(UserAccount {
			did: Some(Did::parse("did:web:bea.example").unwrap()),
			..default()
		});
		reopen(&mut app).await.unwrap();
		app.world()
			.entity(window)
			.contains::<ClosedWindow>()
			.xpect_false();
		drive_until(&mut app, surface, "Periwinkle").xpect_contains("Send");
	}

	/// The group chat's shape, two routes on one folder with no behavior:
	/// both windows join one thread and see each other's posts.
	#[beet_core::test]
	async fn two_routes_on_one_folder_share_a_thread() {
		let (mut app, router, store) = pages().await;
		let ann = open_page(&mut app, router, "ann").await;
		let bob = open_page(&mut app, router, "bob").await;
		held(app.world_mut()).xpect_empty();
		stored(&store, "people").await.len().xpect_eq(1);
		let (ann, bob) = (
			window_of(app.world_mut(), ann),
			window_of(app.world_mut(), bob),
		);
		let thread =
			|app: &App, window| app.world().get::<Thread>(window).unwrap().id();
		thread(&app, ann).xpect_eq(thread(&app, bob));
		post(app.world_mut(), ann, actor_id!("ann"), "hi bob");
		pump_until(&mut app, "bob read it", |world| {
			window_texts(world, bob).contains(&"hi bob".to_string())
		});
	}

	/// Reduces every thread as its page builds, as a scheduled reduce landing
	/// before a window's open would over a slower store.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = reduce_at_build)]
	struct ReduceAtBuild;

	fn reduce_at_build(mut world: DeferredWorld, _cx: HookContext) {
		world.commands().queue(ThreadRecords::reduce_now);
	}

	/// The scheduled reduce, landing between a page's build and its window's
	/// open, leaves the window alone: its own actor waits for its join, so
	/// the window still holds and joins them.
	#[beet_core::test]
	async fn the_scheduled_reduce_leaves_a_page_window() {
		let mut app = thread_app();
		app.register_type::<ReduceAtBuild>();
		let (mut app, router, store) = url_space_in(
			app,
			&[],
			r#"<Route path="ann" {(PrefabPage, MountThreadStore{path:"people"})}>
				<template>
					<Thread bx:ref="ann" {PageWindow}><Actor kind="Person" {DocMeta{title:"Ann"}}/></Thread>
					<p {ReduceAtBuild}/>
				</template>
			</Route>"#,
		)
		.await;
		let surface = open_page(&mut app, router, "ann").await;
		let window = window_of(app.world_mut(), surface);
		app.world()
			.get::<ThreadRecords>(window)
			.unwrap()
			.actor(&actor_id!("ann"))
			.xpect_ok();
		joins(&stored(&store, "people").await[0].1, "ann").xpect_eq(1);
	}

	/// The posts `window` holds by the agent that are not logs.
	fn agent_texts(world: &World, window: Entity) -> Vec<String> {
		texts(
			world
				.get::<ThreadRecords>(window)
				.unwrap()
				.posts()
				.iter()
				.map(|post| &**post)
				.filter(|post| post.author().as_str() == "agent"),
		)
	}

	/// Two surfaces on `chat/rust` share a held thread, `chat/go` gets its own,
	/// and revisiting `chat/rust` after teardown waits for the person to post.
	#[beet_core::test]
	async fn holds_one_chat_per_topic() {
		let (mut app, router, store) = url_space_in(
			thread_app(),
			&[(
				"HeldChat.bsx",
				r#"<Thread {Sequence}>
					<Participant role="System">
						<PostText text="You are a friendly expert. Discuss the topic the person names, briefly."/>
					</Participant>
					<Repeat>
						<Sequence>
							<Fallback>
								<LastWord actor="agent"/>
								<Actor kind="Agent" {MockPostStreamer}/>
							</Fallback>
							<Actor kind="Person" {UserInput}/>
						</Sequence>
					</Repeat>
				</Thread>"#,
			)],
			r#"<Route path="chat/:topic" {(PrefabPage, MountThreadStore{path:"held_chat/{topic}"}, HoldThread{source:Document("HeldChat.bsx"), until:Unattended("0s")})}>
				<template>
					<Thread bx:ref="chat" {PageWindow}/>
					<ThreadView {ThreadRef($entity:chat)}/>
					<CreatePostForm {ThreadRef($entity:chat)}/>
				</template>
			</Route>"#,
		)
		.await;
		let first = open_page(&mut app, router, "chat/rust").await;
		let second = open_page(&mut app, router, "chat/rust").await;
		let canonical = canonical(app.world_mut());
		pump_until(&mut app, "greeted", |world| {
			agent_texts(world, canonical).len() == 1
		});
		let form = composer_of(&mut app, first);
		submit_on(&mut app, form, "hi");
		let windows =
			[first, second].map(|surface| window_of(app.world_mut(), surface));
		pump_until(&mut app, "answered", |world| {
			windows.iter().all(|window| {
				window_texts(world, *window)
					.contains(&"you said: hi".to_string())
			})
		});
		pump_for(&mut app, Duration::from_millis(50));
		agent_texts(app.world(), canonical).len().xpect_eq(2);

		let go = open_page(&mut app, router, "chat/go").await;
		held(app.world_mut()).len().xpect_eq(2);
		let thread = |app: &mut App, surface| {
			let window = window_of(app.world_mut(), surface);
			app.world().get::<Thread>(window).unwrap().id()
		};
		(thread(&mut app, go) != thread(&mut app, first)).xpect_true();

		for surface in [first, second] {
			app.world_mut().entity_mut(surface).despawn();
		}
		pump_until(&mut app, "torn down", |world| held(world).len() == 1);
		let back = open_page(&mut app, router, "chat/rust").await;
		let window = window_of(app.world_mut(), back);
		pump_for(&mut app, Duration::from_millis(100));
		agent_texts(app.world(), window).len().xpect_eq(2);
		let form = composer_of(&mut app, back);
		submit_on(&mut app, form, "again");
		pump_until(&mut app, "answered again", |world| {
			agent_texts(world, window).len() == 3
		});
		stored(&store, "held_chat/rust").await.len().xpect_eq(1);
	}
}
