use crate::o11s::ReasoningEffort;
use crate::o11s::request::ReasoningParam;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::*;

#[cfg(feature = "action")]
use crate::realtime::*;
#[cfg(feature = "action")]
use beet_action::prelude::*;

#[derive(Default)]
pub struct ThreadPlugin {}

impl Plugin for ThreadPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(AsyncPlugin, RouterPlugin, NetPlugin)>();
		// a `PostRef` and each id read from a flag, a param or markup
		PostRef::register_literal();
		ThreadId::register_literal();
		ActorId::register_literal();
		PostId::register_literal();

		#[cfg(feature = "action")]
		app.install_types::<ActionPlugin>()
			// agent-loop control flow, as markup. `StoreToolset` is registered
			// upstream by `RouterPlugin` (init above).
			.register_type::<RepeatWhileFunctionCallOutput>()
			// markup verb: the thread's `Request -> Outcome` entry point, plus the
			// `CallOnStart` that calls it on the entry's start sweep. Owns no
			// action slot.
			.register_type::<RunThread>()
			// a route building a thread per request
			.register_type::<ThreadRoute>()
			// a route holding its thread's behavior while it is attended,
			// joined one window at a time per folder, and the facts a
			// held tree reads
			.register_type::<HoldThread>()
			.register_type::<HoldUntil>()
			// a thread a page opens, joined when a surface holds the page
			.register_type::<PageWindow>()
			.init_resource::<ThreadJoins>()
			.add_observer(attend_held_thread)
			.add_observer(leave_held_thread)
			.register_type::<Attended>()
			.register_type::<UntilUnattended>()
			.register_type::<LastWord>()
			// markup persistence: declare a thread-record store from `.bsx`
			.register_type::<MountThreadStore>()
			.register_type::<ThreadEntryParams>()
			// a route of the surrounding url space as an agent's tool,
			// `<RouteTool path=".."/>`
			.register_type::<RouteToolCall>()
			.install_types::<RouteTool>()
			// a seed post read from a route's answer
			.register_type::<RoutePost>()
			// the OpenResponses streamer is an action
			.register_type::<O11sStreamer>()
			// turns: a person's waits on the records, an agent's may be cut
			// short
			.register_type::<UserInput>()
			.register_type::<InterruptOnPost>()
			// choices: a permission before a tool runs, an agent's own
			// question, each answered from any window
			.register_type::<AnswersFromElsewhere>()
			.register_type::<AskPermission>()
			.register_type::<AskChoice>()
			// compaction: on the agent, its compactor's seed and its one tool
			.register_type::<Compact>()
			.register_type::<CompactMethod>()
			.register_type::<CompactSeed>()
			.install_types::<(CompactInstructions, ReadPosts)>()
			.register_type::<ReadPostsCall>()
			.add_observer(interrupt_turn)
			// an actor run from its own document
			.add_observer(link_actor_instance)
			// voice: an agent's voice, its thread's voice flipped from any
			// window, and the scripted provider
			.register_type::<RealtimeStreamer>()
			.register_type::<Respond>()
			.register_type::<VoiceParams>()
			.add_observer(set_voice)
			.add_observer(set_muted)
			.add_observer(interrupt_call)
			.add_systems(
				PostUpdate,
				(
					interrupt_on_post,
					pass_person_turns,
					pass_chosen,
					forward_posts,
					forward_progress,
				)
					.after(sync_windows),
			)
			.add_observer(insert_tool_definition);

		// an agent's reads and acts of the browser it is in
		#[cfg(feature = "page")]
		app.install_types::<BrowserToolset>();

		// an agent of the Agent Client Protocol, each session's thread sent
		// to its client before its prompt is settled
		#[cfg(feature = "acp")]
		app.register_type::<AcpServer>()
			.register_type::<AcpHarness>()
			.add_systems(
				PostUpdate,
				(crate::acp::send_session_updates, crate::acp::settle_prompts)
					.chain()
					.after(sync_windows),
			);

		// the streamers over a provider's published types, plus the model selection
		// driven by the provider constructors beside it
		#[cfg(feature = "agent")]
		app.register_type::<CompletionsStreamer>()
			.register_type::<MessagesStreamer>()
			.register_type::<Provider>()
			.register_type::<ModelApi>()
			.register_type::<ModelSize>()
			// the scripted mock, so a scene runs its agents with no network
			.register_type::<MockPostStreamer>()
			.register_type::<MockTurn>()
			// the scripted realtime provider, so a spoken thread runs with
			// no audio and no network
			.register_type::<crate::realtime::MockRealtime>()
			.register_type::<crate::realtime::MockVoice>()
			// speech through the audio api, as beet_av's speech seam
			.register_type::<ModelSpeechSynth>()
			.register_type::<SpeechProvider>()
			.register_type::<ModelSpeechRecognizer>()
			.install_types::<ModelStreamer>();

		app
			// ── Ids ───────────────────────────────────────────────────────
			.register_type::<ThreadId>()
			.register_type::<ActorId>()
			.register_type::<PostId>()
			// ── Table types ───────────────────────────────────────────────
			.register_type::<Thread>()
			.register_type::<Participants>()
			// ── Who a scene writes ────────────────────────────────────────
			.register_type::<Actor>()
			.register_type::<DocMeta>()
			.register_type::<Participant>()
			.register_type::<ThreadActor>()
			.register_type::<ThreadActorKind>()
			.register_type::<Post>()
			.install_types::<(
				ContentType<PostText>,
				ContentType<PostLink>,
				ContentType<Attachments>,
				ContentType<Refusal>,
				ContentType<ResponseError>,
				ContentType<Reasoning>,
				ContentType<ReasoningSummary>,
				ContentType<ToolCall>,
				ContentType<ToolOutput>,
			)>()
			.install_types::<(
				ContentType<SessionOpened>,
				ContentType<PostEdited>,
				ContentType<PostDeleted>,
				ContentType<Compaction>,
				ContentType<VoiceOpened>,
				ContentType<VoiceClosed>,
				ContentType<VoiceReconnecting>,
				ContentType<ModelChanged>,
				ContentType<Choice>,
				ContentType<Chosen>,
			)>()
			.register_type::<PostStatus>()
			.register_type::<Timestamp>()
			.register_type::<ResponseMeta>()
			.register_type::<ActorRef>()
			.register_type::<PostRef>()
			.register_type::<Usage>()
			// ── Streaming types ───────────────────────────────────────────
			.register_type::<EnvVar>()
			.register_type::<ModelDef>()
			// ── Reasoning sub-types ───────────────────────────────────────
			.register_type::<ReasoningEffort>()
			.register_type::<o11s::ReasoningSummary>()
			.register_type::<ReasoningParam>()
			// ── Tool definition types ─────────────────────────────────────
			.register_type::<ToolDefinition>()
			.register_type::<FunctionToolDefinition>()
			.register_type::<ProviderToolDefinition>()
			.register_type::<ToolChoice>()
			.register_type::<StringEnumOptions>()
			// how many files an agent's context carries
			.register_type::<KeepBlobs>()
			// the media type an agent reads documents as
			.register_type::<ReadDocuments>()
			.add_observer(reapply_string_enum_options)
			// _
			;

		app.add_systems(First, ThreadRecords::reduce)
			.add_systems(Update, sync_string_enum_options)
			.add_systems(
				PostUpdate,
				(sync_windows, sync_records_to_store, release_bytes).chain(),
			);
	}
}
