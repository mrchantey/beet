//! [`HoldThread`], a route holding its thread's behavior while the thread is
//! attended.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use std::sync::Arc;

/// A thread chosen by navigating: the behavior a route holds for the thread
/// its [`MountThreadStore`] names, built when a window joins it and stopped
/// once the thread is left. The words are the model's, defined once in the
/// [`table`](crate::table) module docs.
///
/// ```bsx
/// <Route path="coach/:claim" {(PrefabPage, MountThreadStore{path:"coach/{claim}"}, HoldThread{source:Document("templates/CoachSitting.bsx")})}>
///     <template>
///         <Thread bx:ref="sitting" {PageWindow}/>
///         <ThreadView {ThreadRef($entity:sitting)}/>
///         <CreatePostForm {ThreadRef($entity:sitting)}/>
///     </template>
/// </Route>
/// <!-- templates/CoachSitting.bsx, its one thread mounting none -->
/// <Thread {Sequence}> ..actors.. </Thread>
/// ```
///
/// It runs nothing by itself. A window joining the thread through
/// [`ThreadJoins::join`] with this hold finds the canonical window live on
/// the thread, else starts one: it builds `source` beneath the route, as a
/// [`ThreadRoute`] does, gives it the route's mount, joins it with an entry
/// made for it (the request's path, the params the mount names and the
/// [`ThreadEntryParams`]), so it keeps none of its first reader's headers,
/// and runs its behavior. The window then joins the same thread and attends
/// it ([`AttendeeOf`]), until it despawns.
///
/// `until` says who ends the behavior. Under [`HoldUntil::Unattended`] the
/// holder stops it once the thread has been unattended for the linger: a
/// turn in flight is closed as interrupted, the records flushed and the
/// build despawned, and the next window to join starts it again, from its
/// top. Under [`HoldUntil::Finished`] its tree ends itself, ie with
/// [`UntilUnattended`], and the thread is torn down once it has finished and
/// is unattended. A behavior that finishes leaves its window standing,
/// running nothing, its outcome recorded ([`HeldThread::outcome`]).
///
/// The window joining is usually a page's: a [`PageWindow`] in the route's
/// [`PrefabPage`], whose docs are the reference for a window in a page, so a
/// person navigating to the url sits in the thread beside anyone else there.
///
/// Declared on an entity with no [`MountThreadStore`], it is refused naming
/// the entity.
#[derive(Debug, Clone, Component, Reflect, SetWith)]
#[reflect(Component)]
#[component(on_add = refuse_unmounted)]
pub struct HoldThread {
	/// The document or rust template building the behavior, its one
	/// `<Thread>` mounting none.
	pub source: TemplateSource,
	/// Who ends a running behavior, by default the holder, a linger after
	/// the thread is last attended.
	#[reflect(default)]
	pub until: HoldUntil,
}

impl HoldThread {
	/// Hold the behavior `source` builds, stopped a linger after the thread
	/// is last attended.
	pub fn new(source: TemplateSource) -> Self {
		Self {
			source,
			until: default(),
		}
	}
}

/// Who ends a held thread's running behavior ([`HoldThread::until`]).
#[derive(Debug, Clone, PartialEq, Reflect)]
pub enum HoldUntil {
	/// The holder, once the thread has been unattended for this linger, ie
	/// `until:Unattended("30s")`: a reload, or a connection dropping for a
	/// second, finds the behavior as it was. Zero stops it at once.
	Unattended(Duration),
	/// Its own tree, the holder never stopping it: the thread is torn down
	/// once its behavior has finished and it is unattended, whichever comes
	/// last, ie `until:Finished`.
	Finished,
}

impl Default for HoldUntil {
	fn default() -> Self { Self::Unattended(Self::DEFAULT_LINGER) }
}

impl HoldUntil {
	/// How long a held thread's behavior runs on after its last window
	/// leaves, by default.
	pub const DEFAULT_LINGER: Duration = Duration::from_secs(30);
}

/// Refuse a [`HoldThread`] on an entity declaring no [`MountThreadStore`],
/// checked once the entity is whole, so a mount spread apart from it, or
/// built after it, still counts.
fn refuse_unmounted(mut world: DeferredWorld, cx: HookContext) {
	let entity = cx.entity;
	world.commands().queue(move |world: &mut World| {
		// a build inserting the entity's components one by one checks once
		// it holds them all
		EntityBuild::when_whole(world, entity, move |world| {
			if world.get::<HoldThread>(entity).is_some()
				&& world.get::<MountThreadStore>(entity).is_none()
			{
				world.handle_command_error::<HoldThread>(bevyhow!(
					"the `HoldThread` on {entity} holds the thread its mount names, \
				 but {entity} declares no `MountThreadStore`: declare one \
				 beside it, ie `{{(HoldThread{{..}}, MountThreadStore{{path:\"..\"}})}}`"
				));
			}
		});
	});
}

/// The root of a held thread's build, a child of its route: the canonical
/// window beneath it, its behavior's task and its outcome, and the windows
/// attending it ([`Attendees`]).
#[derive(Component, Get)]
pub struct HeldThread {
	/// The canonical window, the template's one thread.
	#[get(copy)]
	window: Entity,
	/// The template's root, whose action is the behavior.
	#[get(skip)]
	behavior_root: Entity,
	/// Who ends the behavior.
	until: HoldUntil,
	/// What the behavior ran to, `None` while it runs, its error as text.
	outcome: Option<Result<Outcome, String>>,
	/// The join lock of the thread's mount ([`ThreadJoins`]).
	#[get(skip)]
	lock: Arc<async_lock::Mutex<()>>,
	/// The build, taken by the teardown.
	#[get(skip)]
	function: Option<ThreadFunction>,
	/// The behavior's call, dropped to cancel it, `None` until the first
	/// window attends.
	#[get(skip)]
	behavior: Option<AsyncTask>,
	/// The task stopping the thread once it is unattended, dropped when a
	/// window attends it again.
	#[get(skip)]
	stopping: Option<AsyncTask>,
}

/// A window attending a held thread, joined onto it through its route's
/// [`HoldThread`]: its despawn releases the hold, with no bookkeeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[relationship(relationship_target = Attendees)]
pub struct AttendeeOf(pub Entity);

/// The windows attending a held thread, on its root ([`HeldThread`]): the
/// thread is attended while it has any.
#[derive(Debug, Default, Component)]
#[relationship_target(relationship = AttendeeOf)]
pub struct Attendees(Vec<Entity>);

impl HeldThread {
	/// Start the held thread `hold` declares on `route` for `resolved`, under
	/// its mount's join `lock`: build its template beneath the route and
	/// join its one thread, the canonical window, onto the resolved thread,
	/// creating it with its seed when there is none. Its behavior begins once
	/// a window attends it ([`Self::begin`]). Answers the canonical window.
	///
	/// ## Errors
	///
	/// Errors when the route mounts no store, the template cannot be built,
	/// builds no single `<Thread>` or one mounting its own store, and when
	/// the join is refused, the build despawned.
	pub(crate) async fn start(
		world: &AsyncWorld,
		route: Entity,
		hold: &HoldThread,
		resolved: &ResolvedThread,
		lock: Arc<async_lock::Mutex<()>>,
	) -> Result<Entity> {
		let mount = resolved.mount().clone().ok_or_else(|| {
			bevyhow!(
				"the `HoldThread` of {route} holds the thread its \
				 `MountThreadStore` names, and the thread resolved mounts none"
			)
		})?;
		let entry = Self::entry_of(&mount, resolved.entry());
		let source = hold.source.clone().load(&world.entity(route)).await?;
		// its request context is no page's, so its surface is none
		let function = ThreadFunction::build(
			world,
			route,
			Some(route),
			source,
			entry.parts().clone(),
			Some(mount),
		)
		.await?;
		let joined = async {
			let window = function.only_thread().await?;
			// joined first, so a thread it creates holds its seed
			Thread::join(world, window, resolved.clone().with_entry(entry))
				.await?;
			(window, function.behavior().await?).xok()
		}
		.await;
		let (window, behavior_root) = match joined {
			Ok(joined) => joined,
			Err(err) => {
				function.despawn().await;
				return Err(err);
			}
		};
		let root = function.root();
		let until = hold.until.clone();
		world
			.entity(root)
			.insert(Self {
				window,
				behavior_root,
				until,
				outcome: None,
				lock,
				function: Some(function),
				behavior: None,
				stopping: None,
			})
			.await?;
		window.xok()
	}

	/// Begin the behavior of the held thread at `root` in a task its root
	/// owns, once its first window attends it, so a tree reading whether it
	/// is attended never reads the moment before. A behavior begun, running
	/// or finished, is left as it is.
	pub(crate) fn begin(world: &mut World, root: Entity) {
		let Some(behavior) = world
			.get::<HeldThread>(root)
			.filter(|held| held.behavior.is_none())
			.map(|held| held.behavior_root)
		else {
			return;
		};
		let task = world.run_task_local(async move |world| {
			Self::run(world, root, behavior).await
		});
		if let Some(mut held) = world.get_mut::<HeldThread>(root) {
			held.behavior = Some(task);
		}
	}

	/// The entry a held thread joins with, made from the `joining` window's:
	/// the request's path, only the params `mount`'s path names and the
	/// joining request's [`ThreadEntryParams`], so a behavior outliving its
	/// first reader keeps none of that reader's headers.
	fn entry_of(
		mount: &MountThreadStore,
		joining: &ThreadEntry,
	) -> ThreadEntry {
		let names = mount.param_names();
		let named = |key: &str| {
			names.iter().any(|name| field_name_ext::same_key(name, key))
		};
		let mut parts = RequestParts::get(joining.parts().path_string());
		let mut captures = PathCaptures::new();
		for capture in joining.parts().captures().iter() {
			if named(&capture.name) {
				captures.push(capture.name.clone(), capture.segments.clone());
			}
		}
		parts.set_captures(captures);
		// the named occurrences, in order
		parts.params_mut().extend(
			joining
				.parts()
				.params()
				.iter()
				.filter(|entry| named(&entry.key))
				.cloned(),
		);
		ThreadEntry::new(parts, joining.params().clone())
	}

	/// Run the behavior `behavior` as `() -> Outcome`, recording its outcome
	/// on `root`: a template whose root serves no behavior passes at once.
	async fn run(world: AsyncWorld, root: Entity, behavior: Entity) {
		let entity = world.entity(behavior);
		let outcome = match entity
			.get(|meta: &ActionMeta| meta.matches::<(), Outcome>())
			.await
		{
			Ok(true) => entity.call::<(), Outcome>(()).await,
			_ => Outcome::PASS.xok(),
		};
		world
			.with(move |world: &mut World| Self::finished(world, root, outcome))
			.await;
	}

	/// Record what the behavior of `root` ran to, raising an error through
	/// the command error handler, and under [`HoldUntil::Finished`] stop the
	/// thread if it is unattended.
	fn finished(world: &mut World, root: Entity, outcome: Result<Outcome>) {
		let Some(mut held) = world.get_mut::<HeldThread>(root) else {
			return;
		};
		held.outcome = Some(match &outcome {
			Ok(outcome) => Ok(outcome.clone()),
			Err(err) => Err(err.to_string()),
		});
		let own_end = held.until == HoldUntil::Finished;
		if let Err(err) = outcome {
			world.handle_command_error::<HoldThread>(err);
		}
		if own_end {
			Self::release(world, root);
		}
	}

	/// The root of the held thread whose canonical window is `window`, if
	/// it is one.
	pub(crate) fn of(world: &mut World, window: Entity) -> Option<Entity> {
		world.with_state::<AncestorQuery<(Entity, &HeldThread)>, _>(|held| {
			held.get(window).ok().map(|(root, _)| root)
		})
	}

	/// The root of the held thread the behavior entity `caller` runs in,
	/// for the action `asker`.
	///
	/// ## Errors
	///
	/// Errors outside a held thread, naming `asker` and [`HoldThread`].
	pub(crate) async fn of_behavior(
		caller: &AsyncEntity,
		asker: &'static str,
	) -> Result<Entity> {
		caller
			.with_state::<AncestorQuery<(Entity, &HeldThread)>, _>(
				move |entity, held| {
					held.get(entity).map(|(root, _)| root).map_err(|_| {
						bevyhow!(
							"`{asker}` reads whether its thread is attended, so it \
							 runs in the template of a `HoldThread`: a window \
							 held otherwise is its thread's only view"
						)
					})
				},
			)
			.await?
	}

	/// Whether the held thread at `root` is attended.
	///
	/// ## Errors
	///
	/// Errors once the held thread is torn down.
	pub(crate) async fn attended(
		world: &AsyncWorld,
		root: Entity,
	) -> Result<bool> {
		world
			.with(move |world: &mut World| match world.get_entity(root) {
				Ok(held) if held.contains::<HeldThread>() => {
					held.contains::<Attendees>().xok()
				}
				_ => bevybail!("the held thread {root} is torn down"),
			})
			.await
	}

	/// Wait until the held thread at `root` has been unattended for
	/// `linger`, its being attended again meanwhile starting the wait over:
	/// what the holder waits before stopping it and what
	/// [`UntilUnattended`] waits in its tree.
	///
	/// ## Errors
	///
	/// Errors once the held thread is torn down.
	pub(crate) async fn unattended_for(
		world: &AsyncWorld,
		root: Entity,
		linger: Duration,
	) -> Result {
		loop {
			while Self::attended(world, root).await? {
				async_ext::yield_now().await;
			}
			if linger.is_zero() {
				return Ok(());
			}
			let attended_again = async {
				while !Self::attended(world, root).await? {
					async_ext::yield_now().await;
				}
				Ok::<_, BevyError>(())
			};
			match async_ext::select(
				core::pin::pin!(time_ext::sleep(linger)),
				core::pin::pin!(attended_again),
			)
			.await
			{
				Either::Left(_) => return Ok(()),
				Either::Right((attended, _)) => attended?,
			}
		}
	}

	/// The held thread at `root` stopped being attended, or under
	/// [`HoldUntil::Finished`] its behavior finished: start the task stopping
	/// it if it is unattended, a linger after under
	/// [`HoldUntil::Unattended`], at once under [`HoldUntil::Finished`] once
	/// its behavior has finished.
	pub(crate) fn release(world: &mut World, root: Entity) {
		if world.get::<Attendees>(root).is_some() {
			return;
		}
		let Some(held) = world.get::<HeldThread>(root) else {
			return;
		};
		let linger = match (&held.until, &held.outcome) {
			(HoldUntil::Unattended(linger), _) => Some(*linger),
			(HoldUntil::Finished, Some(_)) => None,
			(HoldUntil::Finished, None) => return,
		};
		let stopping = world.run_task_local(async move |world| {
			Self::stop(world, root, linger).await
		});
		if let Some(mut held) = world.get_mut::<HeldThread>(root) {
			held.stopping = Some(stopping);
		}
	}

	/// Wait out `linger`, then under the mount's join lock tear the held
	/// thread at `root` down if it is still unattended.
	async fn stop(
		world: AsyncWorld,
		root: Entity,
		linger: Option<Duration>,
	) -> Result {
		if let Some(linger) = linger {
			Self::unattended_for(&world, root, linger).await?;
		}
		let Some(lock) = world
			.with(move |world: &mut World| {
				world.get::<HeldThread>(root).map(|held| held.lock.clone())
			})
			.await
		else {
			return Ok(());
		};
		let _joins = lock.lock_arc().await;
		// a window may have joined while this waited for the lock
		match Self::attended(&world, root).await {
			Ok(false) => Self::teardown(&world, root).await,
			_ => Ok(()),
		}
	}

	/// Tear the held thread at `root` down, under its mount's join lock:
	/// drop the behavior's call, cancelling its tool calls in flight; wait
	/// for each dropped turn's guard to close it as interrupted; flush the
	/// canonical window; despawn the build.
	async fn teardown(world: &AsyncWorld, root: Entity) -> Result {
		let (window, function) = world
			.with(move |world: &mut World| {
				let mut held = world.get_mut::<HeldThread>(root)?;
				held.behavior = None;
				(held.window, held.function.take()).xsome()
			})
			.await
			.ok_or_else(|| bevyhow!("the held thread {root} is torn down"))?;
		while world
			.with(move |world: &mut World| {
				world.get_entity(window).is_ok()
					&& TurnGuard::any_open(world, window)
			})
			.await
		{
			async_ext::yield_now().await;
		}
		ThreadStore::flush(&world.entity(window)).await?;
		if let Some(function) = function {
			function.despawn().await;
		}
		Ok(())
	}
}

/// A window attends a held thread: whatever was stopping it stops.
pub(crate) fn attend_held_thread(
	ev: On<Add<Attendees>>,
	mut held: Query<&mut HeldThread>,
) {
	if let Ok(mut held) = held.get_mut(ev.entity) {
		held.stopping = None;
	}
}

/// The last window attending a held thread left: release it.
pub(crate) fn leave_held_thread(
	ev: On<Remove<Attendees>>,
	mut commands: Commands,
) {
	let root = ev.entity;
	commands.queue(move |world: &mut World| HeldThread::release(world, root));
}

/// What the tests of a held thread share: a url space of routes over a store
/// holding each template, windows spawned by hand with no actors and joined
/// through their route's hold, and the stored threads read back.
#[cfg(test)]
pub(crate) mod held_test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// Stop the held thread at `root` as soon as it is unattended, so a test
	/// lingers as long as it needs and no longer.
	pub fn end_linger(world: &mut World, root: Entity) {
		world.get_mut::<super::HeldThread>(root).unwrap().until =
			HoldUntil::Unattended(Duration::ZERO);
	}

	/// An `App` over a store holding each of `templates` by name, its router
	/// built from `routes` with the store on it.
	pub async fn url_space(
		templates: &[(&str, &str)],
		routes: &str,
	) -> (App, Entity, BlobStore) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		url_space_in(app, templates, routes).await
	}

	/// [`url_space`] in `app`, whose plugins are the caller's, ie the served
	/// stack a surface navigates.
	pub async fn url_space_in(
		app: App,
		templates: &[(&str, &str)],
		routes: &str,
	) -> (App, Entity, BlobStore) {
		let store = BlobStore::temp();
		let (app, router) =
			url_space_over(app, &store, templates, routes).await;
		(app, router, store)
	}

	/// [`url_space_in`] with its package in `store`.
	pub async fn url_space_over(
		mut app: App,
		store: &BlobStore,
		templates: &[(&str, &str)],
		routes: &str,
	) -> (App, Entity) {
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		for (name, source) in templates {
			store
				.insert(&FwdPath::new(*name).unwrap(), source.to_string())
				.await
				.unwrap();
		}
		let linked = request_test::link(&mut app, store).await;
		let body =
			BsxParser::body(app.world(), &format!("<Router>{routes}</Router>"))
				.unwrap();
		let router = app.world_mut().spawn_template(body).unwrap().id();
		app.world_mut()
			.entity_mut(router)
			.insert((store.clone(), linked));
		let documents = templates.iter().map(|(_, source)| *source);
		ThreadStore::declare(
			app.world_mut(),
			router,
			store,
			documents.chain([routes]),
		);
		(app, router)
	}

	/// The route mounting `path`.
	pub fn route(app: &mut App, path: &str) -> Entity {
		app.world_mut()
			.query::<(Entity, &MountThreadStore)>()
			.iter(app.world())
			.find(|(_, mount)| mount.path.as_str() == path)
			.map(|(route, _)| route)
			.unwrap()
	}

	/// A request for `topic` of the route `path`, its path param merged as
	/// a router merges it.
	pub fn request(path: &str, topic: &str) -> Request {
		Request::get(format!("{path}/{topic}")).with_param("topic", topic)
	}

	/// Spawn a window with no actors beneath `router` and join it through
	/// the hold of `route` for `request`, answering the window.
	pub async fn visit(
		app: &mut App,
		router: Entity,
		route: Entity,
		request: Request,
	) -> Result<Entity> {
		let window = spawn_window(app, router);
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				join(&world, route, window, request).await
			})
			.await?;
		window.xok()
	}

	/// A window with no actors beneath `router`.
	pub fn spawn_window(app: &mut App, router: Entity) -> Entity {
		app.world_mut()
			.spawn((ChildOf(router), Thread::default()))
			.id()
	}

	/// Join `window` through the hold of `route` for `request`, resolving
	/// with the route as anchor.
	pub async fn join(
		world: &AsyncWorld,
		route: Entity,
		window: Entity,
		request: Request,
	) -> Result {
		let (mount, hold) = world
			.with(move |world: &mut World| {
				(
					world.get::<MountThreadStore>(route).cloned(),
					world.get::<HoldThread>(route).cloned(),
				)
			})
			.await;
		let entry = ThreadEntry::parse(request.parts().clone())?;
		let resolved =
			Thread::resolve(world, route, mount.as_ref(), &entry).await?;
		ThreadJoins::join(
			world,
			window,
			resolved,
			hold.map(|hold| (hold, route)),
		)
		.await
	}

	/// A route `slow` beneath `router` answering a seed once `gate` is
	/// released, counting its calls, so a join creating a thread is held
	/// mid creation for a rival join to race it.
	pub fn slow_seed(
		app: &mut App,
		router: Entity,
	) -> (MockGate, Store<usize>) {
		let gate = MockGate::default();
		let calls = Store::<usize>::default();
		let (route_gate, route_calls) = (gate.clone(), calls.clone());
		app.world_mut().spawn((
			ChildOf(router),
			route::new(
				"slow",
				Action::<Request, Response>::new_async(
					move |_: ActionContext<Request>| {
						let gate = route_gate.clone();
						let calls = route_calls.clone();
						async move {
							calls.set(calls.get() + 1);
							gate.wait().await;
							Response::ok_body("slow seed", MediaType::Text)
								.xok::<BevyError>()
						}
					},
				),
			),
		));
		(gate, calls)
	}

	/// Once a slow seed is first called, give a rival join time to reach
	/// one too, then release both.
	pub async fn release_slow_seeds(
		world: &AsyncWorld,
		gate: MockGate,
		calls: Store<usize>,
	) -> Result {
		while calls.get() == 0 {
			async_ext::yield_now().await;
			world.with(|_| ()).await;
		}
		for _ in 0..100 {
			async_ext::yield_now().await;
			world.with(|_| ()).await;
		}
		gate.release();
		gate.release();
		Ok(())
	}

	/// Update `app` until `holds`, naming `what` if it never does.
	pub fn pump_until(
		app: &mut App,
		what: &str,
		holds: impl Fn(&mut World) -> bool,
	) {
		let start = Instant::now();
		while start.elapsed() < Duration::from_secs(10) {
			if holds(app.world_mut()) {
				return;
			}
			app.update();
		}
		panic!("never {what}");
	}

	/// [`pump_until`], yielding to the host between updates, so a timer
	/// waiting on the host's event loop fires, ie a linger's `setTimeout` on
	/// wasm, which a synchronous loop never lets run.
	pub async fn pump_until_yielding(
		app: &mut App,
		what: &str,
		holds: impl Fn(&mut World) -> bool,
	) {
		let clock = OwnClock::start();
		while clock.elapsed() < Duration::from_secs(10) {
			if holds(app.world_mut()) {
				return;
			}
			app.update();
			time_ext::sleep(Duration::ZERO).await;
		}
		panic!("never {what}");
	}

	/// Update `app` for `duration`.
	pub fn pump_for(app: &mut App, duration: Duration) {
		let start = Instant::now();
		while start.elapsed() < duration {
			app.update();
		}
	}

	/// The roots of every held thread.
	pub fn held(world: &mut World) -> Vec<Entity> {
		world
			.query_filtered::<Entity, With<HeldThread>>()
			.iter(world)
			.collect()
	}

	/// The canonical window of the one held thread.
	pub fn canonical(world: &mut World) -> Entity {
		let roots = held(world);
		roots.len().xpect_eq(1);
		world.get::<HeldThread>(roots[0]).unwrap().window()
	}

	/// The outcome of the one held thread's behavior, `None` while it runs.
	pub fn outcome(world: &mut World) -> Option<Result<Outcome, String>> {
		let roots = held(world);
		world.get::<HeldThread>(roots[0]).unwrap().outcome().clone()
	}

	/// Whether `window` holds the post in progress `text`.
	pub fn streams(world: &World, window: Entity, text: &str) -> bool {
		world.get::<ThreadRecords>(window).is_some_and(|records| {
			records.in_progress().any(|post| post.to_string() == text)
		})
	}

	/// Release the gate of every mock streamer.
	pub fn release(world: &mut World) {
		for streamer in world.query::<&MockPostStreamer>().iter(world) {
			streamer.gate().release();
		}
	}

	/// Post `text` as `author` in `window`.
	pub fn post(
		world: &mut World,
		window: Entity,
		author: ActorId,
		text: &str,
	) {
		let id = world.get::<Thread>(window).unwrap().id();
		world.get_mut::<ThreadRecords>(window).unwrap().upsert_post(
			AgentPost::new_text(author, id, text, PostStatus::Completed),
		);
	}

	/// Each post of `posts` that is not a log, as `text`, or `text (status)`
	/// when not completed.
	pub fn texts<'a>(
		posts: impl IntoIterator<Item = &'a LoadedPost>,
	) -> Vec<String> {
		posts
			.into_iter()
			.filter(|post| !post.is_log())
			.map(|post| match post.status() {
				PostStatus::Completed => post.to_string(),
				status => format!("{post} ({status:?})"),
			})
			.collect()
	}

	/// The posts of `window`'s records that are not logs, as [`texts`].
	pub fn window_texts(world: &World, window: Entity) -> Vec<String> {
		texts(
			world
				.get::<ThreadRecords>(window)
				.unwrap()
				.posts()
				.iter()
				.map(|post| &**post),
		)
	}

	/// How many joins `actor` posted in `posts`.
	pub fn joins<'a>(
		posts: impl IntoIterator<Item = &'a LoadedPost>,
		actor: &str,
	) -> usize {
		posts
			.into_iter()
			.filter(|post| {
				SessionOpened::opens(post) && post.author().as_str() == actor
			})
			.count()
	}

	/// The thread store under `path` of `store`.
	pub fn thread_store(store: &BlobStore, path: &str) -> ThreadStore {
		ThreadStore::declared_in(store, FwdPath::new(path).unwrap())
	}

	/// Store a thread under `path` of `store` holding `texts`, each posted
	/// by the User actor, answering it.
	// only the page tests, which need `ui`, store a thread before a visit
	#[cfg(feature = "ui")]
	pub async fn store_thread(
		store: &BlobStore,
		path: &str,
		texts: &[&str],
	) -> Thread {
		let thread = Thread::new("Stored");
		let posts = texts
			.iter()
			.map(|text| {
				AgentPost::new_text(
					ActorId::USER,
					thread.id(),
					*text,
					PostStatus::Completed,
				)
			})
			.collect();
		thread_store(store, path)
			.store_thread(&thread, vec![ThreadActor::user()], posts)
			.await
			.unwrap();
		thread
	}

	/// Say that whoever `read` names reads the folder at `path`, closed until
	/// then.
	#[cfg(feature = "ui")]
	pub fn set_read(app: &mut App, path: &str, read: &str) {
		app.world_mut()
			.query::<&mut DocFolder>()
			.iter_mut(app.world_mut())
			.find(|folder| folder.path.as_str() == path)
			.unwrap()
			.read = Some(read.into());
	}

	/// The operator's http `GET` of `path` from `router`: its status and
	/// body.
	#[cfg(feature = "ui")]
	pub async fn get(
		app: &mut App,
		router: Entity,
		path: &str,
	) -> (StatusCode, String) {
		let response = app
			.world_mut()
			.entity_mut(router)
			.exchange(Operator::stamp(Request::get(path)))
			.await;
		let status = response.status();
		(status, response.text().await.unwrap())
	}

	/// Every thread stored under `path` of `store`, with its posts.
	pub async fn stored(
		store: &BlobStore,
		path: &str,
	) -> Vec<(Thread, Vec<LoadedPost>)> {
		let threads = thread_store(store, path);
		let mut stored = Vec::new();
		for thread in threads.threads().await.unwrap() {
			let posts = threads.posts(thread.id()).await.unwrap();
			stored.push((thread, posts));
		}
		stored
	}
}

#[cfg(test)]
mod test {
	use super::held_test::*;
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;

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

	/// An agent answering once, so its behavior finishes.
	const ONCE: &str = r#"
<Thread {Sequence}>
	<Actor kind="Agent" {MockPostStreamer{custom_response:"done"}}/>
</Thread>
"#;

	/// A thread run as a function on the echo route's threads.
	const ASK: &str = r#"
<Thread {(Sequence, MountThreadStore{path:"echo/{topic}"})}>
	<Actor kind="Agent" {DocMeta{title:"Asker"}} {MockPostStreamer}/>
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

	/// An agent whose turn errors.
	const FAILING: &str = r#"
<Thread {Sequence}>
	<Actor kind="Agent" {Bail}/>
</Thread>
"#;

	/// A behavior that errors.
	async fn bail(_cx: ActionContext) -> Result<Outcome> { bevybail!("boom") }
	#[derive(Component, Reflect, Default)]
	#[reflect(Component, Default)]
	#[require(Action<(), Outcome> = Action::new_async(bail))]
	struct Bail;

	const TEMPLATES: &[(&str, &str)] = &[
		("Echo.bsx", ECHO),
		("Failing.bsx", FAILING),
		("Seeded.bsx", SEEDED),
		("Stream.bsx", STREAM),
		("Once.bsx", ONCE),
		("Ask.bsx", ASK),
		("Empty.bsx", "<Sequence/>"),
		("Two.bsx", "<Sequence><Thread/><Thread/></Sequence>"),
	];

	const ROUTES: &str = r#"
<Route path="echo/:topic" {(MountThreadStore{path:"echo/{topic}"}, HoldThread{source:Document("Echo.bsx"), until:Unattended("0s")})}/>
<Route path="seeded/:topic" {(MountThreadStore{path:"seeded/{topic}"}, HoldThread{source:Document("Seeded.bsx"), until:Unattended("0s")})}/>
<Route path="stream/:topic" {(MountThreadStore{path:"stream/{topic}"}, HoldThread{source:Document("Stream.bsx"), until:Unattended("0s")})}/>
<Route path="linger/:topic" {(MountThreadStore{path:"linger/{topic}"}, HoldThread{source:Document("Stream.bsx"), until:Unattended("10m")})}/>
<Route path="finished/:topic" {(MountThreadStore{path:"finished/{topic}"}, HoldThread{source:Document("Stream.bsx"), until:Finished})}/>
<Route path="once/:topic" {(MountThreadStore{path:"once/{topic}"}, HoldThread{source:Document("Once.bsx"), until:Unattended("0s")})}/>
<Route path="failing" {(MountThreadStore{path:"failing"}, HoldThread{source:Document("Failing.bsx")})}/>
<Route path="default" {(MountThreadStore{path:"default"}, HoldThread{source:Document("Once.bsx")})}/>
<Route path="empty" {(MountThreadStore{path:"empty"}, HoldThread{source:Document("Empty.bsx")})}/>
<Route path="two" {(MountThreadStore{path:"two"}, HoldThread{source:Document("Two.bsx")})}/>
<Route path="ask/:topic" {ThreadRoute{source:Document("Ask.bsx")}}/>
"#;

	async fn app() -> (App, Entity, BlobStore) {
		let (mut app, router, store) = url_space(TEMPLATES, ROUTES).await;
		app.register_type::<Bail>();
		(app, router, store)
	}

	/// `until` is authored as a duration inside its variant, the linger by
	/// default thirty seconds.
	#[beet_core::test]
	async fn until_is_authored_as_a_duration() {
		let (mut app, ..) = app().await;
		let until = |app: &mut App, path: &str| {
			let route = route(app, path);
			app.world().get::<HoldThread>(route).unwrap().until.clone()
		};
		until(&mut app, "linger/{topic}")
			.xpect_eq(HoldUntil::Unattended(Duration::from_secs(600)));
		until(&mut app, "finished/{topic}").xpect_eq(HoldUntil::Finished);
		until(&mut app, "default")
			.xpect_eq(HoldUntil::Unattended(Duration::from_secs(30)));
	}

	/// A hold on an entity mounting nothing is refused, naming it.
	#[beet_core::test]
	#[should_panic = "declares no `MountThreadStore`"]
	fn refuses_a_hold_without_a_mount() {
		let mut world = World::new();
		world.spawn(HoldThread::new(TemplateSource::document(fwd_path!(
			"Echo.bsx"
		))));
		world.flush();
	}

	/// The first join starts one canonical window beneath the route, which
	/// creates the thread with its seed, and the joining window, beside it
	/// and holding no behavior, joins the same thread after it.
	#[beet_core::test]
	async fn the_first_join_starts_the_canonical_window() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "echo/{topic}");
		let window = visit(&mut app, router, route, request("echo", "rust"))
			.await
			.unwrap();
		let canonical = canonical(app.world_mut());
		let root = held(app.world_mut())[0];
		app.world()
			.get::<ChildOf>(root)
			.unwrap()
			.parent()
			.xpect_eq(route);
		app.world()
			.get::<ChildOf>(window)
			.unwrap()
			.parent()
			.xpect_eq(router);
		let id = app.world().get::<Thread>(canonical).unwrap().id();
		app.world().get::<Thread>(window).unwrap().id().xpect_eq(id);
		app.world()
			.get::<ThreadRecords>(canonical)
			.unwrap()
			.seed()
			.xpect_some();
		let threads = stored(&store, "echo/rust").await;
		threads.len().xpect_eq(1);
		let (thread, posts) = &threads[0];
		thread.id().xpect_eq(id);
		texts(posts).xpect_eq(vec!["be brief".to_string()]);
		thread.seed().xpect_eq(Some(posts[0].id()));
		// the window authored no actor, so joined none: the canonical's own
		joins(posts, "person").xpect_eq(1);
		joins(posts, "agent").xpect_eq(1);
	}

	/// Two first joins at once start one canonical window and create one
	/// thread, the second waiting while the first creates it.
	#[beet_core::test]
	async fn two_first_joins_start_one() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "seeded/{topic}");
		let (gate, calls) = slow_seed(&mut app, router);
		let first = spawn_window(&mut app, router);
		let second = spawn_window(&mut app, router);
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let (first, second, _) = async_ext::join3(
					join(&world, route, first, request("seeded", "rust")),
					join(&world, route, second, request("seeded", "rust")),
					release_slow_seeds(&world, gate, calls.clone()),
				)
				.await;
				first?;
				second
			})
			.await
			.unwrap();
		held(app.world_mut()).len().xpect_eq(1);
		stored(&store, "seeded/rust").await.len().xpect_eq(1);
		let id = app.world().get::<Thread>(first).unwrap().id();
		app.world().get::<Thread>(second).unwrap().id().xpect_eq(id);
	}

	/// A window despawned while it waits for the join lock joins nothing
	/// and leaves nothing behind once the first window leaves.
	#[beet_core::test]
	async fn a_window_gone_while_waiting_joins_nothing() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "seeded/{topic}");
		let (gate, calls) = slow_seed(&mut app, router);
		let first = spawn_window(&mut app, router);
		let second = spawn_window(&mut app, router);
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let leave = async {
					while calls.get() == 0 {
						async_ext::yield_now().await;
						world.with(|_| ()).await;
					}
					world
						.with(move |world: &mut World| {
							world.entity_mut(second).despawn();
						})
						.await;
					release_slow_seeds(&world, gate, calls.clone()).await
				};
				let (first, second, _) = async_ext::join3(
					join(&world, route, first, request("seeded", "rust")),
					join(&world, route, second, request("seeded", "rust")),
					leave,
				)
				.await;
				first?;
				second
			})
			.await
			.unwrap();
		held(app.world_mut()).len().xpect_eq(1);
		app.world_mut().entity_mut(first).despawn();
		pump_until(&mut app, "torn down", |world| held(world).is_empty());
		app.world_mut()
			.query_filtered::<(), With<Thread>>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
		stored(&store, "seeded/rust").await.len().xpect_eq(1);
	}

	/// A behavior that errors records its error on the held thread, raises
	/// it through the command error handler and leaves its window standing.
	#[beet_core::test]
	async fn a_failing_behavior_is_recorded() {
		let (mut app, router, _) = app().await;
		RaisedErrors::record(app.world_mut());
		let route = route(&mut app, "failing");
		visit(&mut app, router, route, Request::get("failing"))
			.await
			.unwrap();
		pump_until(&mut app, "failed", |world| outcome(world).is_some());
		outcome(app.world_mut())
			.unwrap()
			.unwrap_err()
			.xpect_contains("boom");
		held(app.world_mut()).len().xpect_eq(1);
		RaisedErrors::take().xfmt_debug().xpect_contains("boom");
	}

	/// A second window joins the live canonical window: each sees the
	/// other's posts, and the agent answers each once.
	#[beet_core::test]
	async fn windows_share_the_canonical_window() {
		let (mut app, router, _) = app().await;
		let route = route(&mut app, "echo/{topic}");
		let first = visit(&mut app, router, route, request("echo", "rust"))
			.await
			.unwrap();
		let second = visit(&mut app, router, route, request("echo", "rust"))
			.await
			.unwrap();
		held(app.world_mut()).len().xpect_eq(1);
		post(app.world_mut(), first, actor_id!("person"), "hi");
		pump_until(&mut app, "answered hi", |world| {
			window_texts(world, second).contains(&"you said: hi".to_string())
		});
		post(app.world_mut(), second, actor_id!("person"), "there");
		pump_until(&mut app, "answered there", |world| {
			window_texts(world, first).contains(&"you said: there".to_string())
		});
		let expected =
			["be brief", "hi", "you said: hi", "there", "you said: there"]
				.map(String::from)
				.to_vec();
		window_texts(app.world(), first).xpect_eq(expected.clone());
		window_texts(app.world(), second).xpect_eq(expected);
	}

	/// The held thread's entry holds the params its mount names and none of
	/// the joining request's headers or other params.
	#[beet_core::test]
	async fn the_held_entry_keeps_only_the_mount_params() {
		let (mut app, router, _) = app().await;
		let route = route(&mut app, "echo/{topic}");
		visit(
			&mut app,
			router,
			route,
			request("echo", "rust")
				.with_param("other", "1")
				.with_header_raw("authorization", "secret"),
		)
		.await
		.unwrap();
		let canonical = canonical(app.world_mut());
		let parts = app.world().get::<ThreadEntry>(canonical).unwrap().parts();
		parts.get_param("topic").xpect_eq(Some("rust"));
		parts.get_param("other").xpect_none();
		parts.headers().is_empty().xpect_true();
		parts.path_string().xpect_contains("echo/rust");
	}

	/// The last window leaving with a linger of zero stores the post in
	/// progress as interrupted, flushes and despawns the build; a later join
	/// starts it again on the same thread, its agent joining again.
	#[beet_core::test]
	async fn the_last_window_leaving_stops_the_behavior() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "stream/{topic}");
		let window = visit(&mut app, router, route, request("stream", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "streamed", |world| {
			streams(world, window, "thinking")
		});
		app.world_mut().entity_mut(window).despawn();
		pump_until(&mut app, "torn down", |world| held(world).is_empty());
		app.world_mut()
			.query_filtered::<(), With<Thread>>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
		let threads = stored(&store, "stream/rust").await;
		threads.len().xpect_eq(1);
		let id = threads[0].0.id();
		texts(&threads[0].1).xpect_eq(vec![
			"be brief".to_string(),
			"thinking (Interrupted)".to_string(),
		]);

		let window = visit(&mut app, router, route, request("stream", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "streamed again", |world| {
			streams(world, window, "thinking")
		});
		let canonical = canonical(app.world_mut());
		app.world()
			.get::<Thread>(canonical)
			.unwrap()
			.id()
			.xpect_eq(id);
		joins(
			app.world()
				.get::<ThreadRecords>(canonical)
				.unwrap()
				.posts()
				.iter()
				.map(|post| &**post),
			"agent",
		)
		.xpect_eq(2);
	}

	/// A window joining inside the linger finds the turn still running, and
	/// one joining after it finds a fresh start.
	#[beet_core::test(timeout_ms = 30000)]
	async fn a_join_inside_the_linger_keeps_the_turn() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "linger/{topic}");
		let first = visit(&mut app, router, route, request("linger", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "streamed", |world| {
			streams(world, first, "thinking")
		});
		let root = held(app.world_mut())[0];
		app.world_mut().entity_mut(first).despawn();
		app.update();
		let second = visit(&mut app, router, route, request("linger", "rust"))
			.await
			.unwrap();
		held(app.world_mut()).xpect_eq(vec![root]);
		streams(app.world(), second, "thinking").xpect_true();

		end_linger(app.world_mut(), root);
		app.world_mut().entity_mut(second).despawn();
		pump_until_yielding(&mut app, "torn down", |world| {
			held(world).is_empty()
		})
		.await;
		texts(&stored(&store, "linger/rust").await[0].1).xpect_eq(vec![
			"be brief".to_string(),
			"thinking (Interrupted)".to_string(),
		]);
		let third = visit(&mut app, router, route, request("linger", "rust"))
			.await
			.unwrap();
		(held(app.world_mut()) != vec![root]).xpect_true();
		pump_until(&mut app, "streamed afresh", |world| {
			streams(world, third, "thinking")
		});
	}

	/// A window carrying `--new` starts a second canonical window beside the
	/// first, on a thread of its own.
	#[beet_core::test]
	async fn a_new_window_starts_its_own() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "echo/{topic}");
		let first = visit(&mut app, router, route, request("echo", "rust"))
			.await
			.unwrap();
		let second = visit(
			&mut app,
			router,
			route,
			request("echo", "rust").with_param("new", "true"),
		)
		.await
		.unwrap();
		held(app.world_mut()).len().xpect_eq(2);
		stored(&store, "echo/rust").await.len().xpect_eq(2);
		let thread =
			|app: &App, window| app.world().get::<Thread>(window).unwrap().id();
		(thread(&app, first) != thread(&app, second)).xpect_true();
	}

	/// A behavior that finishes leaves its window standing with its outcome
	/// recorded, and a join after the teardown starts it again.
	#[beet_core::test]
	async fn a_finished_behavior_leaves_its_window_standing() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "once/{topic}");
		let window = visit(&mut app, router, route, request("once", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "finished", |world| outcome(world).is_some());
		outcome(app.world_mut()).xpect_eq(Some(Ok(Outcome::PASS)));
		pump_for(&mut app, Duration::from_millis(50));
		held(app.world_mut()).len().xpect_eq(1);
		window_texts(app.world(), window).xpect_eq(vec!["done".to_string()]);

		app.world_mut().entity_mut(window).despawn();
		pump_until(&mut app, "torn down", |world| held(world).is_empty());
		visit(&mut app, router, route, request("once", "rust"))
			.await
			.unwrap();
		pump_until(&mut app, "finished again", |world| {
			outcome(world).is_some()
		});
		// a post reaches its store after the turn that wrote it
		let canonical = canonical(app.world_mut());
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				ThreadStore::flush(&world.entity(canonical)).await
			})
			.await
			.unwrap();
		texts(&stored(&store, "once/rust").await[0].1)
			.xpect_eq(vec!["done".to_string(), "done".to_string()]);
	}

	/// A thread route's request for a thread a held canonical window is on
	/// answers `409`.
	#[beet_core::test]
	async fn a_thread_route_on_a_held_thread_conflicts() {
		let (mut app, router, _) = app().await;
		let route = route(&mut app, "echo/{topic}");
		visit(&mut app, router, route, request("echo", "rust"))
			.await
			.unwrap();
		let response = app
			.world_mut()
			.entity_mut(router)
			.exchange(Request::get("ask/rust"))
			.await;
		response.status().xpect_eq(StatusCode::CONFLICT);
	}

	/// A template building no `<Thread>`, or two, is refused naming the
	/// template, and leaves nothing behind.
	#[beet_core::test]
	async fn a_template_builds_one_thread() {
		let (mut app, router, _) = app().await;
		let empty = route(&mut app, "empty");
		visit(&mut app, router, empty, Request::get("empty"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("Empty.bsx")
			.xpect_contains("builds no `<Thread>`");
		let two = route(&mut app, "two");
		visit(&mut app, router, two, Request::get("two"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("Two.bsx")
			.xpect_contains("builds 2 `<Thread>`s");
		held(app.world_mut()).len().xpect_eq(0);
	}

	/// People alone: two windows joining one mount at once with no hold
	/// create one thread and see each other's posts.
	#[beet_core::test]
	async fn people_alone_join_one_thread() {
		let (mut app, router, store) = app().await;
		ThreadStore::declare_folder(app.world_mut(), router, &store, "people");
		let window = |app: &mut App, id: ActorId, name: &str| {
			app.world_mut()
				.spawn((
					ChildOf(router),
					Thread::default(),
					MountThreadStore::new(fwd_path!("people")),
					children![(
						Actor::PERSON,
						DocMeta::titled(name),
						ActorRef(id)
					)],
				))
				.id()
		};
		let ann = window(&mut app, actor_id!("ann"), "Ann");
		let bob = window(&mut app, actor_id!("bob"), "Bob");
		// each creates the thread with a seed read from the slow route
		let (gate, calls) = slow_seed(&mut app, router);
		for window in [ann, bob] {
			let actor = app.world().get::<Children>(window).unwrap()[0];
			app.world_mut()
				.spawn((ChildOf(actor), RoutePost::new("slow")));
		}
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let join = async |window: Entity| -> Result {
					let entry = ThreadEntry::parse(
						Request::get("chat").parts().clone(),
					)?;
					let mount = MountThreadStore::new(fwd_path!("people"));
					let resolved =
						Thread::resolve(&world, window, Some(&mount), &entry)
							.await?;
					ThreadJoins::join(&world, window, resolved, None).await
				};
				let (ann, bob, _) = async_ext::join3(
					join(ann),
					join(bob),
					release_slow_seeds(&world, gate, calls),
				)
				.await;
				ann?;
				bob
			})
			.await
			.unwrap();
		stored(&store, "people").await.len().xpect_eq(1);
		post(app.world_mut(), ann, actor_id!("ann"), "hi bob");
		pump_until(&mut app, "bob read it", |world| {
			window_texts(world, bob).contains(&"hi bob".to_string())
		});
	}

	/// Under `until:Finished` a turn runs to its end after the last window
	/// leaves, however long, and the thread is torn down once its tree has
	/// finished.
	#[beet_core::test]
	async fn a_finished_hold_lets_its_tree_end() {
		let (mut app, router, store) = app().await;
		let route = route(&mut app, "finished/{topic}");
		let window =
			visit(&mut app, router, route, request("finished", "rust"))
				.await
				.unwrap();
		pump_until(&mut app, "streamed", |world| {
			streams(world, window, "thinking")
		});
		app.world_mut().entity_mut(window).despawn();
		pump_for(&mut app, Duration::from_millis(100));
		held(app.world_mut()).len().xpect_eq(1);
		let canonical = canonical(app.world_mut());
		streams(app.world(), canonical, "thinking").xpect_true();
		release(app.world_mut());
		pump_until(&mut app, "torn down", |world| held(world).is_empty());
		texts(&stored(&store, "finished/rust").await[0].1)
			.xpect_eq(vec!["be brief".to_string(), "thinking".to_string()]);
	}
}
