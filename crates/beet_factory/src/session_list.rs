//! [`SessionList`], every session of the factory with its state, and
//! [`SessionWindow`], the list beside the session chosen.
use crate::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::*;
use std::path::Path;

/// A window over the factory's sessions: the [`SessionList`] beside the
/// session chosen, whose thread, decisions and composer are its slot. The
/// one entry serves it to a terminal, over ssh and as a page:
///
/// ```bsx
/// <Route path="sessions" {PrefabPage}>
///     <template><SessionWindow/></template>
/// </Route>
/// <Route path="sessions/:runner/:plan" {(PrefabPage, MountThreadStore{path:"sessions/{runner}/{plan}"}, ThreadTabs)}>
///     <template>
///         <SessionWindow>
///             <Thread bx:ref="session" {PageWindow}/>
///             <ThreadView {ThreadRef($entity:session)}/>
///             <SessionDecisions/>
///             <CreatePostForm {ThreadRef($entity:session)}/>
///         </SessionWindow>
///     </template>
/// </Route>
/// ```
///
/// Its routes sit in the runtime holding the sessions ([`RunnerSessions`]),
/// under the store it keeps their threads in, so the thread beside the list
/// is the one the harness is speaking in. A browser reads the page, and its
/// tab takes part in the thread ([`ThreadTabs`]) for the operator alone,
/// signed in by the [`OperatorLogin`] on the router above, since a session
/// acts as them.
#[template]
pub fn SessionWindow() -> impl Bundle {
	rsx! {
		<div {Classes::new([SESSIONS])}>
			<nav {SessionList}/>
			<div {Classes::new([SESSION_WINDOW])}><slot/></div>
		</div>
	}
}

/// Every session of the factory: those this runtime holds
/// ([`RunnerSession`]), each linking its window at `/sessions/<runner>/<plan>`
/// with its state as it changes, then every other started plan's, with the
/// state its machine last synced, which is opened on that machine.
///
/// ```bsx
/// <SessionList/>
/// ```
///
/// Drawn as its page is requested, the page's own session marked current.
///
/// A page that cannot list them, ie in a runtime with no [`RunnerSessions`],
/// fails.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(SessionList::on_add))]
pub struct SessionList;

impl SessionList {
	fn on_add(entity: &mut EntityCommands) {
		entity.insert(rsx! { <nav {Classes::new([SESSION_LIST])}/> });
		entity.queue(|entity: EntityWorldMut| {
			Self::draw_requested(entity, Self::draw)
		});
	}

	/// Draw the list on a page `cx` asked for.
	fn draw(world: &mut World, entity: Entity, cx: &RequestContext) -> Result {
		let list = LiveSessions {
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

	/// `draw` what `entity` shows of the request its page is built for. A page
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
	/// Where it stands, `None` where no service has said, ie a session
	/// started in an editor.
	pub state: Option<SessionState>,
	/// The machine holding it, `None` for this runtime.
	pub machine: Option<SmolStr>,
}

impl ListedSession {
	/// The window of the session, `None` where another machine holds it.
	pub fn href(&self) -> Option<String> {
		self.machine
			.is_none()
			.then(|| format!("/sessions/{}/{}", self.runner, self.plan))
	}

	/// Where it runs and how it stands, ie `r3, running` or
	/// `r4 on silver-fox, waiting`.
	pub fn describe(&self) -> String {
		let place = match &self.machine {
			Some(machine) => format!("{} on {machine}", self.runner),
			None => self.runner.to_string(),
		};
		match self.state {
			Some(state) => format!("{place}, {}", state.as_str()),
			None => place,
		}
	}

	/// The session of the started plan at `folder`, as its machine last
	/// synced it: its [`Goal`]'s runner, and the state beside it
	/// ([`SESSION_FILE`]) where that is this assignment's. `None` where no
	/// runner has the plan, or its goal does not read.
	fn synced(folder: &Path, goals: &GoalReader) -> Option<Self> {
		let index = fs_ext::read_to_string(folder.join("index.md")).ok()?;
		let goal = goals.read(&index).ok()?;
		let (runner, machine) = (goal.runner?, goal.machine?);
		let assigned = format!("{runner} on {machine}");
		let state = fs_ext::read_to_string(folder.join(SESSION_FILE))
			.ok()
			.and_then(|text| {
				let (state, place) =
					text.trim().strip_prefix("State: ")?.split_once(", ")?;
				(place == assigned).then(|| SessionState::parse(state))?
			});
		Self {
			plan: folder.file_name()?.to_string_lossy().into(),
			runner,
			state,
			machine: Some(machine),
		}
		.xsome()
	}
}

/// Every session of the factory, those held here read from the world and
/// every other from the factory's files.
#[derive(SystemParam)]
pub struct SessionListing<'w, 's> {
	services: Query<'w, 's, &'static RunnerSessions>,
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
			})
			.collect::<Vec<_>>();
		listed.sort_by_key(|session| {
			Runner::number(Path::new(session.runner.as_str()))
		});
		let mut synced = ReadDir::dirs(factory.join("plans/started"))
			.unwrap_or_default()
			.iter()
			.filter_map(|folder| ListedSession::synced(folder, &self.goals))
			.filter(|session| {
				!listed.iter().any(|held| held.plan == session.plan)
			})
			.collect::<Vec<_>>();
		synced.sort_by(|left, right| left.plan.cmp(&right.plan));
		listed.extend(synced);
		listed.xok()
	}
}

/// A [`SessionList`] on a surface, drawn again as a session's state changes.
#[derive(Debug, Clone, Component)]
pub(crate) struct LiveSessions {
	/// The path of the page it is on.
	current: SmolStr,
	/// The sessions last drawn.
	drawn: Vec<ListedSession>,
}

impl LiveSessions {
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
	mut lists: Populated<(Entity, &mut LiveSessions)>,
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
	<Route path="sessions" {PrefabPage}>
		<template><SessionWindow/></template>
	</Route>
	<Route path="sessions/:runner/:plan" {(PrefabPage, MountThreadStore{path:"sessions/{runner}/{plan}"}, ThreadTabs)}>
		<template>
			<SessionWindow>
				<Thread bx:ref="session" {PageWindow}/>
				<ThreadView {ThreadRef($entity:session)}/>
				<SessionDecisions/>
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
		let frame = |world: &mut World| {
			world
				.get::<DoubleBuffer>(surface)
				.map(|buffer| buffer.front_buffer().render_plain())
				.unwrap_or_default()
		};
		for _ in 0..1000 {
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
	/// its review answered and submitted by clicks reaches its harness. The
	/// page rendered once shows the same and offers nothing to press.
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
		app.world_mut().entity_mut(root).insert((
			SweepDescendants::<StartRunning<Request>>::default(),
			JsonTableStore::over(store).unwrap(),
		));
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
		frame_with(&mut app, surface, "done: /plan-execute chat")
			.xpect_contains("Which word?")
			.xpect_contains("○ b)")
			.xpect_contains("Approve and send")
			.xnot()
			.xpect_contains("Send without approving");

		// the same window as a page, with nothing to press
		app.world_mut()
			.entity_mut(router)
			.exchange(
				Request::get("sessions/r3/chat").with_accept(MediaType::Html),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains(r#"href="/sessions/r4/tools""#)
			.xpect_contains("r3, waiting")
			.xpect_contains("done: /plan-execute chat")
			.xpect_contains("Which word?")
			.xnot()
			.xpect_contains("<button")
			.xnot()
			.xpect_contains("/kiosk");

		click(&mut app, |world, button| labeled(world, button, "○ b)"));
		frame_with(&mut app, surface, "● b)").xpect_contains("○ a)");
		let review = factory.join("plans/started/chat/reviews/1-words");
		fs_ext::read_to_string(review.join("2-draft.md"))
			.unwrap()
			.xpect_contains("1. b)");
		frame_with(&mut app, surface, "Send without approving");
		click(&mut app, |world, button| {
			labeled(world, button, "Send without approving")
		});
		review.join("2-reply.md").exists().xpect_true();
		frame_with(&mut app, surface, "done: The reply")
			.xnot()
			.xpect_contains("Which word?");
	}
}
