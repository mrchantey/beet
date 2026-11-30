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
/// connection reopened mid thread carries on where the last left off, and
/// behaves as the session it was opened with configures the provider's
/// voice detection (`create_response`, `interrupt_response`):
///
/// - [`MockVoice::Said`] plays once the microphone is open: speech starting
///   and stopping, then its transcript, a delta and its completion. Over a
///   held reply it plays at once, and where the provider interrupts, it
///   cancels the reply as it starts.
/// - [`MockVoice::Reply`], [`MockVoice::Hold`] and [`MockVoice::Call`]
///   answer the next response: one a `response.create` asks for, or one the
///   provider creates itself after a `Said` where it responds. A `Hold`
///   streams in progress until its [`gate`](Self::gate) is released, and a
///   `response.cancel` ends a response in progress as cancelled.
/// - Once its steps are spent, each `response.create` is answered with the
///   last thing said prefixed with "you said:", and the provider creates
///   nothing itself.
///
/// Every connection, every client event it received, every change of the
/// microphone's mute and every silencing of the speaker is recorded, in
/// order ([`Self::records`]).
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
	/// The next response says this.
	Reply(String),
	/// The next response says this, its transcript in progress until the
	/// gate is released, ie a reply still being spoken.
	Hold(String),
	/// The next response calls the agent's tool at the route `tool`, then
	/// says `say`, if anything.
	Call {
		/// The tool's route path in the agent's url space, ie `read-blob`.
		tool: String,
		/// The call's arguments, a JSON object.
		arguments: Value,
		/// What the response says after calling it, empty for nothing.
		say: String,
	},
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
	/// The speaker was silenced, its queued audio dropped.
	Silenced,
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
			let detection = config.session.turn_detection.clone();
			let detects =
				|read: fn(&RealtimeSessionTurnDetection) -> Option<bool>| {
					detection.as_deref().and_then(read).unwrap_or(false)
				};
			let (responds, interrupts) = (
				detects(|detection| detection.create_response),
				detects(|detection| detection.interrupt_response),
			);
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
				queue: [MockQueued::event(
					None,
					RealtimeServerEvent::SessionCreated,
				)]
				.into(),
				asked: 0,
				owed: 0,
				responds,
				interrupts,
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
	/// Each response a `response.create` asked for and not yet begun.
	asked: usize,
	/// Each response the provider owes itself, a `Said` heard where it
	/// responds, not yet begun.
	owed: usize,
	/// Whether the provider creates a response once the person stops.
	responds: bool,
	/// Whether the provider cancels a response the person speaks over.
	interrupts: bool,
	muted: bool,
	/// The response in progress and when it began, which a cancel ends.
	responding: Option<(SmolStr, Instant)>,
}

/// One item of what a [`MockLink`] sends next, and the response it belongs
/// to, dropped with it on a cancel.
struct MockQueued {
	response: Option<SmolStr>,
	step: MockStep,
}

enum MockStep {
	Event(RealtimeServerEvent),
	/// Wait for the gate before what follows.
	Gate,
}

impl MockQueued {
	fn event(response: Option<SmolStr>, event: RealtimeServerEvent) -> Self {
		Self {
			response,
			step: MockStep::Event(event),
		}
	}
}

impl MockLink {
	fn record(&self, record: MockRecord) {
		self.state.0.lock().unwrap().records.push(record);
	}

	/// Queue the next step the connection may play, answering whether one
	/// was queued.
	fn plan(&mut self) -> bool {
		let step = {
			let shared = self.state.0.lock().unwrap();
			self.script.get(shared.cursor).cloned()
		};
		let pending = self.asked + self.owed > 0;
		match step {
			Some(MockVoice::Said(text)) if !self.muted => {
				let speech = self.hear(text);
				self.queue.extend(speech);
				true
			}
			Some(MockVoice::Said(_)) => false,
			Some(step) if pending => {
				self.state.0.lock().unwrap().cursor += 1;
				self.respond(step);
				true
			}
			Some(_) => false,
			None => {
				// a spent script owes nothing, and echoes what is asked
				self.owed = 0;
				if self.asked == 0 {
					return false;
				}
				let text = format!(
					"you said: {}",
					self.state.0.lock().unwrap().last_said
				);
				self.respond(MockVoice::Reply(text));
				true
			}
		}
	}

	/// Take the `Said` of `text`, answering its events: speech starting and
	/// stopping, then its transcript. Where the provider responds, a
	/// response is owed; where it interrupts, the response in progress is
	/// cancelled as speech starts.
	fn hear(&mut self, text: String) -> Vec<MockQueued> {
		let item = {
			let mut shared = self.state.0.lock().unwrap();
			shared.cursor += 1;
			shared.last_said = text.clone();
			shared.mint("item")
		};
		let mut speech = vec![MockQueued::event(
			None,
			RealtimeServerEvent::SpeechStarted {
				item_id: item.clone(),
			},
		)];
		if self.interrupts
			&& let Some(cancelled) = self.cancel()
		{
			speech.push(cancelled);
		}
		speech.extend(
			[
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
			.map(|event| MockQueued::event(None, event)),
		);
		if self.responds {
			self.owed += 1;
		}
		speech
	}

	/// Queue the response `step` answers with, the provider's own before
	/// one asked for.
	fn respond(&mut self, step: MockVoice) {
		match self.owed > 0 {
			true => self.owed -= 1,
			false => self.asked -= 1,
		}
		let (response, item, call) = {
			let mut shared = self.state.0.lock().unwrap();
			(
				shared.mint("resp"),
				shared.mint("item"),
				shared.mint("call"),
			)
		};
		let (text, held, called) = match step {
			MockVoice::Reply(text) => (text, false, None),
			MockVoice::Hold(text) => (text, true, None),
			MockVoice::Call {
				tool,
				arguments,
				say,
			} => (say, false, Some((tool, arguments))),
			MockVoice::Said(_) => unreachable!("a `Said` is heard, never said"),
		};
		self.responding = Some((response.clone(), Instant::now()));
		let mut steps =
			vec![MockStep::Event(RealtimeServerEvent::ResponseCreated {
				response: RealtimeResponseRef::new(
					response.clone(),
					"in_progress",
				),
			})];
		if let Some((tool, arguments)) = called {
			steps.push(MockStep::Event(
				RealtimeServerEvent::ResponseItemDone {
					response_id: response.clone(),
					item: RealtimeItem::FunctionCall {
						call_id: call,
						name: FunctionToolDefinition::encode_name(&tool).into(),
						arguments: arguments.to_json_string(),
					},
				},
			));
		}
		if !text.is_empty() {
			steps.push(MockStep::Event(
				RealtimeServerEvent::OutputTranscriptDelta {
					response_id: response.clone(),
					item_id: item.clone(),
					delta: text.clone(),
				},
			));
			if held {
				steps.push(MockStep::Gate);
			}
			steps.push(MockStep::Event(
				RealtimeServerEvent::OutputTranscriptDone {
					response_id: response.clone(),
					item_id: item,
					transcript: text,
				},
			));
		}
		steps.push(MockStep::Event(RealtimeServerEvent::ResponseDone {
			response: RealtimeResponseRef::new(response.clone(), "completed"),
		}));
		self.queue.extend(steps.into_iter().map(|step| MockQueued {
			response: Some(response.clone()),
			step,
		}));
	}

	/// Play a `Said` over the held reply, if it is next and the microphone
	/// is open, answering whether it did.
	fn speak_over(&mut self) -> bool {
		let next = {
			let shared = self.state.0.lock().unwrap();
			self.script.get(shared.cursor).cloned()
		};
		match next {
			Some(MockVoice::Said(text)) if !self.muted => {
				let speech = self.hear(text);
				for queued in speech.into_iter().rev() {
					self.queue.push_front(queued);
				}
				true
			}
			_ => false,
		}
	}

	/// End the response in progress as cancelled, dropping what it had yet
	/// to say, answering its end.
	fn cancel(&mut self) -> Option<MockQueued> {
		let (response, _) = self.responding.take()?;
		self.queue
			.retain(|queued| queued.response.as_ref() != Some(&response));
		MockQueued::event(
			Some(response.clone()),
			RealtimeServerEvent::ResponseDone {
				response: RealtimeResponseRef::new(response, "cancelled"),
			},
		)
		.xsome()
	}
}

impl RealtimeLink for MockLink {
	fn send(&mut self, event: &RealtimeClientEvent) -> Result {
		self.record(MockRecord::Sent(event.clone()));
		match event {
			RealtimeClientEvent::ResponseCreate => self.asked += 1,
			RealtimeClientEvent::ResponseCancel => {
				if let Some(cancelled) = self.cancel() {
					self.queue.push_back(cancelled);
				}
			}
			_ => {}
		}
		Ok(())
	}

	fn recv(
		&mut self,
	) -> LocalBoxedFuture<'_, Option<Result<RealtimeServerEvent>>> {
		Box::pin(async move {
			loop {
				let gated = self
					.queue
					.front()
					.map(|front| matches!(front.step, MockStep::Gate));
				match gated {
					Some(true) => {
						if self.speak_over() {
							continue;
						}
						// a dropped wait takes no release, so a cancel racing
						// it loses nothing
						self.gate.wait().await;
						self.queue.pop_front();
					}
					Some(false) => {
						let Some(MockQueued {
							step: MockStep::Event(event),
							..
						}) = self.queue.pop_front()
						else {
							unreachable!()
						};
						if let RealtimeServerEvent::ResponseDone { response } =
							&event && self
							.responding
							.as_ref()
							.is_some_and(|(id, _)| *id == response.id)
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

	/// What was heard is the time since the response in progress began.
	fn silence(&mut self) -> Duration {
		self.record(MockRecord::Silenced);
		self.responding
			.as_ref()
			.map(|(_, began)| began.elapsed())
			.unwrap_or_default()
	}

	fn levels(&self) -> AudioLevels { AudioLevels::default() }
}

impl Drop for MockLink {
	fn drop(&mut self) { self.record(MockRecord::Closed); }
}
