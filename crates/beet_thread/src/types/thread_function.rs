//! A thread run as a function, see [`ThreadFunction`].
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// A thread built from a template beneath a route or a window: run as a
/// function, built for one call, entered, run to its outcome and despawned,
/// nobody typing, as a [`ThreadRoute`] runs one per request and a [`Compact`]
/// one per compaction; or held, as a [`HoldThread`] builds one while its
/// thread is attended, sharing the build and the teardown.
///
/// Dropped before [`Self::despawn`], ie its call cancelled by an interrupt,
/// it despawns its build in a task of its own, so a dropped call never leaves
/// a thread behind.
pub(crate) struct ThreadFunction {
	world: AsyncWorld,
	/// The build root, the container holding the template's own root.
	root: Entity,
	/// The template's name, for errors.
	name: String,
	spawner: AsyncSpawner,
	despawned: bool,
}

/// What a [`ThreadFunction`] ran to.
pub(crate) struct ThreadOutcome {
	/// The behavior's outcome.
	pub outcome: Outcome,
	/// The template's first thread, still spawned until the function
	/// despawns.
	pub thread: Entity,
}

impl ThreadFunction {
	/// Build `source` for the request `parts`, the build reading `anchor`'s
	/// url space, settle it and attach it beneath `parent`, where it resolves
	/// its ancestor stores and the surrounding url space as if authored there.
	/// It is built detached first, so the surrounding [`RouteTree`] never
	/// rebuilds for it.
	///
	/// A route's `mount`, read off the route and never by ancestry, is given
	/// to the template's first `<Thread>` when that thread mounts none, so one
	/// template is run as a function or held, the route naming its thread.
	///
	/// ## Errors
	///
	/// Errors when the build fails, and when the template's first thread
	/// mounts a store of its own beside `mount`, naming both, the build
	/// despawned.
	pub async fn build(
		world: &AsyncWorld,
		anchor: Entity,
		parent: Option<Entity>,
		source: LoadedTemplate,
		parts: RequestParts,
		mount: Option<MountThreadStore>,
	) -> Result<Self> {
		let name = source.name().to_string();
		let handed = mount.clone();
		let build_name = name.clone();
		let (root, spawner, given) = world
			.with(
				move |world: &mut World| -> Result<(Entity, AsyncSpawner, bool)> {
					// run by the package itself, whoever asked for it, and
					// never shown to them as a page is
					let root = world.spawn(PageCaller::PACKAGE).id();
					let cx =
						RequestContext::of_route(world, parts, root, anchor)?;
					RequestContextStack::scoped(world, cx, |world| {
						source.build(&mut world.entity_mut(root))
					})?;
					// the build's route tree wakes run while the thread is
					// still detached, so they reach its own url spaces and
					// never the surrounding one's; attached after, it resolves
					// its ancestors as if authored beneath the parent, before
					// any seed is read
					world.flush();
					// given at once, so no scheduled reduce takes the thread
					// for one mounting nothing
					let given =
						Self::hand_mount(world, root, handed, &build_name);
					if let Some(parent) = parent {
						world.entity_mut(root).insert(ChildOf(parent));
					}
					(root, world.resource::<AsyncSpawner>().clone(), given?)
						.xok()
				},
			)
			.await?;
		let function = Self {
			world: world.clone(),
			root,
			name,
			spawner,
			despawned: false,
		};
		TemplatePending::settle_root(&world.entity(root)).await;
		let build_name = function.name.clone();
		let error = world
			.with(move |world: &mut World| {
				// a thread the settle brought is given the mount now
				let handed = match given {
					true => Ok(true),
					false => Self::hand_mount(world, root, mount, &build_name),
				};
				world
					.get::<TemplateError>(root)
					.map(|error| BevyError::from(error.error.clone()))
					.or(handed.err())
			})
			.await;
		match error {
			Some(error) => {
				function.despawn().await;
				Err(error)
			}
			None => function.xok(),
		}
	}

	/// Give `mount` to the first `<Thread>` built under `root`, answering
	/// whether there was one to give it to.
	///
	/// ## Errors
	///
	/// Errors when that thread mounts a store of its own, naming both, or
	/// was reduced as a storeless thread before the mount reached it.
	fn hand_mount(
		world: &mut World,
		root: Entity,
		mount: Option<MountThreadStore>,
		template: &str,
	) -> Result<bool> {
		let Some(mount) = mount else {
			return Ok(true);
		};
		let Some(thread) = Self::threads_of(world, root).first().copied()
		else {
			return Ok(false);
		};
		if let Some(own) = world.get::<MountThreadStore>(thread) {
			bevybail!(
				"the thread of `{template}` mounts `{}`, and its route mounts `{}`: \
				 one of them names the thread, so remove the template's",
				own.path,
				mount.path
			);
		}
		if world.get::<ThreadRecords>(thread).is_some() {
			bevybail!(
				"the thread of `{template}` was reduced before its route's mount \
				 `{}` reached it",
				mount.path
			);
		}
		world.entity_mut(thread).insert(mount);
		Ok(true)
	}

	/// Every `<Thread>` at or under `root`, in tree order.
	fn threads_of(world: &mut World, root: Entity) -> Vec<Entity> {
		world.with_state::<(Query<&Children>, Query<(), With<Thread>>), _>(
			|(children, threads)| {
				children
					.iter_descendants_depth_first(root)
					.filter(|entity| threads.contains(*entity))
					.collect()
			},
		)
	}

	/// The template's one `<Thread>`, as a held thread's template builds.
	///
	/// ## Errors
	///
	/// Errors when it builds none or several, naming the template.
	pub async fn only_thread(&self) -> Result<Entity> {
		let root = self.root;
		let template = self.name.clone();
		self.world
			.with(move |world: &mut World| {
				match Self::threads_of(world, root).as_slice() {
					[thread] => (*thread).xok(),
					[] => bevybail!("`{template}` builds no `<Thread>`"),
					threads => bevybail!(
						"`{template}` builds {} `<Thread>`s, and a held thread's \
						 template builds exactly one",
						threads.len()
					),
				}
			})
			.await
	}

	/// The template's own root, whose action is the behavior.
	///
	/// ## Errors
	///
	/// Errors when the build holds no single root, naming the template.
	pub async fn behavior(&self) -> Result<Entity> {
		let template = self.name.as_str();
		self.world
			.entity(self.root)
			.with_state::<Query<&Children>, _>(|root, children| {
				children.get(root).ok().and_then(|children| {
					(children.len() == 1).then(|| children[0])
				})
			})
			.await?
			.ok_or_else(|| bevyhow!("`{template}` must build exactly one root"))
	}

	/// The build root.
	pub fn root(&self) -> Entity { self.root }

	/// The template's name.
	pub fn name(&self) -> &str { &self.name }

	/// The world it runs in.
	pub fn world(&self) -> &AsyncWorld { &self.world }

	/// Enter every thread of the build with `entry`, run the template's
	/// behavior to its [`Outcome`], unless the entry asks again what was
	/// answered, and wait for every thread to reach its
	/// store, however the behavior ended.
	///
	/// ## Errors
	///
	/// Errors when the template holds a [`UserInput`], naming its actor, when
	/// it builds no single root or no `<Thread>`, when an entry is refused and
	/// when the behavior errors.
	pub async fn run(&self, entry: ThreadEntry) -> Result<ThreadOutcome> {
		let root = self.world.entity(self.root);
		let template = self.name.as_str();
		self.assert_unattended().await?;
		let threads = RunThread::enter_all(&root, &entry).await?;
		let behavior = self.behavior().await?;
		let thread = *threads
			.first()
			.ok_or_else(|| bevyhow!("`{template}` builds no `<Thread>`"))?;
		let outcome = match self.is_answered(thread).await {
			true => Outcome::PASS.xok(),
			false => self.world.entity(behavior).call::<(), Outcome>(()).await,
		};
		RunThread::flush_all(&self.world, &threads).await?;
		ThreadOutcome {
			outcome: outcome?,
			thread,
		}
		.xok()
	}

	/// Whether `thread` was asked again for an answer it already gave: the
	/// entry's posts are ones it held ([`ThreadEntry::repeats`]), an agent
	/// has read them, and its answer is no failure to be tried again.
	async fn is_answered(&self, thread: Entity) -> bool {
		self.world
			.with(move |world: &mut World| {
				let window = world.entity(thread);
				window
					.get::<ThreadEntry>()
					.is_some_and(ThreadEntry::repeats)
					&& !window.contains::<OwedTurn>()
					&& window
						.get::<ThreadRecords>()
						.is_some_and(|records| records.unread_word().is_none())
					&& Self::last_text(world, thread).is_ok()
			})
			.await
	}

	/// Refuse a template holding a [`UserInput`], naming its actor: nobody
	/// types into a thread run as a function. The actor is its entity's own
	/// until its thread reduces, then its window's, by [`ActorRef`].
	async fn assert_unattended(&self) -> Result {
		let template = &self.name;
		let typing = self
			.world
			.entity(self.root)
			.with_state::<(
				Query<&Children>,
				Query<(), With<UserInput>>,
				AuthoredActorQuery,
				ThreadRecordsQuery,
			), _>(|root, (children, inputs, authored, records)| {
				children
					.iter_descendants(root)
					.filter(|entity| inputs.contains(*entity))
					.map(|entity| {
						authored
							.read(entity)
							.or_else(|_| records.actor(entity).cloned())
							.ok()
							.map(|actor| {
								format!("the actor `{}`", actor.name())
							})
							.unwrap_or_else(|| "no actor".to_string())
					})
					.next()
			})
			.await?;
		match typing {
			Some(actor) => bevybail!(
				"`{template}` holds a `UserInput` on {actor}, \
				 but a thread run as a function runs with nobody typing: a \
				 thread a person sits in is held, by a `HoldThread` or a \
				 `RunThread`"
			),
			None => Ok(()),
		}
	}

	/// Tear down the build, awaited.
	pub async fn despawn(mut self) {
		self.despawned = true;
		let root = self.root;
		self.world
			.with(move |world: &mut World| Self::despawn_root(world, root))
			.await;
	}

	/// Tear down the build `root`: detached from its parent first, then
	/// every entity leaves first, so each route removal records the url space
	/// it leaves while its ancestry is whole and the surrounding
	/// [`RouteTree`] never rebuilds for a thread that was never part of it.
	fn despawn_root(world: &mut World, root: Entity) {
		let Ok(mut root_mut) = world.get_entity_mut(root) else {
			return;
		};
		root_mut.remove::<ChildOf>();
		let entities = world.with_state::<Query<&Children>, _>(|children| {
			children
				.iter_descendants_inclusive(root)
				.collect::<Vec<_>>()
		});
		for entity in entities.into_iter().rev() {
			if let Ok(entity) = world.get_entity_mut(entity) {
				entity.despawn();
			}
		}
	}

	/// The last completed text an acting actor of `thread` posted, as shown:
	/// an actor with behavior beneath it ([`ActorRef`]) other than a person,
	/// so an agent's reply or a loop's decision answers, never a person's
	/// post, and never what was deleted or edited away. Refused where an
	/// error post came after it, ie a model call that failed, since the
	/// thread then ended on no answer of its own.
	pub fn last_text(
		world: &mut World,
		thread: Entity,
	) -> Result<Option<String>> {
		let acting = world
			.with_state::<(Query<&Children>, Query<&ActorRef>), _>(
				|(children, actor_refs)| {
					children
						.iter_descendants(thread)
						.filter_map(|entity| actor_refs.get(entity).ok())
						.map(|actor_ref| actor_ref.0.clone())
						.collect::<Vec<_>>()
				},
			);
		let Some(records) = world.get::<ThreadRecords>(thread) else {
			return Ok(None);
		};
		let last_word = records
			.shown(..)
			.iter()
			.rev()
			.filter(|post| {
				acting.contains(post.author())
					&& records
						.actor(post.author())
						.is_ok_and(|actor| actor.role() != ActorRole::User)
					&& !post.in_progress()
			})
			.find_map(|post| match post.as_agent_post()? {
				AgentPost::Text(text) => Some(Ok(text.to_string())),
				AgentPost::ResponseError(error) => Some(Err(bevyhow!(
					"`{}` ended on an error: {}",
					post.author(),
					error.to_string()
				))),
				_ => None,
			});
		last_word.transpose()
	}
}

impl Drop for ThreadFunction {
	fn drop(&mut self) {
		if self.despawned {
			return;
		}
		let world = self.world.clone();
		let root = self.root;
		self.spawner
			.spawn(async move {
				world
					.with(move |world: &mut World| {
						Self::despawn_root(world, root)
					})
					.await;
			})
			.detach();
	}
}
