//! [`RealtimeStreamer`], an agent's voice: configuration beside its text
//! streamer, taking its turn on its connection while voice is on.
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;

/// An agent's voice, configuration beside its text streamer and never a
/// second action, since an entity has one action. While voice is on in its
/// thread ([`VoiceState`]) the agent's one turn action
/// ([`post_streamer_action_stateful`]) takes the turn on its connection
/// ([`RealtimeConnection`]); while it is off, through its text streamer. The
/// words are the [`realtime`](crate::realtime) module's.
///
/// ```bsx
/// <CreateActor name="Coach" kind="Agent" {(ModelStreamer{provider:OpenAi}, RealtimeStreamer{voice:"marin"})}/>
/// ```
///
/// A template naming nothing else about voice runs typed or spoken.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RealtimeStreamer {
	/// The provider's voice, ie `marin`; empty for the provider's default.
	pub voice: SmolStr,
	/// Who starts the agent's responses.
	pub respond: Respond,
}

/// Who starts a spoken agent's responses, the agent's own setting and never
/// the thread's ([`RealtimeStreamer::respond`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum Respond {
	/// A turn asks for one response and ends with it, the provider creating
	/// and interrupting nothing.
	#[default]
	Asked,
	/// A turn holds the connection for the life of the call, the provider's
	/// voice detection creating and cancelling responses: full duplex.
	Provider,
}

impl RealtimeStreamer {
	/// The provider the posts it writes name.
	pub fn provider_slug(&self) -> SmolStr { "openai".into() }

	/// The model the posts it writes name.
	pub fn model_slug(&self) -> SmolStr { "gpt-realtime".into() }

	/// Refuse what is not built: `respond: Provider`.
	///
	/// ## Errors
	///
	/// Errors under `respond: Provider`.
	pub(crate) fn refuse(&self) -> Result {
		match self.respond {
			Respond::Asked => Ok(()),
			Respond::Provider => bevybail!(
				"`RealtimeStreamer{{respond: Provider}}` is not built yet: a \
				 full duplex agent's turn holding its call is voice's next \
				 step, so respond `Asked`"
			),
		}
	}

	/// The provider's session settings a connection of this voice opens
	/// with: `instructions`, its voice, the person's speech transcribed, and
	/// voice detection creating no response and interrupting none, since a
	/// turn asks for each.
	///
	/// ## Errors
	///
	/// Errors when the voice is not one the provider has.
	pub fn session(
		&self,
		instructions: Option<String>,
	) -> Result<RealtimeSessionCreateRequest> {
		let voice = match self.voice.is_empty() {
			true => None,
			false => Value::Str(self.voice.clone())
				.into_serde::<VoiceIdsShared>()
				.map_err(|_| {
					bevyhow!("the provider has no voice `{}`", self.voice)
				})?
				.xmap(Box::new)
				.xsome(),
		};
		let respond = self.respond == Respond::Provider;
		RealtimeSessionCreateRequest {
			instructions,
			voice,
			input_audio_transcription: Box::new(
				RealtimeSessionInputAudioTranscription {
					model: Some("gpt-4o-mini-transcribe".into()),
					..default()
				},
			)
			.xsome(),
			turn_detection: Box::new(RealtimeSessionTurnDetection {
				r#type: Some(realtime_session_turn_detection::Type::ServerVad),
				create_response: Some(respond),
				interrupt_response: Some(respond),
				..default()
			})
			.xsome(),
			..default()
		}
		.xok()
	}

	/// This streamer of the agent at `caller` when voice is on in its
	/// thread, so its turn is spoken.
	pub(crate) async fn voiced(caller: &AsyncEntity) -> Result<Option<Self>> {
		caller
			.with_state::<(
				Query<&RealtimeStreamer>,
				ThreadRecordsQuery,
				Query<&VoiceState>,
			), _>(|entity, (streamers, query, states)| {
				let streamer = streamers.get(entity).ok()?;
				let window = query.thread_entity(entity).ok()?;
				states
					.get(window)
					.ok()
					.filter(|state| state.on())
					.map(|_| streamer.clone())
			})
			.await
	}

	/// Take the agent at `caller`'s turn on its connection: one response
	/// asked for, the microphone muted for it unless the agent yields when
	/// spoken over ([`InterruptOnPost`]), and the turn ending as it does,
	/// answering whether it was cut short. A turn dropped before its
	/// response ends cancels it.
	///
	/// ## Errors
	///
	/// Errors when the streamer is refused or the connection failed.
	pub(crate) async fn take_turn(self, caller: AsyncEntity) -> Result<bool> {
		self.refuse()?;
		let mut guard = AskGuard::begin(caller).await?;
		let end = guard.end.take().unwrap().wait().await;
		guard.finish().await?;
		match end {
			ResponseEnd::Completed => false,
			ResponseEnd::Cancelled | ResponseEnd::Closed => true,
			ResponseEnd::Failed(_) => false,
		}
		.xok()
	}
}

/// Holds a spoken turn's ask, so a turn dropped before its response ends,
/// ie its call cancelled by an interrupt or a `Race`, cancels the response
/// in a task of its own: the drop guard pattern of `beet_action`'s README.
struct AskGuard {
	caller: AsyncEntity,
	spawner: AsyncSpawner,
	id: u64,
	end: Option<OnceValueRx<ResponseEnd>>,
	finished: bool,
}

impl AskGuard {
	/// Ask for the response of the agent at `caller`'s turn.
	async fn begin(caller: AsyncEntity) -> Result<Self> {
		let (spawner, (id, end)) = caller
			.with_world(|world, entity| -> Result<_> {
				let mute = !world.entity(entity).contains::<InterruptOnPost>();
				let spawner = world.resource::<AsyncSpawner>().clone();
				(spawner, RealtimeCall::ask(world, entity, mute)?).xok()
			})
			.await??;
		Self {
			caller,
			spawner,
			id,
			end: Some(end),
			finished: false,
		}
		.xok()
	}

	/// Let go of the ask once its response has ended.
	async fn finish(mut self) -> Result {
		self.finished = true;
		let id = self.id;
		self.caller
			.with_world(move |world, entity| {
				RealtimeCall::release(world, entity, id, false)
			})
			.await
	}
}

impl Drop for AskGuard {
	fn drop(&mut self) {
		if self.finished {
			return;
		}
		let (caller, id) = (self.caller.clone(), self.id);
		self.spawner
			.spawn(async move {
				// a despawned agent has no call left to cancel
				let _ = caller
					.with_world(move |world, entity| {
						RealtimeCall::release(world, entity, id, true)
					})
					.await;
			})
			.detach();
	}
}

/// What the voice tests share: a spoken chat over a store, its provider a
/// [`MockRealtime`] declared above it, so the template names nothing about
/// voice but its agent's [`RealtimeStreamer`].
#[cfg(all(test, feature = "agent"))]
pub(crate) mod voice_test {
	use crate::prelude::*;
	use crate::realtime::*;
	use crate::types::hold_thread::held_test::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A turn based chat looped `times`, a person's turn then a spoken
	/// agent's, the agent answering typed with an echo while voice is off.
	pub fn chat(times: usize) -> String {
		format!(
			r#"<RepeatTimes total_times={times} {{RunThread}}>
	<Thread {{(Sequence, MountThreadStore{{path:"chat"}})}}>
		<CreateActor name="System" kind="System"><CreatePost text="be brief"/></CreateActor>
		<CreateActor name="Person" kind="User" {{UserInput}}/>
		<CreateActor name="Agent" kind="Agent" {{(MockPostStreamer, RealtimeStreamer)}}/>
	</Thread>
</RepeatTimes>"#
		)
	}

	/// An app over `store` holding `chat`, `mock` declared above it,
	/// answering the app and the chat's root.
	pub async fn spoken(
		store: &BlobStore,
		chat: &str,
		mock: MockRealtime,
	) -> (App, Entity) {
		let (mut app, router, _) = url_space(&[], chat).await;
		app.world_mut().entity_mut(router).insert((
			store.clone(),
			JsonTableStore::over(store.clone()).unwrap(),
			mock,
		));
		let root = app
			.world_mut()
			.query_filtered::<Entity, With<RunThread>>()
			.single(app.world())
			.unwrap();
		(app, root)
	}

	/// Start the chat at `root`, with `--voice` when `voice`, answering
	/// whether its behavior has finished.
	pub fn start(app: &mut App, root: Entity, voice: bool) -> Store<bool> {
		let done = Store::default();
		let request = match voice {
			true => Request::get("chat").with_param("voice", "true"),
			false => Request::get("chat"),
		};
		app.world_mut()
			.run_async(async move |world: AsyncWorld| -> Result {
				world.entity(root).call::<Request, Outcome>(request).await?;
				done.set(true);
				Ok(())
			});
		done
	}

	/// The chat's window.
	pub fn window(world: &mut World) -> Entity {
		world
			.query_filtered::<Entity, With<Thread>>()
			.single(world)
			.unwrap()
	}

	/// The posts of the chat that are not logs, each `author: text`, its
	/// status beside it when not completed.
	pub fn said(world: &mut World) -> Vec<String> {
		let Some(records) = world.query::<&ThreadRecords>().iter(world).next()
		else {
			return Vec::new();
		};
		records
			.content_posts()
			.map(|view| match view.post.status() {
				PostStatus::Completed => {
					format!("{}: {}", view.post.author(), view.post)
				}
				status => {
					format!(
						"{}: {} ({status:?})",
						view.post.author(),
						view.post
					)
				}
			})
			.collect()
	}

	/// The mock declared above the chat.
	pub fn mock(world: &mut World) -> MockRealtime {
		world
			.query::<&MockRealtime>()
			.single(world)
			.unwrap()
			.clone()
	}

	/// What the mock's connections saw, each in a word: `connected` with its
	/// instructions, an item's text, `create`, `cancel`, `muted`, `open`
	/// and `closed`.
	pub fn heard(world: &mut World) -> Vec<String> {
		mock(world)
			.records()
			.into_iter()
			.map(|record| match record {
				MockRecord::Connected(session) => format!(
					"connected: {}",
					session.instructions.unwrap_or_default()
				),
				MockRecord::Sent(RealtimeClientEvent::ItemCreate { item }) => {
					format!("item: {}", item.text().unwrap_or_default())
				}
				MockRecord::Sent(RealtimeClientEvent::ResponseCreate) => {
					"create".into()
				}
				MockRecord::Sent(RealtimeClientEvent::ResponseCancel) => {
					"cancel".into()
				}
				MockRecord::Sent(event) => format!("{event:?}"),
				MockRecord::Muted(true) => "muted".into(),
				MockRecord::Muted(false) => "open".into(),
				MockRecord::Closed => "closed".into(),
			})
			.collect()
	}

	/// The kind and author of each voice flip in the chat.
	pub fn flips(world: &mut World) -> Vec<String> {
		let window = window(world);
		world
			.get::<ThreadRecords>(window)
			.unwrap()
			.posts()
			.iter()
			.filter(|post| {
				matches!(
					post.kind(),
					PostKind::VoiceOpened | PostKind::VoiceClosed
				)
			})
			.map(|post| format!("{}: {}", post.author(), post.kind()))
			.collect()
	}

	/// Post `text` typed by the person.
	pub fn type_post(world: &mut World, text: &str) {
		let window = window(world);
		post(world, window, actor_id!("person"), text);
	}

	/// The note a run of joins is read as, by the person and the agent.
	pub fn joined(world: &mut World) -> String {
		let window = window(world);
		let records = world.get::<ThreadRecords>(window).unwrap();
		let joins = records
			.posts()
			.iter()
			.filter(|post| SessionOpened::opens(post))
			.filter_map(|post| records.authored(post.id()))
			.collect::<Vec<_>>();
		records.note(&joins)
	}

	/// Each text, as another actor's post reads to the agent.
	pub fn wrapped(text: &str) -> String {
		format!(
			"<post author=Person author_kind=human author_id=person>{text}</post>"
		)
	}
}

#[cfg(all(test, feature = "agent"))]
mod test {
	use super::voice_test::*;
	use crate::prelude::*;
	use crate::realtime::*;
	use crate::types::hold_thread::held_test::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A turn based thread runs spoken from a template naming nothing about
	/// voice but its agent's `RealtimeStreamer`: the turns alternate, the
	/// microphone muted for each of the agent's, and every transcript lands
	/// as a post by the actor who spoke it.
	#[beet_core::test]
	async fn a_turn_based_thread_alternates() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(2),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Reply("hi there".into()),
				MockVoice::Said("how are you".into()),
				MockVoice::Reply("well".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			[
				"system: be brief",
				"person: hello",
				"agent: hi there",
				"person: how are you",
				"agent: well",
			]
			.map(String::from)
			.to_vec(),
		);
		let joined = joined(app.world_mut());
		heard(app.world_mut()).xpect_eq(vec![
			"connected: be brief".to_string(),
			format!("item: {joined}"),
			"muted".into(),
			"create".into(),
			"open".into(),
			"muted".into(),
			"create".into(),
			"open".into(),
		]);
	}

	/// A streaming transcript is a post in progress, the agent's carrying its
	/// response, completed as its transcript does.
	#[beet_core::test]
	async fn a_streaming_transcript_is_a_post_in_progress() {
		let store = BlobStore::temp();
		let gate = MockGate::default();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Hold("thinking".into()),
			])
			.with_gate(gate.clone()),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "streamed", |world| {
			said(world).contains(&"agent: thinking (InProgress)".to_string())
		});
		let window = window(app.world_mut());
		let records = app.world().get::<ThreadRecords>(window).unwrap();
		let streaming = records.in_progress().next().unwrap();
		let meta = records.meta(streaming.id()).unwrap();
		meta.provider_slug.as_str().xpect_eq("openai");
		meta.response_stored.xpect_false();
		gate.release();
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			["system: be brief", "person: hello", "agent: thinking"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A spoken turn cut short cancels its response, its post closed as
	/// interrupted and the microphone opened again.
	#[beet_core::test]
	async fn an_interrupted_turn_cancels_its_response() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Hold("thinking".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "streamed", |world| {
			said(world).contains(&"agent: thinking (InProgress)".to_string())
		});
		let agent = app
			.world_mut()
			.query_filtered::<Entity, With<RealtimeStreamer>>()
			.single(app.world())
			.unwrap();
		app.world_mut().trigger(InterruptTurn::new(agent));
		pump_until(&mut app, "finished", |_| done.get());
		pump_until(&mut app, "opened", |world| {
			heard(world).last().is_some_and(|heard| heard == "open")
		});
		said(app.world_mut()).xpect_eq(
			[
				"system: be brief",
				"person: hello",
				"agent: thinking (Interrupted)",
			]
			.map(String::from)
			.to_vec(),
		);
		heard(app.world_mut())[2..].to_vec().xpect_eq(
			["muted", "create", "cancel", "open"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A typed post reaches the connection as an item, and passes the
	/// person's turn as any post does.
	#[beet_core::test]
	async fn a_typed_post_reaches_the_connection() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([MockVoice::Reply("noted".into())]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "connected", |world| heard(world).len() == 2);
		type_post(app.world_mut(), "typed");
		pump_until(&mut app, "finished", |_| done.get());
		heard(app.world_mut())[2..].to_vec().xpect_eq(vec![
			format!("item: {}", wrapped("typed")),
			"muted".into(),
			"create".into(),
			"open".into(),
		]);
		said(app.world_mut()).xpect_eq(
			["system: be brief", "person: typed", "agent: noted"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A thread run once typed and once spoken continues one stored thread,
	/// the spoken run primed with what was typed.
	#[beet_core::test]
	async fn typed_then_spoken_continues_one_thread() {
		let store = BlobStore::temp();
		let (mut app, root) =
			spoken(&store, &chat(1), MockRealtime::default()).await;
		let done = start(&mut app, root, false);
		pump_until(&mut app, "entered", |world| {
			world
				.query::<&ThreadRecords>()
				.iter(world)
				.any(|records| !records.is_empty())
		});
		type_post(app.world_mut(), "typed hi");
		pump_until(&mut app, "finished typed", |_| done.get());
		pump_for(&mut app, Duration::from_millis(50));
		drop(app);

		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("spoken hi".into()),
				MockVoice::Reply("spoken back".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished spoken", |_| done.get());
		pump_for(&mut app, Duration::from_millis(50));
		let heard = heard(app.world_mut());
		heard[0].xpect_eq("connected: be brief");
		heard
			.contains(&format!("item: {}", wrapped("typed hi")))
			.xpect_true();
		heard
			.contains(&"item: you said: typed hi".to_string())
			.xpect_true();
		let stored = stored(&store, "chat").await;
		stored.len().xpect_eq(1);
		texts(&stored[0].1).xpect_eq(
			[
				"be brief",
				"typed hi",
				"you said: typed hi",
				"spoken hi",
				"spoken back",
			]
			.map(String::from)
			.to_vec(),
		);
	}

	/// Turning voice off mid thread closes the connection, the agent
	/// answering typed, and turning it on again opens one primed with the
	/// posts since, each flip a log by the person.
	#[beet_core::test]
	async fn toggling_voice_reopens_primed() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(2),
			MockRealtime::with_script([
				MockVoice::Said("one".into()),
				MockVoice::Reply("first".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "answered", |world| {
			said(world).contains(&"agent: first".to_string())
		});
		let window = window(app.world_mut());
		VoiceState::set(app.world_mut(), window, false, None).unwrap();
		pump_until(&mut app, "hung up", |world| {
			heard(world).last().is_some_and(|heard| heard == "closed")
		});
		type_post(app.world_mut(), "typed");
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut())
			.last()
			.unwrap()
			.xpect_eq("agent: you said: typed");
		VoiceState::set(app.world_mut(), window, true, None).unwrap();
		pump_until(&mut app, "reconnected", |world| {
			heard(world)
				.iter()
				.filter(|heard| *heard == "closed")
				.count() == 1
				&& heard(world)
					.iter()
					.filter(|heard| heard.starts_with("connected"))
					.count() == 2
		});
		let heard = heard(app.world_mut());
		let reopened =
			heard.iter().position(|heard| heard == "closed").unwrap();
		heard[reopened + 1..]
			.iter()
			.filter(|heard| heard.starts_with("item"))
			.cloned()
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				format!("item: {}", joined(app.world_mut())),
				format!("item: {}", wrapped("one")),
				"item: first".into(),
				format!("item: {}", wrapped("typed")),
				"item: you said: typed".into(),
			]);
		flips(app.world_mut()).xpect_eq(
			[
				"person: voice_opened",
				"person: voice_closed",
				"person: voice_opened",
			]
			.map(String::from)
			.to_vec(),
		);
	}
}
