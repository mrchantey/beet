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

/// Why a tool call is given an output saying it has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unanswered {
	/// Its turn was cut short.
	CutShort,
	/// The runtime taking its turn stopped.
	Stopped,
	/// A branch left its parent at it, so what answered it, if anything did,
	/// is the parent's.
	LeftInParent,
}

impl Unanswered {
	/// What a model reads as the output of the call `name`.
	pub(crate) fn output(self, name: &str) -> String {
		match self {
			Self::CutShort => format!(
				"Function call interrupted '{name}': the turn was cut short \
				 before it answered"
			),
			Self::Stopped => format!(
				"Function call interrupted '{name}': the thread stopped \
				 before it answered, so it may or may not have run"
			),
			Self::LeftInParent => format!(
				"The answer to the function call '{name}' is not known here: \
				 this thread branched off before it was given"
			),
		}
	}
}

impl ThreadRecords {
	/// Close every tool call the thread's last runtime stopped without an
	/// output, any it inherits among them, as no turn is open on a thread
	/// nothing runs: each is given one saying why it has no answer, and the
	/// permission it waited on is refused. Answers who is owed their turn
	/// again: whoever has the last word, where it is such a call, a tool's
	/// answer they never read or anything a harness wrote mid-turn
	/// ([`ResponseMeta::mid_turn`]). A turn cut short on purpose was closed,
	/// so it is not owed.
	pub(crate) fn close_dangling(
		&mut self,
		thread: ThreadId,
	) -> Option<OwedTurn> {
		let answered = self.answered_calls();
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
		// a later word was said, so the output is not the last one
		let status = match owed.is_some() {
			true => PostStatus::Completed,
			false => PostStatus::Interrupted,
		};
		self.answer_calls(thread, status, |post| {
			match post.thread() == thread {
				true => Unanswered::Stopped,
				false => Unanswered::LeftInParent,
			}
			.xsome()
		});
		owed
	}

	/// Close every tool call the branch `thread` inherits whose answer came
	/// after it left its parent, or never did: without an output of its own
	/// the branch would send the call unanswered for good.
	pub(crate) fn close_inherited(&mut self, thread: ThreadId) {
		self.answer_calls(thread, PostStatus::Interrupted, |post| {
			(post.thread() != thread).then_some(Unanswered::LeftInParent)
		});
	}

	/// Write in `thread` an output for each call with none that `why` answers
	/// for, saying so, and refuse the permission it waited on.
	pub(crate) fn answer_calls(
		&mut self,
		thread: ThreadId,
		status: PostStatus,
		why: impl Fn(&LoadedPost) -> Option<Unanswered>,
	) {
		let answered = self.answered_calls();
		let unanswered = self
			.posts()
			.iter()
			.filter(|post| {
				post.is::<ToolCall>() && !answered.contains(&post.id())
			})
			.filter_map(|post| {
				let why = why(post)?;
				let AgentPost::FunctionCall(call) = AgentPost::new(post)?
				else {
					return None;
				};
				(post.author().clone(), call.into_owned(), why).xsome()
			})
			.collect::<Vec<_>>();
		for (actor, call, why) in unanswered {
			self.refuse_unanswered(&actor, thread, call.post());
			self.upsert_post(AgentPost::new_function_call_output(
				actor,
				thread,
				call.post(),
				call.call_id().to_string(),
				why.output(call.name()),
				status,
			));
		}
	}

	/// The calls these records hold an output of.
	fn answered_calls(&self) -> HashSet<PostId> {
		self.posts()
			.iter()
			.filter(|post| post.is::<ToolOutput>())
			.filter_map(|post| post.subject())
			.collect()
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

	/// A stored thread in which the owner said `go` and the coach called
	/// `wait`, asking permission for it, when the runtime stopped, `later`
	/// what the owner said since; joined again by a window looping the
	/// owner's turn then the coach's.
	async fn joined(later: Option<&str>) -> (App, Entity) {
		let (owner, coach) = (
			ThreadActor::new("Owner", ActorRole::User).unwrap(),
			ThreadActor::new("Coach", ActorRole::Agent).unwrap(),
		);
		let package = ThreadStore::temp_package();
		let store = ThreadStore::new(&package, fwd_path!("threads")).unwrap();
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

		entered(package, default()).await
	}

	/// A window looping the owner's turn then the coach's, entered at
	/// `entry` onto the threads `package` keeps.
	async fn entered(package: DocStore, entry: ThreadEntry) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let root = app
			.world_mut()
			.spawn((package, Repeat::new(), children![(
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
				Thread::enter(world, window, entry).await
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

	/// A branch taken at a tool's call holds an answer of its own to it, as
	/// it is made or, one stored without, as it is joined again, so no model
	/// is sent the call alone. The answer its parent was given stays there.
	#[beet_core::test]
	async fn a_branch_answers_the_call_it_left_at() {
		let coach = ThreadActor::new("Coach", ActorRole::Agent).unwrap();
		let mut parent = Thread::new("Parent");
		parent.set_mount(fwd_path!("threads"));
		let call = AgentPost::new_function_call(
			coach.id().clone(),
			parent.id(),
			"wait",
			"c1",
			"{}",
			PostStatus::Completed,
		);
		let answer = AgentPost::new_function_call_output(
			coach.id().clone(),
			parent.id(),
			call.id(),
			"c1",
			"waited",
			PostStatus::Completed,
		);
		let point = parent.post_path(call.id()).unwrap();
		let stored = Thread::new("Stored").with_branch_of(point.clone());
		for (entry, is_stored) in [
			(
				ThreadEntryParams {
					branch_of: Some(point),
					..default()
				},
				false,
			),
			(
				ThreadEntryParams {
					thread: Some(stored.id()),
					..default()
				},
				true,
			),
		] {
			let package = ThreadStore::temp_package();
			let store =
				ThreadStore::new(&package, fwd_path!("threads")).unwrap();
			let actors = || vec![coach.clone()];
			let posts = vec![call.clone(), answer.clone()];
			store.store_thread(&parent, actors(), posts).await.unwrap();
			if is_stored {
				store
					.store_thread(&stored, actors(), Vec::new())
					.await
					.unwrap();
			}
			let (app, window) =
				entered(package, ThreadEntry::new(default(), entry)).await;
			let records = records(app.world(), window);
			records
				.model_posts(&records.shown(..), coach.id(), None)
				.into_iter()
				.filter_map(|item| item.post())
				.map(|view| (view.post.content_label(), view.post.subject()))
				.collect::<Vec<_>>()
				.xpect_eq(vec![
					(call.content_label(), None),
					(answer.content_label(), Some(call.id())),
				]);
			output(app.world(), window)
				.0
				.xpect_contains("branched off before it was given")
				.xnot()
				.xpect_contains("interrupted");
			// a branch left at a call owes no turn until it is joined again
			app.world()
				.get::<OwedTurn>(window)
				.is_some()
				.xpect_eq(is_stored);
			store.posts(parent.id()).await.unwrap().len().xpect_eq(2);
		}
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
