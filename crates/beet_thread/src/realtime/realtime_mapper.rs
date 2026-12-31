//! The realtime mapper: an agent's context as a realtime conversation, beside
//! the open responses and completions mappers, by the rule every protocol
//! shares (the model page, [`crate::table`], "Posts").
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;
use core::ops::Bound;

/// What an opening connection is primed with: the instructions, each item
/// of the agent's context and the newest post they account for.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RealtimePriming {
	/// The seed's system and developer posts, the provider session's
	/// instructions.
	pub instructions: Option<String>,
	/// The rest of the context, in model order.
	pub items: Vec<RealtimeItem>,
	/// The newest post the priming accounts for, after which every post is
	/// forwarded as it lands ([`RealtimePriming::forwarded`]).
	pub through: Option<PostId>,
}

impl RealtimePriming {
	/// Prime a connection of the agent `agent` from `records`: its context
	/// ([`ThreadRecords::model_posts`]), the seed's system and developer
	/// posts as instructions, every other post as an item, and each note,
	/// a compaction's and a run of joins alike, as the one user message the
	/// thread crate makes it. A post in progress by another actor, and
	/// everything after it, waits to be forwarded once it completes, as does
	/// the first document `documents` has yet to render.
	pub fn new(
		records: &ThreadRecords,
		agent: &ActorId,
		documents: &RequestDocuments,
	) -> Self {
		let end = Self::first_open(records, agent, None, &default(), documents);
		let shown = records.shown((Bound::Unbounded, end));
		let seed = records.seed();
		let mut instructions = Vec::new();
		let mut items = Vec::new();
		for item in records.model_posts(&shown, agent, None) {
			match item {
				ModelPost::Post(view)
					if seed.is_some_and(|seed| view.post.id() <= seed)
						&& matches!(
							view.actor.kind(),
							ThreadActorKind::System
								| ThreadActorKind::Developer
						) =>
				{
					instructions.push(documents.read(view.post));
				}
				item => items.push(Self::item(agent, item, documents)),
			}
		}
		Self {
			instructions: (!instructions.is_empty())
				.then(|| instructions.join("\n\n")),
			items,
			through: shown.last().map(|post| post.id()),
		}
	}

	/// The items to forward to a connection of `agent` that accounts for
	/// every post through `through`, leaving out those in `own`, which it
	/// wrote, and answering the newest post they account for. A post in
	/// progress by another actor or a document yet to be rendered, and
	/// everything after it, waits.
	pub fn forwarded(
		records: &ThreadRecords,
		agent: &ActorId,
		through: Option<PostId>,
		own: &HashSet<PostId>,
		documents: &RequestDocuments,
	) -> (Vec<RealtimeItem>, Option<PostId>) {
		let start = match through {
			Some(through) => Bound::Excluded(through),
			None => Bound::Unbounded,
		};
		let end = Self::first_open(records, agent, through, own, documents);
		let shown = records.shown((start, end));
		let items = records
			.model_posts(&shown, agent, None)
			.into_iter()
			.filter(|item| {
				item.post()
					.is_none_or(|view| !own.contains(&view.post.id()))
			})
			.map(|item| Self::item(agent, item, documents))
			.collect();
		(items, shown.last().map(|post| post.id()).or(through))
	}

	/// The bound before the first post after `after` in progress by an
	/// actor other than `agent`, and not in `own`, or yet to be rendered,
	/// unbounded when there is none.
	fn first_open(
		records: &ThreadRecords,
		agent: &ActorId,
		after: Option<PostId>,
		own: &HashSet<PostId>,
		documents: &RequestDocuments,
	) -> Bound<PostId> {
		records
			.in_progress()
			.filter(|post| post.author() != agent && !own.contains(&post.id()))
			.map(LoadedPost::id)
			.chain(documents.unread())
			.filter(|id| after.is_none_or(|after| *id > after))
			.min()
			.map_or(Bound::Unbounded, Bound::Excluded)
	}

	/// The item of one [`ModelPost`] read by `agent`: its own posts native,
	/// a system or developer post a system message, anyone else's a user
	/// message wrapped in `<post author="..">`, another actor's call with its
	/// output one user message, and a note as it is. A file is the line
	/// naming it, since a realtime conversation carries no bytes.
	pub fn item(
		agent: &ActorId,
		item: ModelPost,
		documents: &RequestDocuments,
	) -> RealtimeItem {
		let view = match item {
			ModelPost::Note(note) => {
				return RealtimeItem::message(RealtimeRole::User, note);
			}
			ModelPost::Call { call, output } => {
				let output =
					output.map(|output| Self::output_text(output.post));
				return RealtimeItem::message(
					RealtimeRole::User,
					call.call_text(output),
				);
			}
			ModelPost::Post(view) => view,
		};
		let role = match view.actor.kind() {
			ThreadActorKind::System | ThreadActorKind::Developer => {
				RealtimeRole::System
			}
			_ if view.actor_id() == agent => RealtimeRole::Assistant,
			_ => RealtimeRole::User,
		};
		let text = match view.post.as_agent_post() {
			Some(AgentPost::FunctionCall(call)) => {
				return RealtimeItem::FunctionCall {
					call_id: Self::call_id(call.call_id()),
					name: call.name().into(),
					arguments: call.arguments().to_string(),
				};
			}
			Some(AgentPost::FunctionCallOutput(output)) => {
				return RealtimeItem::FunctionCallOutput {
					call_id: Self::call_id(output.call_id()),
					output: Self::output_text(view.post),
				};
			}
			Some(AgentPost::Media(_)) => view
				.post
				.files()
				.iter()
				.map(PostFile::line)
				.collect::<Vec<_>>()
				.join("\n"),
			_ => documents.read(view.post),
		};
		let text = match role {
			RealtimeRole::User => view.wrap_user_text(&text),
			_ => text,
		};
		RealtimeItem::message(role, text)
	}

	/// The longest call id a realtime conversation takes.
	const MAX_CALL_ID: usize = 32;

	/// A call's id as a realtime conversation takes it: itself where short
	/// enough, else `call_` and a hash of it, the same for the call and its
	/// output, since another provider's ids run longer, ie a typed turn's on
	/// the Responses API.
	fn call_id(id: &str) -> SmolStr {
		match id.len() <= Self::MAX_CALL_ID {
			true => id.into(),
			false => {
				format!("call_{:016x}", digest_ext::stable_u64(id.as_bytes()))
					.into()
			}
		}
	}

	/// A tool's answer as text: its text, then each file's line.
	pub(crate) fn output_text(output: &LoadedPost) -> String {
		output
			.field("text")
			.filter(|text| !text.is_empty())
			.map(str::to_string)
			.into_iter()
			.chain(output.files().iter().map(PostFile::line))
			.collect::<Vec<_>>()
			.join("\n")
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn text(author: &ActorId, thread: ThreadId, text: &str) -> LoadedPost {
		AgentPost::new_text(author.clone(), thread, text, PostStatus::Completed)
	}

	/// Records of a system seed, a person, an agent and a second person, the
	/// seed `be brief` then `hi` and the agent's `hello`.
	fn records() -> (ThreadRecords, ThreadId, ActorId, ActorId) {
		let thread = ThreadId::now();
		let mut records = ThreadRecords::new();
		let system = records.insert_actor(ThreadActor::system());
		let person = records.insert_actor(ThreadActor::user());
		let agent = records.insert_actor(ThreadActor::agent());
		records.upsert_post(text(&system, thread, "be brief"));
		records.set_seed(records.last_post().map(LoadedPost::id));
		records.upsert_post(text(&person, thread, "hi"));
		records.upsert_post(text(&agent, thread, "hello"));
		(records, thread, person, agent)
	}

	/// A typed turn's call, its id longer than a realtime conversation
	/// takes, primes with a short id its output shares.
	#[beet_core::test]
	fn shortens_a_long_call_id() {
		let (mut records, thread, _, agent) = records();
		let long = "call_0123456789abcdef0123456789abcdef";
		let call = AgentPost::new_function_call(
			agent.clone(),
			thread,
			"read-blob",
			long,
			"{}",
			PostStatus::Completed,
		);
		let call_post = call.id();
		records.upsert_post(call);
		records.upsert_post(AgentPost::new_function_call_output(
			agent.clone(),
			thread,
			call_post,
			long,
			"read",
			PostStatus::Completed,
		));
		let ids = RealtimePriming::new(&records, &agent, &default())
			.items
			.into_iter()
			.filter_map(|item| match item {
				RealtimeItem::FunctionCall { call_id, .. }
				| RealtimeItem::FunctionCallOutput { call_id, .. } => Some(call_id),
				_ => None,
			})
			.collect::<Vec<_>>();
		ids.len().xpect_eq(2);
		(ids[0].len() <= 32).xpect_true();
		ids[1].xpect_eq(ids[0].clone());
	}

	/// The seed's system post is the instructions, the rest its items in
	/// their roles, another's wrapped by its author.
	#[beet_core::test]
	fn primes_from_the_context() {
		let (records, _, _, agent) = records();
		let priming = RealtimePriming::new(&records, &agent, &default());
		priming.instructions.xpect_eq(Some("be brief".to_string()));
		priming
			.items
			.iter()
			.map(|item| item.text().unwrap())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"<post author=\"User\" author_kind=\"human\" author_id=\"user\">hi</post>"
					.to_string(),
				"hello".to_string(),
			]);
		priming
			.through
			.xpect_eq(records.last_post().map(LoadedPost::id));
	}

	/// A join is the note the thread crate makes it, and what the connection
	/// wrote itself is never forwarded back.
	#[beet_core::test]
	fn forwards_what_it_did_not_write() {
		let (mut records, thread, person, agent) = records();
		let through =
			RealtimePriming::new(&records, &agent, &default()).through;
		records.join(thread, [person.clone()], &default()).unwrap();
		let spoken = text(&person, thread, "spoken");
		let own = [spoken.id()].into_iter().collect();
		records.upsert_post(spoken);
		records.upsert_post(text(&person, thread, "typed"));
		let (items, newest) = RealtimePriming::forwarded(
			&records,
			&agent,
			through,
			&own,
			&default(),
		);
		items
			.iter()
			.map(|item| item.text().unwrap())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				records.note(&[records
					.authored(records.posts()[3].id())
					.unwrap()]),
				"<post author=\"User\" author_kind=\"human\" author_id=\"user\">typed</post>"
					.to_string(),
			]);
		newest.xpect_eq(records.last_post().map(LoadedPost::id));
	}

	/// A post another actor has in progress waits, with everything after it.
	#[beet_core::test]
	fn waits_on_a_post_in_progress() {
		let (mut records, thread, person, agent) = records();
		let through = records.last_post().map(LoadedPost::id);
		let open = AgentPost::new_text(
			person.clone(),
			thread,
			"typing",
			PostStatus::InProgress,
		);
		records.upsert_post(open.clone());
		records.upsert_post(text(&person, thread, "after"));
		let (items, newest) = RealtimePriming::forwarded(
			&records,
			&agent,
			through,
			&default(),
			&default(),
		);
		items.xpect_empty();
		newest.xpect_eq(through);
	}
}
