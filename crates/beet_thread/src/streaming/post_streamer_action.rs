use crate::prelude::*;
use crate::types::AgentTurn;
use beet_action::prelude::*;
use beet_core::prelude::*;
use core::pin::pin;

/// [`PostStreamer::take_turn`]'s body.
pub(super) async fn take_turn<T>(cx: ActionContext<T>) -> Result<Outcome>
where
	T: Clone + Component + PostStreamer,
{
	let caller = cx.caller.clone();
	let voiced = RealtimeStreamer::voiced(&caller).await?;
	// a held call is the turn, so an interrupt cuts what it says and leaves
	// it open ([`InterruptTurn`])
	let holds = voiced
		.as_ref()
		.is_some_and(|streamer| streamer.respond == Respond::Provider);
	let (turn, interrupted) = TurnGuard::begin(caller.clone()).await?;
	let interrupted = async move {
		match holds {
			true => core::future::pending().await,
			false => interrupted.await,
		}
	};
	let streamed = pin!(async move {
		match voiced {
			Some(streamer) => streamer.take_turn(cx.caller).await,
			None => stream_into_records(cx).await.map(|()| false),
		}
	});
	let interrupted = pin!(interrupted);
	// the losing future drops with the match, the stream and its tool calls
	// with it
	let interrupted = match async_ext::select(streamed, interrupted).await {
		Either::Left((Ok(interrupted), _)) => interrupted,
		Either::Left((Err(err), _)) => {
			push_error_post(&caller, err).await?;
			false
		}
		Either::Right(_) => true,
	};
	turn.close(interrupted).await?;
	Ok(Pass(()))
}

/// Close what the failed turn of the agent at `caller` left unfinished, then
/// append `err` to the records as its error post, having read what its turn
/// began with, so a person waits to speak again rather than the failed call
/// being made again.
async fn push_error_post(caller: &AsyncEntity, err: BevyError) -> Result {
	let message = err.to_string();
	// also log for headless/non-TUI runs where the thread view isn't visible
	error!("model streaming failed: {message}");
	caller
		.with_state::<(ThreadRecordsQuery, Query<&AgentTurn>), _>(
			move |entity, (mut query, turns)| -> Result {
				let actor = query.actor_id(entity)?;
				let thread = query.thread_id(entity)?;
				let turn = turns.get(entity).ok();
				let read = turn.and_then(AgentTurn::since);
				let mut records = query.records_mut(entity)?;
				if turn.is_some() {
					records.close_unfinished(&actor, thread, read, |_| true);
				}
				let post = AgentPost::new_error(
					actor,
					thread,
					message,
					PostStatus::Completed,
				);
				records.set_meta(ResponseMeta {
					post_id: post.id(),
					read,
					..default()
				});
				records.upsert_post(post);
				Ok(())
			},
		)
		.await?
}

/// The streaming core: drive the model response into the window's records,
/// which its view draws, window sync applies to other windows and its store
/// persists, rather than spawning per-post entities.
/// Completed function-call posts are collected and dispatched after the stream
/// finishes. Errors propagate to [`PostStreamer::take_turn`], which renders
/// them as an error post.
async fn stream_into_records<T>(cx: ActionContext<T>) -> Result
where
	T: Clone + Component + PostStreamer,
{
	let streamer = cx.input;
	// a compacting agent refreshes or compacts its context before each call
	Compact::prepare(&cx.caller).await?;
	let mut stream = streamer.stream_posts(cx.caller.clone()).await?;
	let mut function_calls = HashMap::new();
	let mut last_created = None;
	// a harness's turn is many posts, a model's response one answer
	let mid_turn = streamer.runs_own_tools();

	while let Some(changes) = stream.next().await {
		let changes = changes?;

		// collect completed function calls to dispatch after the stream
		for post in changes
			.iter_all()
			.filter(|post| post.status() == PostStatus::Completed)
		{
			if let Some(AgentPost::FunctionCall(view)) = AgentPost::new(post) {
				function_calls.insert(view.id(), view.into_owned());
			}
		}

		// build response metas only once posts have been created
		let PostChanges { created, modified } = changes;
		if let Some(post) = created.last() {
			last_created = Some(post.id());
		}
		let metas = if created.is_empty() {
			Vec::new()
		} else {
			let meta_builder = stream.meta_builder()?;
			created
				.iter()
				.map(|post| ResponseMeta {
					mid_turn,
					..meta_builder.build(post.id())
				})
				.collect::<Vec<_>>()
		};

		// apply the changes to the thread records
		cx.caller
			.with_state::<ThreadRecordsQuery, _>(
				move |entity, mut records_mut| -> Result {
					let mut records = records_mut.records_mut(entity)?;
					modified
						.into_iter()
						.for_each(|post| records.upsert_post(post));
					created.into_iter().zip(metas).for_each(|(post, meta)| {
						records.set_meta(meta);
						records.upsert_post(post);
					});
					Ok(())
				},
			)
			.await??;
	}

	// the response's usage lands on its last post's meta, so a total over
	// the records counts each response once; log the prompt-cache hit rate, for
	// tuning the append-only records (see perceive-act).
	if let Some(usage) = stream.token_usage().map(Usage::from) {
		let pct = if usage.input_tokens > 0 {
			usage.cached_input_tokens as f32 / usage.input_tokens as f32 * 100.0
		} else {
			0.0
		};
		info!(
			"tokens: {} in ({} cached {pct:.0}%), {} out",
			usage.input_tokens, usage.cached_input_tokens, usage.output_tokens
		);
		if let Some(post) = last_created {
			cx.caller
				.with_state::<ThreadRecordsQuery, _>(
					move |entity, mut records_mut| {
						records_mut.set_usage(entity, post, usage)
					},
				)
				.await??;
		}
	}
	if !streamer.runs_own_tools() {
		answer_cut_calls(&cx.caller).await?;
		call_functions(cx.caller, function_calls.into_values()).await?;
	}

	Ok(())
}

/// Answer each call of the turn of the agent at `caller` its response cut
/// short, ie by its token limit, as interrupted: it is never run, and its
/// provider still reads every call answered.
async fn answer_cut_calls(caller: &AsyncEntity) -> Result {
	caller
		.with_state::<(ThreadRecordsQuery, Query<&AgentTurn>), _>(
			|entity, (mut query, turns)| -> Result {
				let Ok(turn) = turns.get(entity) else {
					return Ok(());
				};
				let actor = query.actor_id(entity)?;
				let thread = query.thread_id(entity)?;
				query.records_mut(entity)?.close_unfinished(
					&actor,
					thread,
					turn.since(),
					|call| call.status() != PostStatus::Completed,
				);
				Ok(())
			},
		)
		.await?
}
