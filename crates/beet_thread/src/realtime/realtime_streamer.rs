//! [`RealtimeStreamer`], an agent's voice: configuration beside its text
//! streamer, taking its turn on its connection while voice is on.
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;

/// An agent's voice, configuration beside its text streamer and never a
/// second action, since an entity has one action. While voice is on in its
/// thread ([`VoiceState`]) the agent's one turn action
/// ([`PostStreamer::take_turn`]) takes the turn on its connection
/// ([`RealtimeConnection`]); while it is off, through its text streamer. The
/// words are the [`realtime`](crate::realtime) module's.
///
/// ```bsx
/// <CreateActor name="Coach" kind="Agent" {(ModelStreamer{provider:OpenAi}, RealtimeStreamer{voice:"marin", delegate:"work"})}>
/// 	<Router>
/// 		<Route path="work" {ThreadRoute{source:Document("templates/Worker.bsx"), message:"{prompt}"}}/>
/// 	</Router>
/// </CreateActor>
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
	/// The route of the agent's own url space the delegate tool requests,
	/// ie a [`ThreadRoute`] posting `{prompt}`; empty for no delegate tool.
	pub delegate: SmolStr,
	/// Whether the delegate continues the conversation so far, its thread a
	/// branch of the delegating post (`--branch-of`), which its mount's store
	/// must hold.
	pub branch: bool,
	/// The microphone a native connection hears, by device name, ie
	/// `beet-rig-mic`; empty for the default.
	pub microphone: SmolStr,
	/// The speaker a native connection plays on, by device name; empty for
	/// the default.
	pub speaker: SmolStr,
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
	/// The name of voice's silence tool, letting the model say nothing.
	pub const SILENCE: &str = "silence";
	/// The name of voice's delegate tool, handing long work to a text agent.
	pub const DELEGATE: &str = "delegate";

	/// The provider the posts it writes name.
	pub fn provider_slug(&self) -> SmolStr { "openai".into() }

	/// The model the posts it writes name.
	pub fn model_slug(&self) -> SmolStr { RealtimeSession::MODEL.into() }

	/// The provider's session settings a connection of this voice opens
	/// with: `instructions`, its voice, the person's speech transcribed,
	/// voice detection creating and interrupting responses only under
	/// [`Respond::Provider`], and as tools the agent's `tools` beside voice's
	/// own, the silence tool and the delegate tool where it names a route.
	///
	/// ## Errors
	///
	/// Errors when the voice is not one the provider has, or one of `tools`
	/// shares a name with voice's own.
	pub fn session(
		&self,
		instructions: Option<String>,
		tools: &[ToolDefinition],
	) -> Result<RealtimeSession> {
		let voice = match self.voice.is_empty() {
			true => None,
			false if RealtimeSession::VOICES.contains(&self.voice.as_str()) => {
				Some(self.voice.clone())
			}
			false => bevybail!(
				"the provider has no voice `{}`, only {}",
				self.voice,
				RealtimeSession::VOICES.join(", ")
			),
		};
		let respond = self.respond == Respond::Provider;
		RealtimeSession {
			model: Some(self.model_slug()),
			instructions,
			audio: RealtimeAudio {
				input: RealtimeAudioInput {
					transcription: Some(RealtimeTranscription {
						model: RealtimeSession::TRANSCRIPTION_MODEL.into(),
					}),
					noise_reduction: None,
					turn_detection: Some(RealtimeTurnDetection {
						r#type: RealtimeVad::ServerVad,
						create_response: respond,
						interrupt_response: respond,
						silence_duration_ms: Some(
							RealtimeSession::SILENCE_DURATION.as_millis()
								as u32,
						),
					}),
				},
				output: RealtimeAudioOutput { voice },
			},
			tools: self.tools(tools)?,
			tool_choice: Some("auto".into()),
		}
		.xok()
	}

	/// What a connection of this voice opens with: [`Self::session`], the
	/// agent's key and its devices.
	///
	/// ## Errors
	///
	/// Errors as [`Self::session`] does.
	pub fn config(
		&self,
		instructions: Option<String>,
		tools: &[ToolDefinition],
		key: Option<StoredSecret>,
	) -> Result<RealtimeConfig> {
		RealtimeConfig {
			session: self.session(instructions, tools)?,
			key,
			microphone: self.microphone.clone(),
			speaker: self.speaker.clone(),
		}
		.xok()
	}

	/// The session's tools: each of the agent's routes by its encoded name,
	/// then voice's own.
	fn tools(&self, tools: &[ToolDefinition]) -> Result<Vec<RealtimeTool>> {
		let function =
			|name: &str, description: &str, parameters: Value| RealtimeTool {
				name: name.into(),
				description: description.into(),
				parameters,
			};
		let mut declared = Vec::new();
		for func in tools.iter().filter_map(|tool| match tool {
			ToolDefinition::Function(func) => Some(func),
			ToolDefinition::Provider(_) => None,
		}) {
			let name = FunctionToolDefinition::encode_name(func.path());
			if name == Self::SILENCE || name == Self::DELEGATE {
				bevybail!(
					"the agent's tool `{}` shares its name with voice's own \
					 `{name}` tool: mount it at another path",
					func.path()
				);
			}
			declared.push(function(
				&name,
				func.description(),
				func.params_schema().clone().into_inner(),
			));
		}
		declared.push(function(
			Self::SILENCE,
			"Say nothing at all, ie after a progress update or a note that needs no reply.",
			value!({"type": "object", "properties": {}}),
		));
		if !self.delegate.is_empty() {
			declared.push(function(
				Self::DELEGATE,
				"Hand long work to a text agent, passing the person's own words verbatim as `prompt`. Its progress arrives as `<progress>` notes, and its result as this call's output, which you then say briefly, never reading code aloud.",
				value!({
					"type": "object",
					"properties": {"prompt": {"type": "string"}},
					"required": ["prompt"],
				}),
			));
		}
		declared.xok()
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

	/// Take the agent at `caller`'s turn on its connection, answering
	/// whether it was cut short. A compacting agent compacts first, as
	/// before any model call, reconnecting primed from the summary when it
	/// wrote one. Under [`Respond::Asked`] one response is asked for, the
	/// microphone muted for it unless the agent yields when spoken over
	/// ([`InterruptOnPost`]), the turn ending as it does; under
	/// [`Respond::Provider`] the turn holds the call until it closes. A turn
	/// dropped first cancels its response, or hangs up the call it held.
	///
	/// ## Errors
	///
	/// Errors when compaction fails or the connection failed.
	pub(crate) async fn take_turn(self, caller: AsyncEntity) -> Result<bool> {
		if Compact::prepare(&caller).await? {
			caller
				.with_world(|world, entity| {
					RealtimeCall::reconnect(world, entity)
				})
				.await??;
		}
		let mut guard = CallGuard::begin(caller, self.respond).await?;
		let end = guard.end.take().unwrap().wait().await;
		guard.finish().await?;
		match end {
			ResponseEnd::Completed => false,
			ResponseEnd::Cancelled => true,
			ResponseEnd::Closed => self.respond == Respond::Asked,
			ResponseEnd::Failed(_) => false,
		}
		.xok()
	}
}

/// Holds a spoken turn's place on its call: the response it asked for, or
/// the call itself under [`Respond::Provider`]. A turn dropped first, ie
/// its call cancelled by an interrupt or a `Race`, cancels the response or
/// hangs up the call in a task of its own: the drop guard pattern of
/// `beet_action`'s README.
struct CallGuard {
	caller: AsyncEntity,
	spawner: AsyncSpawner,
	/// The ask held, `None` for a held call.
	ask: Option<u64>,
	end: Option<OnceValueRx<ResponseEnd>>,
	finished: bool,
}

impl CallGuard {
	/// Ask for the response of the agent at `caller`'s turn, or hold its
	/// call, as `respond` says.
	async fn begin(caller: AsyncEntity, respond: Respond) -> Result<Self> {
		let (spawner, (ask, end)) = caller
			.with_world(move |world, entity| -> Result<_> {
				let spawner = world.resource::<AsyncSpawner>().clone();
				let held = match respond {
					Respond::Asked => {
						let mute =
							!world.entity(entity).contains::<InterruptOnPost>();
						let (id, end) = RealtimeCall::ask(world, entity, mute)?;
						(Some(id), end)
					}
					Respond::Provider => {
						(None, RealtimeCall::hold(world, entity)?)
					}
				};
				(spawner, held).xok()
			})
			.await??;
		Self {
			caller,
			spawner,
			ask,
			end: Some(end),
			finished: false,
		}
		.xok()
	}

	/// Let go once the response or the call has ended.
	async fn finish(mut self) -> Result {
		self.finished = true;
		let ask = self.ask;
		self.caller
			.with_world(move |world, entity| {
				Self::release(world, entity, ask, false)
			})
			.await
	}

	/// Let go of `ask`, cancelling it when `cut`, or hang up a held call.
	fn release(world: &mut World, entity: Entity, ask: Option<u64>, cut: bool) {
		match ask {
			Some(id) => RealtimeCall::release(world, entity, id, cut),
			None => RealtimeCall::hang_up(world, entity),
		}
	}
}

impl Drop for CallGuard {
	fn drop(&mut self) {
		if self.finished {
			return;
		}
		let (caller, ask) = (self.caller.clone(), self.ask);
		self.spawner
			.spawn(async move {
				// a despawned agent has no call left to cancel
				let _ = caller
					.with_world(move |world, entity| {
						Self::release(world, entity, ask, true)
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

	/// The spread of [`chat`]'s agent: a text streamer echoing, and a voice.
	pub const AGENT: &str = "(MockPostStreamer, RealtimeStreamer)";

	/// A turn based chat looped `times`, a person's turn then a spoken
	/// agent's, the agent answering typed with an echo while voice is off.
	pub fn chat(times: usize) -> String { chat_with(times, AGENT, "") }

	/// [`chat`] with `agent` as its agent's spread, ie [`AGENT`] beside
	/// `InterruptOnPost`, and `children` beneath it, ie its `<Router>`.
	pub fn chat_with(times: usize, agent: &str, children: &str) -> String {
		format!(
			r#"<RepeatTimes total_times={times} {{RunThread}}>
	<Thread {{(Sequence, MountThreadStore{{path:"chat"}})}}>
		<CreateActor name="System" kind="System"><CreatePost text="be brief"/></CreateActor>
		<CreateActor name="Person" kind="User" {{UserInput}}/>
		<CreateActor name="Agent" kind="Agent" {{{agent}}}>{children}</CreateActor>
	</Thread>
</RepeatTimes>"#
		)
	}

	/// A full duplex call: the person and an agent the provider responds
	/// for, at once, raced against hanging up once the person says `bye`.
	pub fn call() -> String {
		r#"<RepeatTimes total_times=1 {RunThread}>
	<Thread {(Race, MountThreadStore{path:"chat"})}>
		<CreateActor name="System" kind="System"><CreatePost text="be brief"/></CreateActor>
		<Parallel>
			<CreateActor name="Person" kind="User" {UserInput}/>
			<CreateActor name="Agent" kind="Agent" {(MockPostStreamer, RealtimeStreamer{respond:Provider})}/>
		</Parallel>
		<HangUpOnBye/>
	</Thread>
</RepeatTimes>"#
			.into()
	}

	/// A condition passing once anyone in its thread has said `bye`, a
	/// call's end: a wait signalled by [`hear_bye`], as a person's turn is,
	/// so it needs no timer, which a browser's test never fires.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	#[require(Action<(), Outcome> = Action::new_async(hang_up_on_bye))]
	pub struct HangUpOnBye;

	/// A [`HangUpOnBye`] waiting.
	#[derive(Component)]
	pub(crate) struct Listening(Option<OnceValue<()>>);

	async fn hang_up_on_bye(cx: ActionContext) -> Result<Outcome> {
		let (signal, heard) = OnceValue::oneshot();
		cx.caller.insert(Listening(Some(signal))).await?;
		heard.wait().await;
		Outcome::PASS.xok()
	}

	/// Signal each [`HangUpOnBye`] whose thread holds a `bye` said in full:
	/// a transcript's words land before its completion does.
	pub fn hear_bye(
		mut listening: Populated<(Entity, &mut Listening)>,
		query: ThreadRecordsQuery,
	) {
		for (entity, mut listening) in listening.iter_mut() {
			let bye = query.records(entity).is_ok_and(|records| {
				records.content_posts().any(|view| {
					view.post.status() == PostStatus::Completed
						&& view.post.to_string() == "bye"
				})
			});
			if bye && let Some(signal) = listening.0.take() {
				signal.signal(());
			}
		}
	}

	/// An `App` over `store` holding `chat`, `mock` declared above it,
	/// answering the `App` and the chat's root.
	pub async fn spoken(
		store: &BlobStore,
		chat: &str,
		mock: MockRealtime,
	) -> (App, Entity) {
		spoken_with(store, &[], chat, mock).await
	}

	/// [`spoken`] with each of `documents` in the store, by its path.
	pub async fn spoken_with(
		store: &BlobStore,
		documents: &[(&str, &str)],
		chat: &str,
		mock: MockRealtime,
	) -> (App, Entity) {
		for (path, source) in documents {
			store
				.insert(&FwdPath::new(*path).unwrap(), source.to_string())
				.await
				.unwrap();
		}
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>()
			.register_type::<HangUpOnBye>()
			.add_systems(PostUpdate, hear_bye);
		let (mut app, router, _) = url_space_in(app, &[], chat).await;
		let linked =
			crate::streaming::request_test::link(&mut app, store).await;
		app.world_mut().entity_mut(router).insert((
			store.clone(),
			linked,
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

	/// The chat's window, the thread its spoken agent is in, among any a
	/// tool spawned.
	pub fn window(world: &mut World) -> Entity {
		let agent = world
			.query_filtered::<Entity, With<RealtimeStreamer>>()
			.single(world)
			.unwrap();
		world
			.with_state::<(Query<&ChildOf>, Query<(), With<Thread>>), _>(
				|(parents, threads)| {
					parents
						.iter_ancestors(agent)
						.find(|ancestor| threads.contains(*ancestor))
				},
			)
			.unwrap()
	}

	/// The posts of the chat that are not logs, each `author: text`, its
	/// status beside it when not completed.
	pub fn said(world: &mut World) -> Vec<String> {
		let window = window(world);
		let Some(records) = world.get::<ThreadRecords>(window) else {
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
	/// instructions, an item's text, a call's output, `create`, `cancel`,
	/// `muted`, `open`, `silenced` and `closed`.
	pub fn heard(world: &mut World) -> Vec<String> {
		mock(world)
			.records()
			.into_iter()
			.map(|record| match record {
				MockRecord::Connected(session) => format!(
					"connected: {}",
					session.instructions.unwrap_or_default()
				),
				MockRecord::Sent(RealtimeClientEvent::ItemCreate {
					item: RealtimeItem::FunctionCallOutput { output, .. },
				}) => format!("output: {output}"),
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
				MockRecord::Silenced => "silenced".into(),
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
			"<post author=\"Person\" author_kind=\"human\" author_id=\"person\">{text}</post>"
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

	/// Speech transcribed as nothing, ie a noise, is no post, so it never
	/// passes the person's turn.
	#[beet_core::test]
	async fn nothing_heard_is_no_post() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("".into()),
				MockVoice::Said("hello".into()),
				MockVoice::Reply("hi there".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			["system: be brief", "person: hello", "agent: hi there"]
				.map(String::from)
				.to_vec(),
		);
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
		let heard = heard(app.world_mut());
		heard[2..7].to_vec().xpect_eq(
			["muted", "create", "cancel", "silenced", "open"]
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

	/// The session the mock's `n`th connection opened with.
	fn session(app: &mut App, n: usize) -> RealtimeSession {
		mock(app.world_mut())
			.records()
			.into_iter()
			.filter_map(|record| match record {
				MockRecord::Connected(session) => Some(session),
				_ => None,
			})
			.nth(n)
			.unwrap()
	}

	/// Whether the provider's voice detection creates and interrupts
	/// responses in `session`.
	fn detects(session: &RealtimeSession) -> (bool, bool) {
		let detection = session.audio.input.turn_detection.as_ref().unwrap();
		(detection.create_response, detection.interrupt_response)
	}

	/// Semi duplex: speech over a yielding agent's reply is beet's own
	/// interrupt, the provider interrupting nothing: a cancel, the speaker
	/// silenced and the item truncated to what was heard, the reply closed
	/// as interrupted and the person answered next.
	#[beet_core::test]
	async fn speech_over_a_yielding_agent_interrupts_it() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat_with(
				2,
				"(MockPostStreamer, RealtimeStreamer, InterruptOnPost)",
				"",
			),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Hold("thinking".into()),
				MockVoice::Said("stop".into()),
				MockVoice::Reply("answered".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			[
				"system: be brief",
				"person: hello",
				"agent: thinking (Interrupted)",
				"person: stop",
				"agent: answered",
			]
			.map(String::from)
			.to_vec(),
		);
		detects(&session(&mut app, 0)).xpect_eq((false, false));
		let heard = heard(app.world_mut());
		// the microphone stays open for an agent that yields
		heard.contains(&"muted".to_string()).xpect_false();
		let cancel = heard.iter().position(|heard| heard == "cancel").unwrap();
		heard[cancel + 1].xpect_eq("silenced");
		heard
			.iter()
			.filter(|heard| *heard == "create")
			.count()
			.xpect_eq(2);
	}

	/// Full duplex: the provider responds for the agent, its turn holding
	/// the call. Speech over the agent's reply sends no cancel from beet,
	/// the provider's own leaving the reply interrupted and the speaker
	/// silenced, and beet asks for no response.
	#[beet_core::test]
	async fn the_provider_decides_in_a_call() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&call(),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Hold("a long answer".into()),
				MockVoice::Said("wait".into()),
				MockVoice::Reply("sure".into()),
				MockVoice::Said("bye".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			[
				"system: be brief",
				"person: hello",
				"agent: a long answer (Interrupted)",
				"person: wait",
				"agent: sure",
				"person: bye",
			]
			.map(String::from)
			.to_vec(),
		);
		detects(&session(&mut app, 0)).xpect_eq((true, true));
		let heard = heard(app.world_mut());
		heard.contains(&"cancel".to_string()).xpect_false();
		heard.contains(&"create".to_string()).xpect_false();
		heard.contains(&"silenced".to_string()).xpect_true();
	}

	/// A call's end condition ends it, its agent's turn dropped and the
	/// connection it held hung up; turning voice on opened none for it,
	/// since its turn opens its own.
	#[beet_core::test]
	async fn hanging_up_ends_the_call() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&call(),
			MockRealtime::with_script([MockVoice::Said("bye".into())]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		pump_until(&mut app, "hung up", |world| {
			heard(world).last().is_some_and(|heard| heard == "closed")
		});
		heard(app.world_mut())
			.iter()
			.filter(|heard| heard.starts_with("connected"))
			.count()
			.xpect_eq(1);
		app.world_mut()
			.query::<&RealtimeCall>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
	}

	/// A connection dropping mid reply is opened again at once, primed with
	/// the thread so far: the reply cut short closes as interrupted, the
	/// person is told the agent is reconnecting, and the turn waiting on the
	/// reply is answered on the new connection.
	#[beet_core::test]
	async fn a_dropped_connection_reconnects() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Hold("a long answer".into()),
				MockVoice::Disconnect,
				MockVoice::Reply("as I was saying".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			[
				"system: be brief",
				"person: hello",
				"agent: a long answer (Interrupted)",
				"agent: as I was saying",
			]
			.map(String::from)
			.to_vec(),
		);
		let window = window(app.world_mut());
		app.world()
			.get::<ThreadRecords>(window)
			.unwrap()
			.posts()
			.iter()
			.filter(|post| post.kind() == &PostKind::VoiceReconnecting)
			.count()
			.xpect_eq(1);
		let heard = heard(app.world_mut());
		let reopened =
			heard.iter().position(|heard| heard == "closed").unwrap();
		let again = &heard[reopened + 1..];
		again[0].as_str().xpect_starts_with("connected");
		again
			.iter()
			.any(|heard| {
				heard.starts_with("item: <post") && heard.contains("hello")
			})
			.xpect_true();
		again
			.contains(&"item: a long answer".to_string())
			.xpect_true();
		again.contains(&"create".to_string()).xpect_true();
	}

	/// A compacting spoken agent past its `threshold` compacts before it answers,
	/// tells the person it is reconnecting, and reconnects primed from the
	/// summary, no summarised post in any item of the new connection.
	#[beet_core::test]
	async fn a_compacting_agent_reconnects_on_its_summary() {
		let store = BlobStore::temp();
		let long = format!("LONG-POST {}", "words ".repeat(200));
		let (mut app, root) = spoken_with(
			&store,
			&[("Fixed.bsx", crate::types::compact::test::FIXED)],
			&chat_with(
				1,
				r#"(MockPostStreamer, RealtimeStreamer, Compact{template:Document("Fixed.bsx"), threshold:200, keep:60})"#,
				"",
			),
			MockRealtime::with_script([
				MockVoice::Said(long),
				MockVoice::Reply("noted".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut())
			.last()
			.unwrap()
			.xpect_eq("agent: noted");
		let window = window(app.world_mut());
		let records = app.world().get::<ThreadRecords>(window).unwrap();
		records
			.posts()
			.iter()
			.filter(|post| post.kind() == &PostKind::Compaction)
			.count()
			.xpect_greater_than(0);
		// however many steps it took, one reconnect
		records
			.posts()
			.iter()
			.filter(|post| post.kind() == &PostKind::VoiceReconnecting)
			.map(|post| post.author().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["agent".to_string()]);
		let heard = heard(app.world_mut());
		let reopened =
			heard.iter().position(|heard| heard == "closed").unwrap();
		heard[reopened + 1].as_str().xpect_starts_with("connected");
		let items = heard[reopened + 1..]
			.iter()
			.filter(|heard| heard.starts_with("item"))
			.cloned()
			.collect::<Vec<_>>();
		items
			.iter()
			.any(|item| item.contains("FIXED-SUMMARY"))
			.xpect_true();
		items
			.iter()
			.any(|item| item.contains("LONG-POST"))
			.xpect_false();
	}
}
