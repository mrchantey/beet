//! The served chat surface, end to end: a thread scene's view and composer
//! wrapped in the shipped [`PageShell`], booted into the live-TUI stack and
//! driven with terminal bytes.
//!
//! What only this suite can show is that the pieces assemble: the rows
//! reaching a painted frame, the composer's keystrokes posting and so passing a
//! person's turn,
//! and the transcript scrolling inside its own region rather than shoving the
//! composer off screen.

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::CarriedText;
	use beet_ui::prelude::*;
	// explicit: bevy_ui ships its own `ScrollPosition`, which reaches this module
	// through `beet_core::prelude` whenever a co-compiled crate enables that
	// feature. The charcell view means beet_ui's.
	use crate::types::hold_thread::held_test;
	use crate::types::page_window::page_test;
	use crate::ui::test_ext::composer_of;
	use crate::ui::test_ext::drive_until;
	use crate::ui::test_ext::element_by_tag;
	use crate::ui::test_ext::navigate;
	use crate::ui::test_ext::open_surface;
	use crate::ui::test_ext::run_thread;
	use crate::ui::test_ext::serve_thread;
	use crate::ui::test_ext::spawn_router;
	use crate::ui::test_ext::submit_on;
	use crate::ui::test_ext::surface_frame;
	use crate::ui::test_ext::thread_app;
	use beet_ui::prelude::ScrollPosition;
	use bevy::math::UVec2;

	/// An `App` + surface serving `page`, settled so the composer's store-backed
	/// template registration has landed. Returns `(app, surface)`.
	async fn serve(size: UVec2, page: impl Bundle) -> (App, Entity) {
		let mut app = thread_app();
		// settle Startup + the async `CreatePostForm` registration before any
		// content is attached, so a form in the page resolves deterministically.
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		let router = spawn_router(&mut app, page);
		let surface = open_surface(&mut app, router, "", size);
		(app, surface)
	}

	/// The composer's first `<button>` of `type`, ie its `Stop` as `button`,
	/// never a row's control.
	fn composer_button(app: &mut App, r#type: &str) -> Entity {
		let form = app
			.world_mut()
			.query_filtered::<Entity, With<CreatePostForm>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.with_state::<(ElementQuery, Query<&Children>), _>(
				|(elements, children)| {
					children
						.iter_descendants(form)
						.filter_map(|entity| elements.get(entity).ok())
						.find(|view| {
							view.tag() == "button"
								&& view.attribute_string("type") == r#type
						})
						.map(|view| view.entity)
						.unwrap()
				},
			)
	}

	/// End to end through the served shape: calling the thread runs the agent's
	/// turn (its `Sequence` child), which draws into the view's rows and
	/// renders as charcell text on the surface, the agent's streamed echo included.
	#[beet_core::test]
	async fn renders_record_posts() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(40, 12),
			(Thread::default(), Sequence::new(), children![
				(Actor::PERSON, children![PostText::new("hello")]),
				(Actor::AGENT, MockPostStreamer::default()),
			]),
		)
		.await;
		run_thread(&mut app, thread);

		// both rows render: author label + body, with the agent's streamed echo
		// flowing through the per-row FieldRef binding
		drive_until(&mut app, surface, "you said: hello")
			.xpect_contains("User")
			.xpect_contains("hello")
			.xpect_contains("Agent");
	}

	/// The page is themed per request, not per host: a `?color-scheme=` on the
	/// navigated url pins the scheme class on the served `<body>`, the hop a
	/// session's own scheme takes too (`TuiServer` seeds its session from
	/// `--color-scheme`, its navigator pins it on every request and
	/// [`PageClasses`] reads it).
	#[beet_core::test]
	async fn page_pins_color_scheme() {
		// the session default (dark) with no override ...
		let (mut app, surface) =
			serve(UVec2::new(40, 8), children![rsx! { <p>"hi"</p> }]).await;
		drive_until(&mut app, surface, "hi");
		let scheme_class = |app: &mut App, name: &ClassName| {
			let body = element_by_tag(app, "body").unwrap();
			app.world()
				.get::<Classes>(body)
				.is_some_and(|classes| classes.contains_name(name))
		};
		scheme_class(&mut app, &classes::DARK_SCHEME).xpect_true();

		// ... and a seeded light theme themes the next navigation
		app.world_mut().global_mut().get_or_init::<Theme>().scheme =
			ColorScheme::Light;
		navigate(&mut app, surface, "").await;
		drive_until(&mut app, surface, "hi");
		scheme_class(&mut app, &classes::LIGHT_SCHEME).xpect_true();
		// the re-navigation replaced the page rather than adding to it, so the
		// previous scheme is gone. This is what the settle in `navigate` buys:
		// without it the assertion reads the *first* render's dark page.
		scheme_class(&mut app, &classes::DARK_SCHEME).xpect_false();
	}

	/// Push a [`ResponseError`] post authored by the thread's agent into its
	/// records, so the transcript snapshot exercises the `error` role styling
	/// without a failing network call.
	fn push_error_post(app: &mut App, thread: Entity) {
		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let agent_id = agent_id(app, thread);
		app.world_mut()
			.get_mut::<ThreadRecords>(thread)
			.unwrap()
			.upsert_post(AgentPost::new_error(
				agent_id,
				thread_id,
				"model request failed: 401 Unauthorized",
				PostStatus::Completed,
			));
	}

	/// The id of the thread's agent actor, the author of pushed posts.
	fn agent_id(app: &App, thread: Entity) -> ActorId {
		app.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.actors()
			.iter()
			.find(|actor| actor.role() == ActorRole::Agent)
			.unwrap()
			.id()
			.clone()
	}

	/// Append numbered text posts (`line NN`) authored by the thread's agent over
	/// `lines`, so a transcript can be grown past its viewport.
	fn push_numbered_posts(
		app: &mut App,
		thread: Entity,
		lines: std::ops::RangeInclusive<usize>,
	) {
		let thread_id = app.world().get::<Thread>(thread).unwrap().id();
		let agent_id = agent_id(app, thread);
		for index in lines {
			app.world_mut()
				.get_mut::<ThreadRecords>(thread)
				.unwrap()
				.upsert_post(AgentPost::new_text(
					agent_id.clone(),
					thread_id,
					format!("line {index:02}"),
					PostStatus::Completed,
				));
		}
	}

	/// The full chat surface (scrollable transcript + composer) renders every
	/// role with its own styling. A static thread (seed posts, no streamers) plus
	/// a pushed error post keeps the snapshot deterministic and offline.
	#[beet_core::test]
	async fn chat_surface_snapshot() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(56, 24),
			(Thread::default(), Sequence::new(), children![
				(Participant::SYSTEM, children![PostText::new(
					"you are a friendly robot"
				)],),
				(Actor::PERSON, DocMeta::titled("Billy"), children![
					PostText::new("hello there robot")
				],),
				(Actor::AGENT, DocMeta::titled("BeepBot"), children![
					PostText::new("Beep boop! Greetings, human.")
				],),
			]),
		)
		.await;
		ThreadRecords::reduce_now(app.world_mut());
		push_error_post(&mut app, thread);
		drive_until(&mut app, surface, "401 Unauthorized");
		surface_frame(&mut app, surface).xpect_snapshot();
	}

	/// A transcript taller than its viewport scrolls *inside its own region*
	/// rather than pushing the composer off screen: the composer stays visible,
	/// and `follow_thread_scroll` pins the view to the latest post (the earliest
	/// are clipped out the top). Regression for charcell internal scroll, where a
	/// `flex-grow` + `overflow-y: auto` child used to grow to its full content
	/// height and shove later flex items past the screen.
	#[beet_core::test]
	async fn chat_scroll_keeps_composer_visible() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(48, 16),
			(Thread::default(), Sequence::new(), children![
				(Participant::SYSTEM, children![PostText::new("be brief")],),
				(Actor::AGENT,),
			]),
		)
		.await;
		ThreadRecords::reduce_now(app.world_mut());
		// far more posts than the 16-row viewport can hold
		push_numbered_posts(&mut app, thread, 1..=14);
		let frame = drive_until(&mut app, surface, "line 14");
		// the composer survived (the transcript clipped instead of pushing it off) ...
		frame
			.as_str()
			.xpect_contains("Send")
			// ... and the earliest post is scrolled out of the clipped region.
			.xnot()
			.xpect_contains("line 01");
		frame.xpect_snapshot();
	}

	/// Follow-to-bottom only sticks while the reader is at the bottom: once they
	/// scroll up, a new post does not yank them back down. Regression for
	/// `follow_thread_scroll` wrestling the scroll from the user.
	#[beet_core::test]
	async fn follow_leaves_scrolled_up_reader() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(48, 16),
			(Thread::default(), Sequence::new(), children![
				(Participant::SYSTEM, children![PostText::new("be brief")],),
				(Actor::AGENT,),
			]),
		)
		.await;
		ThreadRecords::reduce_now(app.world_mut());
		push_numbered_posts(&mut app, thread, 1..=12);
		drive_until(&mut app, surface, "line 12");
		// settle the follow + the scroll clamp against the laid-out geometry, so
		// the reader's scroll below is measured against a real `max`
		for _ in 0..30 {
			app.update();
		}

		// the view auto-followed to the bottom; scroll the reader back to the top
		let scroll = app
			.world_mut()
			.query_filtered::<Entity, With<ThreadScroll>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.get_mut::<ScrollPosition>(scroll)
			.unwrap()
			.offset
			.y = 0;
		for _ in 0..5 {
			app.update();
		}
		// a new post arrives: the scrolled-up reader is left in place, not yanked
		push_numbered_posts(&mut app, thread, 13..=13);
		for _ in 0..15 {
			app.update();
		}
		let pos = app.world().get::<ScrollPosition>(scroll).unwrap();
		(pos.offset.y < pos.max.y).xpect_true();
		// still showing the top, not pinned to the latest
		surface_frame(&mut app, surface)
			.as_str()
			.xpect_contains("line 01");
	}

	/// The widget builds its `<form>` from its rust template on add, and the
	/// served page renders it: a `<form>` with the `message` `<input>` and the
	/// `Send` `<button>`.
	#[beet_core::test]
	async fn composer_renders_form() {
		let (mut app, surface, _) = serve_thread(
			UVec2::new(40, 12),
			(Thread::default(), Sequence::new()),
		)
		.await;
		drive_until(&mut app, surface, "Send");
		element_by_tag(&mut app, "form").is_some().xpect_true();
		element_by_tag(&mut app, "input").is_some().xpect_true();
		element_by_tag(&mut app, "button").is_some().xpect_true();
	}

	/// The composer's `<input>` resolves to the surface serving it, however deep
	/// the page sits (layout, portal transclusion, wrapper element), and
	/// `{FocusOnAdd}` focuses it, so typed bytes route to the right widget with
	/// no per-widget surface wiring.
	#[beet_core::test]
	async fn composer_focus_resolves_to_surface() {
		let (mut app, surface, _) = serve_thread(
			UVec2::new(40, 12),
			(Thread::default(), Sequence::new()),
		)
		.await;
		drive_until(&mut app, surface, "Send");

		let input = element_by_tag(&mut app, "input").unwrap();
		app.world().entity(input).contains::<Focus>().xpect_true();
		app.world_mut()
			.with_state::<SurfaceQuery, _>(|surfaces| {
				surfaces.surface_of(input)
			})
			.xpect_eq(Some(surface));
	}

	/// A thread whose person's turn precedes the agent's, so one `Sequence` call
	/// exercises both.
	fn user_then_agent() -> impl Bundle {
		(Thread::default(), Sequence::new(), children![
			(Actor::PERSON, UserInput),
			(Actor::AGENT, MockPostStreamer::default()),
		])
	}

	/// Submit `text` on the composer's `<form>`.
	fn submit(app: &mut App, text: &str) {
		let form = element_by_tag(app, "form").unwrap();
		submit_on(app, form, text);
	}

	/// The thread's posts that are not logs, as `text` or `text (status)`
	/// when not completed.
	fn said(app: &App, thread: Entity) -> Vec<String> {
		app.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.content_posts()
			.map(|view| match view.post.status() {
				PostStatus::Completed => view.post.to_string(),
				status => format!("{} ({status:?})", view.post),
			})
			.collect()
	}

	/// The person's turn is a wait on the records: calling the thread reaches
	/// the `User` actor's [`UserInput`], the composer's submit posts, and the
	/// post passes the turn so the agent replies to it. The `Submit` is fired
	/// directly here (the focus/typing path is `beet_ui`'s); a full keystroke
	/// run is `keyboard_submit_drives_reply`.
	#[beet_core::test]
	async fn user_input_advances_on_submit() {
		let (mut app, surface, thread) =
			serve_thread(UVec2::new(40, 12), user_then_agent()).await;
		run_thread(&mut app, thread);
		drive_until(&mut app, surface, "Send");
		submit(&mut app, "hello");
		drive_until(&mut app, surface, "you said: hello")
			.xpect_contains("User")
			.xpect_contains("Agent");
	}

	/// The full deterministic interaction: real keystrokes through the terminal
	/// input bridge type into the focused form and Enter submits, posting and
	/// so passing the person's turn, and the mock agent replies. The bytes arrive
	/// on the surface's own channel, exactly as a `StdioTerminal` or an SSH
	/// session delivers them.
	#[beet_core::test]
	async fn keyboard_submit_drives_reply() {
		let (mut app, surface, thread) =
			serve_thread(UVec2::new(40, 12), user_then_agent()).await;
		run_thread(&mut app, thread);
		drive_until(&mut app, surface, "Send");
		app.world_mut()
			.get_mut::<ChannelTerminal>(surface)
			.unwrap()
			.send_input(b"hello\r")
			.unwrap();
		drive_until(&mut app, surface, "you said: hello")
			.xpect_contains("User")
			.xpect_contains("Agent");
	}

	/// A group chat, with no agent and no behavior: its composer posts at
	/// once, an empty submit is ignored, and the posts persist.
	#[beet_core::test]
	async fn a_group_chat_persists_its_posts() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(40, 12),
			(
				Thread::default(),
				ThreadStore::temp_package(),
				MountThreadStore::new(fwd_path!("group_chat")),
				children![Actor::PERSON],
			),
		)
		.await;
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				Thread::enter(
					world.clone(),
					thread,
					ThreadEntry::parse(
						Request::get("group_chat").parts().clone(),
					)?,
				)
				.await
			})
			.await
			.unwrap();
		drive_until(&mut app, surface, "Send");
		submit(&mut app, "  ");
		submit(&mut app, "hello all");
		drive_until(&mut app, surface, "hello all");
		said(&app, thread).xpect_eq(vec!["hello all".to_string()]);

		let id = app.world().get::<Thread>(thread).unwrap().id();
		let store = app.world().get::<ThreadStore>(thread).unwrap().clone();
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				ThreadStore::flush(&world.entity(thread)).await
			})
			.await
			.unwrap();
		store
			.posts(id)
			.await
			.unwrap()
			.into_iter()
			.filter(|post| !post.is_log())
			.map(|post| post.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["hello all".to_string()]);
	}

	/// Serve a view and composer onto a window mounting `threads` in a package
	/// of its own, `load` posts at a time, its stored thread holding `count`
	/// numbered posts by the user (`line 000000` first), and enter it.
	/// Returns `(app, surface, window)` and how long the entry took.
	async fn serve_stored(
		count: usize,
		load: usize,
	) -> (App, Entity, Entity, std::time::Duration) {
		let mut mount = MountThreadStore::new(fwd_path!("threads"));
		mount.load = load;
		let (mut app, surface, window) = serve_thread(
			UVec2::new(48, 16),
			(
				Thread::default(),
				ThreadStore::temp_package(),
				mount,
				children![Actor::PERSON],
			),
		)
		.await;
		let package = app.world().get::<DocStore>(window).unwrap().clone();
		let stored = Thread::new("Long");
		let posts = (0..count)
			.map(|index| {
				AgentPost::new_text(
					ActorId::USER,
					stored.id(),
					format!("line {index:06}"),
					PostStatus::Completed,
				)
			})
			.collect();
		ThreadStore::new(&package, fwd_path!("threads"))
			.unwrap()
			.store_thread(&stored, vec![ThreadActor::user()], posts)
			.await
			.unwrap();
		let clock = OwnClock::start();
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				Thread::enter(
					world.clone(),
					window,
					ThreadEntry::parse(
						Request::get("threads").parts().clone(),
					)?,
				)
				.await
			})
			.await
			.unwrap();
		let entered = clock.elapsed();
		(app, surface, window, entered)
	}

	/// Open a stored thread of `count` posts, paint its newest, post and
	/// flush, answering how long each took.
	async fn open_paint_post(count: usize) -> [std::time::Duration; 3] {
		let (mut app, surface, window, opened) =
			serve_stored(count, MountThreadStore::DEFAULT_LOAD).await;
		let clock = OwnClock::start();
		drive_until(&mut app, surface, &format!("line {:06}", count - 1));
		let painted = clock.elapsed();
		let clock = OwnClock::start();
		submit(&mut app, "hello all");
		drive_until(&mut app, surface, "hello all");
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				ThreadStore::flush(&world.entity(window)).await
			})
			.await
			.unwrap();
		let posted = clock.elapsed();
		// the window holds the newest posts, its join and the new post
		let records = app.world().get::<ThreadRecords>(window).unwrap();
		records
			.posts()
			.len()
			.xpect_eq(MountThreadStore::DEFAULT_LOAD + 2);
		records.has_older().xpect_true();
		[opened, painted, posted]
	}

	/// A thread of 100,000 posts opens, paints and posts in time independent
	/// of its length: its window reads the newest posts and its view draws
	/// only those.
	#[beet_core::test(timeout_ms = 300_000)]
	async fn a_long_thread_opens_in_time_independent_of_its_length() {
		let short = open_paint_post(1_000).await;
		let long = open_paint_post(100_000).await;
		info!(
			"open, paint, post: 1,000 posts {short:?}, 100,000 posts {long:?}"
		);
		for (short, long) in short.into_iter().zip(long) {
			(long < short * 4 + std::time::Duration::from_millis(200))
				.xpect_true();
		}
	}

	/// Scrolled to its top, a view reads its window's older posts, keeping
	/// the reader's place, and a view scrolled up stays put while posts
	/// arrive.
	// serving two hundred stored posts outlasts the 5s default in a debug
	// wasm build
	#[beet_core::test(timeout_ms = 30000)]
	async fn scrolling_up_reads_older_posts() {
		let (mut app, surface, window, _) = serve_stored(200, 20).await;
		drive_until(&mut app, surface, "line 000199");
		for _ in 0..30 {
			app.update();
		}
		let held = |app: &App| {
			app.world()
				.get::<ThreadRecords>(window)
				.unwrap()
				.posts()
				.len()
		};
		// the newest twenty and the join
		held(&app).xpect_eq(21);
		let scroll = app
			.world_mut()
			.query_filtered::<Entity, With<ThreadScroll>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.get_mut::<ScrollPosition>(scroll)
			.unwrap()
			.offset
			.y = 0;
		for _ in 0..10 {
			app.update();
			AsyncRunner::settle_async_tasks(app.world_mut()).await;
		}
		held(&app).xpect_eq(41);
		// the reader still sees the row they scrolled to, not the older ones
		// landing above it
		let shown = surface_frame(&mut app, surface);
		shown.as_str().xpect_contains("line 000180");
		shown.as_str().xnot().xpect_contains("line 000179");
		// posts arriving below leave the reader in place
		for text in ["below", "further below"] {
			submit(&mut app, text);
		}
		for _ in 0..15 {
			app.update();
		}
		surface_frame(&mut app, surface)
			.as_str()
			.xpect_contains("line 000180");
	}

	/// The `<button>`s of the view's rows, never the composer's, in document
	/// order.
	fn row_buttons(app: &mut App) -> Vec<Entity> {
		app.world_mut().with_state::<(
			ElementQuery,
			Query<&Children>,
			Query<Entity, With<ThreadView>>,
		), _>(|(elements, children, views)| {
			views
				.iter()
				.flat_map(|view| children.iter_descendants(view))
				.filter_map(|entity| elements.get(entity).ok())
				.filter(|view| view.tag() == "button")
				.map(|view| view.entity)
				.collect()
		})
	}

	/// Click `button`.
	fn click(app: &mut App, button: Entity) {
		app.world_mut()
			.entity_mut(button)
			.trigger(PointerUp::new(button));
		app.update();
	}

	/// The composer's input's value.
	fn composer_text(app: &mut App) -> String {
		let input = element_by_tag(app, "input").unwrap();
		app.world()
			.get::<Value>(input)
			.and_then(|value| value.as_str().ok().map(String::from))
			.unwrap_or_default()
	}

	/// A page built again while a post of it is being edited goes on editing
	/// that post, rather than sending its text as another.
	#[beet_core::test]
	async fn a_reloaded_composer_goes_on_editing() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(48, 20),
			(Thread::default(), children![Actor::PERSON]),
		)
		.await;
		drive_until(&mut app, surface, "Send");
		submit(&mut app, "helo");
		drive_until(&mut app, surface, "delete");
		let edit = row_buttons(&mut app)[0];
		click(&mut app, edit);
		let post = |app: &mut App| {
			app.world_mut()
				.query::<(Entity, &EditingPost)>()
				.iter(app.world())
				.map(|(form, editing)| (form, *editing))
				.collect::<Vec<_>>()
		};
		let [(edited_in, editing)] = post(&mut app)[..] else {
			panic!("no post is being edited");
		};
		let again = app
			.world_mut()
			.spawn((Element::new("main"), children![CreatePostForm::new(
				thread
			)]))
			.flush();
		let outgoing = app.world().get::<SurfaceRefs>(surface).unwrap().page();
		CarriedText::carry(app.world_mut(), outgoing, again);
		post(&mut app)
			.into_iter()
			.filter(|(form, _)| *form != edited_in)
			.map(|(_, editing)| editing)
			.collect::<Vec<_>>()
			.xpect_eq(vec![editing]);
	}

	/// The html of the page's one view.
	fn view_html(app: &mut App) -> String {
		let view = app
			.world_mut()
			.query_filtered::<Entity, With<ThreadView>>()
			.single(app.world())
			.unwrap();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				app.world_mut(),
				view,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// A message is drawn as markdown and drawn again as it streams, its
	/// markup the text it is, and a tool call and its output each fold to a
	/// line naming the tool, opened by a click.
	#[beet_core::test]
	async fn draws_markdown_and_folds_tool_calls() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(60, 30),
			(Thread::default(), children![Actor::PERSON, Actor::AGENT]),
		)
		.await;
		drive_until(&mut app, surface, "Send");
		let id = app.world().get::<Thread>(thread).unwrap().id();
		let upsert = |app: &mut App, post: LoadedPost| {
			app.world_mut()
				.get_mut::<ThreadRecords>(thread)
				.unwrap()
				.upsert_post(post);
		};
		let mut reply = AgentPost::new_text(
			ActorId::AGENT,
			id,
			"a **bol",
			PostStatus::InProgress,
		);
		upsert(&mut app, reply.clone());
		drive_until(&mut app, surface, "a **bol");
		reply.set_text("a **bold** Vec<String>\n\n- <script>x</script>");
		reply.set_status(PostStatus::Completed);
		upsert(&mut app, reply);
		drive_until(&mut app, surface, "a bold Vec<String>");
		let call = AgentPost::new_function_call(
			ActorId::AGENT,
			id,
			"read_file",
			"c1",
			"THE-ARGUMENTS",
			PostStatus::Completed,
		);
		let output = AgentPost::new_function_call_output(
			ActorId::AGENT,
			id,
			call.id(),
			"c1",
			"THE-OUTPUT",
			PostStatus::Completed,
		);
		upsert(&mut app, call);
		upsert(&mut app, output);
		drive_until(&mut app, surface, "read_file output")
			.xnot()
			.xpect_contains("THE-ARGUMENTS")
			.xnot()
			.xpect_contains("THE-OUTPUT");
		view_html(&mut app)
			.xpect_contains("<strong>bold</strong>")
			.xpect_contains("THE-ARGUMENTS")
			.xnot()
			.xpect_contains("<script>");

		let summary = element_by_tag(&mut app, "summary").unwrap();
		click(&mut app, summary);
		drive_until(&mut app, surface, "THE-ARGUMENTS")
			.xnot()
			.xpect_contains("THE-OUTPUT");
	}

	/// A choice offers its options as buttons, a click answers it as the
	/// composer's actor, and the row then says what was chosen, offering
	/// nothing more.
	#[beet_core::test]
	async fn a_click_answers_a_choice() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(60, 20),
			(Thread::default(), children![Actor::PERSON, Actor::AGENT]),
		)
		.await;
		drive_until(&mut app, surface, "Send");
		let id = app.world().get::<Thread>(thread).unwrap().id();
		let choice = Choice::new("Which?", [
			ChoiceOption::new("a", "Apples"),
			ChoiceOption::new("b", "Beets"),
		])
		.into_post(ActorId::AGENT, id, None)
		.unwrap();
		let asked = choice.id();
		app.world_mut()
			.get_mut::<ThreadRecords>(thread)
			.unwrap()
			.upsert_post(choice);
		drive_until(&mut app, surface, "Beets")
			.xpect_contains("asks: Which? ──");
		let buttons = row_buttons(&mut app);
		buttons.len().xpect_eq(2);
		click(&mut app, buttons[1]);
		drive_until(&mut app, surface, "User chose b")
			.xpect_contains("Which? [Apples | Beets]");
		row_buttons(&mut app).xpect_empty();
		app.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.chosen(asked)
			.xpect_eq(Some("b".into()));
	}

	/// A person's own posts carry `edit` and `delete` on the terminal, and
	/// nobody else's do. `edit` hands the text to the composer, whose submit
	/// edits the post and whose Escape leaves the edit; `delete` leaves a
	/// tombstone with no body. Neither change's log is a row of its own,
	/// and the records keep what was there.
	#[beet_core::test]
	async fn the_composer_edits_and_deletes_its_own_posts() {
		let (mut app, surface, thread) = serve_thread(
			UVec2::new(48, 20),
			(Thread::default(), children![Actor::PERSON, Actor::AGENT]),
		)
		.await;
		drive_until(&mut app, surface, "Send");
		let id = app.world().get::<Thread>(thread).unwrap().id();
		app.world_mut()
			.get_mut::<ThreadRecords>(thread)
			.unwrap()
			.upsert_post(AgentPost::new_text(
				ActorId::AGENT,
				id,
				"from the agent",
				PostStatus::Completed,
			));
		submit(&mut app, "helo");
		drive_until(&mut app, surface, "delete");
		// the person's post alone carries controls, the same `<button>`s in
		// the browser's dom
		let buttons = row_buttons(&mut app);
		buttons.len().xpect_eq(2);
		let view = app
			.world_mut()
			.query_filtered::<Entity, With<ThreadView>>()
			.single(app.world())
			.unwrap();
		let html = HtmlRenderer::new()
			.render(&mut RenderContext::new(
				app.world_mut(),
				view,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string();
		html.as_str()
			.xpect_contains(">edit</button>")
			.xpect_contains(">delete</button>");
		html.matches("</button>").count().xpect_eq(2);

		click(&mut app, buttons[0]);
		composer_text(&mut app).xpect_eq("helo");
		let input = element_by_tag(&mut app, "input").unwrap();
		app.world_mut()
			.entity_mut(input)
			.insert(Value::str("hello"));
		submit(&mut app, "hello");
		drive_until(&mut app, surface, "(edited)").xpect_contains("hello");
		// the composer empties once it hears the edit is made; `helo` is no
		// part of `hello`, so the original is then nowhere on screen
		app.update();
		composer_text(&mut app).xpect_eq("");
		surface_frame(&mut app, surface)
			.xnot()
			.xpect_contains("helo");

		// Escape leaves an edit, stopping nothing
		let buttons = row_buttons(&mut app);
		click(&mut app, buttons[0]);
		composer_text(&mut app).xpect_eq("hello");
		app.world_mut()
			.get_mut::<ChannelTerminal>(surface)
			.unwrap()
			.send_input(b"\x1b")
			.unwrap();
		for _ in 0..5 {
			app.update();
		}
		composer_text(&mut app).xpect_eq("");
		app.world_mut()
			.query::<&EditingPost>()
			.iter(app.world())
			.count()
			.xpect_eq(0);

		let buttons = row_buttons(&mut app);
		click(&mut app, buttons[1]);
		let frame = drive_until(&mut app, surface, "(deleted)");
		frame.as_str().xnot().xpect_contains("hello");
		frame.as_str().xpect_contains("from the agent");
		row_buttons(&mut app).xpect_empty();
		// the records keep it
		said(&app, thread).xpect_eq(vec![
			"from the agent".to_string(),
			"hello (Deleted)".to_string(),
		]);
	}

	/// A chat whose agent thinks until stopped: `Repeat[Sequence[person,
	/// agent]]`, the person having said `go`.
	fn thinking_chat() -> impl Bundle {
		(Thread::default(), Repeat::new(), children![(
			Sequence::new(),
			children![
				(Actor::PERSON, UserInput, children![PostText::new("go")]),
				(
					Actor::AGENT,
					MockPostStreamer::with_script([MockTurn::Hold(
						"thinking".into()
					)])
				),
			]
		)])
	}

	/// Stop the thinking chat with `stop`: the agent's post is closed as
	/// interrupted, the person's turn waits for their next post, and the agent
	/// answers that.
	async fn stops_the_thinking_chat(stop: impl FnOnce(&mut App, Entity)) {
		let (mut app, surface, thread) =
			serve_thread(UVec2::new(48, 16), thinking_chat()).await;
		run_thread(&mut app, thread);
		drive_until(&mut app, surface, "thinking");
		stop(&mut app, surface);
		for _ in 0..30 {
			app.update();
		}
		// the person's turn waits: nothing more is said
		said(&app, thread).xpect_eq(
			["go", "thinking (Interrupted)"].map(String::from).to_vec(),
		);
		submit(&mut app, "next");
		drive_until(&mut app, surface, "you said: next");
	}

	/// The composer's `Stop` button interrupts every actor of its thread.
	#[beet_core::test]
	async fn stop_button_interrupts_the_thread() {
		stops_the_thinking_chat(|app, _| {
			let stop = composer_button(app, "button");
			app.world_mut()
				.entity_mut(stop)
				.trigger(PointerUp::new(stop));
		})
		.await;
	}

	/// Escape in the composer's focused input interrupts every actor of its
	/// thread.
	#[beet_core::test]
	async fn escape_interrupts_the_thread() {
		stops_the_thinking_chat(|app, surface| {
			app.world_mut()
				.get_mut::<ChannelTerminal>(surface)
				.unwrap()
				.send_input(b"\x1b")
				.unwrap();
		})
		.await;
	}

	/// A navigator's first paint of a page holding a window already holds
	/// the thread's stored posts: the rows land with the page.
	#[beet_core::test]
	async fn the_first_paint_holds_the_stored_posts() {
		let (mut app, router, store) = page_test::pages().await;
		held_test::store_thread(&store, "people", &["from before"]).await;
		let surface = open_surface(&mut app, router, "ann", UVec2::new(48, 16));
		drive_until(&mut app, surface, "Send").xpect_contains("from before");
	}

	/// Two surfaces on one url each draw their own composer and see each
	/// other's posts, and the agent answers each post once.
	#[beet_core::test]
	async fn two_surfaces_sit_in_one_thread() {
		let (mut app, router, _) = page_test::pages().await;
		let size = UVec2::new(48, 16);
		let ann = open_surface(&mut app, router, "echo/rust", size);
		let bob = open_surface(&mut app, router, "echo/rust", size);
		drive_until(&mut app, ann, "Send");
		drive_until(&mut app, bob, "Send");
		let (ann_form, bob_form) =
			(composer_of(&mut app, ann), composer_of(&mut app, bob));
		(ann_form != bob_form).xpect_true();
		submit_on(&mut app, ann_form, "hi");
		drive_until(&mut app, bob, "you said: hi");
		submit_on(&mut app, bob_form, "there");
		drive_until(&mut app, ann, "you said: there");
		let canonical = held_test::canonical(app.world_mut());
		held_test::window_texts(app.world(), canonical)
			.into_iter()
			.filter(|text| text.starts_with("you said"))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"you said: hi".to_string(),
				"you said: there".to_string(),
			]);
	}

	/// PROBE 4. A post carrying raw control bytes (an ANSI escape, a delete)
	/// and a right-to-left override (the "Trojan Source" spoof) is laid into
	/// the terminal with those bytes dropped: when the owner opens the thread,
	/// no escape, delete or bidi character reaches the painted frame, so a
	/// guest cannot smuggle a terminal control sequence or reorder a line
	/// through what they posted. The visible text around them survives.
	#[beet_core::test]
	async fn a_posts_control_and_bidi_bytes_never_reach_the_terminal() {
		let (mut app, surface, _) = serve_thread(
			UVec2::new(56, 24),
			(Thread::default(), Sequence::new(), children![(
				Actor::PERSON,
				DocMeta::titled("Mallory"),
				children![
					// an ESC, an RTL override and a DEL, as a guest might paste
					// to repaint or reorder the owner's screen; kept short so
					// the stripped text stays on one line
					PostText::new("GUARD\u{1b}\u{202e}\u{7f}WORD")
				],
			),]),
		)
		.await;
		ThreadRecords::reduce_now(app.world_mut());
		// the dangerous bytes are gone, so the text collapses to `GUARDWORD`;
		// seeing it proves the post was laid into the terminal
		let frame = drive_until(&mut app, surface, "GUARDWORD");
		// none of the dangerous bytes survived into a cell
		frame.contains('\u{1b}').xpect_false(); // escape
		frame.contains('\u{7f}').xpect_false(); // delete
		frame.contains('\u{202e}').xpect_false(); // right-to-left override
		// yet the surrounding, inert text is still there
		frame.as_str().xpect_contains("GUARD");
	}
}
