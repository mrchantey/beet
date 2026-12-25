//! What a person asks of a thread ([`ThreadIntent`]): the one path from the
//! composer and the rows to the thread, whichever runtime they are in.
use crate::prelude::*;
use beet_core::prelude::*;

/// Something a person asks of the thread they look at. It names no actor, no
/// thread and no id of its own to write, which are the window's to say, so
/// one from another runtime ([`ThreadTabs`]) asks for no more than its page
/// offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadIntent {
	/// Post a text.
	Post {
		/// What it says.
		text: String,
	},
	/// Answer a choice, the first answer standing.
	Choose {
		/// The [`Choice`]'s post.
		choice: PostId,
		/// The id of an option it offers.
		option: SmolStr,
	},
	/// Edit a post of theirs ([`EditPost`]).
	Edit {
		/// The post.
		post: PostId,
		/// What it says now.
		text: String,
	},
	/// Delete a post of theirs ([`DeletePost`]).
	Delete {
		/// The post.
		post: PostId,
	},
	/// Interrupt every actor of the thread ([`InterruptTurn`]).
	Stop,
	/// Read the posts before the oldest loaded.
	ReadOlder,
}

impl ThreadIntent {
	/// The longest text a person may post, in bytes.
	pub const MAX_TEXT: usize = 64 * 1024;

	/// Refuse a text saying nothing or too much.
	///
	/// ## Errors
	///
	/// Errors with what is wrong with the text, for the person to read.
	fn check_text(text: &str) -> Result {
		if text.trim().is_empty() {
			bevybail!("a post says something");
		}
		if text.len() > Self::MAX_TEXT {
			bevybail!(
				"this is {} KB, and a post holds at most {} KB",
				text.len().div_ceil(1024),
				Self::MAX_TEXT / 1024
			);
		}
		Ok(())
	}

	/// Do this in the window `window`, as `actor`, else its first User actor.
	async fn apply(
		self,
		window: &AsyncEntity,
		actor: Option<ActorId>,
	) -> Result {
		let id = window.id();
		let author = async || {
			let actor = actor.clone();
			window
				.world()
				.with(move |world: &mut World| -> Result<ActorId> {
					Self::records(world, id)?.author(actor.as_ref())
				})
				.await
		};
		match self {
			Self::Edit { post, text } => {
				Self::check_text(&text)?;
				EditPost::new(author().await?, post, text)
					.apply(window)
					.await
			}
			Self::Delete { post } => {
				DeletePost::new(author().await?, post).apply(window).await
			}
			Self::ReadOlder => {
				ThreadStore::read_older_into(window).await.map(|_| ())
			}
			now => {
				window
					.world()
					.with(move |world: &mut World| {
						now.apply_now(world, id, actor)
					})
					.await
			}
		}
	}

	/// Do this in one step, for those that write the records alone.
	fn apply_now(
		self,
		world: &mut World,
		window: Entity,
		actor: Option<ActorId>,
	) -> Result {
		let thread = world
			.get::<Thread>(window)
			.ok_or_else(|| bevyhow!("the entity {window} is no window"))?
			.id();
		let post = match self {
			Self::Post { text } => {
				Self::check_text(&text)?;
				let author =
					Self::records(world, window)?.author(actor.as_ref())?;
				AgentPost::new_text(author, thread, text, PostStatus::Completed)
			}
			Self::Choose { choice, option } => {
				let records = Self::records(world, window)?;
				if records.chosen(choice).is_some() {
					return Ok(());
				}
				let offered = records
					.post(choice)
					.and_then(|post| post.log::<Choice>())
					.ok_or_else(|| bevyhow!("{choice} is no choice here"))?;
				if offered.option(&option).is_none() {
					bevybail!(
						"`{option}` is no option of `{}`",
						offered.question
					);
				}
				let author = records.author(actor.as_ref())?;
				Chosen { option }.into_post(author, thread, choice)?
			}
			Self::Stop => {
				let actors = world.with_state::<ThreadWindows, _>(|windows| {
					windows.actors(thread).collect::<Vec<_>>()
				});
				for actor in actors {
					world.trigger(InterruptTurn::new(actor));
				}
				return Ok(());
			}
			asked => bevybail!("{asked:?} takes more than one step"),
		};
		world
			.get_mut::<ThreadRecords>(window)
			.ok_or_else(|| bevyhow!("the window {window} closed"))?
			.upsert_post(post);
		Ok(())
	}

	/// Whether this is done in one step ([`Self::apply_now`]).
	fn is_immediate(&self) -> bool {
		matches!(self, Self::Post { .. } | Self::Choose { .. } | Self::Stop)
	}

	fn records(world: &World, window: Entity) -> Result<&ThreadRecords> {
		world.get::<ThreadRecords>(window).ok_or_else(|| {
			bevyhow!(
				"the window {window} has no records to post to, has it been entered?"
			)
		})
	}
}

/// Ask a [`ThreadIntent`] of the window [`Self::window`], answered on
/// [`Self::asker`] by a [`ThreadAnswer`]. A window beside its store does it,
/// and a tab's ([`TabWindow`]) sends it to the server whose thread it shows.
#[derive(Debug, Clone, EntityEvent)]
pub struct AskThread {
	/// The window asked.
	#[event_target]
	pub window: Entity,
	/// Who hears the answer, ie the composer.
	pub asker: Entity,
	/// The actor asking, else the thread's first User actor.
	pub actor: Option<ActorId>,
	/// What is asked.
	pub intent: ThreadIntent,
}

/// What became of an [`AskThread`], heard by who asked.
#[derive(Debug, Clone, EntityEvent)]
pub struct ThreadAnswer {
	/// Who asked.
	#[event_target]
	pub asker: Entity,
	/// The window asked.
	pub window: Entity,
	/// What was asked.
	pub intent: ThreadIntent,
	/// Why it was refused, `None` where it was done.
	pub refused: Option<String>,
}

impl AskThread {
	/// The answer to this, `result` being what became of it.
	pub(crate) fn answer(self, result: Result) -> ThreadAnswer {
		ThreadAnswer {
			asker: self.asker,
			window: self.window,
			intent: self.intent,
			refused: result.err().map(|err| err.to_string()),
		}
	}
}

/// Observer: do what is asked of a window, unless it is a tab's, whose server
/// does it. What needs no store is done as it is asked.
pub(super) fn answer_ask(
	ev: On<AskThread>,
	tabs: Query<(), With<TabWindow>>,
	mut commands: AsyncCommands,
) {
	if tabs.contains(ev.window) {
		return;
	}
	let ask = ev.event().clone();
	if ask.intent.is_immediate() {
		commands.commands.queue(move |world: &mut World| {
			let result = ask.intent.clone().apply_now(
				world,
				ask.window,
				ask.actor.clone(),
			);
			answer(world, ask, result);
		});
		return;
	}
	commands.run(async move |world: AsyncWorld| {
		let window = world.entity(ask.window);
		let result = ask.intent.clone().apply(&window, ask.actor.clone()).await;
		world
			.with(move |world: &mut World| answer(world, ask, result))
			.await;
	});
}

/// Tell who asked, unless they left meanwhile.
fn answer(world: &mut World, ask: AskThread, result: Result) {
	if world.get_entity(ask.asker).is_ok() {
		world.trigger(ask.answer(result));
	}
}
