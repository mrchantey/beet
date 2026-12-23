//! Voice: an actor taking its turn spoken rather than typed, over a realtime
//! conversation with a model provider.
//!
//! Voice adds nothing to what a thread is. Threads, actors, posts, windows,
//! turns, interrupts, sessions, notes and the three shapes are the thread
//! model's words, defined once in the [`table`](crate::table) module docs;
//! every word below is audio on those, and holds for every provider. The
//! provider here is OpenAI's Realtime API ([guide], [reference]), its events
//! [`RealtimeClientEvent`] and [`RealtimeServerEvent`] and its session
//! [`RealtimeSession`].
//!
//! [guide]: https://platform.openai.com/docs/guides/realtime
//! [reference]: https://platform.openai.com/docs/api-reference/realtime
//!
//! # Modality and shape
//!
//! - **Voice.** How an actor takes its turn, typed or spoken, is that actor's
//!   business; a thread's shape is its behavior's. The two are independent,
//!   so all six combinations exist and none has machinery of its own. A
//!   template is written once and runs typed or spoken, and nothing at the
//!   thread level selects a mode.
//!
//! | | turn based | semi duplex | full duplex |
//! | --- | --- | --- | --- |
//! | behavior | `Sequence` | `Sequence`, its agents carrying `InterruptOnPost` | `Parallel` |
//! | who acts | one at a time | one at a time, a turn cut short | everyone at once |
//! | who stops an actor | nobody | beet, by `InterruptTurn`, the same for every provider | the actor itself |
//! | typed | a chat, a note read at the next model call | by the way: a note or the stop control cuts the agent short | everyone typing at once |
//! | spoken | walkie talkie: the microphone closed while the agent speaks | speaking cuts the agent short | a call: both speak at once, and the agent yields if it chooses |
//!
//! # The connection
//!
//! - **Realtime streamer.** [`RealtimeStreamer`]`{voice:"..", respond}` on an
//!   agent actor, configuration beside its text streamer and never a second
//!   action, since an entity has one action. The actor's one turn action takes
//!   the turn on the connection while voice is on, and through its text
//!   streamer while it is off, the choice made in
//!   [`PostStreamer::take_turn`](crate::prelude::PostStreamer::take_turn),
//!   which every text streamer's action runs.
//! - **Who responds.** Whether beet or the provider starts the agent's
//!   responses, the agent's own setting, never the thread's: under
//!   [`Respond::Asked`], the default, a turn asks for one response and ends with
//!   it, the provider creating and interrupting nothing; under
//!   [`Respond::Provider`] a turn holds its connection for the life of the call,
//!   the provider's voice detection creating and cancelling responses.
//! - **Connection.** One live realtime conversation with a provider
//!   ([`RealtimeConnection`]): `connect(config)`, `send(event)`, `recv()`,
//!   `set_muted(bool)`, `silence()` and the microphone and speaker levels,
//!   its events [`RealtimeClientEvent`] and [`RealtimeServerEvent`]. It
//!   belongs to an agent, so it lives on the agent's behavior entity and
//!   hangs up when dropped: under `respond: Asked` for as long as voice is
//!   on, across turns, whoever's turn it is, opened as voice turns on; under
//!   `respond: Provider` for the turn holding it, which opens it, since a
//!   provider responding on its own must never speak outside the agent's
//!   turn.
//!   The same type serves every target: the browser's own peer on wasm, a
//!   native peer with a microphone and a speaker (`NativeRealtime`, the
//!   `webrtc` feature), or a transport installed at runtime
//!   ([`RealtimeConnection::set_transport`]), as the http transport is. A
//!   scene may declare its own above the agent ([`RealtimeTransport`]), which
//!   its connections take instead.
//! - **The provider's session.** The session settings a connection opens
//!   with and updates ([`RealtimeSession`]): instructions, voice,
//!   transcription, voice detection and tools. It is the provider's word, and
//!   never a thread model session, which is an actor's join.
//! - **Key.** The bearer a connection calls its provider with, read through
//!   the agent's nearest `SecretStore` as the connection opens, never at the
//!   call site: an api key natively, an ephemeral one in a browser, minted
//!   where the api key is kept ([`RealtimeApi::client_secret`]), since a
//!   browser must never hold the api key itself.
//! - **Mock.** `MockRealtime{script}`, a declared transport per instance
//!   playing scripted server events and recording every client event it
//!   receives, so a spoken thread is tested as `MockPostStreamer` tests a
//!   typed one, with no audio and no network.
//!
//! # The records are the bus
//!
//! - **Pump.** The task owned by the agent's behavior entity moving events
//!   both ways for as long as its connection is open. The model's transcript
//!   is appended as posts by the agent; a person's as posts by the thread's
//!   person, by the rule a composer's post follows: the named actor, the
//!   person who turned voice on, else the thread's first User actor. Each streaming transcript is a post in
//!   progress, closed when its transcript completes, so a spoken thread
//!   persists exactly as a typed one. Every post the pump did not write, a
//!   typed note or a delegate's progress, is forwarded to the model as a
//!   conversation item.
//! - **Utterance.** A person's spoken post, its body the transcript of what
//!   they said. Its audio is in the provider's conversation once committed,
//!   so the post is begun when its transcript is, and a person's turn passes
//!   on it as on any post.
//! - **Priming.** An opening connection is primed from its agent's context
//!   (`ThreadRecords::model_posts`), never the whole records, by the realtime
//!   mapper beside the open responses and completions mappers
//!   ([`RealtimePriming`]): the seed's system and developer posts as the
//!   provider session's instructions, the agent's newest compaction as the
//!   note it is read as, every other post of its context as a conversation
//!   item, and each run of notes as the one message `ThreadRecords::note`
//!   makes. A connection reopened mid thread is primed the same way, so it
//!   holds what was said while it was closed.
//!
//! # Voice on and off
//!
//! - **Voice state.** Whether voice is on, and whether the microphone is
//!   muted ([`VoiceState`]): live state on the thread's canonical window,
//!   never part of a record. A connection belongs to its agent, so it lives in the canonical
//!   window whichever window's surface holds the microphone, and any window,
//!   a page's included, reads and flips the state through its thread rather
//!   than its own window ([`VoiceState::set`], [`SetVoice`]), since window
//!   sync carries records and no live state.
//! - **Flip.** Each change of voice state is a log post authored by the
//!   person who made it, `voice_opened` or `voice_closed`, in the thread
//!   model's closed list of kinds: a model reads nothing of it and a view
//!   shows it as a divider. Turning voice off closes the connection; turning
//!   it on opens and primes a new one.
//! - **Who turns it on.** A thread fixed in an entry (`RunThread`) takes
//!   `--voice` from its start request ([`VoiceParams`]). A held thread
//!   (`HoldThread`) starts from an entry made for it, which keeps none of its first reader's
//!   request, so voice there is turned on by a page's `voice` request param
//!   or by the surface's toggle, each flipping the canonical window's state.
//!   A thread run as a function (`ThreadRoute`) takes no `--voice`, since
//!   nobody is there to speak. Stopping a held thread's behavior despawns the
//!   connection with it, and its next start begins with voice off. A held
//!   call's turn begins spoken or not at all, so a full duplex thread has
//!   voice on before its behavior starts.
//! - **Surface.** The voice bar beside a composer (`VoiceControls`, the `ui`
//!   feature): the voice and mute toggles, the microphone's and the
//!   speaker's meters, and what the voice is doing ([`VoiceActivity`]), ie
//!   `listening`, `speaking`, or `catching up, reconnecting` while a
//!   compacted agent's connection opens again, each read and flipped
//!   through the canonical window from whichever window the bar is bound to
//!   ([`VoiceQuery`]). The meters are the connection's levels, which its
//!   pump reads as the bar asks. Transcripts are posts, so live captions are
//!   the thread view's rows, one in progress growing as it is said.
//!
//! # Spoken shapes
//!
//! - **Turn based voice.** The agent's turn, under `respond: Asked`, asks for
//!   one response and ends when the response does. The microphone is muted
//!   for the agent's turn and the provider's voice detection creates no
//!   response of its own, so this
//!   shape needs no echo cancellation and works on open speakers. The
//!   person's turn is `UserInput` unchanged, passing once the last word is
//!   theirs.
//! - **Semi duplex voice.** The same `Sequence`, its agent carrying
//!   `InterruptOnPost` as a typed one does, with the microphone open while the
//!   agent speaks. For that agent, speech starting is the post it is about to
//!   be, as the provider's voice detection or a local one reports it, and is
//!   `InterruptTurn`, beet's own: the provider is told to cancel and never
//!   left to decide, queued audio is dropped at once, the provider's and
//!   the speaker's, which truncates the item to what was sent (the
//!   connection's `silence`), the post in progress
//!   closes as interrupted, the turn's tool calls are cancelled, and the
//!   `Sequence` moves to the person. The provider's own interruption is off,
//!   so every provider behaves alike.
//! - **Full duplex voice.** The same actors under a `Parallel`, the agent
//!   responding by `respond: Provider`, so its turn holds its connection for
//!   the life of the call. Whether the agent stops when spoken over is its own
//!   business, so here it is its provider's: the provider's voice detection
//!   creates and cancels responses as it sees fit, and beet interrupts
//!   nothing and asks for nothing. The pump records what the provider did, a
//!   cancelled response closing its post as interrupted and dropping queued
//!   audio. A call ends by a condition raced against the actors (`Race`), its
//!   loss dropping the agent's turn, which hangs up; voice turning off ends
//!   the turn as it closes the call.
//! - **The stop control.** Silences the agent in every shape, an
//!   `InterruptTurn` on every actor of the thread, as typed: a turn asked
//!   for is cut short as speech over it is, its response cancelled and the
//!   speaker silenced; a held call's turn is the call, so its agent has
//!   what it is saying cut short, its post closed as interrupted, and the
//!   call stays open, its tool calls answering with no response after them;
//!   and an agent taking no turn has its speaker silenced, since over WebRTC
//!   what it last said plays on after its response has ended. Typing follows
//!   the shape as speech does: a post interrupts an agent carrying
//!   `InterruptOnPost`, and otherwise reaches the connection at once and is
//!   read by the agent's next response.
//!
//! ```bsx
//! <Thread {(Race, MountThreadStore{path:"calls"})}>
//! 	<Parallel>
//! 		<CreateActor name="Ann" kind="User" {UserInput}/>
//! 		<CreateActor name="Coach" kind="Agent" {(ModelStreamer{provider:OpenAi}, RealtimeStreamer{respond:Provider})}/>
//! 	</Parallel>
//! 	..the call's end, a condition passing once it is over..
//! </Thread>
//! ```
//!
//! # A reply cut short
//!
//! A spoken reply's transcript arrives seconds ahead of its audio, so its
//! post holds the whole reply long before the speaker has played it. Cut
//! short, by speech over it, the stop control, voice turning off or a
//! dropped connection, the post closes as interrupted and keeps what the
//! provider sent, never trimmed to a guess at what was heard. A model reads
//! it whole with a note that it was interrupted (the model page,
//! [`crate::table`], "Note"), as it reads a typed reply cut short, and judges
//! what may need saying again. The connection open at the cut holds the
//! provider's own item, truncated to the audio sent.
//!
//! # Compaction
//!
//! A compacting agent's spoken turn compacts before it asks for its
//! response, as a typed turn does before each model call (the thread model's
//! Contexts and compaction). A compaction written while its connection is
//! open leaves the provider's conversation holding what the summary
//! replaces, so the connection closes and its turn opens another, primed
//! from the compacted context, and the person is told by a
//! `voice_reconnecting` log authored by the agent, in the closed list of
//! kinds: a model reads nothing of it and a view shows it as a divider,
//! `── Coach is catching up, reconnecting ──`. A held call compacts as its
//! turn begins, never mid call.
//!
//! # Reconnects
//!
//! A connection that drops mid conversation, its network gone or its provider
//! hanging up, is opened again at once and primed from the agent's context as
//! an opening one is, the person told by the same `voice_reconnecting` log a
//! compaction posts. What was in flight ends where the connection did: a
//! transcript in progress, either side's, closes as interrupted, a tool call
//! running is answered as interrupted, and a response a turn still waits on is
//! asked for again on the new connection, so the turn carries on. A connection
//! that cannot open again, or drops again soon after opening, is tried again
//! after a growing pause a few times before the call fails as an error post by
//! the agent. A native peer notices a remote gone quiet within seconds
//! (`RtcPeerConfig::unheard`), a browser's as its peer fails.
//!
//! # Tools
//!
//! A spoken agent's tools are its routes, as a typed agent's are (the thread
//! model's Tools), declared in the provider's session as the connection
//! opens and dispatched by the code `call_functions` uses, shared and never
//! copied. Each call runs in a task of its own, so speech continues while a
//! tool works; the call and its output are posts the connection wrote, the
//! output sent as the call's item, and once a response has ended with every
//! call it made answered, one more response is asked for to say what they
//! answered. A turn under `respond: Asked` ends with the last of them. Two
//! tools are voice's own, and a route sharing a name with one is refused:
//!
//! - **Delegate** (`delegate`, `{prompt}`). Hands long work to a text agent:
//!   a request of the route its streamer names
//!   (`RealtimeStreamer{delegate:"work"}`), ie a `ThreadRoute` posting
//!   `{prompt}`, with the delegating post as `--spawned-by`, and as
//!   `--branch-of` too where the delegate needs the conversation so far
//!   (`branch`). While it runs, each completed text of an agent in a window
//!   its post spawned is forwarded to the model as it lands,
//!   `<progress author="Researcher">..</progress>`, and its answer is the
//!   call's output.
//! - **Silence** (`silence`). Lets the model say nothing, ie after a progress
//!   update: answered at once, it asks for no response after it.
//!
//! # The seam
//!
//! Audio lives where the person is; events live where the thread is. These
//! are the seam's two halves, and nothing in it assumes they share a process.
//! Devices, audio processing and codecs are `beet_av`'s; a native peer, its
//! tracks and data channels are `beet_net`'s, behind its `webrtc` feature;
//! the provider's session over the two, the connection, the mock, the mapper
//! and the pump are this module's.
//!
//! - **Built.** Both halves on one machine: a browser tab, whose peer carries
//!   the microphone and the `oai-events` data channel together, and a native
//!   runtime with a microphone and a speaker (`NativeRealtime`), its events
//!   on the same channel and its devices named by the agent's streamer
//!   (`RealtimeStreamer{microphone, speaker}`).
//! - **Limit.** A remote surface, a browser tab or an ssh terminal whose
//!   person is elsewhere while the thread, its tools and the provider's key
//!   stay in the runtime, needs the provider's server side connection to the
//!   same call (its sideband), and is not built.
#[cfg(target_arch = "wasm32")]
mod connect_webrtc;
#[cfg(target_arch = "wasm32")]
use connect_webrtc::connect_webrtc;
#[cfg(feature = "agent")]
mod mock_realtime;
#[cfg(feature = "agent")]
pub use mock_realtime::*;
#[cfg(all(feature = "webrtc", not(target_arch = "wasm32")))]
mod native_realtime;
#[cfg(all(feature = "webrtc", not(target_arch = "wasm32")))]
pub use native_realtime::*;
mod realtime_api;
pub use realtime_api::*;
#[cfg(feature = "action")]
mod realtime_call;
#[cfg(feature = "action")]
pub(crate) use realtime_call::*;
mod realtime_connection;
pub use realtime_connection::*;
mod realtime_event;
pub use realtime_event::*;
mod realtime_mapper;
pub use realtime_mapper::*;
mod realtime_session;
pub use realtime_session::*;
#[cfg(feature = "action")]
mod realtime_streamer;
#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
mod spoken_call;
#[cfg(feature = "action")]
pub use realtime_streamer::*;
#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
pub use spoken_call::*;
#[cfg(feature = "action")]
mod voice_state;
#[cfg(feature = "action")]
pub use voice_state::*;
