//! [`MediaDevicesBackend`], the browser's devices through its media devices.
//!
//! A camera is a `getUserMedia` stream too, read through a video element
//! (`media_devices_camera.rs`). A microphone is a `getUserMedia` stream, read as PCM by an audio worklet
//! only once something asks for samples, so a browser peer taking its track
//! ([`AudioInput::media_stream`]) never runs one. A speaker is an audio
//! context, each write scheduled as a buffer after the last. The browser
//! cancels its own echo, as `getUserMedia` does by default, so a speaker
//! here keeps no rendered reference.
use crate::prelude::*;
use alloc::collections::VecDeque;
use core::any::Any;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::AudioBufferSourceNode;
use web_sys::AudioContext;
use web_sys::AudioWorkletNode;
use web_sys::AudioWorkletNodeOptions;
use web_sys::MediaStream;
use web_sys::MessageEvent;

/// The browser backend: the media devices of the page's browser.
pub struct MediaDevicesBackend;

/// A browser microphone, the [`AudioSource`] of an [`AudioInput`] on wasm.
/// Its media stream's tracks stop when it drops.
pub struct BrowserInput {
	stream: MediaStream,
	capture: CaptureState,
	meter: PeakMeter,
}

/// A browser speaker, the [`AudioSink`] of an [`AudioOutput`] on wasm.
pub struct BrowserOutput {
	context: AudioContext,
	/// what is scheduled, oldest first
	scheduled: VecDeque<Scheduled>,
	/// the context time the next write begins at
	next: f64,
	/// what played of the buffers already let go since the last clear
	played: f64,
	meter: PeakMeter,
}

/// The worklet posting the microphone's audio to rust, mono, in runs of
/// four render quanta.
const CAPTURE_WORKLET: &str = r#"
class BeetCapture extends AudioWorkletProcessor {
	constructor() { super(); this.run = []; this.len = 0; }
	process(inputs) {
		const input = inputs[0];
		if (input && input[0]) {
			this.run.push(input[0].slice());
			this.len += input[0].length;
			if (this.len >= 512) {
				const samples = new Float32Array(this.len);
				let offset = 0;
				for (const block of this.run) { samples.set(block, offset); offset += block.length; }
				this.port.postMessage(samples, [samples.buffer]);
				this.run = []; this.len = 0;
			}
		}
		return true;
	}
}
registerProcessor('beet-capture', BeetCapture);
"#;

/// How far ahead of the context's clock the first write is scheduled, so
/// it never starts in the past.
const LEAD: f64 = 0.02;

enum CaptureState {
	/// nothing has asked for samples
	Idle,
	Starting(LocalBoxedFuture<'static, Result<Capture>>),
	Running(Capture),
	Failed,
}

/// The audio graph reading a microphone as PCM, torn down when dropped.
struct Capture {
	context: AudioContext,
	_node: AudioWorkletNode,
	messages: HtmlEventListener<MessageEvent>,
	format: AudioFormat,
}

struct Scheduled {
	node: AudioBufferSourceNode,
	start: f64,
	end: f64,
}

impl AvBackendProvider for MediaDevicesBackend {
	fn describe(&self) -> String { "the browser's media devices".into() }

	fn devices(
		&self,
		kind: DeviceKind,
	) -> LocalBoxedFuture<'static, Result<Vec<DeviceInfo>>> {
		Box::pin(Self::list(kind))
	}

	fn open_audio_input(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioInput>> {
		let name = SmolStr::new(name);
		Box::pin(async move {
			let stream =
				Self::user_media(DeviceKind::AudioInput, &name).await?;
			AudioInput::new(name, BrowserInput::new(stream)).xok()
		})
	}

	fn open_video_input(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<VideoInput>> {
		let name = SmolStr::new(name);
		Box::pin(async move {
			let stream =
				Self::user_media(DeviceKind::VideoInput, &name).await?;
			VideoInput::new(name, BrowserCamera::new(stream)?).xok()
		})
	}

	fn open_audio_output(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioOutput>> {
		let name = SmolStr::new(name);
		Box::pin(async move {
			if name != DeviceInfo::DEFAULT {
				bevybail!(
					"the browser's media devices play only on the default \
					 speaker, not `{name}`"
				);
			}
			let output = BrowserOutput::new()?;
			JsFuture::from(output.context.resume().map_jserr()?)
				.await
				.map_jserr()?;
			AudioOutput::new(name, output).xok()
		})
	}
}

impl MediaDevicesBackend {
	async fn list(kind: DeviceKind) -> Result<Vec<DeviceInfo>> {
		let devices = JsFuture::from(
			document_ext::media_devices()?
				.enumerate_devices()
				.map_jserr()?,
		)
		.await
		.map_jserr()?;
		let want = match kind {
			DeviceKind::AudioInput => web_sys::MediaDeviceKind::Audioinput,
			DeviceKind::AudioOutput => web_sys::MediaDeviceKind::Audiooutput,
			DeviceKind::VideoInput => web_sys::MediaDeviceKind::Videoinput,
		};
		js_sys::Array::from(&devices)
			.iter()
			.map(|device| device.unchecked_into::<web_sys::MediaDeviceInfo>())
			.filter(|device| device.kind() == want)
			.map(|device| DeviceInfo {
				is_default: device.device_id() == DeviceInfo::DEFAULT,
				name: device.device_id().into(),
				description: device.label(),
				kind,
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The microphone or camera named `name` as a media stream, by its
	/// device id.
	pub(super) async fn user_media(
		kind: DeviceKind,
		name: &str,
	) -> Result<MediaStream> {
		let track: JsValue = if name == DeviceInfo::DEFAULT {
			JsValue::TRUE
		} else {
			let exact = js_sys::Object::new();
			js_sys::Reflect::set(&exact, &"exact".into(), &name.into())
				.map_jserr()?;
			let track = web_sys::MediaTrackConstraints::new();
			track.set_device_id(&exact);
			track.into()
		};
		let constraints = web_sys::MediaStreamConstraints::new();
		match kind {
			DeviceKind::AudioInput => constraints.set_audio(&track),
			DeviceKind::VideoInput => constraints.set_video(&track),
			DeviceKind::AudioOutput => {
				bevybail!("a speaker is no media stream")
			}
		}
		JsFuture::from(
			document_ext::media_devices()?
				.get_user_media_with_constraints(&constraints)
				.map_jserr()?,
		)
		.await
		.map_jserr()?
		.dyn_into::<MediaStream>()
		.map_jserr()
	}
}

impl AudioInput {
	/// The browser microphone's media stream, for a browser peer that
	/// takes its track rather than its samples; `None` for any other input.
	pub fn media_stream(&self) -> Option<MediaStream> {
		self.source()
			.downcast_ref::<BrowserInput>()
			// `MediaStream::clone` is the JS method minting a new stream of
			// cloned tracks, so the reference is copied by `Clone`
			.map(|input| Clone::clone(&input.stream))
	}

	/// An input reading `stream`'s audio, ie a synthetic one, named by its
	/// id.
	pub fn from_media_stream(stream: MediaStream) -> Self {
		Self::new(stream.id(), BrowserInput::new(stream))
	}
}

impl BrowserInput {
	fn new(stream: MediaStream) -> Self {
		Self {
			stream,
			capture: CaptureState::Idle,
			meter: default(),
		}
	}

	/// Build the graph reading `stream` as PCM: its source into the capture
	/// worklet, whose messages carry the samples.
	async fn start(stream: MediaStream) -> Result<Capture> {
		let context = AudioContext::new().map_jserr()?;
		let blob = web_sys::Blob::new_with_str_sequence_and_options(
			&js_sys::Array::of1(&CAPTURE_WORKLET.into()),
			&{
				let options = web_sys::BlobPropertyBag::new();
				options.set_type("application/javascript");
				options
			},
		)
		.map_jserr()?;
		let url =
			web_sys::Url::create_object_url_with_blob(&blob).map_jserr()?;
		let added = context
			.audio_worklet()
			.map_jserr()?
			.add_module(&url)
			.map_jserr()?;
		JsFuture::from(added).await.map_jserr()?;
		web_sys::Url::revoke_object_url(&url).map_jserr()?;

		let options = AudioWorkletNodeOptions::new();
		options.set_number_of_inputs(1);
		options.set_number_of_outputs(0);
		options.set_channel_count(1);
		options.set_channel_count_mode(web_sys::ChannelCountMode::Explicit);
		let node = AudioWorkletNode::new_with_options(
			&context,
			"beet-capture",
			&options,
		)
		.map_jserr()?;
		let port = node.port().map_jserr()?;
		let messages =
			HtmlEventListener::new_with_target("message", port.clone());
		port.start();
		context
			.create_media_stream_source(&stream)
			.map_jserr()?
			.connect_with_audio_node(&node)
			.map_jserr()?;
		JsFuture::from(context.resume().map_jserr()?)
			.await
			.map_jserr()?;
		Capture {
			format: AudioFormat::new(context.sample_rate() as u32, 1),
			context,
			_node: node,
			messages,
		}
		.xok()
	}
}

impl AudioSource for BrowserInput {
	/// The rate is the audio context's, known once capture starts; until
	/// then the browser's usual 48 kHz.
	fn format(&self) -> AudioFormat {
		match &self.capture {
			CaptureState::Running(capture) => capture.format,
			_ => AudioFormat::VOICE,
		}
	}

	fn poll_frame(
		&mut self,
		cx: &mut Context<'_>,
	) -> Poll<Option<Result<AudioFrame>>> {
		loop {
			match &mut self.capture {
				CaptureState::Idle => {
					self.capture = CaptureState::Starting(Box::pin(
						Self::start(Clone::clone(&self.stream)),
					));
				}
				CaptureState::Starting(start) => {
					match start.as_mut().poll(cx) {
						Poll::Ready(Ok(capture)) => {
							self.capture = CaptureState::Running(capture);
						}
						Poll::Ready(Err(err)) => {
							self.capture = CaptureState::Failed;
							return Poll::Ready(Some(Err(err)));
						}
						Poll::Pending => return Poll::Pending,
					}
				}
				CaptureState::Running(capture) => {
					return match Pin::new(&mut capture.messages).poll_next(cx) {
						Poll::Ready(Some(ev)) => {
							let samples =
								js_sys::Float32Array::new(&ev.data()).to_vec();
							for sample in &samples {
								self.meter.record(*sample);
							}
							let duration =
								capture.format.duration_of(samples.len());
							let now = Instant::now();
							let start =
								now.checked_sub(duration).unwrap_or(now);
							Poll::Ready(Some(Ok(AudioFrame::new(
								capture.format,
								samples,
								start,
							))))
						}
						Poll::Ready(None) => Poll::Ready(None),
						Poll::Pending => Poll::Pending,
					};
				}
				CaptureState::Failed => return Poll::Ready(None),
			}
		}
	}

	fn take_level(&mut self) -> f32 { self.meter.take() }

	fn as_any(&self) -> &dyn Any { self }
}

impl Drop for BrowserInput {
	fn drop(&mut self) {
		if let CaptureState::Running(capture) = &self.capture {
			let _ = capture.context.close();
		}
		for track in self.stream.get_tracks().iter() {
			track.unchecked_into::<web_sys::MediaStreamTrack>().stop();
		}
	}
}

impl BrowserOutput {
	fn new() -> Result<Self> {
		Self {
			context: AudioContext::new().map_jserr()?,
			scheduled: default(),
			next: 0.,
			played: 0.,
			meter: default(),
		}
		.xok()
	}

	/// Let go of buffers that finished, keeping what they played.
	fn prune(&mut self) {
		let now = self.context.current_time();
		while let Some(first) = self.scheduled.front()
			&& first.end <= now
		{
			self.played += first.end - first.start;
			self.scheduled.pop_front();
		}
	}
}

impl AudioSink for BrowserOutput {
	fn format(&self) -> AudioFormat {
		AudioFormat::new(self.context.sample_rate() as u32, 1)
	}

	fn write(&mut self, samples: &[f32]) -> Result<usize> {
		if samples.is_empty() {
			return Ok(0);
		}
		self.prune();
		let format = self.format();
		let buffer = self
			.context
			.create_buffer(1, samples.len() as u32, format.rate as f32)
			.map_jserr()?;
		buffer.copy_to_channel(samples, 0).map_jserr()?;
		let node = self.context.create_buffer_source().map_jserr()?;
		node.set_buffer(Some(&buffer));
		node.connect_with_audio_node(&self.context.destination())
			.map_jserr()?;
		let start = self.next.max(self.context.current_time() + LEAD);
		node.start_with_when(start).map_jserr()?;
		for sample in samples {
			self.meter.record(*sample);
		}
		let end = start + format.duration_of(samples.len()).as_secs_f64();
		self.next = end;
		self.scheduled.push_back(Scheduled { node, start, end });
		Ok(samples.len())
	}

	fn queued(&self) -> Duration {
		Duration::from_secs_f64(
			(self.next - self.context.current_time()).max(0.),
		)
	}

	fn played(&self) -> Duration {
		let now = self.context.current_time();
		let playing: f64 = self
			.scheduled
			.iter()
			.map(|scheduled| (now.min(scheduled.end) - scheduled.start).max(0.))
			.sum();
		Duration::from_secs_f64(self.played + playing)
	}

	fn clear(&mut self) -> Duration {
		let played = self.played();
		for scheduled in self.scheduled.drain(..) {
			let _ = web_sys::AudioScheduledSourceNode::stop(&scheduled.node);
		}
		self.played = 0.;
		self.next = 0.;
		played
	}

	fn take_rendered(&mut self) -> Option<AudioFrame> { None }

	fn take_level(&mut self) -> f32 { self.meter.take() }

	fn as_any(&self) -> &dyn Any { self }
}

impl Drop for BrowserOutput {
	fn drop(&mut self) { let _ = self.context.close(); }
}


#[cfg(test)]
mod test {
	use crate::prelude::*;
	use wasm_bindgen::JsCast;
	use wasm_bindgen_futures::JsFuture;
	use web_sys::AudioContext;

	/// A 440 Hz oscillator as a media stream, standing in for a microphone.
	async fn synthetic_microphone() -> (AudioContext, web_sys::MediaStream) {
		let context = AudioContext::new().unwrap();
		let oscillator = context.create_oscillator().unwrap();
		oscillator.frequency().set_value(440.);
		let destination = context.create_media_stream_destination().unwrap();
		oscillator.connect_with_audio_node(&destination).unwrap();
		oscillator.start().unwrap();
		JsFuture::from(context.resume().unwrap()).await.unwrap();
		(context, destination.stream())
	}

	#[beet_core::test(browser)]
	async fn reads_a_synthetic_microphone() {
		let (_context, stream) = synthetic_microphone().await;
		let mut input = AudioInput::from_media_stream(Clone::clone(&stream));
		input.media_stream().unwrap().id().xpect_eq(stream.id());
		let mut samples = Vec::new();
		while samples.len() < 24_000 {
			samples.extend(input.next().await.unwrap().unwrap().samples);
		}
		// the newest quarter second: a stream crossing between two audio
		// contexts underruns now and then in headless chrome, padding a
		// few milliseconds of silence that a longer span would count
		let tail = &samples[samples.len() - 12_000..];
		signal_ext::frequency(tail, input.format().rate)
			.xpect_close_within(440., 2.);
		input.take_level().xpect_greater_than(0.5);
	}

	/// Chrome's synthetic microphone, the browser test host's fake device.
	#[beet_core::test(browser)]
	async fn opens_the_default_microphone() {
		let mut input = AudioInput::open(DeviceInfo::DEFAULT).await.unwrap();
		// its track for a peer, live before any samples are read
		let track: web_sys::MediaStreamTrack = input
			.media_stream()
			.unwrap()
			.get_audio_tracks()
			.get(0)
			.unchecked_into();
		track
			.ready_state()
			.xpect_eq(web_sys::MediaStreamTrackState::Live);
		let frame = input.next().await.unwrap().unwrap();
		frame.format.channels.xpect_eq(1);
		(frame.samples.len() as f32).xpect_greater_than(0.);
		drop(input);
		track
			.ready_state()
			.xpect_eq(web_sys::MediaStreamTrackState::Ended);
	}

	#[beet_core::test(browser)]
	async fn plays_and_clears_on_the_speaker() {
		let mut output = AvBackend::try_install_default()
			.unwrap()
			.open_audio_output(DeviceInfo::DEFAULT)
			.await
			.unwrap();
		let format = output.format();
		let tone = signal_ext::tone(440., format.rate, Duration::from_secs(1));
		output
			.write(&AudioFrame::new(format, tone, Instant::now()))
			.unwrap();
		output
			.queued()
			.xpect_greater_than(Duration::from_millis(900));
		// the context's clock, not the wall's, so wait on it
		while output.played() < Duration::from_millis(100) {
			time_ext::sleep(Duration::from_millis(20)).await;
		}
		output
			.clear()
			.xpect_greater_than(Duration::from_millis(100));
		output.queued().xpect_eq(Duration::ZERO);
	}
}
