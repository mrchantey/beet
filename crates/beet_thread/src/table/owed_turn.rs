//! [`OwedTurn`]: the turn a thread was in when its runtime stopped, taken
//! again on joining it, the words defined in the [`table`](crate::table)
//! module docs, "Posting and turns".
use crate::prelude::*;
use beet_core::prelude::*;

/// The actor whose turn was cut short with its runtime, a tool's answer or a
/// harness's words mid-turn the last, on the window until any turn begins. A [`UserInput`] passes and
/// a [`LastWord`] naming the actor fails, so the behavior comes round to the
/// turn again rather than waiting on a person who was never answered.
#[derive(Debug, Clone, PartialEq, Eq, Component, Deref)]
pub struct OwedTurn(ActorId);

impl ThreadRecords {
	/// Close every tool call the thread's last runtime stopped without an
	/// output, as no turn is open on a thread nothing runs: each is given one
	/// saying it may or may not have run, and the permission it waited on is
	/// refused. Answers who is owed their turn again: whoever has the last
	/// word, where it is such a call, a tool's answer they never read or
	/// anything a harness wrote mid-turn ([`ResponseMeta::mid_turn`]). A turn
	/// cut short on purpose was closed, so it is not owed.
	pub(crate) fn close_dangling(
		&mut self,
		thread: ThreadId,
	) -> Option<OwedTurn> {
		let answered = self
			.posts()
			.iter()
			.filter(|post| post.is::<ToolOutput>())
			.filter_map(|post| post.subject())
			.collect::<HashSet<_>>();
		let owed = self
			.last_word()
			.filter(|post| {
				let mid_turn = self.meta(post.id()).map(|meta| meta.mid_turn);
				let is_unanswered =
					post.is::<ToolCall>() && !answered.contains(&post.id());
				// an output with no metadata is beet's answer to a model
				is_unanswered
					|| mid_turn.unwrap_or_else(|| post.is::<ToolOutput>())
			})
			.map(|post| OwedTurn(post.author().clone()));
		let dangling = self
			.posts()
			.iter()
			.filter(|post| {
				post.thread() == thread && !answered.contains(&post.id())
			})
			.filter_map(|post| match AgentPost::new(post)? {
				AgentPost::FunctionCall(call) => {
					(post.author().clone(), call.into_owned()).xsome()
				}
				_ => None,
			})
			.collect::<Vec<_>>();
		// a later word was said, so the output is not the last one
		let status = match owed.is_some() {
			true => PostStatus::Completed,
			false => PostStatus::Interrupted,
		};
		for (actor, call) in dangling {
			self.refuse_unanswered(&actor, thread, call.post());
			self.upsert_post(AgentPost::new_function_call_output(
				actor,
				thread,
				call.post(),
				call.call_id().to_string(),
				format!(
					"Function call interrupted '{}': the thread stopped before it answered, so it may or may not have run",
					call.name()
				),
				status,
			));
		}
		owed
	}

	/// Whether the last word is `actor`'s, written in a turn yet to end.
	pub(crate) fn is_mid_turn(&self, actor: &ActorId) -> bool {
		self.last_word().is_some_and(|post| {
			post.author() == actor
				&& self.meta(post.id()).is_some_and(|meta| meta.mid_turn)
		})
	}

	/// Record that the turn of the last word has ended.
	pub(crate) fn end_turn(&mut self) {
		let meta = self
			.last_word()
			.and_then(|post| self.meta(post.id()))
			.cloned();
		if let Some(meta) = meta {
			self.set_meta(ResponseMeta {
				mid_turn: false,
				..meta
			});
		}
	}

	/// Refuse each permission about `call` nobody answered, as `actor`, so no
	/// window still offers it.
	pub(crate) fn refuse_unanswered(
		&mut self,
		actor: &ActorId,
		thread: ThreadId,
		call: PostId,
	) {
		let refusals = self
			.posts()
			.iter()
			.filter(|post| {
				post.subject() == Some(call)
					&& post.is::<Choice>()
					&& self.chosen(post.id()).is_none()
			})
			.filter_map(|post| {
				Chosen::from(Consent::RejectOnce)
					.into_post(actor.clone(), thread, post.id())
					.ok()
			})
			.collect::<Vec<_>>();
		for refusal in refusals {
			self.upsert_post(refusal);
		}
	}
}

#[cfg(all(test, feature = "agent"))]
mod test {
	use super::OwedTurn;
	use crate::prelude::*;
	use crate::types::hold_thread::held_test::pump_until;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::DocMeta;

	/// A stored thread in which the owner said `go` and the coach called
	/// `wait`, asking permission for it, when the runtime stopped, `later`
	/// what the owner said since; joined again by a window looping the
	/// owner's turn then the coach's.
	async fn joined(later: Option<&str>) -> (App, Entity) {
		let (owner, coach) = (
			ThreadActor::new("Owner", ThreadActorKind::User).unwrap(),
			ThreadActor::new("Coach", ThreadActorKind::Agent).unwrap(),
		);
		let table = TableStore::new(InMemoryTableStore::new());
		let store =
			ThreadStore::new(table.clone(), fwd_path!("threads")).unwrap();
		store.try_create().await.unwrap();
		let thread = Thread::new("Stopped");
		let say = |text: &str| {
			AgentPost::new_text(
				owner.id().clone(),
				thread.id(),
				text,
				PostStatus::Completed,
			)
		};
		let mut posts = vec![say("go")];
		let call = AgentPost::new_function_call(
			coach.id().clone(),
			thread.id(),
			"wait",
			"c1",
			"{}",
			PostStatus::Completed,
		);
		posts.push(call.clone());
		posts.push(
			Choice::permission("wait", Consent::ALL)
				.into_post(coach.id().clone(), thread.id(), Some(call.id()))
				.unwrap(),
		);
		posts.extend(later.map(say));
		store
			.store_thread(&thread, vec![owner.clone(), coach.clone()], posts)
			.await
			.unwrap();

		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let root = app
			.world_mut()
			.spawn((table, Repeat::new(), children![(
				Thread::default(),
				Sequence::new(),
				MountThreadStore::new(fwd_path!("threads")),
				children![
					(Actor::PERSON, DocMeta::titled("Owner"), UserInput),
					(
						Actor::AGENT,
						DocMeta::titled("Coach"),
						MockPostStreamer::with_response("carried on")
					),
				]
			)]))
			.id();
		let window = app.world().get::<Children>(root).unwrap()[0];
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				Thread::enter(world, window, default()).await
			})
			.await
			.unwrap();
		(app, window)
	}

	fn records(world: &World, window: Entity) -> &ThreadRecords {
		world.get::<ThreadRecords>(window).unwrap()
	}

	/// The output of the call, with its status.
	fn output(world: &World, window: Entity) -> (String, PostStatus) {
		records(world, window)
			.posts()
			.iter()
			.find_map(|post| match post.as_agent_post()? {
				AgentPost::FunctionCallOutput(output) => {
					(output.output().to_string(), post.status()).xsome()
				}
				_ => None,
			})
			.unwrap()
	}

	/// How many times the coach carried on.
	fn carried_on(world: &World, window: Entity) -> usize {
		records(world, window)
			.posts()
			.iter()
			.filter(|post| post.text() == Some("carried on"))
			.count()
	}

	/// A thread stopped during a tool call comes back with the call answered,
	/// its permission refused and its agent taking the turn again, once.
	#[beet_core::test]
	async fn a_stopped_turn_is_taken_again() {
		let (mut app, window) = joined(None).await;
		let (text, status) = output(app.world(), window);
		text.xpect_contains("may or may not have run");
		status.xpect_eq(PostStatus::Completed);
		records(app.world(), window)
			.posts()
			.iter()
			.find_map(|post| post.content::<Chosen>())
			.xpect_eq(Some(Chosen::from(Consent::RejectOnce)));
		app.world()
			.get::<OwedTurn>(window)
			.unwrap()
			.xpect_eq(OwedTurn(actor_id!("coach")));

		let root = app.world().get::<ChildOf>(window).unwrap().parent();
		app.world_mut()
			.run_async(async move |world: AsyncWorld| -> Result {
				world.entity(root).call::<(), Outcome>(()).await?;
				Ok(())
			});
		pump_until(&mut app, "carried on", |world| {
			carried_on(world, window) == 1
		});
		for _ in 0..30 {
			app.update();
		}
		// paid, so the owner's turn waits
		carried_on(app.world(), window).xpect_eq(1);
		app.world().get::<OwedTurn>(window).xpect_none();
	}

	/// Where the owner spoke since, the call is closed as interrupted and
	/// nothing is owed but their answer.
	#[beet_core::test]
	async fn later_words_owe_no_turn() {
		let (app, window) = joined(Some("still there?")).await;
		output(app.world(), window)
			.1
			.xpect_eq(PostStatus::Interrupted);
		app.world().get::<OwedTurn>(window).xpect_none();
		records(app.world(), window)
			.last_word()
			.unwrap()
			.to_string()
			.xpect_eq("still there?");
	}

	/// An owed agent has not had the last word, so a tree guarding its turn
	/// takes it.
	#[beet_core::test]
	async fn an_owed_agent_has_no_last_word() {
		let (mut app, window) = joined(None).await;
		let condition = app
			.world_mut()
			.spawn((ChildOf(window), LastWord {
				actor: actor_id!("coach"),
			}))
			.id();
		app.world_mut()
			.entity_mut(condition)
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::FAIL);
		app.world_mut().entity_mut(window).remove::<OwedTurn>();
		app.world_mut()
			.entity_mut(condition)
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}
}
