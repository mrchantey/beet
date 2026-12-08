//! [`RtcPeer`], a WebRTC peer as a client offers it.
use beet_core::prelude::*;
use rtc::media::Sample;
use rtc::rtp_transceiver::rtp_sender::RTCRtpCodec;
use rtc::rtp_transceiver::rtp_sender::RTCRtpCodecParameters;
use rtc::rtp_transceiver::rtp_sender::RTCRtpCodingParameters;
use rtc::rtp_transceiver::rtp_sender::RTCRtpEncodingParameters;
use rtc::rtp_transceiver::rtp_sender::RtpCodecKind;
use std::sync::Arc;
use std::sync::Mutex;
use webrtc::data_channel::DataChannel;
use webrtc::data_channel::DataChannelEvent;
use webrtc::media_stream::MediaStreamTrack;
use webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample;
use webrtc::media_stream::track_remote::TrackRemote;
use webrtc::media_stream::track_remote::TrackRemoteEvent;
use webrtc::peer_connection::MediaEngine;
use webrtc::peer_connection::PeerConnection;
use webrtc::peer_connection::PeerConnectionBuilder;
use webrtc::peer_connection::PeerConnectionEventHandler;
use webrtc::peer_connection::RTCIceCandidateInit;
use webrtc::peer_connection::RTCIceGatheringState;
use webrtc::peer_connection::RTCPeerConnectionState;
use webrtc::peer_connection::RTCSessionDescription;
use webrtc::peer_connection::SettingEngine;
use webrtc::runtime::JoinHandle;
use webrtc::runtime::Runtime;
use webrtc::runtime::SmolRuntime;

/// One WebRTC peer as a client offers it: a single send track of Opus audio
/// and one data channel it opens itself. Its offer is taken after ICE
/// gathering completes ([`Self::offer`]), so the sdp carries every candidate
/// and needs no trickle, and the answer is applied with every candidate it
/// bundles ([`Self::accept`]).
///
/// The peer runs on webrtc-rs's smol runtime, its own threads, so every
/// method is a queue or a wait and its owner needs no runtime of its own:
/// text is sent on the channel by [`Self::send`] and received by
/// [`Self::recv`], audio sent by [`Self::audio_sender`] and received by
/// [`Self::audio`]. Dropping it closes the connection.
pub struct RtcPeer {
	connection: Arc<dyn PeerConnection>,
	runtime: Arc<dyn Runtime>,
	config: RtcPeerConfig,
	text: async_channel::Sender<String>,
	messages: async_channel::Receiver<String>,
	audio_out: RtcAudioSender,
	audio_in: async_channel::Receiver<RtpAudio>,
	gathered: async_channel::Receiver<()>,
	opened: async_channel::Receiver<()>,
	tasks: Arc<Mutex<Vec<Box<dyn JoinHandle>>>>,
}

/// How an [`RtcPeer`] is made.
#[derive(Debug, Clone)]
pub struct RtcPeerConfig {
	/// The label of the data channel the peer opens, ie `oai-events`.
	pub channel: SmolStr,
	/// The addresses ICE gathers UDP host candidates on.
	pub udp_addrs: Vec<String>,
	/// The addresses ICE gathers TCP host candidates on, so a network
	/// blocking UDP still connects.
	pub tcp_addrs: Vec<String>,
	/// How long gathering, and connecting once answered, may each take.
	pub wait: Duration,
	/// How long the remote may go unheard before the connection is
	/// disconnected, and as long again before it fails, ending what the
	/// peer receives ([`RtcPeer::recv`]): its network gone, or the remote
	/// gone without a word.
	pub unheard: Duration,
}

impl Default for RtcPeerConfig {
	fn default() -> Self {
		Self {
			channel: "events".into(),
			udp_addrs: vec!["0.0.0.0:0".into(), "[::]:0".into()],
			tcp_addrs: vec!["0.0.0.0:0".into(), "[::]:0".into()],
			wait: Duration::from_secs(15),
			unheard: Duration::from_secs(4),
		}
	}
}

impl RtcPeerConfig {
	/// A peer opening the data channel `label`.
	pub fn new(label: impl Into<SmolStr>) -> Self {
		Self {
			channel: label.into(),
			..default()
		}
	}

	/// Gather on the loopback interface alone, ie for a test.
	pub fn loopback(mut self) -> Self {
		self.udp_addrs = vec!["127.0.0.1:0".into()];
		self.tcp_addrs = Vec::new();
		self
	}
}

/// One encoded audio payload received, numbered as its RTP packet was, so a
/// reorder buffer can put it back in order.
#[derive(Debug, Clone, PartialEq)]
pub struct RtpAudio {
	/// The packet's sequence number.
	pub seq: u16,
	/// The encoded audio, ie one Opus packet.
	pub payload: Vec<u8>,
}

/// Queues encoded audio on an [`RtcPeer`]'s send track, each payload a
/// fixed [`RtcPeer::FRAME`] long, written in order. `Clone + Send`, so a
/// thread of its own can feed it.
#[derive(Clone)]
pub struct RtcAudioSender(async_channel::Sender<Vec<u8>>);

impl RtcAudioSender {
	/// Queue `payload`, one frame of encoded audio.
	///
	/// ## Errors
	///
	/// Errors once the peer is gone.
	pub fn send(&self, payload: Vec<u8>) -> Result {
		self.0
			.try_send(payload)
			.map_err(|_| bevyhow!("the peer's audio track is closed"))
	}
}

impl RtcPeer {
	/// The payload type the Opus send track is offered as.
	pub const OPUS_PAYLOAD_TYPE: u8 = 111;
	/// How long each payload sent plays, an Opus packet of voice.
	pub const FRAME: Duration = Duration::from_millis(20);
	/// The most candidates an answer may bundle.
	pub const MAX_ANSWER_CANDIDATES: usize = 32;

	/// Make a peer, its track and channel added, nothing yet offered.
	///
	/// ## Errors
	///
	/// Errors when the peer cannot be built, ie no address binds.
	pub async fn new(config: RtcPeerConfig) -> Result<Self> {
		let runtime: Arc<dyn Runtime> = Arc::new(SmolRuntime);
		let tasks = Arc::new(Mutex::new(Vec::new()));
		let (gathered_tx, gathered) = async_channel::bounded(1);
		let (audio_in_tx, audio_in) = async_channel::unbounded();
		let (messages_tx, messages) = async_channel::unbounded();
		let connection: Arc<dyn PeerConnection> = Arc::new(
			PeerConnectionBuilder::new()
				.with_handler(Arc::new(PeerEvents {
					runtime: runtime.clone(),
					tasks: tasks.clone(),
					gathered: gathered_tx,
					audio: audio_in_tx,
					messages: messages_tx.clone(),
				}))
				.with_media_engine(Self::media_engine()?)
				.with_setting_engine(Self::setting_engine(&config))
				.with_runtime(runtime.clone())
				.with_udp_addrs(config.udp_addrs.clone())
				.with_tcp_addrs(config.tcp_addrs.clone())
				.build()
				.await?,
		);

		// the send track, its payloads written in order as they are queued
		let ssrc: u32 = FastRandom::default().random();
		let track =
			Arc::new(TrackLocalStaticSample::new(MediaStreamTrack::new(
				format!("beet-{ssrc}"),
				format!("audio-{ssrc}"),
				"audio".into(),
				RtpCodecKind::Audio,
				vec![RTCRtpEncodingParameters {
					rtp_coding_parameters: RTCRtpCodingParameters {
						ssrc: Some(ssrc),
						..default()
					},
					codec: Self::opus(),
					active: true,
					..default()
				}],
			))?);
		connection.add_track(track.clone()).await?;
		let (audio_out_tx, audio_out) = async_channel::unbounded::<Vec<u8>>();
		let write_audio = async move {
			while let Ok(payload) = audio_out.recv().await {
				let sample = Sample {
					data: payload.into(),
					duration: Self::FRAME,
					..default()
				};
				if let Err(err) = track
					.sample_writer(ssrc, Self::OPUS_PAYLOAD_TYPE)
					.write_sample(&sample)
					.await
				{
					warn!("the peer's audio failed to send: {err}");
				}
			}
		};

		// the data channel: its messages in, queued text out
		let channel = connection
			.create_data_channel(&config.channel, None)
			.await?;
		let (opened_tx, opened) = async_channel::bounded(1);
		let read_channel = {
			let channel = channel.clone();
			async move {
				while let Some(event) = channel.poll().await {
					match event {
						DataChannelEvent::OnOpen => {
							opened_tx.try_send(()).ok();
						}
						DataChannelEvent::OnMessage(message) => {
							let text = String::from_utf8_lossy(&message.data)
								.into_owned();
							if messages_tx.send(text).await.is_err() {
								break;
							}
						}
						DataChannelEvent::OnError
						| DataChannelEvent::OnClosing
						| DataChannelEvent::OnClose => break,
						_ => {}
					}
				}
				// dropping the senders tells `recv` and `accept` it closed
			}
		};
		let (text, outgoing) = async_channel::unbounded::<String>();
		let write_channel = async move {
			while let Ok(text) = outgoing.recv().await {
				if let Err(err) = channel.send_text(&text).await {
					warn!("the peer's channel failed to send: {err}");
				}
			}
		};

		let peer = Self {
			connection,
			runtime,
			config,
			text,
			messages,
			audio_out: RtcAudioSender(audio_out_tx),
			audio_in,
			gathered,
			opened,
			tasks,
		};
		peer.spawn(write_audio);
		peer.spawn(read_channel);
		peer.spawn(write_channel);
		peer.xok()
	}

	/// Run `future` on the peer's runtime for as long as the peer lives, ie
	/// work moving audio between it and a device.
	pub fn spawn(&self, future: impl 'static + Send + Future<Output = ()>) {
		Self::spawn_on(&self.runtime, &self.tasks, future);
	}

	fn spawn_on(
		runtime: &Arc<dyn Runtime>,
		tasks: &Mutex<Vec<Box<dyn JoinHandle>>>,
		future: impl 'static + Send + Future<Output = ()>,
	) {
		let task = runtime.spawn(Box::pin(future));
		tasks.lock().unwrap().push(task);
	}

	/// The sdp offer, taken once ICE gathering completes.
	///
	/// ## Errors
	///
	/// Errors when the offer cannot be made, or gathering outlasts
	/// [`RtcPeerConfig::wait`].
	pub async fn offer(&self) -> Result<String> {
		let offer = self.connection.create_offer(None).await?;
		self.connection.set_local_description(offer).await?;
		async_ext::timeout(self.config.wait, self.gathered.recv())
			.await
			.map_err(|_| {
				bevyhow!(
					"ice gathering outlasted {}s",
					self.config.wait.as_secs()
				)
			})?
			.map_err(|_| bevyhow!("the peer closed while gathering"))?;
		self.connection
			.local_description()
			.await
			.map(|offer| offer.sdp)
			.ok_or_else(|| bevyhow!("the peer has no offer"))
	}

	/// Apply the sdp answer `sdp`, then wait for the data channel to open.
	///
	/// Each candidate the answer bundles is also added explicitly, since
	/// webrtc-rs's async driver dials a TCP candidate only when it is added
	/// so: without them a peer reaching the provider over TCP alone never
	/// connects.
	///
	/// ## Errors
	///
	/// Errors when the answer is malformed or bundles more than
	/// [`Self::MAX_ANSWER_CANDIDATES`], or the channel does not open within
	/// [`RtcPeerConfig::wait`].
	pub async fn accept(&self, sdp: impl Into<String>) -> Result {
		let answer = RTCSessionDescription::answer(sdp.into())?;
		let candidates = Self::candidates(&answer)?;
		self.connection.set_remote_description(answer).await?;
		for candidate in candidates {
			self.connection.add_ice_candidate(candidate).await?;
		}
		async_ext::timeout(self.config.wait, self.opened.recv())
			.await
			.map_err(|_| {
				bevyhow!(
					"the peer did not connect within {}s",
					self.config.wait.as_secs()
				)
			})?
			.map_err(|_| bevyhow!("the peer's channel closed before opening"))
	}

	/// The first component's candidates bundled in `answer`, each once.
	fn candidates(
		answer: &RTCSessionDescription,
	) -> Result<Vec<RTCIceCandidateInit>> {
		let parsed = answer.unmarshal()?;
		let mut seen = HashSet::<&str>::default();
		let mut candidates = Vec::new();
		for (index, candidate) in parsed
			.media_descriptions
			.iter()
			.flat_map(|media| &media.attributes)
			.filter(|attribute| attribute.key == "candidate")
			.filter_map(|attribute| attribute.value.as_deref())
			.enumerate()
		{
			if index >= Self::MAX_ANSWER_CANDIDATES {
				bevybail!(
					"the answer bundles more than {} candidates",
					Self::MAX_ANSWER_CANDIDATES
				);
			}
			let parsed = rtc::ice::candidate::unmarshal_candidate(candidate)?;
			if parsed.component() == 1 && seen.insert(candidate) {
				candidates.push(RTCIceCandidateInit {
					candidate: format!("candidate:{candidate}"),
					..default()
				});
			}
		}
		candidates.xok()
	}

	/// Queue `text` on the data channel.
	///
	/// ## Errors
	///
	/// Errors once the channel has closed.
	pub fn send(&self, text: impl Into<String>) -> Result {
		self.text
			.try_send(text.into())
			.map_err(|_| bevyhow!("the peer's channel is closed"))
	}

	/// The next text the data channel received, `None` once it or the
	/// connection closes, or the connection fails. Safe to race: dropped
	/// before it resolves, it loses nothing.
	pub async fn recv(&self) -> Option<String> {
		self.messages.recv().await.ok()
	}

	/// What queues audio on the send track.
	pub fn audio_sender(&self) -> RtcAudioSender { self.audio_out.clone() }

	/// The audio the remote peer sends, each payload as it arrives.
	pub fn audio(&self) -> async_channel::Receiver<RtpAudio> {
		self.audio_in.clone()
	}

	/// The ICE timing of a peer of `config`: a remote unheard for
	/// [`RtcPeerConfig::unheard`] is disconnected, and fails as long again
	/// after, keepalives sent at the default interval.
	fn setting_engine(config: &RtcPeerConfig) -> SettingEngine {
		let mut engine = SettingEngine::default();
		engine.set_ice_timeouts(
			Some(config.unheard),
			Some(config.unheard),
			None,
		);
		engine
	}

	fn opus() -> RTCRtpCodec {
		RTCRtpCodec {
			mime_type: "audio/opus".into(),
			clock_rate: 48_000,
			channels: 2,
			sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
			rtcp_feedback: Vec::new(),
		}
	}

	fn media_engine() -> Result<MediaEngine> {
		let mut media = MediaEngine::default();
		media.register_codec(
			RTCRtpCodecParameters {
				rtp_codec: Self::opus(),
				payload_type: Self::OPUS_PAYLOAD_TYPE,
			},
			RtpCodecKind::Audio,
		)?;
		media.xok()
	}
}

impl Drop for RtcPeer {
	fn drop(&mut self) {
		// a runtime's handle detaches when dropped, so each is aborted
		for task in self.tasks.lock().unwrap().drain(..) {
			task.abort();
		}
		let connection = self.connection.clone();
		self.runtime
			.spawn(Box::pin(async move {
				if let Err(err) = connection.close().await {
					debug!("the peer failed to close: {err}");
				}
			}))
			.detach();
	}
}

/// An [`RtcPeer`]'s connection events: gathering's end, each remote
/// track's audio, and the connection failing or closing.
struct PeerEvents {
	runtime: Arc<dyn Runtime>,
	tasks: Arc<Mutex<Vec<Box<dyn JoinHandle>>>>,
	gathered: async_channel::Sender<()>,
	audio: async_channel::Sender<RtpAudio>,
	/// Closed as the connection fails or closes, so [`RtcPeer::recv`] ends
	/// though the data channel never reported its own close.
	messages: async_channel::Sender<String>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for PeerEvents {
	async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
		if state == RTCIceGatheringState::Complete {
			self.gathered.try_send(()).ok();
		}
	}

	/// A connection failed, ie its network gone, or closed ends what the
	/// peer receives.
	async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
		if matches!(
			state,
			RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
		) {
			self.messages.close();
		}
	}

	/// The peer opens its own channel, so one the remote opens is refused.
	async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
		channel.close().await.ok();
	}

	async fn on_track(&self, track: Arc<dyn TrackRemote>) {
		let sender = self.audio.clone();
		RtcPeer::spawn_on(&self.runtime, &self.tasks, async move {
			while let Some(event) = track.poll().await {
				let TrackRemoteEvent::OnRtpPacket(packet) = event else {
					continue;
				};
				// an empty payload carries no audio, ie padding
				if packet.payload.is_empty() {
					continue;
				}
				let received = RtpAudio {
					seq: packet.header.sequence_number,
					payload: packet.payload.to_vec(),
				};
				if sender.send(received).await.is_err() {
					break;
				}
			}
		});
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The remote side, as a provider answers: echoes each channel message
	/// and sends each audio payload it receives back on a track of its own.
	struct Echo {
		runtime: Arc<dyn Runtime>,
		gathered: async_channel::Sender<()>,
		track: Arc<TrackLocalStaticSample>,
	}

	const ECHO_SSRC: u32 = 0x5eed;

	#[async_trait::async_trait]
	impl PeerConnectionEventHandler for Echo {
		async fn on_ice_gathering_state_change(
			&self,
			state: RTCIceGatheringState,
		) {
			if state == RTCIceGatheringState::Complete {
				self.gathered.try_send(()).ok();
			}
		}

		async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
			self.runtime
				.spawn(Box::pin(async move {
					while let Some(event) = channel.poll().await {
						if let DataChannelEvent::OnMessage(message) = event {
							let text = String::from_utf8_lossy(&message.data);
							channel
								.send_text(&format!("echo:{text}"))
								.await
								.ok();
						}
					}
				}))
				.detach();
		}

		async fn on_track(&self, remote: Arc<dyn TrackRemote>) {
			let track = self.track.clone();
			self.runtime
				.spawn(Box::pin(async move {
					while let Some(event) = remote.poll().await {
						if let TrackRemoteEvent::OnRtpPacket(packet) = event {
							let sample = Sample {
								data: packet.payload.clone(),
								duration: RtcPeer::FRAME,
								..default()
							};
							track
								.sample_writer(
									ECHO_SSRC,
									RtcPeer::OPUS_PAYLOAD_TYPE,
								)
								.write_sample(&sample)
								.await
								.ok();
						}
					}
				}))
				.detach();
		}
	}

	/// Answer `offer` as an [`Echo`], answering its sdp and the peer, which
	/// lives as long as it is held.
	async fn answer(offer: String) -> (String, Arc<dyn PeerConnection>) {
		let runtime: Arc<dyn Runtime> = Arc::new(SmolRuntime);
		let (gathered, gathered_rx) = async_channel::bounded(1);
		let track = Arc::new(
			TrackLocalStaticSample::new(MediaStreamTrack::new(
				"echo".into(),
				"echo-audio".into(),
				"audio".into(),
				RtpCodecKind::Audio,
				vec![RTCRtpEncodingParameters {
					rtp_coding_parameters: RTCRtpCodingParameters {
						ssrc: Some(ECHO_SSRC),
						..default()
					},
					codec: RtcPeer::opus(),
					active: true,
					..default()
				}],
			))
			.unwrap(),
		);
		let peer: Arc<dyn PeerConnection> = Arc::new(
			PeerConnectionBuilder::new()
				.with_handler(Arc::new(Echo {
					runtime: runtime.clone(),
					gathered,
					track: track.clone(),
				}))
				.with_media_engine(RtcPeer::media_engine().unwrap())
				.with_runtime(runtime)
				.with_udp_addrs(vec!["127.0.0.1:0".to_string()])
				.build()
				.await
				.unwrap(),
		);
		peer.set_remote_description(
			RTCSessionDescription::offer(offer).unwrap(),
		)
		.await
		.unwrap();
		peer.add_track(track).await.unwrap();
		let answer = peer.create_answer(None).await.unwrap();
		peer.set_local_description(answer).await.unwrap();
		gathered_rx.recv().await.unwrap();
		(peer.local_description().await.unwrap().sdp, peer)
	}

	#[beet_core::test(timeout_ms = 30_000)]
	async fn carries_text_and_audio_both_ways() {
		let peer = RtcPeer::new(RtcPeerConfig::new("events").loopback())
			.await
			.unwrap();
		let offer = peer.offer().await.unwrap();
		offer.as_str().xpect_contains("a=candidate:");
		let (answer, _remote) = answer(offer).await;
		peer.accept(answer).await.unwrap();

		peer.send("hello").unwrap();
		peer.recv().await.unwrap().xpect_eq("echo:hello");

		let sender = peer.audio_sender();
		for index in 0..10u8 {
			sender.send(vec![index; 8]).unwrap();
		}
		let audio = peer.audio();
		let mut received = Vec::new();
		while received.len() < 10 {
			received.push(audio.recv().await.unwrap());
		}
		// in order, each numbered one past the last
		received
			.iter()
			.map(|audio| audio.payload[0])
			.collect::<Vec<_>>()
			.xpect_eq((0..10).collect::<Vec<_>>());
		received
			.windows(2)
			.all(|pair| pair[1].seq == pair[0].seq.wrapping_add(1))
			.xpect_true();
	}

	/// The remote hanging up ends what the peer receives, so a call holding
	/// it sees the drop.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_hang_up_ends_what_it_receives() {
		let peer = RtcPeer::new(RtcPeerConfig::new("events").loopback())
			.await
			.unwrap();
		let (answer, remote) = answer(peer.offer().await.unwrap()).await;
		peer.accept(answer).await.unwrap();
		peer.send("hello").unwrap();
		peer.recv().await.unwrap().xpect_eq("echo:hello");
		remote.close().await.unwrap();
		peer.recv().await.xpect_none();
	}
}
