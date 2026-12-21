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
		let (signal, chosen) = OnceValue::oneshot();
		let awaited = caller
			.with_world(move |world, entity| -> Result<Entity> {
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
				world
					.spawn(AwaitedChoice {
						window,
						choice,
						since: default(),
						chosen: Some(signal),
					})
					.id()
					.xok()
			})
			.await??;
		let _guard = AwaitedGuard {
			entity: caller.world().entity(awaited),
			spawner: caller
				.world()
				.with(|world: &mut World| {
					world.resource::<AsyncSpawner>().clone()
				})
				.await,
		};
		AsyncSpawner::idle(chosen.wait()).await.xok()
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
