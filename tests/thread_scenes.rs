//! Each thread example's `.bsx` author scene parses + reduces into the expected
//! `ThreadRecords` + behavior, guarding the shipped scenes against drift. A
//! streamer reads its key when a request is made, so the agent scenes build with
//! none; no network is touched (reduction only).
beet::test_main!();

use beet::prelude::*;

/// A stand-in for `tool_call`'s inline tool, so `{AgentChoiceAction}` resolves
/// when reducing its scene here (the example defines an identically-shaped one).
#[action(exchange, pure)]
#[derive(Component, Reflect)]
#[reflect(Component)]
fn AgentChoiceAction(cx: ActionContext<ChoiceInput>) -> String {
	cx.catchphrase.clone()
}
#[derive(Reflect, serde::Serialize, serde::Deserialize)]
struct ChoiceInput {
	/// a line of dialog
	catchphrase: String,
}

/// Parse, spawn and reduce a scene held inert, returning the reduced `App`:
/// its agents name real providers, which the scene's own start would call.
async fn reduce(source: &str) -> App { reduce_in(source, None).await }

/// As [`reduce`], or, given the package `package`, live beneath it, compiled
/// and linked so its documents bind: such a scene's agents are mocks.
async fn reduce_in(source: &str, package: Option<BlobStore>) -> App {
	let mut app = App::new();
	app.add_plugins(MinimalPlugins)
		.install_types::<(
			ThreadPlugin,
			// registers `{UserInput}` and the `CreatePostForm` template so the
			// interactive chat scenes resolve
			ThreadUiPlugin,
			// resolves each scene's `<RequireCfg cfg=".."/>` tag
			CrateCheckPlugin,
		)>()
		.register_type::<AgentChoiceAction>();
	app.world_mut().spawn(cli_registration());
	AsyncRunner::settle_async_tasks(app.world_mut()).await;
	// compiled and linked, and the scene built beneath it, so a document it
	// names binds to its scene
	let root = match package {
		Some(package) => {
			let source = package.clone();
			let linked = app
				.world_mut()
				.run_async_local_then(async move |world| {
					LinkedPackage::compile_documents(&world, &source).await
				})
				.await
				.unwrap();
			app.world_mut()
				.spawn((PackageFiles::new(package.clone()), package, linked))
				.id()
				.xmap(Some)
		}
		None => None,
	};
	match root {
		Some(root) => {
			let scene = BsxParser::body(app.world(), source).unwrap();
			app.world_mut()
				.spawn(ChildOf(root))
				.insert_template(scene)
				.unwrap();
		}
		None => {
			BsxParser::spawn_checked(app.world_mut(), source).unwrap();
		}
	}
	ThreadRecords::reduce_now(app.world_mut());
	app.world_mut().flush();
	app
}

/// A stand-in for the `beet` binary the scenes check against, declaring the cli
/// feature names they name.
///
/// Hand-built rather than `crate_registration!`, whose `cfg!` reads the *calling*
/// crate: `tui`/`ssh` are beet-cli features forwarding to this crate's
/// `tui_server`/`ssh_tui`, which this test is gated on, so the declaration holds.
/// `extra` supplies `tool_call`'s inline tool, stubbed here.
fn cli_registration() -> CrateRegistration {
	["thread", "tui", "ssh", "extra"]
		.into_iter()
		.fold(
			CrateRegistration::new(
				"beet",
				Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
			),
			CrateRegistration::with_feature,
		)
		.with_skip_prefix()
}

/// No `<RequireCfg>` failed: its observer reports a missing feature by writing
/// `AppExit::error()`, which nothing else here reads, so an undeclared
/// requirement would otherwise pass silently.
fn assert_crate_check_passed(app: &mut App) {
	app.world_mut()
		.run_system_once(|mut exits: MessageReader<AppExit>| {
			exits.read().count()
		})
		.unwrap()
		.xpect_eq(0);
}

/// Every scene declares the same served shape: a root carrying the local TUI
/// server (default-booting) plus the two opt-in ones, a `PageShell`-wrapped
/// router, one `PrefabPage` route, so each surface has its own of the page, and a
/// `ThreadView` whose `$entity:thread` reference resolved to the scene's own thread. Asserted per scene, since an unresolved
/// tag would otherwise reduce to a thread that renders nowhere.
fn assert_served_shape(app: &mut App) {
	let world = app.world_mut();
	// the local terminal boots by default, http and ssh only when named
	world
		.query_once::<&TuiServer>()
		.into_iter()
		.map(|server| server.default_boot)
		.collect::<Vec<_>>()
		.xpect_eq(vec![true]);
	world
		.query_once::<&HttpServer>()
		.into_iter()
		.map(|server| server.default_boot)
		.collect::<Vec<_>>()
		.xpect_eq(vec![false]);
	world
		.query_once::<&SshTuiServer>()
		.into_iter()
		.map(|server| server.default_boot)
		.collect::<Vec<_>>()
		.xpect_eq(vec![false]);
	// one layout-wrapped router serving one page
	world
		.query_filtered_once::<Entity, (With<Router>, With<Layout>)>()
		.len()
		.xpect_eq(1);
	world
		.query_filtered_once::<Entity, With<PrefabPage>>()
		.len()
		.xpect_eq(1);
	// the view's `$entity:thread` reference resolved to the scene's thread
	let thread = world
		.query_filtered_once::<Entity, With<Thread>>()
		.into_iter()
		.next()
		.unwrap();
	let views = world
		.query_filtered_once::<&ThreadRef, (With<ThreadView>, Allow<Held>)>()
		.into_iter()
		.map(|thread_ref| thread_ref.thread())
		.collect::<Vec<_>>();
	views.xpect_eq(vec![thread]);
}

/// The reduced thread's `(actor count, seed-post count)`, its joins aside. An
/// error counts: only a scene calling its provider while it loads posts one.
fn record_counts(app: &mut App) -> (usize, usize) {
	let mut threads = app.world_mut().query_filtered::<Entity, With<Thread>>();
	let thread = threads.iter(app.world()).next().unwrap();
	let records = app.world().get::<ThreadRecords>(thread).unwrap();
	(records.actors().len(), records.content_posts().count())
}

/// `source`, what it keeps beneath `target` kept in `dir` instead.
fn kept_in(source: &str, dir: &TempDir) -> String {
	source.contains("path=\"target/").xpect_true();
	source.replace("path=\"target/", &format!("path=\"{}/", dir.path()))
}

/// Enter every thread mounting a store, in the folder its example declares,
/// as its start would: a mounted thread reduces once its entry knows whether
/// it creates its thread.
async fn enter_mounted(app: &mut App) {
	let threads = app
		.world_mut()
		.query_filtered_once::<Entity, With<MountThreadStore>>()
		.into_iter()
		.collect::<Vec<_>>();
	for thread in &threads {
		// a scene reduced with no package has no documents of one
		app.world_mut()
			.entity_mut(*thread)
			.insert(DocStore::new(TableDocStore::temp()));
	}
	app.world_mut()
		.run_async_local_then(async move |world: AsyncWorld| -> Result {
			for thread in threads {
				Thread::enter(world.clone(), thread, default()).await?;
			}
			Ok(())
		})
		.await
		.unwrap();
}

/// The kinds of every actor in the reduced records, so a scene's `kind="..."`
/// attributes are verified to resolve (not silently default to `Agent`).
fn actor_kinds(app: &mut App) -> Vec<ActorRole> {
	let mut threads = app.world_mut().query_filtered::<Entity, With<Thread>>();
	let thread = threads.iter(app.world()).next().unwrap();
	let records = app.world().get::<ThreadRecords>(thread).unwrap();
	records.actors().iter().map(|actor| actor.role()).collect()
}

/// Count of reduced agents: an `ActorRef` carrying a model streamer.
fn agent_count(app: &mut App) -> usize {
	let mut agents = app
		.world_mut()
		.query_filtered::<Entity, (With<ActorRef>, With<O11sStreamer>)>();
	agents.iter(app.world()).count()
}

/// Count of tools the reduced agents hold, each agent's the routes of the
/// `<Router>` beneath it.
fn tool_count(app: &mut App) -> usize {
	app.world_mut()
		.with_state::<(Query<Entity, With<ActorRef>>, ThreadQuery), _>(
			|(agents, query)| {
				agents
					.iter()
					.map(|agent| query.tools(agent).unwrap().len())
					.sum()
			},
		)
}

#[beet::test]
async fn chat_scene_reduces() {
	let mut app = reduce(include_str!("../examples/thread/chat.bsx")).await;
	assert_crate_check_passed(&mut app);
	assert_served_shape(&mut app);
	record_counts(&mut app).xpect_eq((3, 1));
	agent_count(&mut app).xpect_eq(1);
	// the `kind="System"` / `kind="User"` attributes resolve, rather than
	// silently defaulting to `Agent`
	let kinds = actor_kinds(&mut app);
	kinds.contains(&ActorRole::User).xpect_true();
	kinds.contains(&ActorRole::System).xpect_true();
}

#[beet::test]
async fn multi_agent_scene_reduces() {
	let mut app =
		reduce(include_str!("../examples/thread/multi_agent.bsx")).await;
	assert_crate_check_passed(&mut app);
	assert_served_shape(&mut app);
	record_counts(&mut app).xpect_eq((3, 1));
	// two differently-instructed agents reduce side by side
	agent_count(&mut app).xpect_eq(2);
}

#[beet::test]
async fn tool_call_scene_reduces() {
	let mut app =
		reduce(include_str!("../examples/thread/tool_call.bsx")).await;
	assert_crate_check_passed(&mut app);
	assert_served_shape(&mut app);
	record_counts(&mut app).xpect_eq((2, 1));
	agent_count(&mut app).xpect_eq(1);
	// the inline `{AgentChoiceAction}` reduced to a routed tool
	tool_count(&mut app).xpect_eq(1);
}

/// One agent's document at work in two threads at once: each hears its own
/// thread and nothing of the other, over a seed both read from one file.
#[beet::test]
async fn two_caves_share_an_agent_and_no_context() {
	let package = BlobStore::temp();
	for (path, source) in [
		(
			"actors/warrior.bsx",
			include_str!("../examples/thread/actors/warrior.bsx").replace(
				r#"ModelStreamer{provider:OpenAi, instructions:"You are a fearless warrior, more so of beets than of anything else."}"#,
				"MockPostStreamer",
			),
		),
		(
			"seeds/roleplay.md",
			include_str!("../examples/thread/seeds/roleplay.md").to_string(),
		),
	] {
		package
			.insert(&FwdPath::new(path).unwrap(), source)
			.await
			.unwrap();
	}
	let mut app = reduce_in(
		include_str!("../examples/thread/two_caves.bsx"),
		Some(package),
	)
	.await;
	assert_crate_check_passed(&mut app);
	// the entry's start runs both for two turns, a mock calling the agent's
	// tool on each: the two seeds, then each call and its output
	app_ext::update_until(&mut app, |world| {
		let threads = world.query_once::<&ThreadRecords>();
		threads.len() == 2
			&& threads
				.into_iter()
				.all(|records| records.content_posts().count() == 6)
	})
	.await
	.xpect_true();
	let warrior = actor_id!("/actors/warrior.bsx");
	for (name, own, other) in [
		("cave", "red beet", "turnips"),
		("cellar", "turnips", "red beet"),
	] {
		let threads = app.world_mut().query_once::<(&Thread, &ThreadRecords)>();
		let (_, records) = threads
			.into_iter()
			.find(|(thread, _)| thread.name() == name)
			.unwrap();
		records
			.actor(&warrior)
			.unwrap()
			.name()
			.xpect_eq("Fearless Warrior");
		let shown = records.shown(..);
		records
			.model_posts(&shown, &warrior, None)
			.into_iter()
			.map(|item| match item {
				ModelPost::Note(note) => note,
				ModelPost::Post(view) => view.post.to_string(),
				ModelPost::Call { call, .. } => call.post.to_string(),
			})
			.collect::<Vec<_>>()
			.join("\n")
			.as_str()
			.xpect_starts_with("This is a tool call test.")
			.xpect_contains(own)
			.xpect_contains("catchphrase")
			.xnot()
			.xpect_contains(other);
	}
	// each copy holds the agent's own tool
	tool_count(&mut app).xpect_eq(2);
}

#[beet::test]
async fn self_evolving_scene_reduces() {
	let mut app =
		reduce(include_str!("../examples/thread/self_evolving.bsx")).await;
	assert_crate_check_passed(&mut app);
	assert_served_shape(&mut app);
	record_counts(&mut app).xpect_eq((2, 1));
	agent_count(&mut app).xpect_eq(1);
	// the `<StoreToolset/>` reduced to the five blob tools
	tool_count(&mut app).xpect_eq(5);
}

#[beet::test]
async fn coding_agent_scene_reduces() {
	let mut app =
		reduce(include_str!("../examples/thread/coding_agent.bsx")).await;
	assert_crate_check_passed(&mut app);
	assert_served_shape(&mut app);
	record_counts(&mut app).xpect_eq((2, 1));
	agent_count(&mut app).xpect_eq(1);
	tool_count(&mut app).xpect_eq(5);
}

#[beet::test]
async fn persistent_chat_scene_reduces() {
	let dir = TempDir::new().unwrap();
	let mut app = reduce(&kept_in(
		include_str!("../examples/thread/persistent_chat.bsx"),
		&dir,
	))
	.await;
	enter_mounted(&mut app).await;
	assert_crate_check_passed(&mut app);
	assert_served_shape(&mut app);
	record_counts(&mut app).xpect_eq((3, 1));
	agent_count(&mut app).xpect_eq(1);
	let kinds = actor_kinds(&mut app);
	kinds.contains(&ActorRole::User).xpect_true();
	kinds.contains(&ActorRole::System).xpect_true();
}

/// The page routes a scene declares, each its path, mount and hold: a page
/// per request whose `<template>` holds a [`PageWindow`].
fn page_routes(
	app: &mut App,
) -> Vec<(String, MountThreadStore, Option<HoldThread>)> {
	let mut routes = app
		.world_mut()
		.query_filtered_once::<(
			&PathPattern,
			&MountThreadStore,
			Option<&HoldThread>,
		), With<PrefabPage>>()
		.into_iter()
		.map(|(pattern, mount, hold)| {
			(pattern.to_string(), mount.clone(), hold.cloned())
		})
		.collect::<Vec<_>>();
	routes.sort_by(|left, right| left.0.cmp(&right.0));
	routes
}

/// The entities of the `<template>`s a scene's routes hold, of type `T`.
fn held<T: Component>(app: &mut App) -> Vec<Entity> {
	app.world_mut()
		.query_filtered_once::<Entity, (With<T>, Allow<Held>)>()
		.to_vec()
}

/// Two page routes on one folder, each page's window declaring its own
/// person and its composer posting as them, with no behavior anywhere.
#[beet::test]
async fn group_chat_scene_serves_two_pages() {
	let mut app =
		reduce(include_str!("../examples/thread/group_chat.bsx")).await;
	assert_crate_check_passed(&mut app);
	page_routes(&mut app)
		.into_iter()
		.map(|(path, mount, hold)| {
			(path, mount.path.to_string(), hold.is_some())
		})
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			("".to_string(), "threads".to_string(), false),
			("guest".to_string(), "threads".to_string(), false),
		]);
	held::<PageWindow>(&mut app).len().xpect_eq(2);
	// people alone: no actor takes a turn, and nothing runs the thread
	app.world_mut()
		.query_filtered_once::<Entity, (With<Actor>, With<ActionMeta>, Allow<Held>)>(
		)
		.len()
		.xpect_eq(0);
	held::<Actor>(&mut app).len().xpect_eq(2);
	held::<RunThread>(&mut app).xpect_empty();
	app.world_mut()
		.query_filtered_once::<&CreatePostForm, Allow<Held>>()
		.into_iter()
		.filter_map(|form| form.actor.as_ref().map(ActorId::to_string))
		.collect::<HashSet<_>>()
		.xpect_eq(
			["ann", "bob"]
				.map(String::from)
				.into_iter()
				.collect::<HashSet<_>>(),
		);
}

/// One page route per topic holding its behavior, whose template's agent is
/// guarded by `<LastWord/>`.
#[beet::test]
async fn held_chat_scene_holds_its_behavior() {
	let mut app =
		reduce(include_str!("../examples/thread/held_chat.bsx")).await;
	assert_crate_check_passed(&mut app);
	let routes = page_routes(&mut app);
	routes.len().xpect_eq(1);
	let (path, mount, hold) = &routes[0];
	path.as_str().xpect_eq("chat/:topic");
	mount.path.as_str().xpect_eq("threads/{topic}");
	match &hold.as_ref().unwrap().source {
		TemplateSource::Document(document) => {
			document.as_str().xpect_eq("templates/HeldChat.bsx")
		}
		TemplateSource::Template(name) => panic!("a template, `{name}`"),
	};
	held::<PageWindow>(&mut app).len().xpect_eq(1);
	let mut app =
		reduce(include_str!("../examples/thread/templates/HeldChat.bsx")).await;
	agent_count(&mut app).xpect_eq(1);
	app.world_mut().query_once::<&LastWord>().len().xpect_eq(1);
	app.world_mut()
		.query_filtered_once::<Entity, With<Thread>>()
		.len()
		.xpect_eq(1);
}

/// An ACP server holding a behavior per session, whose agent asks
/// permission before each tool call.
#[beet::test]
async fn acp_agent_scene_serves_its_held_thread() {
	let mut app =
		reduce(include_str!("../examples/thread/acp_agent.bsx")).await;
	assert_crate_check_passed(&mut app);
	let (mount, hold) = app
		.world_mut()
		.query_filtered_once::<(&MountThreadStore, &HoldThread), With<AcpServer>>(
		)
		.into_iter()
		.map(|(mount, hold)| (mount.clone(), hold.clone()))
		.next()
		.unwrap();
	mount.path.as_str().xpect_eq("sessions");
	match &hold.source {
		TemplateSource::Document(document) => {
			document.as_str().xpect_eq("templates/AcpAgent.bsx")
		}
		TemplateSource::Template(name) => panic!("a template, `{name}`"),
	};
	let mut app =
		reduce(include_str!("../examples/thread/templates/AcpAgent.bsx")).await;
	agent_count(&mut app).xpect_eq(1);
	app.world_mut()
		.query_once::<&AskPermission>()
		.len()
		.xpect_eq(1);
}

#[beet::test]
async fn by_the_way_scene_reduces() {
	let mut app =
		reduce(include_str!("../examples/thread/by_the_way.bsx")).await;
	assert_crate_check_passed(&mut app);
	app.world_mut()
		.query_filtered_once::<Entity, (With<ActorRef>, With<InterruptOnPost>)>(
		)
		.len()
		.xpect_eq(1);
	record_counts(&mut app).xpect_eq((3, 1));
	agent_count(&mut app).xpect_eq(1);
	// the `<RouteTool/>` resolved the surrounding `survey` route
	tool_count(&mut app).xpect_eq(1);
}

/// The function example's route names the template beside it, whose agent's
/// one tool is a route.
#[beet::test]
async fn function_scene_declares_its_route() {
	let mut app = reduce(include_str!("../examples/thread/function.bsx")).await;
	assert_crate_check_passed(&mut app);
	let routes = app.world_mut().query_once::<&ThreadRoute>();
	routes.len().xpect_eq(1);
	match &routes[0].source {
		TemplateSource::Document(document) => {
			document.as_str().xpect_eq("templates/ReviewThread.bsx")
		}
		TemplateSource::Template(name) => panic!("a template, `{name}`"),
	};
	routes[0].message.is_some().xpect_true();
	let mut app = reduce(include_str!(
		"../examples/thread/templates/ReviewThread.bsx"
	))
	.await;
	agent_count(&mut app).xpect_eq(0);
	app.world_mut()
		.query_once::<&RouteToolCall>()
		.len()
		.xpect_eq(1);
}

/// The long chat compacts on the mock: its agent's context past `at` is
/// summarised by the thread its compactor template builds, from the package,
/// whose compactor reads posts before it answers, and the summary stands in
/// for the posts it covers in the agent's context.
#[beet::test]
async fn long_chat_compacts_on_the_mock() {
	let mock = |source: &str| {
		source
			.replace(
				"ModelStreamer{provider:OpenAi, size:Large}",
				"MockPostStreamer{custom_response:\"ok\"}",
			)
			.replace(
				"ModelStreamer{provider:OpenAi, size:Small}",
				r#"MockPostStreamer{script:[Call{tool:"read-posts", arguments:{from:"2222222222222", count:2}}, Text("THE-SUMMARY")]}"#,
			)
	};
	let package = BlobStore::temp();
	package
		.insert(
			&fwd_path!("templates/Compactor.bsx"),
			mock(include_str!("../examples/thread/templates/Compactor.bsx")),
		)
		.await
		.unwrap();
	let dir = TempDir::new().unwrap();
	let mut app = reduce_in(
		&kept_in(
			&mock(include_str!("../examples/thread/long_chat.bsx")),
			&dir,
		),
		Some(package),
	)
	.await;
	// live, so its own start enters it and takes the agent's first turn
	app_ext::update_until(&mut app, |world| {
		world
			.query_once::<&ThreadRecords>()
			.iter()
			.any(|records| records.content_posts().count() == 2)
	})
	.await
	.xpect_true();
	assert_crate_check_passed(&mut app);
	let window = app
		.world_mut()
		.query_filtered_once::<Entity, With<ThreadRecords>>()[0];
	// a person says enough for the agent's context to pass `at`, the scene
	// taking the agent's turn each time
	for turn in 0..12 {
		let mut entity = app.world_mut().entity_mut(window);
		let thread = entity.get::<Thread>().unwrap().id();
		entity.get_mut::<ThreadRecords>().unwrap().upsert_post(
			AgentPost::new_text(
				actor_id!("user"),
				thread,
				format!("TURN-{turn} {}", "a long thought ".repeat(60)),
				PostStatus::Completed,
			),
		);
		app_ext::update_until(&mut app, |world| {
			world
				.get::<ThreadRecords>(window)
				.unwrap()
				.last_word()
				.is_some_and(|post| {
					post.author() == &actor_id!("agent")
						&& post.status() == PostStatus::Completed
				})
		})
		.await
		.xpect_true();
	}
	// only the conversation is left: each compaction thread despawned, a
	// later turn's compaction settled first, since it runs on past the turn
	// that started it
	app_ext::update_until(&mut app, |world| {
		world
			.query_filtered::<(), With<Thread>>()
			.iter(world)
			.count() == 1
	})
	.await
	.xpect_true();
	let records = app.world().get::<ThreadRecords>(window).unwrap();
	let compaction = records.compaction(&actor_id!("agent")).unwrap().clone();
	compaction
		.content::<Compaction>()
		.unwrap()
		.text
		.xpect_eq("THE-SUMMARY");
	let shown = records.shown(..);
	let read = records
		.model_posts(&shown, &actor_id!("agent"), None)
		.into_iter()
		.map(|item| match item {
			ModelPost::Note(note) => note,
			ModelPost::Post(view) => view.post.to_string(),
			ModelPost::Call { call, .. } => call.post.to_string(),
		})
		.collect::<Vec<_>>()
		.join("\n");
	read.as_str()
		.xpect_contains("THE-SUMMARY")
		.xpect_contains("patient tutor")
		.xnot()
		.xpect_contains("TURN-0 ")
		.xpect_contains("TURN-11 ");
	// and the conversation parked on the person counts idle, waiting on a
	// person being no work, nor a caller waiting on that wait: the served
	// `TuiServer`, a listener, is all that is left in flight
	app_ext::update_until(&mut app, |world| {
		world.resource::<AsyncSpawner>().in_flight() == 1
	})
	.await
	.xpect_true();
}
