//! The browser's transport for a realtime connection: microphone audio up,
//! model audio down, and the `oai-events` data channel carrying both
//! directions of realtime events as JSON text.
//!
//! Speaks beet's [`Result`]: each web-sys call converts its [`JsValue`] error
//! via [`map_jserr`], so a bevy error (eg `document_ext::media_devices`) flows
//! through with a plain `?` rather than being round-tripped back into a
//! `JsValue`.
use crate::realtime::realtime_session_create_request::Model;
use crate::realtime::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::HtmlAudioElement;
use web_sys::MediaDevices;
use web_sys::MediaStreamConstraints;
use web_sys::MediaStreamTrack;
use web_sys::MessageEvent;
use web_sys::RtcDataChannel;
use web_sys::RtcPeerConnection;
use web_sys::RtcSessionDescriptionInit;
use web_sys::RtcTrackEvent;

/// A browser's live realtime session over WebRTC, the [`RealtimeLink`] of a
/// [`RealtimeConnection`] on wasm.
///
/// Owns every browser-side resource: the peer connection, the data channel,
/// the microphone's track, the detached `<audio>` sink and the `track`
/// handler wiring remote audio into it. Dropping it closes the peer
/// connection and unsubscribes the handler, so nothing leaks and no callback
/// outlives its rust state.
struct WebRtcLink {
	pc: RtcPeerConnection,
	dc: RtcDataChannel,
	/// the microphone, disabled while muted, so it sends silence
	microphone: MediaStreamTrack,
	/// remote model audio plays through this detached element
	_audio: HtmlAudioElement,
	/// applied inside the browser's dispatch, so remote audio attaches even
	/// while no rust future is polling
	_on_track: HtmlEventHandler<RtcTrackEvent>,
	/// server events, a stream of `message` events on the data channel
	messages: HtmlEventListener<MessageEvent>,
	/// when the speaker began playing the response it plays, as the
	/// provider reports it
	playing: Option<Instant>,
}

impl RealtimeLink for WebRtcLink {
	fn send(&mut self, event: &RealtimeClientEvent) -> Result {
		self.dc.send_with_str(&event.to_json()?).map_jserr()
	}

	fn recv(
		&mut self,
	) -> LocalBoxedFuture<'_, Option<Result<RealtimeServerEvent>>> {
		Box::pin(async move {
			let ev = self.messages.next_event().await?;
			let event = Self::parse_event(ev);
			match &event {
				Ok(RealtimeServerEvent::OutputAudioStarted) => {
					self.playing = Some(Instant::now());
				}
				Ok(RealtimeServerEvent::OutputAudioStopped) => {
					self.playing = None;
				}
				_ => {}
			}
			Some(event)
		})
	}

	fn set_muted(&mut self, muted: bool) {
		self.microphone.set_enabled(!muted);
	}

	/// The provider holds what the browser's speaker has yet to play, so it
	/// is told to drop it, and what was heard is the time since it began.
	fn silence(&mut self) -> Duration {
		if let Err(err) = self.send(&RealtimeClientEvent::OutputAudioClear) {
			warn!("the speaker failed to silence: {err}");
		}
		self.playing
			.take()
			.map(|playing| playing.elapsed())
			.unwrap_or_default()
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
		// event
		self.pc.close();
		self.microphone.stop();
	}
}

/// Establish the WebRTC session: microphone capture, the remote audio sink,
/// SDP negotiation against the realtime endpoint, and the opened `oai-events`
/// data channel, then a `session.update` applying `request`'s session settings.
pub(super) async fn connect_webrtc(
	ephemeral_key: String,
	request: RealtimeSessionCreateRequest,
) -> Result<RealtimeConnection> {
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

	// microphone input; `document_ext::media_devices` fails with remedies on an
	// insecure origin instead of a cryptic getUserMedia TypeError
	let media_devices: MediaDevices = document_ext::media_devices()?;
	let constraints = MediaStreamConstraints::new();
	constraints.set_audio(&JsValue::TRUE);
	let stream_promise = media_devices
		.get_user_media_with_constraints(&constraints)
		.map_jserr()?;
	let stream = JsFuture::from(stream_promise)
		.await
		.map_jserr()?
		.dyn_into::<web_sys::MediaStream>()
		.map_jserr()?;
	let microphone: MediaStreamTrack =
		stream.get_tracks().get(0).unchecked_into();
	pc.add_track_0(&microphone, &stream);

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

	// SDP offer -> answer against the realtime endpoint, through beet's
	// `Request` (wasm-capable), never a raw fetch.
	debug!("creating sdp offer");
	let offer: RtcSessionDescriptionInit =
		JsFuture::from(pc.create_offer()).await.map_jserr()?.into();
	JsFuture::from(pc.set_local_description(&offer))
		.await
		.map_jserr()?;
	let model = model_slug(request.model.unwrap_or_default())?;
	let answer_sdp = Request::new(
		HttpMethod::Post,
		format!("https://api.openai.com/v1/realtime?model={model}"),
	)
	.with_auth_bearer(&ephemeral_key)
	.with_content_type(MediaType::Other("application/sdp".into()))
	.with_body(offer.get_sdp().unwrap_or_default())
	.send()
	.await?
	.into_result()
	.await?
	.text()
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
		microphone,
		_audio: audio,
		_on_track: on_track,
		messages,
		playing: None,
	});
	// align the live session with the requested settings (instructions, voice,
	// ..): the session was created server-side, but an updated request or a
	// reconnect re-applies them here.
	connection.send(&RealtimeClientEvent::SessionUpdate {
		session: Value::from_serde(&request)?,
	})?;
	Ok(connection)
}

/// The wire name a [`Model`] serializes to, ie `gpt-4o-realtime-preview`.
fn model_slug(model: Model) -> Result<String> {
	Value::from_serde(model)?.as_str()?.to_string().xok()
}
