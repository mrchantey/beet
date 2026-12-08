//! [`NativeRealtime`], a native realtime connection: `beet_net`'s WebRTC
//! peer joined to `beet_av`'s microphone and speaker.
use crate::realtime::*;
use beet_av::prelude::*;
use beet_core::exports::futures_lite::future;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// A native realtime connection, the [`RealtimeLink`] the `webrtc` feature
/// installs: a WebRTC peer ([`RtcPeer`]) carrying the microphone's voice as
/// Opus and events on its `oai-events` data channel, and the provider's
/// voice played on the speaker, both devices serviced on a thread of their
/// own ([`VoiceThread`]).
///
/// Over WebRTC the provider holds a response's audio and sends it as it
/// plays, so a cancel alone leaves the rest arriving: silencing tells it to
/// drop what it holds (`output_audio_buffer.clear`, which also truncates its
/// item to what it sent), drops what the speaker queued, and ignores what
/// was in flight until the next response begins, at
/// `output_audio_buffer.started`.
pub struct NativeRealtime {
	// dropped first: the peer hangs up before the devices close
	peer: RtcPeer,
	voice: VoiceThread,
}

impl NativeRealtime {
	/// The data channel the provider's events travel on.
	pub const CHANNEL: &str = "oai-events";

	/// Open a connection: the devices `config` names, then a call posting
	/// the peer's offer and the session to the provider, its answer applied.
	/// The devices open first, so a missing one is refused before the
	/// provider is called.
	///
	/// ## Errors
	///
	/// Errors when a device fails to open, the key cannot be read, or the
	/// provider refuses or fails to connect the call.
	pub async fn connect(config: RealtimeConfig) -> Result<RealtimeConnection> {
		let key = config.bearer().await?;
		let peer = RtcPeer::new(RtcPeerConfig::new(Self::CHANNEL)).await?;
		// the microphone's packets are held back until the call connects
		let live = Arc::new(AtomicBool::new(false));
		let voice = {
			let sender = peer.audio_sender();
			let live = live.clone();
			VoiceThread::open(
				VoiceDevices {
					microphone: Self::device(&config.microphone),
					speaker: Self::device(&config.speaker),
					echo: default(),
				},
				move |packet| {
					if live.load(Ordering::Acquire) {
						sender.send(packet.data).ok();
					}
				},
			)
			.await?
		};
		{
			let receiver = voice.receiver();
			let audio = peer.audio();
			peer.spawn(async move {
				while let Ok(received) = audio.recv().await {
					if receiver.push(received.seq, received.payload).is_err() {
						break;
					}
				}
			});
		}
		Self::call(&peer, &config.session, key.expose()).await?;
		live.store(true, Ordering::Release);
		RealtimeConnection::new(Self { peer, voice }).xok()
	}

	/// Call the provider through `peer`: its offer and `session` posted, the
	/// answer applied, waiting for the event channel to open.
	///
	/// ## Errors
	///
	/// Errors when the provider refuses the call, or it fails to connect.
	pub async fn call(
		peer: &RtcPeer,
		session: &RealtimeSession,
		key: &str,
	) -> Result {
		let offer = peer.offer().await?;
		let answer = RealtimeApi::create_call(&offer, session, key).await?;
		peer.accept(answer).await
	}

	/// The device `name` names, its default when empty.
	fn device(name: &str) -> SmolStr {
		match name.is_empty() {
			true => DeviceInfo::DEFAULT.into(),
			false => name.into(),
		}
	}
}

impl RealtimeLink for NativeRealtime {
	fn send(&mut self, event: &RealtimeClientEvent) -> Result {
		self.peer.send(event.to_json()?)
	}

	fn recv(
		&mut self,
	) -> LocalBoxedFuture<'_, Option<Result<RealtimeServerEvent>>> {
		Box::pin(async move {
			let text = future::or(self.peer.recv(), async {
				// a device that failed ends the conversation, as a hang up
				// does
				let err = self.voice.failed().await;
				warn!("the voice connection's devices failed: {err}");
				None
			})
			.await?;
			let event = RealtimeServerEvent::parse_json(&text);
			if let Ok(RealtimeServerEvent::OutputAudioStarted) = &event {
				self.voice.begin_response();
			}
			Some(event)
		})
	}

	fn set_muted(&mut self, muted: bool) { self.voice.set_muted(muted); }

	fn silence(&mut self) {
		if let Err(err) = self.send(&RealtimeClientEvent::OutputAudioClear) {
			warn!("the speaker failed to silence: {err}");
		}
		self.voice.silence();
	}

	fn levels(&self) -> AudioLevels {
		let (microphone, speaker) = self.voice.levels();
		AudioLevels {
			microphone,
			speaker,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A call opened with the provider, no device needed: the session event
	/// arrives on the channel.
	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "calls the provider"]
	async fn opens_a_call() {
		let key = env_ext::var(RealtimeApi::AUTH_ENV).unwrap();
		let peer = RtcPeer::new(RtcPeerConfig::new(NativeRealtime::CHANNEL))
			.await
			.unwrap();
		NativeRealtime::call(
			&peer,
			&RealtimeSession {
				model: Some(RealtimeSession::MODEL.into()),
				..default()
			},
			&key,
		)
		.await
		.unwrap();
		RealtimeServerEvent::parse_json(&peer.recv().await.unwrap())
			.unwrap()
			.xpect_eq(RealtimeServerEvent::SessionCreated);
	}
}
