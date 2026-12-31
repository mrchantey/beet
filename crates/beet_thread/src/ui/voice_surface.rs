//! The spoken surface, end to end: a thread's view, voice bar and composer
//! served into the live-TUI stack and driven with terminal bytes, its agent
//! speaking through a [`MockRealtime`], as `chat_surface` drives a typed chat.
//!
//! What only this suite can show is that a person runs a whole spoken thread
//! from the terminal: voice turned on and off, the microphone muted, the
//! meters and the working state painted, the transcripts as the view's rows,
//! and typing and the stop control following the thread's shape as speech
//! does.

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::realtime::voice_test::*;
	use crate::types::hold_thread::held_test;
	use crate::types::page_window::page_test;
	use crate::ui::test_ext::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_ui::prelude::ChannelTerminal;
	use beet_ui::prelude::ElementQuery;
	use beet_ui::prelude::PointerUp;
	use bevy::math::UVec2;

	/// The terminal every test paints, wide enough for the voice bar.
	const SIZE: UVec2 = UVec2::new(56, 20);

	/// Shift+Tab, as a terminal sends it.
	const BACK_TAB: &[u8] = b"\x1b[Z";

	/// A turn based chat looped forever, the person first, its agent's
	/// spread `agent` beside an echoing text streamer, its provider `mock`.
	fn chat(mock: MockRealtime, agent: impl Bundle) -> impl Bundle {
		(Thread::default(), mock, Repeat::new(), children![(
			Sequence::new(),
			children![
				(ThreadActor::user(), UserInput),
				(ThreadActor::agent(), MockPostStreamer::default(), agent),
			]
		)])
	}

	/// A full duplex call: the person and an agent the provider responds
	/// for, at once, raced against hanging up once anyone says `bye`.
	fn call(mock: MockRealtime) -> impl Bundle {
		(Thread::default(), mock, Race::new(), children![
			(Parallel::new(), children![
				(ThreadActor::user(), UserInput),
				(
					ThreadActor::agent(),
					MockPostStreamer::default(),
					RealtimeStreamer {
						respond: Respond::Provider,
						..default()
					}
				),
			]),
			HangUpOnBye,
		])
	}

	/// Serve `thread`'s view, voice bar and composer, the bar above the
	/// composer, turn voice on from the bar where `voice`, and start its
	/// behavior. Returns `(app, surface, thread)`.
	async fn serve_spoken(
		thread: impl Bundle,
		voice: bool,
	) -> (App, Entity, Entity) {
		let mut app = thread_app();
		app.register_type::<HangUpOnBye>()
			.add_systems(PostUpdate, hear_bye);
		let (mut app, surface, thread) =
			serve_thread_page(app, SIZE, thread, |thread| {
				children![
					ThreadView::new(thread),
					VoiceControls::new(thread),
					CreatePostForm::new(thread),
				]
			})
			.await;
		drive_until(&mut app, surface, "Voice off");
		if voice {
			click(&mut app, "Voice off");
			drive_until(&mut app, surface, "turned voice on");
		}
		run_thread(&mut app, thread);
		(app, surface, thread)
	}

	/// Send `bytes` to `surface`'s terminal and let them land.
	fn press(app: &mut App, surface: Entity, bytes: &[u8]) {
		app.world_mut()
			.get_mut::<ChannelTerminal>(surface)
			.unwrap()
			.send_input(bytes)
			.unwrap();
		for _ in 0..3 {
			app.update();
		}
	}

	/// Click the first `<button>` reading `label`.
	fn click(app: &mut App, label: &str) {
		let button = app
			.world_mut()
			.with_state::<(ElementQuery, Query<&Children>, Query<&Value>), _>(
				|(elements, children, values)| {
					elements
						.iter()
						.filter(|view| view.tag() == "button")
						.find(|view| {
							children.iter_descendants(view.entity).any(
								|child| {
									values.get(child).is_ok_and(|value| {
										value.as_str().ok() == Some(label)
									})
								},
							)
						})
						.map(|view| view.entity)
				},
			)
			.unwrap_or_else(|| panic!("no button reads `{label}`"));
		app.world_mut()
			.entity_mut(button)
			.trigger(PointerUp::new(button));
		app.update();
	}

	/// The last thing the mock's connections saw.
	fn last_heard(world: &mut World) -> String {
		heard(world).last().cloned().unwrap_or_default()
	}

	/// A person runs a whole spoken thread from the terminal with no flag:
	/// typed at first, voice turned on from the bar by keystrokes, a spoken
	/// exchange shown as the view's rows, the microphone muted and the
	/// meters and working state painted, then voice off and typing again,
	/// each flip a divider.
	#[beet_core::test]
	async fn a_whole_spoken_thread_from_the_terminal() {
		let mock = MockRealtime::with_script([
			MockVoice::Said("how are you".into()),
			MockVoice::Reply("very well".into()),
		]);
		let (mut app, surface, _) = serve_spoken(
			chat(mock.clone(), RealtimeStreamer::default()),
			false,
		)
		.await;
		drive_until(&mut app, surface, "Voice off")
			.xpect_contains("Mic on")
			.xpect_contains("voice off");

		// typed, the agent answering through its text streamer
		press(&mut app, surface, b"hello\r");
		drive_until(&mut app, surface, "you said: hello");
		heard(app.world_mut()).xpect_empty();

		// the bar sits just before the composer's input: back to `Voice off`
		press(&mut app, surface, BACK_TAB);
		press(&mut app, surface, BACK_TAB);
		press(&mut app, surface, b"\r");
		drive_until(&mut app, surface, "turned voice on")
			.xpect_contains("Voice on");
		// what the person said and the agent's answer are the view's rows
		drive_until(&mut app, surface, "very well")
			.xpect_contains("how are you");
		drive_until(&mut app, surface, "listening");

		// the meters read the connection's levels
		mock.set_levels(AudioLevels {
			microphone: 1.,
			speaker: 0.01,
		});
		drive_until(&mut app, surface, "mic █████").xpect_contains("spk ██░░░");

		// forward to the mute toggle
		press(&mut app, surface, b"\t");
		press(&mut app, surface, b"\r");
		drive_until(&mut app, surface, "Muted").xpect_contains("muted");
		last_heard(app.world_mut()).xpect_eq("muted");

		// back to the voice toggle, turning voice off hangs up
		press(&mut app, surface, BACK_TAB);
		press(&mut app, surface, b"\r");
		drive_until(&mut app, surface, "turned voice off")
			.xpect_contains("voice off");
		last_heard(app.world_mut()).xpect_eq("closed");

		// forward past the mute toggle to the input, typing again
		press(&mut app, surface, b"\t");
		press(&mut app, surface, b"\t");
		press(&mut app, surface, b"bye\r");
		drive_until(&mut app, surface, "you said: bye");
		said(app.world_mut()).xpect_eq(
			[
				"user: hello",
				"agent: you said: hello",
				"user: how are you",
				"agent: very well",
				"user: bye",
				"agent: you said: bye",
			]
			.map(String::from)
			.to_vec(),
		);
		flips(app.world_mut()).xpect_eq(
			["user: voice_opened", "user: voice_closed"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A reply still being spoken is its row, its transcript growing as a
	/// caption, while the bar says the agent is speaking.
	#[beet_core::test]
	async fn a_reply_in_progress_is_its_caption() {
		let mock = MockRealtime::with_script([
			MockVoice::Said("hello".into()),
			MockVoice::Hold("thinking it over".into()),
		]);
		let (mut app, surface, window) =
			serve_spoken(chat(mock, RealtimeStreamer::default()), true).await;
		drive_until(&mut app, surface, "thinking it over");
		drive_until(&mut app, surface, "speaking");
		held_test::streams(app.world(), window, "thinking it over")
			.xpect_true();
	}

	/// In a semi duplex thread a submit while the agent speaks cuts it
	/// short, as speech does: its reply closes as interrupted, its
	/// response cancelled and the speaker silenced, and the typed post is
	/// answered next.
	#[beet_core::test]
	async fn typing_over_a_yielding_agent_interrupts_it() {
		let mock = MockRealtime::with_script([
			MockVoice::Said("hello".into()),
			MockVoice::Hold("a long answer".into()),
			MockVoice::Reply("answered".into()),
		]);
		let (mut app, surface, _) = serve_spoken(
			chat(mock, (RealtimeStreamer::default(), InterruptOnPost)),
			true,
		)
		.await;
		drive_until(&mut app, surface, "a long answer");
		press(&mut app, surface, b"wait\r");
		drive_until(&mut app, surface, "answered");
		said(app.world_mut()).xpect_eq(
			[
				"user: hello",
				"agent: a long answer (Interrupted)",
				"user: wait",
				"agent: answered",
			]
			.map(String::from)
			.to_vec(),
		);
		let heard = heard(app.world_mut());
		let cancel = heard.iter().position(|heard| heard == "cancel").unwrap();
		heard[cancel + 1].xpect_eq("silenced");
	}

	/// In a turn based thread a submit while the agent speaks waits: the
	/// reply runs to its end, the typed post reaches the connection at once,
	/// and the agent's next response reads it.
	#[beet_core::test]
	async fn typing_over_a_turn_based_agent_waits() {
		let mock = MockRealtime::with_script([
			MockVoice::Said("hello".into()),
			MockVoice::Hold("a long answer".into()),
			MockVoice::Reply("noted".into()),
		]);
		let (mut app, surface, _) =
			serve_spoken(chat(mock.clone(), RealtimeStreamer::default()), true)
				.await;
		drive_until(&mut app, surface, "a long answer");
		press(&mut app, surface, b"a note\r");
		drive_until(&mut app, surface, "a note");
		let note = "item: <post author=\"User\" author_kind=\"human\" author_id=\"user\">a note</post>".to_string();
		held_test::pump_until(&mut app, "the note was sent", |world| {
			heard(world).contains(&note)
		});
		heard(app.world_mut())
			.contains(&"cancel".to_string())
			.xpect_false();
		mock.gate().release();
		drive_until(&mut app, surface, "noted");
		said(app.world_mut()).xpect_eq(
			[
				"user: hello",
				"agent: a long answer",
				"user: a note",
				"agent: noted",
			]
			.map(String::from)
			.to_vec(),
		);
		// the note was in the conversation before the response reading it
		let heard = heard(app.world_mut());
		let sent = heard.iter().position(|heard| *heard == note).unwrap();
		let asked = heard.iter().rposition(|heard| heard == "create").unwrap();
		(sent < asked).xpect_true();
	}

	/// The stop control in a call cuts short what the agent is saying and
	/// leaves the call open: the reply closes as interrupted, the speaker is
	/// silenced, and the call carries on until it ends.
	#[beet_core::test]
	async fn stop_in_a_call_silences_it_and_keeps_it_open() {
		let mock = MockRealtime::with_script([
			MockVoice::Said("hello".into()),
			MockVoice::Hold("a long answer".into()),
		]);
		// a held call's turn begins spoken, so voice is on before it
		let (mut app, surface, _) = serve_spoken(call(mock), true).await;
		drive_until(&mut app, surface, "a long answer");
		click(&mut app, "Stop");
		held_test::pump_until(&mut app, "cut short", |world| {
			said(world)
				.contains(&"agent: a long answer (Interrupted)".to_string())
		});
		let seen = heard(app.world_mut());
		let cancel = seen.iter().position(|heard| heard == "cancel").unwrap();
		seen[cancel + 1].xpect_eq("silenced");
		seen.contains(&"closed".to_string()).xpect_false();
		// still open: the provider hears what is said next
		drive_until(&mut app, surface, "listening");
		let window = window(app.world_mut());
		held_test::post(app.world_mut(), window, ActorId::USER, "bye");
		held_test::pump_until(&mut app, "hung up", |world| {
			last_heard(world) == "closed"
		});
		heard(app.world_mut())
			.iter()
			.filter(|heard| heard.starts_with("connected"))
			.count()
			.xpect_eq(1);
	}

	/// The bar on a held thread's page reads and flips its canonical
	/// window's voice, never its own window's, which holds none.
	#[beet_core::test]
	async fn a_pages_bar_flips_its_held_thread() {
		let (mut app, router, _) = page_test::pages().await;
		app.world_mut()
			.entity_mut(router)
			.insert(MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Reply("hi".into()),
			]));
		let surface = open_surface(&mut app, router, "spoken/rust", SIZE);
		drive_until(&mut app, surface, "Voice off");
		click(&mut app, "Voice off");
		drive_until(&mut app, surface, "hi").xpect_contains("Voice on");
		let canonical = held_test::canonical(app.world_mut());
		let page = page_test::window_of(app.world_mut(), surface);
		VoiceState::is_on(app.world(), canonical).xpect_true();
		app.world().get::<VoiceState>(page).xpect_none();
		click(&mut app, "Mic on");
		drive_until(&mut app, surface, "Muted");
		app.world()
			.get::<VoiceState>(canonical)
			.unwrap()
			.muted()
			.xpect_true();
	}
}
