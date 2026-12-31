use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

impl Post {
	/// Spawn a thread from an `author_scene` (its actors and seed posts), run its
	/// behavior, one turn each, to completion, and collect the posts it made.
	///
	/// You **call the thread**, not "the agent": the scene reduces into a
	/// [`ThreadRecords`], then calling the thread's `Sequence` runs each actor's turn
	/// in document order. Whatever posts land after the seed are returned as
	/// shown ([`ThreadRecords::shown`]), ie the replies. This presumes no topology, so it works for zero, one, or many
	/// agents, with or without a user actor.
	///
	/// The non-interactive counterpart to a long-running server scene: the `oneshot`
	/// example and the [`PostStreamer`] conformance tests build on it.
	pub async fn run_oneshot(
		author_scene: impl Bundle,
	) -> Result<Vec<LoadedPost>> {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let world = app.world_mut();

		// the thread is its actors wrapped in a Sequence; a seed-only actor carries
		// no action and is skipped, the rest take their turn in order
		let thread = world
			.spawn((
				Thread::new("Oneshot Thread"),
				Sequence::new(),
				BypassErrors(ChildError::NO_ACTION),
				author_scene,
			))
			.id();
		world.flush();
		// reduce the author scene into a ThreadRecords + behavior entities
		ThreadRecords::reduce_now(world);

		// a cursor past the seed, so only the turns' posts come back
		let cursor = world.with_state::<Query<&ThreadRecords>, _>(
			move |thread_records| {
				thread_records.get(thread).ok().and_then(|records| {
					records.last_post().map(|post| post.id())
				})
			},
		);

		world.entity_mut(thread).call::<(), Outcome>(()).await?;

		world.with_state::<Query<&ThreadRecords>, _>(
			move |thread_records| -> Result<Vec<LoadedPost>> {
				let start = cursor
					.map_or(core::ops::Bound::Unbounded, |cursor| {
						core::ops::Bound::Excluded(cursor)
					});
				thread_records
					.get(thread)?
					.shown((start, core::ops::Bound::Unbounded))
					.iter()
					.map(|post| (**post).clone())
					.collect::<Vec<_>>()
					.xok()
			},
		)
	}
}
