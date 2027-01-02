//! [`SessionList`], every session of the factory with its state, and
//! [`SessionWindow`], the list beside the session chosen.
use crate::prelude::*;
use beet_net::prelude::PageReaderQuery;
use beet_router::prelude::*;
use beet_ui::prelude::*;
use std::path::Path;

/// A window over the factory's sessions: the [`SessionList`] beside the
/// session chosen, whose thread, decisions and composer are its slot. The
/// one entry serves it to this machine's terminal and as a page:
///
/// ```bsx
/// <SqliteStore bx:ref="sessions" path="sessions.db"/>
/// <DocFolder path="sessions" store=$entity:sessions partition="Child"/>
/// <ServerIslands/>
/// <Route path="answer" {AnswerReview}/>
/// <Route path="sessions" {PrefabPage}>
///     <template><SessionWindow/></template>
/// </Route>
/// <Route path="sessions/:runner/:plan" {(PrefabPage, MountThreadStore{path:"sessions/{runner}/{plan}"}, ThreadTabs)}>
///     <template>
///         <SessionWindow>
///             <Thread bx:ref="session" {PageWindow}/>
///             <ThreadView {ThreadRef($entity:session)}/>
///             <ServerIsland name="decisions"><SessionDecisions/></ServerIsland>
///             <CreatePostForm {ThreadRef($entity:session)}/>
///         </SessionWindow>
///     </template>
/// </Route>
/// ```
///
/// Its routes sit in the runtime holding the sessions ([`RunnerSessions`]),
/// under the store it keeps their threads in, so the thread beside the list
/// is the one the harness is speaking in. A browser's tab takes part in the
/// thread ([`ThreadTabs`]) and answers its decisions ([`AnswerReview`]) for
/// the operator alone, signed in by the [`OperatorLogin`] on the router
/// above, since a session acts as them. The list and the decisions are theirs
/// alone too, and the thread is read by whom its folder says
/// ([`DocFolder::read`](beet_net::prelude::DocFolder::read)).
///
/// The list, and the decisions as authored above, are each a
/// [`ServerIsland`], since a tab runs neither: its own entry places an empty
/// one of the same name, which the server fills as the page loads, and again
/// on the next load. `examples/thread/factory_sessions.bsx` is the whole of
/// both entries.
#[template]
pub fn SessionWindow() -> impl Bundle {
	rsx! {
		<div {Classes::new([SESSIONS])}>
			<nav {Classes::new([SESSION_LIST])}>
				<ServerIsland name="sessions" content={|| rsx! { <SessionList/> }}/>
			</nav>
			<div {Classes::new([SESSION_PANE])}><slot/></div>
		</div>
	}
}

/// Every session of the factory: those this runtime holds
/// ([`RunnerSession`]), each linking its window at `/sessions/<runner>/<plan>`
/// with its state as it changes, then every other started plan's, with the
/// state its machine or the cloud last reported ([`LiveStates`]), else the one
/// its machine last synced. Another machine's is opened there, and the cloud's
/// links its own page.
///
/// ```bsx
/// <SessionList/>
/// ```
///
/// Drawn as its page is requested, the page's own session marked current. A
/// list on a surface keeps itself current. One rendered once shows what was
/// last fetched.
///
/// A page that cannot list them, ie in a runtime with no [`RunnerSessions`],
/// fails.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(SessionList::on_add))]
pub struct SessionList;

impl SessionList {
	fn on_add(entity: &mut EntityCommands) {
		entity.insert(rsx! { <div/> });
		entity.queue(|entity: EntityWorldMut| {
			Self::draw_requested(entity, Self::draw)
		});
	}

	/// Draw the list on a page `cx` asked for.
	fn draw(world: &mut World, entity: Entity, cx: &RequestContext) -> Result {
		let list = DrawnSessions {
			current: cx.current_path().with_leading_slash().into(),
			drawn: world
				.with_state::<SessionListing, _>(|listing| listing.read())?,
		};
		let mut entity = world.entity_mut(entity);
		entity.with_child(list.view());
		if cx.surface().is_some() {
			entity.insert(list);
		}
		Ok(())
	}

	/// `draw` what `entity` shows of the request its page is built for, where
	/// whoever it is for runs this process, a line saying so else. A page
	/// is a clone of a template built once and outside any request, where
	/// there is nothing to draw. An error fails the page.
	pub(crate) fn draw_requested(
		entity: EntityWorldMut,
		draw: impl FnOnce(&mut World, Entity, &RequestContext) -> Result,
	) {
		let Some(cx) = entity
			.world()
			.resource::<RequestContextStack>()
			.try_current()
			.cloned()
		else {
			return;
		};
		let id = entity.id();
		let world = entity.into_world_mut();
		let caller = world.with_state::<PageReaderQuery, _>(|pages| {
			pages.caller(cx.content())
		});
		if caller != Caller::Package {
			world
				.entity_mut(id)
				.with_child(rsx! { <p>"No session here is open to you."</p> });
			return;
		}
		if let Err(err) = draw(world, id, &cx) {
			world
				.entity_mut(cx.content())
				.insert(TemplateError::new(CloneError::new(err)));
		}
	}
}

/// One session as a [`SessionList`] shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedSession {
	/// The plan it works.
	pub plan: SmolStr,
	/// The runner it works in, ie `r3`.
	pub runner: SmolStr,
	/// Where it stands, `None` where nothing has said, neither the service
	/// holding it nor the hooks of an editor's or a cloud session
	/// ([`LiveStates`]).
	pub state: Option<SessionState>,
	/// The machine holding it, `None` for this runtime.
	pub machine: Option<SmolStr>,
	/// What another machine or the cloud last reported of it.
	pub live: Option<LiveState>,
}

impl ListedSession {
	/// The site-rooted url of the window of the session of `plan` in `runner`.
	pub(crate) fn window_url(runner: &str, plan: &str) -> String {
		format!("/sessions/{runner}/{plan}")
	}

	/// The window of the session, or a cloud session's own page, `None` where
	/// another machine holds it.
	pub fn href(&self) -> Option<String> {
		match &self.machine {
			None => Self::window_url(&self.runner, &self.plan).xsome(),
			Some(_) => self.live.as_ref()?.page()?.to_string().xsome(),
		}
	}

	/// Where it runs and how it stands, ie `r3, running` or
	/// `r4 on silver-fox, waiting`.
	pub fn describe(&self) -> String {
		let place = match &self.machine {
			Some(machine) => format!("{} on {machine}", self.runner),
			None => self.runner.to_string(),
		};
		match (&self.live, self.state) {
			(Some(live), _) => format!("{place}, {}", live.describe()),
			(None, Some(state)) => format!("{place}, {}", state.as_str()),
			(None, None) => place,
		}
	}

	/// The session of the started plan at `folder`: its [`Goal`]'s runner,
	/// and the state that runner last reported among `live`, else the one
	/// synced beside the plan ([`SESSION_FILE`]) where that is this
	/// assignment's. `None` where no runner has the plan, or its goal does not
	/// read.
	fn elsewhere(
		folder: &Path,
		goals: &GoalReader,
		live: &LiveStates,
	) -> Option<Self> {
		let index = fs_ext::read_to_string(folder.join("index.md")).ok()?;
		let goal = goals.read(&index).ok()?;
		let (runner, machine) = (goal.runner?, goal.machine?);
		let assigned = format!("{runner} on {machine}");
		let plan = folder.file_name()?.to_string_lossy();
		let live = live.of(&runner, &machine, &plan).cloned();
		let synced = fs_ext::read_to_string(folder.join(SESSION_FILE))
			.ok()
			.and_then(|text| {
				let (state, place) =
					text.trim().strip_prefix("State: ")?.split_once(", ")?;
				(place == assigned).then(|| SessionState::parse(state))?
			});
		Self {
			plan: plan.into(),
			runner,
			state: live.as_ref().and_then(LiveState::state).or(synced),
			machine: Some(machine),
			live,
		}
		.xsome()
	}
}

/// Every session of the factory, those held here read from the world and
/// every other from the factory's files and [`LiveStates`].
#[derive(SystemParam)]
pub struct SessionListing<'w, 's> {
	services: Query<'w, 's, &'static RunnerSessions>,
	live: Query<'w, 's, &'static LiveStates>,
	sessions: Query<'w, 's, (&'static RunnerSession, &'static SessionState)>,
	goals: Local<'s, GoalReader>,
}

impl SessionListing<'_, '_> {
	/// The sessions held here in runner order, then every other by plan.
	///
	/// ## Errors
	///
	/// Errors when the runtime declares no [`RunnerSessions`], whose factory
	/// it reads.
	pub fn read(&self) -> Result<Vec<ListedSession>> {
		let factory = RunnerSessions::factory_of(&self.services)?;
		let mut listed = self
			.sessions
			.iter()
			.map(|(session, state)| ListedSession {
				plan: session.plan.clone(),
				runner: session.runner.clone(),
				state: Some(*state),
				machine: None,
				live: None,
			})
			.collect::<Vec<_>>();
		listed.sort_by_key(|session| {
			Runner::number(Path::new(session.runner.as_str()))
		});
		let nothing = LiveStates::default();
		let live = self.live.iter().next().unwrap_or(&nothing);
		let mut elsewhere = ReadDir::dirs(factory.join("plans/started"))
			.unwrap_or_default()
			.iter()
			.filter_map(|folder| {
				ListedSession::elsewhere(folder, &self.goals, live)
			})
			.filter(|session| {
				!listed.iter().any(|held| held.plan == session.plan)
			})
			.collect::<Vec<_>>();
		elsewhere.sort_by(|left, right| left.plan.cmp(&right.plan));
		listed.extend(elsewhere);
		listed.xok()
	}
}

/// What a [`SessionList`] on a surface last drew, drawn again as a session's
/// state changes.
#[derive(Debug, Clone, Component)]
pub(crate) struct DrawnSessions {
	/// The path of the page it is on.
	current: SmolStr,
	/// The sessions last drawn.
	drawn: Vec<ListedSession>,
}

impl DrawnSessions {
	/// The list as rows, the page's own session marked current.
	fn view(&self) -> OnSpawn {
		if self.drawn.is_empty() {
			return OnSpawn::insert(rsx! { <p>"No session is held."</p> });
		}
		let rows = self
			.drawn
			.iter()
			.map(|session| {
				let plan = session.plan.clone();
				let state = SessionRow(session.plan.clone());
				let described = session.describe();
				let name = match session.href() {
					Some(href) => {
						let current = (href == self.current.as_str())
							.then_some("page");
						OnSpawn::insert(rsx! {
							<a {Attribute::bundle_option("aria-current", current)} href=href>{plan}</a>
						})
					}
					None => OnSpawn::insert(rsx! { <span>{plan}</span> }),
				};
				rsx! {
					<li>
						<div {name}/>
						<div>{(Value::new(described), state)}</div>
					</li>
				}
			})
			.collect::<Vec<_>>();
		OnSpawn::insert(rsx! { <ul>{rows}</ul> })
	}
}

/// The text saying how the session of the plan it names stands.
#[derive(Debug, Clone, Component)]
pub(crate) struct SessionRow(SmolStr);

/// Draw what changed in each live [`SessionList`]: a state's text alone where
/// the sessions are the same, so a reader's focus stays where it is.
pub(crate) fn refresh_session_lists(
	mut commands: Commands,
	listing: SessionListing,
	mut lists: Populated<(Entity, &mut DrawnSessions)>,
	children: Query<&Children>,
	mut rows: Query<(&SessionRow, &mut Value)>,
) -> Result {
	let sessions = listing.read()?;
	for (entity, mut list) in &mut lists {
		if list.drawn == sessions {
			continue;
		}
		let same = list.drawn.len() == sessions.len()
			&& list.drawn.iter().zip(&sessions).all(|(drawn, session)| {
				(&drawn.plan, drawn.href()) == (&session.plan, session.href())
			});
		list.drawn = sessions.clone();
		if !same {
			commands
				.entity(entity)
				.despawn_related::<Children>()
				.with_child(list.view());
			continue;
		}
		for row in children.iter_descendants(entity) {
			if let Ok((SessionRow(plan), mut text)) = rows.get_mut(row)
				&& let Some(session) =
					sessions.iter().find(|session| session.plan == *plan)
			{
				text.set_if_neq(Value::new(session.describe()));
			}
		}
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::session_test::*;
	use beet_action::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_thread::prelude::*;
	use beet_ui::prelude::*;
	use bevy::math::UVec2;
	use std::path::Path;

	/// The window's routes beside the service holding its sessions, as a
	/// factory's entry declares them.
	const ENTRY: &str = r#"
<Router {(Layout(Template("PageShell")), SweepDescendants)}>
	<ServerIslands/>
	<Route path="answer" {AnswerReview}/>
	<Route path="sessions" {PrefabPage}>
		<template><SessionWindow/></template>
	</Route>
	<Route path="sessions/:runner/:plan" {(PrefabPage, MountThreadStore{path:"sessions/{runner}/{plan}"}, ThreadTabs)}>
		<template>
			<SessionWindow>
				<Thread bx:ref="session" {PageWindow}/>
				<ThreadView {ThreadRef($entity:session)}/>
				<ServerIsland name="decisions"><SessionDecisions/></ServerIsland>
				<CreatePostForm {ThreadRef($entity:session)}/>
			</SessionWindow>
		</template>
	</Route>
</Router>
"#;

	/// Write a started plan `name` assigned to `runner`, with `files` beside
	/// its index.
	fn plan(factory: &Path, name: &str, runner: &str, files: &[(&str, &str)]) {
		let folder = factory.join("plans/started").join(name);
		let (runner, machine) = runner.split_once(" on ").unwrap();
		let index = format!(
			"+++\n[Goal]\nphase = \"1\"\nrunner = \"{runner}\"\nmachine = \"{machine}\"\n+++\n\n# A\n"
		);
		for (path, text) in
			files.iter().copied().chain([("index.md", index.as_str())])
		{
			let path = folder.join(path);
			fs_ext::create_dir_all(path.parent().unwrap()).unwrap();
			fs_ext::write(path, text).unwrap();
		}
	}

	/// The on-screen frame of `surface` once it holds `needle`.
	fn frame_with(app: &mut App, surface: Entity, needle: &str) -> String {
		frame_until(app, surface, needle, 10)
	}

	/// [`frame_with`], failing after `seconds`.
	fn frame_until(
		app: &mut App,
		surface: Entity,
		needle: &str,
		seconds: u64,
	) -> String {
		let frame = |world: &mut World| {
			world
				.get::<DoubleBuffer>(surface)
				.map(|buffer| buffer.front_buffer().render_plain())
				.unwrap_or_default()
		};
		let started = Instant::now();
		while started.elapsed() < Duration::from_secs(seconds) {
			app.update();
			if frame(app.world_mut()).contains(needle) {
				return frame(app.world_mut());
			}
			std::thread::sleep(Duration::from_millis(5));
		}
		panic!("never showed `{needle}`:\n{}", frame(app.world_mut()));
	}

	/// Click the first button `is` picks by its entity and label.
	fn click(app: &mut App, is: impl Fn(&World, Entity) -> bool) {
		let button = app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(app.world())
			.filter(|(_, element)| element.tag() == "button")
			.map(|(entity, _)| entity)
			.find(|entity| is(app.world(), *entity))
			.unwrap();
		let pointer = app.world_mut().spawn_empty().id();
		app.world_mut()
			.entity_mut(button)
			.trigger(PointerUp::new(pointer))
			.flush();
	}

	/// Whether `button` reads `label`.
	fn labeled(world: &World, button: Entity, label: &str) -> bool {
		world.get::<Children>(button).is_some_and(|children| {
			children.iter().any(|child| {
				world.get::<Value>(child) == Some(&Value::new(label))
			})
		})
	}

	/// Two sessions in two runners are listed with their states beside
	/// another machine's, the one opened shows its thread, and a decision of
	/// its review answered and submitted by clicks reaches its harness. A
	/// browser's page shows the same, its answer posted and back at the window.
	#[beet_core::test]
	async fn a_session_is_read_and_answered_from_its_window() {
		let (_temp, factory, runners) = factory();
		plan(&factory, "chat", "r3 on here", &[(
			"reviews/1-words/1-summary.md",
			"# S\n\n## Decisions\n\n1. **Which word?**\n\t- a) **Taken**: runner\n\t- b) session\n",
		)]);
		plan(&factory, "tools", "r4 on here", &[]);
		plan(&factory, "kiosk", "r9 on far", &[(
			"session.md",
			"State: waiting, r9 on far\n",
		)]);
		// assigned again since its state was synced
		plan(&factory, "moved", "r8 on far", &[(
			"session.md",
			"State: died, r2 on far\n",
		)]);
		fs_ext::create_dir_all(runners.join("r4/cache/factory")).unwrap();
		fs_ext::write(runners.join("r4/cache/factory/held"), "tools\n")
			.unwrap();

		// two machines' reports, one of them about a plan its runner has left,
		// and a cloud session's, each request of the script kept in a log
		plan(&factory, "roof", "r1 on far", &[]);
		plan(&factory, "pond", "c4 on cloud", &[]);
		let log = factory.join("live.log");
		let answer = factory.join("live.json");
		let report = |runner: &str, machine: &str, plan: &str, rest: &str| {
			format!(
				r#"{{"runner":"{runner}","machine":"{machine}","plan":"{plan}","since":"then","heard":"then",{rest}}}"#
			)
		};
		let live = |pond: &str| {
			let reports = [
				report("r8", "far", "tools", r#""state":"running""#),
				report("r1", "far", "roof", r#""state":"running","quiet":50"#),
				report("c4", "cloud", "pond", pond),
			];
			format!("[{}]", reports.join(","))
		};
		fs_ext::write(
			&answer,
			live(
				r#""state":"asking","link":"https://claude.ai/code/session_1""#,
			),
		)
		.unwrap();
		let script = factory.join(".agents/scripts/live-state.py");
		fs_ext::create_dir_all(script.parent().unwrap()).unwrap();
		fs_ext::write(
			&script,
			format!(
				"#!/bin/sh\necho \"$@\" >> '{}'\n[ \"$1\" != list ] || cat '{}'\n",
				log.display(),
				answer.display()
			),
		)
		.unwrap();
		std::fs::set_permissions(
			&script,
			std::os::unix::fs::PermissionsExt::from_mode(0o755),
		)
		.unwrap();

		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			NavigatorPlugin,
			PageHostPlugin,
			CharcellTuiPlugin,
		))
		.install_types::<(ThreadPlugin, ThreadUiPlugin, FactoryPlugin)>();
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("main.bsx"), ENTRY.to_string())
			.await
			.unwrap();
		// live, as a launch loads it, since an inert entry starts no session
		let resolved =
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx"));
		let root = app
			.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				entry_build::load_launch(
					&world,
					&resolved,
					BlobCache::local(),
					false,
					&[],
				)
				.await
			})
			.await
			.unwrap();
		let router = app
			.world_mut()
			.query_filtered::<Entity, With<Router>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.entity_mut(root)
			.insert(SweepDescendants::<StartRunning<Request>>::default());
		keep_sessions(app.world_mut(), root, &store);
		app.world_mut().spawn((ChildOf(root), RunnerSessions {
			order: vec!["r3".into(), "r4".into()],
			root: runners.to_string_lossy().into(),
			factory: factory.to_string_lossy().into(),
			..default()
		}));
		app.world_mut()
			.entity_mut(root)
			.trigger(|entity| StartRunning::new(entity, Request::default()));
		pump_until(&mut app, "took up both sessions", |world| {
			world
				.query_filtered::<(), With<AcpHarness>>()
				.iter(world)
				.count() == 2
		});
		// each speaks to a fake before its first turn, which waits on the
		// operator
		let harnesses = app
			.world_mut()
			.query_filtered::<Entity, With<AcpHarness>>()
			.iter(app.world())
			.collect::<Vec<_>>();
		for harness in harnesses {
			let fake = fake_harness(app.world_mut());
			app.world_mut().entity_mut(harness).insert(fake);
		}
		let session = app
			.world_mut()
			.query::<(Entity, &RunnerSession)>()
			.iter(app.world())
			.find(|(_, session)| session.plan == "chat")
			.map(|(entity, _)| entity)
			.unwrap();
		pump_until(&mut app, "opened its thread", |world| {
			RunnerSession::window(world, session).is_some()
		});
		RunnerSession::post(app.world_mut(), session, "/plan-execute chat")
			.unwrap();

		// each is reported as it changes, and no list is yet on a surface
		pump_until(&mut app, "reported its state", |_| {
			fs_ext::read_to_string(&log).is_ok_and(|log| {
				log.contains("report r3 chat waiting")
					&& log.contains("report r4 tools stopped")
			})
		});
		fs_ext::read_to_string(&log)
			.unwrap()
			.xnot()
			.xpect_contains("list");

		let (channel, terminal) =
			ChannelTerminal::new(TerminalConfig::default());
		let surface = app
			.world_mut()
			.spawn((
				channel,
				terminal,
				PageHost::open(
					router,
					"sessions/r3/chat",
					DoubleBuffer::new(UVec2::new(110, 40)),
				),
			))
			.id();
		frame_with(&mut app, surface, "r3, waiting")
			.xpect_contains("r4, stopped")
			.xpect_contains("r9 on far, waiting")
			.xpect_contains("r8 on far")
			.xnot()
			.xpect_contains("died");
		// each wraps in the list's narrow column
		frame_with(&mut app, surface, "asking")
			.xpect_contains("c4 on cloud,")
			.xpect_contains("running, not heard")
			.xpect_contains("from in 50 minutes");
		fs_ext::write(
			&answer,
			live(r#""state":"stopped","reason":"rate_limit""#),
		)
		.unwrap();
		let changed = Instant::now();
		frame_until(&mut app, surface, "stopped, rate", 12);
		(changed.elapsed() < Duration::from_secs(12)).xpect_true();
		frame_with(&mut app, surface, "done: /plan-execute chat")
			.xpect_contains("Which word?")
			.xpect_contains("○ b)")
			.xpect_contains("Approve and submit")
			.xpect_contains("Submit without approving");

		// the same window as a page, the list and the decisions the server's
		let mut get = async |path: &str| {
			app.world_mut()
				.entity_mut(router)
				.exchange(Operator::stamp(
					Request::get(path).with_accept(MediaType::Html),
				))
				.await
				.unwrap_str()
				.await
		};
		get("sessions/r3/chat")
			.await
			.xpect_contains("done: /plan-execute chat")
			.xpect_contains("/_server-islands/sessions/r3/chat/sessions")
			.xpect_contains("/_server-islands/sessions/r3/chat/decisions")
			.xnot()
			.xpect_contains("Which word?");
		get("_server-islands/sessions/r3/chat/sessions")
			.await
			.xpect_contains(r#"href="/sessions/r4/tools""#)
			.xpect_contains("c4 on cloud, stopped, rate limit")
			.xpect_contains("r3, waiting")
			.xnot()
			.xpect_contains("/kiosk");
		get("_server-islands/sessions/r3/chat/decisions")
			.await
			.xpect_contains("Which word?")
			.xpect_contains(r#"<form method="post" action="/answer""#)
			.xpect_contains(r#"name="runner" value="r3""#)
			.xnot()
			.xpect_contains("?size=");
		// and nothing of the factory to anybody else
		for path in [
			"sessions",
			"sessions/r3/chat",
			"_server-islands/sessions/r3/chat/sessions",
			"_server-islands/sessions/r3/chat/decisions",
		] {
			let shown = app
				.world_mut()
				.entity_mut(router)
				.exchange(Request::get(path).with_accept(MediaType::Html))
				.await
				.text()
				.await
				.unwrap();
			shown
				.as_str()
				.xnot()
				.xpect_contains("done:")
				.xnot()
				.xpect_contains("Which word?")
				.xnot()
				.xpect_contains("r4")
				.xnot()
				.xpect_contains("waiting");
			if path.starts_with('_') {
				shown.xpect_contains("No session here is open to you.");
			}
		}
		// pressed there, it is answered at the window it was pressed in, a
		// runner that is no folder's name leading nowhere else
		for (runner, location) in [
			("r3", "/sessions/r3/chat"),
			("..%2F%2Fevil", "/plans/started/chat/reviews/1-words"),
		] {
			let response = app
				.world_mut()
				.entity_mut(router)
				.exchange(Operator::stamp(
					Request::post("/answer")
						.with_header_raw("sec-fetch-site", "same-origin")
						.with_content_type(MediaType::FormUrlEncoded)
						.with_body(format!(
							"plan=chat&review=1-words&decision=1&option=a&runner={runner}"
						)),
				))
				.await;
			response.status().xpect_eq(StatusCode::SEE_OTHER);
			response
				.headers()
				.get::<header::Location>()
				.unwrap()
				.unwrap()
				.to_string()
				.xpect_eq(location);
		}
		// the terminal follows the page's answer
		frame_with(&mut app, surface, "● a)");

		click(&mut app, |world, button| labeled(world, button, "○ b)"));
		frame_with(&mut app, surface, "● b)").xpect_contains("○ a)");
		let review = factory.join("plans/started/chat/reviews/1-words");
		fs_ext::read_to_string(review.join("2-draft.md"))
			.unwrap()
			.xpect_contains("1. b)");
		frame_with(&mut app, surface, "Submit without approving");
		click(&mut app, |world, button| {
			labeled(world, button, "Submit without approving")
		});
		review.join("2-reply.md").exists().xpect_true();
		frame_with(&mut app, surface, "done: The reply")
			.xnot()
			.xpect_contains("Which word?");
	}
}
