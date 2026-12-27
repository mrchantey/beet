//! Putting a [`Choice`] to the actors of a thread and waiting for the option
//! chosen, the words defined in the [`table`](crate::table) module docs,
//! "Choices".
use crate::prelude::*;
use beet_core::prelude::*;

impl Choice {
	/// Put this choice to the actors of the thread `caller` acts in, as the
	/// actor `caller` acts as, about `subject`, and wait for its answer: the
	/// id of the option chosen. Waiting on another actor is not work, so it holds
	/// nothing busy, and dropping the future stops the wait.
	///
	/// ## Errors
	///
	/// Errors outside a thread or an actor, and as [`Choice::into_post`].
	pub async fn put(
		self,
		caller: &AsyncEntity,
		subject: Option<PostId>,
	) -> Result<SmolStr> {
		let (_, chosen, _guard) = self.ask(caller, subject).await?;
		AsyncSpawner::idle(chosen.wait()).await.xok()
	}

	/// As [`Self::put`], waiting no longer than `wait`: `None` once it passes
	/// with nobody choosing, the choice then answered `otherwise` by the actor
	/// asking, so no window still offers it.
	///
	/// ## Errors
	///
	/// As [`Self::put`].
	pub async fn put_within(
		self,
		caller: &AsyncEntity,
		subject: Option<PostId>,
		wait: Duration,
		otherwise: Chosen,
	) -> Result<Option<SmolStr>> {
		self.put_until(caller, subject, time_ext::sleep(wait), otherwise)
			.await
	}

	/// As [`Self::put_within`], waiting until `ended` resolves, ie the turn
	/// asking is cut short.
	///
	/// ## Errors
	///
	/// As [`Self::put`].
	pub async fn put_until(
		self,
		caller: &AsyncEntity,
		subject: Option<PostId>,
		ended: impl Future<Output = ()>,
		otherwise: Chosen,
	) -> Result<Option<SmolStr>> {
		let (choice, chosen, _guard) = self.ask(caller, subject).await?;
		let chosen = core::pin::pin!(chosen.wait());
		let ended = core::pin::pin!(ended);
		if let Either::Left((option, _)) =
			AsyncSpawner::idle(async_ext::select(chosen, ended)).await
		{
			return option.xsome().xok();
		}
		caller
			.with_state::<ThreadRecordsQuery, _>(
				move |entity, mut query| -> Result<Option<SmolStr>> {
					// chosen as the wait ended
					if let Some(option) = query.records(entity)?.chosen(choice)
					{
						return option.xsome().xok();
					}
					let post = otherwise.into_post(
						query.actor_id(entity)?,
						query.thread_id(entity)?,
						choice,
					)?;
					query.push_post(entity, post)?;
					Ok(None)
				},
			)
			.await?
	}

	/// Post this choice, answering its post, the option it will be answered
	/// with, and the guard ending the wait.
	async fn ask(
		self,
		caller: &AsyncEntity,
		subject: Option<PostId>,
	) -> Result<(PostId, OnceValueRx<SmolStr>, AwaitedGuard)> {
		let (signal, chosen) = OnceValue::oneshot();
		let (awaited, choice) = caller
			.with_world(move |world, entity| -> Result<(Entity, PostId)> {
				let (window, choice) = world
					.with_state::<ThreadRecordsQuery, _>(
						|mut query| -> Result<(Entity, PostId)> {
							let window = query.thread_entity(entity)?;
							let post = self.into_post(
								query.actor_id(entity)?,
								query.thread_id(entity)?,
								subject,
							)?;
							let choice = post.id();
							query.push_post(entity, post)?;
							(window, choice).xok()
						},
					)?;
				let awaited = world
					.spawn(AwaitedChoice {
						window,
						choice,
						since: default(),
						chosen: Some(signal),
					})
					.id();
				(awaited, choice).xok()
			})
			.await??;
		let guard = AwaitedGuard {
			entity: caller.world().entity(awaited),
			spawner: caller
				.world()
				.with(|world: &mut World| {
					world.resource::<AsyncSpawner>().clone()
				})
				.await,
		};
		(choice, chosen, guard).xok()
	}
}

/// A choice waiting for its answer, on an entity of its own beside the
/// thread rather than in its scene, passed by [`pass_chosen`].
#[derive(Component)]
pub(crate) struct AwaitedChoice {
	/// The window whose records the answer lands in.
	window: Entity,
	/// The choice's post.
	choice: PostId,
	/// The revision of the records last read, so an unchanged window is
	/// skipped.
	since: Revision,
	/// Fired once, with the option chosen.
	chosen: Option<OnceValue<SmolStr>>,
}

/// Despawns an [`AwaitedChoice`] whose wait ended or was dropped, in a task
/// of its own, the drop guard pattern of `beet_action`'s README.
struct AwaitedGuard {
	entity: AsyncEntity,
	spawner: AsyncSpawner,
}

impl Drop for AwaitedGuard {
	fn drop(&mut self) {
		let entity = self.entity.clone();
		self.spawner
			.spawn(async move {
				// answered, it is already gone
				let _ = entity.despawn().await;
			})
			.detach();
	}
}

/// Answer each [`AwaitedChoice`] whose option was chosen in its window.
pub(crate) fn pass_chosen(
	mut awaited: Populated<(Entity, &mut AwaitedChoice)>,
	records: Query<&ThreadRecords>,
	mut commands: Commands,
) {
	for (entity, mut awaited) in awaited.iter_mut() {
		let Ok(records) = records.get(awaited.window) else {
			continue;
		};
		if records.revision() == awaited.since {
			continue;
		}
		awaited.since = records.revision();
		if let Some(option) = records.chosen(awaited.choice)
			&& let Some(signal) = awaited.chosen.take()
		{
			signal.signal(option);
			commands.entity(entity).try_despawn();
		}
	}
}
