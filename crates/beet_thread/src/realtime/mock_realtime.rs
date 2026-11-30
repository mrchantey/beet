//! [`MockRealtime`], a scripted realtime connection, so a spoken thread is
//! tested as [`MockPostStreamer`] tests a typed one, with no audio and no
//! network.
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;

/// A scripted provider for the connections opened beneath it, declared on an
/// agent or any ancestor, a [`RealtimeTransport`] of its own. Each instance
/// is its own provider, never a process global, so tests run in parallel:
///
/// ```bsx
/// <CreateActor name="Coach" kind="Agent" {(MockPostStreamer, RealtimeStreamer, MockRealtime{script:[
/// 	Said("hello"),
/// 	Reply("hi, how can I help?"),
/// ]})}/>
/// ```
///
/// ## Behavior
///
/// It plays its steps in order across every connection it opens, so a
/// connection reopened mid thread carries on where the last left off:
///
/// - [`MockVoice::Said`] plays once the microphone is open: speech starting
///   and stopping, then its transcript, a delta and its completion.
/// - [`MockVoice::Reply`] and [`MockVoice::Hold`] answer the next
///   `response.create` the connection receives, the provider creating no
///   response of its own; a `Hold` streams in progress until its
///   [`gate`](Self::gate) is released, and a `response.cancel` ends it as
///   cancelled.
/// - Once its steps are spent, each `response.create` is answered with the
///   last thing said prefixed with "you said:".
///
/// Every connection, every client event it received and every change of the
/// microphone's mute is recorded, in order ([`Self::records`]).
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = MockRealtime::on_insert)]
pub struct MockRealtime {
	/// The steps played, in order.
	pub script: Vec<MockVoice>,
	/// Releases the [`MockVoice::Hold`] steps.
	#[reflect(ignore)]
	gate: MockGate,
	/// What every connection did, shared by them all.
	#[reflect(ignore)]
	state: MockState,
}

/// One step of a [`MockRealtime`] script.
#[derive(Debug, Clone, PartialEq, Reflect)]
pub enum MockVoice {
	/// The person says this, once the microphone is open.
	Said(String),
	/// The next response asked for says this.
	Reply(String),
	/// The next response asked for says this, its transcript in progress
	/// until the gate is released, ie a reply still being spoken.
	Hold(String),
}

/// One thing a [`MockRealtime`] connection saw, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum MockRecord {
	/// A connection opened with these session settings.
	Connected(RealtimeSessionCreateRequest),
	/// A client event arrived.
	Sent(RealtimeClientEvent),
	/// The microphone was muted, or opened.
	Muted(bool),
	/// A connection closed, its client hanging up.
	Closed,
}

impl MockRecord {
	/// The client event this record is, if it is one.
	pub fn sent(&self) -> Option<&RealtimeClientEvent> {
		match self {
			Self::Sent(event) => Some(event),
			_ => None,
		}
	}
}

/// The script's position and the records, shared by an instance's clones
/// and every connection it opened.
#[derive(Debug, Clone, Default)]
struct MockState(Arc<Mutex<MockShared>>);

#[derive(Debug, Default)]
struct MockShared {
	/// The next step of the script.
	cursor: usize,
	/// The last thing the person said, echoed once the script is spent.
	last_said: String,
	/// Each id minted, so items and responses never collide across
	/// connections.
	minted: u64,
	records: Vec<MockRecord>,
}

impl MockShared {
	fn mint(&mut self, prefix: &str) -> SmolStr {
		self.minted += 1;
		format!("{prefix}_{}", self.minted).into()
	}
}

impl MockRealtime {
	/// A mock playing `script`.
	pub fn with_script(script: impl IntoIterator<Item = MockVoice>) -> Self {
		Self {
			script: script.into_iter().collect(),
			..default()
		}
	}

	/// Hold its [`MockVoice::Hold`] steps for `gate` to release.
	pub fn with_gate(self, gate: MockGate) -> Self { Self { gate, ..self } }

	/// The gate releasing its [`MockVoice::Hold`] steps.
	pub fn gate(&self) -> &MockGate { &self.gate }

	/// Everything its connections saw, in order.
	pub fn records(&self) -> Vec<MockRecord> {
		self.state.0.lock().unwrap().records.clone()
	}

	/// Each client event its connections received, in order.
	pub fn sent(&self) -> Vec<RealtimeClientEvent> {
		self.records()
			.iter()
			.filter_map(MockRecord::sent)
			.cloned()
			.collect()
	}

	/// Land the transport on the declaring entity, so connections opened
	/// beneath it are this mock's.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(mock) = world.get::<Self>(cx.entity).cloned() else {
			return;
		};
		world
			.commands()
			.entity(cx.entity)
			.insert(RealtimeTransport::new(MockTransport(mock)));
	}
}

/// The provider of a [`MockRealtime`]'s transport.
struct MockTransport(MockRealtime);

impl RealtimeTransportProvider for MockTransport {
	fn describe(&self) -> String { "a scripted mock".into() }

	fn connect(
		&self,
		config: RealtimeConfig,
	) -> LocalBoxedFuture<'static, Result<RealtimeConnection>> {
		let mock = self.0.clone();
		Box::pin(async move {
			mock.state
				.0
				.lock()
				.unwrap()
				.records
				.push(MockRecord::Connected(config.session));
			RealtimeConnection::new(MockLink {
				script: mock.script,
				gate: mock.gate,
				state: mock.state,
				queue: [MockQueued::Event(RealtimeServerEvent::SessionCreated)]
					.into(),
				asked: 0,
				muted: false,
				responding: None,
			})
			.xok()
		})
	}
}

/// One connection of a [`MockRealtime`].
struct MockLink {
	script: Vec<MockVoice>,
	gate: MockGate,
	state: MockState,
	/// What the connection sends next, in order.
	queue: VecDeque<MockQueued>,
	/// Each response asked for and not yet begun.
	asked: usize,
	muted: bool,
	/// The response in progress, which a cancel ends.
	responding: Option<SmolStr>,
}

/// One item of what a [`MockLink`] sends next.
enum MockQueued {
	Event(RealtimeServerEvent),
	/// Wait for the gate before what follows.
	Gate,
}

impl MockLink {
	fn record(&self, record: MockRecord) {
		self.state.0.lock().unwrap().records.push(record);
	}

	/// Queue the next step the connection may play, answering whether one
	/// was queued.
	fn plan(&mut self) -> bool {
		let mut shared = self.state.0.lock().unwrap();
		let step = self.script.get(shared.cursor).cloned();
		match step {
			Some(MockVoice::Said(text)) if !self.muted => {
				shared.cursor += 1;
				shared.last_said = text.clone();
				let item = shared.mint("item");
				self.queue.extend(
					[
						RealtimeServerEvent::SpeechStarted {
							item_id: item.clone(),
						},
						RealtimeServerEvent::SpeechStopped {
							item_id: item.clone(),
						},
						RealtimeServerEvent::InputTranscriptDelta {
							item_id: item.clone(),
							delta: text.clone(),
						},
						RealtimeServerEvent::InputTranscriptDone {
							item_id: item,
							transcript: text,
						},
					]
					.map(MockQueued::Event),
				);
				true
			}
			Some(MockVoice::Reply(text)) if self.asked > 0 => {
				shared.cursor += 1;
				drop(shared);
				self.reply(text, false);
				true
			}
			Some(MockVoice::Hold(text)) if self.asked > 0 => {
				shared.cursor += 1;
				drop(shared);
				self.reply(text, true);
				true
			}
			None if self.asked > 0 => {
				let text = format!("you said: {}", shared.last_said);
				drop(shared);
				self.reply(text, false);
				true
			}
			_ => false,
		}
	}

	/// Queue a response saying `text`, held for the gate when `held`.
	fn reply(&mut self, text: String, held: bool) {
		self.asked -= 1;
		let (response, item) = {
			let mut shared = self.state.0.lock().unwrap();
			(shared.mint("resp"), shared.mint("item"))
		};
		self.responding = Some(response.clone());
		self.queue.extend([
			MockQueued::Event(RealtimeServerEvent::ResponseCreated {
				response: RealtimeResponseRef::new(
					response.clone(),
					"in_progress",
				),
			}),
			MockQueued::Event(RealtimeServerEvent::OutputTranscriptDelta {
				response_id: response.clone(),
				item_id: item.clone(),
				delta: text.clone(),
			}),
		]);
		if held {
			self.queue.push_back(MockQueued::Gate);
		}
		self.queue.extend(
			[
				RealtimeServerEvent::OutputTranscriptDone {
					response_id: response.clone(),
					item_id: item,
					transcript: text,
				},
				RealtimeServerEvent::ResponseDone {
					response: RealtimeResponseRef::new(response, "completed"),
				},
			]
			.map(MockQueued::Event),
		);
	}

	/// End the response in progress as cancelled, dropping what it had yet
	/// to say.
	fn cancel(&mut self) {
		let Some(response) = self.responding.take() else {
			return;
		};
		self.queue.clear();
		self.queue.push_back(MockQueued::Event(
			RealtimeServerEvent::ResponseDone {
				response: RealtimeResponseRef::new(response, "cancelled"),
			},
		));
	}
}

impl RealtimeLink for MockLink {
	fn send(&mut self, event: &RealtimeClientEvent) -> Result {
		self.record(MockRecord::Sent(event.clone()));
		match event {
			RealtimeClientEvent::ResponseCreate => self.asked += 1,
			RealtimeClientEvent::ResponseCancel => self.cancel(),
			_ => {}
		}
		Ok(())
	}

	fn recv(
		&mut self,
	) -> LocalBoxedFuture<'_, Option<Result<RealtimeServerEvent>>> {
		Box::pin(async move {
			loop {
				let front = self
					.queue
					.front()
					.map(|front| matches!(front, MockQueued::Gate));
				match front {
					Some(true) => {
						// a dropped wait takes no release, so a cancel racing
						// it loses nothing
						self.gate.wait().await;
						self.queue.pop_front();
					}
					Some(false) => {
						let Some(MockQueued::Event(event)) =
							self.queue.pop_front()
						else {
							unreachable!()
						};
						if let RealtimeServerEvent::ResponseDone { .. } = event
						{
							self.responding = None;
						}
						return Some(Ok(event));
					}
					// nothing to play until a client event or an unmute
					None if !self.plan() => {
						futures::future::pending::<()>().await;
					}
					None => {}
				}
			}
		})
	}

	fn set_muted(&mut self, muted: bool) {
		self.muted = muted;
		self.record(MockRecord::Muted(muted));
	}

	fn levels(&self) -> AudioLevels { AudioLevels::default() }
}

impl Drop for MockLink {
	fn drop(&mut self) { self.record(MockRecord::Closed); }
}
