//! The browser's transport for a realtime connection: microphone audio up,
//! model audio down, and the `oai-events` data channel carrying both
//! directions of realtime events as JSON text.
//!
//! Speaks beet's [`Result`]: each web-sys call converts its [`JsValue`](wasm_bindgen::JsValue) error
//! via [`map_jserr`], so a bevy error (eg the microphone failing to open) flows
//! through with a plain `?` rather than being round-tripped back into a
//! `JsValue`.
use crate::realtime::*;
use beet_av::prelude::AudioInput;
use beet_av::prelude::DeviceInfo;
use beet_core::exports::futures_lite::future;
use beet_core::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::HtmlAudioElement;
use web_sys::MediaStreamTrack;
use web_sys::MessageEvent;
use web_sys::RtcDataChannel;
use web_sys::RtcPeerConnection;
use web_sys::RtcPeerConnectionState;
use web_sys::RtcSessionDescriptionInit;
use web_sys::RtcTrackEvent;

/// A browser's live realtime session over WebRTC, the [`RealtimeLink`] of a
/// [`RealtimeConnection`] on wasm.
///
/// Owns every browser-side resource: the peer connection, the data channel,
/// the microphone, opened through `beet_av`'s browser backend, the detached
/// `<audio>` sink and the `track` handler wiring remote audio into it. Dropping it closes the peer
/// connection and unsubscribes the handler, so nothing leaks and no callback
/// outlives its rust state.
struct WebRtcLink {
	pc: RtcPeerConnection,
	dc: RtcDataChannel,
	/// the microphone, its tracks stopped when dropped
	_microphone: AudioInput,
	/// the microphone's track the peer sends, disabled while muted, so it
	/// sends silence
	track: MediaStreamTrack,
	/// remote model audio plays through this detached element
	_audio: HtmlAudioElement,
	/// applied inside the browser's dispatch, so remote audio attaches even
	/// while no rust future is polling
	_on_track: HtmlEventHandler<RtcTrackEvent>,
	/// server events, a stream of `message` events on the data channel
	messages: HtmlEventListener<MessageEvent>,
	/// the data channel closing, which ends the conversation
	closed: HtmlEventListener<web_sys::Event>,
	/// each change of the peer's connection state, its failure ending the
	/// conversation as a dropped network does
	changed: HtmlEventListener<web_sys::Event>,
}

/// What a [`WebRtcLink`] heard next.
enum Heard {
	Message(Option<MessageEvent>),
	Closed,
	Changed,
}

impl RealtimeLink for WebRtcLink {
	fn send(&mut self, event: &RealtimeClientEvent) -> Result {
		self.dc.send_with_str(&event.to_json()?).map_jserr()
	}

	fn recv(
		&mut self,
	) -> LocalBoxedFuture<'_, Option<Result<RealtimeServerEvent>>> {
		Box::pin(async move {
			let Self {
				pc,
				messages,
				closed,
				changed,
				..
			} = self;
			loop {
				let heard = future::or(
					future::or(
						async { Heard::Message(messages.next_event().await) },
						async {
							closed.next_event().await;
							Heard::Closed
						},
					),
					async {
						changed.next_event().await;
						Heard::Changed
					},
				)
				.await;
				match heard {
					Heard::Message(Some(ev)) => {
						return Some(Self::parse_event(ev));
					}
					Heard::Message(None) | Heard::Closed => return None,
					Heard::Changed
						if matches!(
							pc.connection_state(),
							RtcPeerConnectionState::Failed
								| RtcPeerConnectionState::Closed
						) =>
					{
						return None;
					}
					Heard::Changed => {}
				}
			}
		})
	}

	fn set_muted(&mut self, muted: bool) { self.track.set_enabled(!muted); }

	/// The provider holds what the browser's speaker has yet to play, so it
	/// is told to drop it.
	fn silence(&mut self) {
		if let Err(err) = self.send(&RealtimeClientEvent::OutputAudioClear) {
			warn!("the speaker failed to silence: {err}");
		}
	}

	/// The browser's levels are not measured, so both read zero.
	fn levels(&self) -> AudioLevels { AudioLevels::default() }
}

impl WebRtcLink {
	fn parse_event(ev: MessageEvent) -> Result<RealtimeServerEvent> {
		let Some(text) = ev.data().as_string() else {
			bevybail!("expected a text data channel message");
		};
		RealtimeServerEvent::parse_json(&text)
	}
}

impl Drop for WebRtcLink {
	fn drop(&mut self) {
		// closed first, so the handler unsubscribing can never miss a live
		// event; the microphone's tracks stop as it drops
		self.pc.close();
	}
}

/// Establish the WebRTC session: microphone capture, the remote audio sink,
/// the sdp exchange through [`RealtimeApi::create_call_ephemeral`] with the
/// ephemeral key `config` holds, and the opened `oai-events` data channel,
/// then a `session.update` applying `config`'s session settings, since an
/// ephemeral key carries those it was minted with.
pub(super) async fn connect_webrtc(
	config: RealtimeConfig,
) -> Result<RealtimeConnection> {
	let ephemeral_key = config.bearer().await?;
	let pc = RtcPeerConnection::new().map_jserr()?;

	// remote model audio plays through a detached element, wired inside the
	// browser's dispatch so it attaches though no rust future is polling
	let audio = HtmlAudioElement::new().map_jserr()?;
	audio.set_autoplay(true);
	let on_track = {
		let audio = audio.clone();
		HtmlEventHandler::new("track", pc.clone(), move |ev: RtcTrackEvent| {
			audio.set_src_object(Some(ev.streams().get(0).unchecked_ref()));
		})
	};

	// the default microphone through `beet_av`'s browser backend; the peer
	// takes its track and never its samples
	let microphone = AudioInput::open(DeviceInfo::DEFAULT).await?;
	let Some(stream) = microphone.media_stream() else {
		bevybail!("the browser's microphone has no media stream");
	};
	let track: MediaStreamTrack =
		stream.get_audio_tracks().get(0).unchecked_into();
	pc.add_track_0(&track, &stream);

	// the event channel; listeners registered before negotiation so no event
	// can slip past unobserved.
	let dc = pc.create_data_channel("oai-events");
	let mut opened = HtmlEventListener::<web_sys::Event>::new_with_target(
		"open",
		dc.clone(),
	);
	let messages = HtmlEventListener::<MessageEvent>::new_with_target(
		"message",
		dc.clone(),
	);
	let closed = HtmlEventListener::<web_sys::Event>::new_with_target(
		"close",
		dc.clone(),
	);
	let changed = HtmlEventListener::<web_sys::Event>::new_with_target(
		"connectionstatechange",
		pc.clone(),
	);

	// sdp offer to answer, through beet's `Request`, never a raw fetch
	debug!("creating sdp offer");
	let offer: RtcSessionDescriptionInit =
		JsFuture::from(pc.create_offer()).await.map_jserr()?.into();
	JsFuture::from(pc.set_local_description(&offer))
		.await
		.map_jserr()?;
	let answer_sdp = RealtimeApi::create_call_ephemeral(
		&offer.get_sdp().unwrap_or_default(),
		ephemeral_key.expose(),
	)
	.await?;
	let answer = RtcSessionDescriptionInit::new(web_sys::RtcSdpType::Answer);
	answer.set_sdp(&answer_sdp);
	JsFuture::from(pc.set_remote_description(&answer))
		.await
		.map_jserr()?;
	debug!("remote description set");

	// the channel opens once the connection settles; sending before that throws
	opened
		.next_event()
		.await
		.ok_or_else(|| bevyhow!("data channel closed before opening"))?;
	debug!("data channel open");

	let mut connection = RealtimeConnection::new(WebRtcLink {
		pc,
		dc,
		_microphone: microphone,
		track,
		_audio: audio,
		_on_track: on_track,
		messages,
		closed,
		changed,
	});
	connection.send(&RealtimeClientEvent::SessionUpdate {
		session: Value::from_serde(&config.session)?,
	})?;
	Ok(connection)
}
