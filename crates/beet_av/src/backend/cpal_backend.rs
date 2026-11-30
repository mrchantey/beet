//! [`CpalBackend`], the native devices through cpal.
//!
//! On Linux cpal reaches PipeWire natively, its `pipewire` host, so a device
//! is named by its PipeWire node name, ie a virtual sink loaded under its own
//! name, and cpal falls back to ALSA where no PipeWire daemon runs. The ALSA
//! host alone lists ALSA PCMs (`default`, `pipewire`, plugin names), never
//! PipeWire's nodes, and reaching one through its `pipewire` PCM takes the
//! `PIPEWIRE_NODE` environment variable, one target for the whole process.
use crate::prelude::*;
use alloc::sync::Arc;
use cpal::FromSample;
use cpal::Sample;
use cpal::SampleFormat;
use cpal::SizedSample;
use cpal::traits::DeviceTrait;
use cpal::traits::HostTrait;
use cpal::traits::StreamTrait;

/// The native backend: devices through cpal, PipeWire on Linux, CoreAudio
/// and WASAPI elsewhere. Each callback only copies into a preallocated
/// ring ([`CaptureRing`], [`PlaybackRing`]): no allocation, lock or log.
pub struct CpalBackend;

/// The callback length asked of a device, where it lets one be asked.
const CALLBACK: Duration = Duration::from_millis(10);
/// The most samples an output callback converts at once, so it needs no
/// buffer of its own past a fixed one.
const SCRATCH: usize = 4096;

impl AvBackendProvider for CpalBackend {
	fn describe(&self) -> String {
		format!("cpal ({})", cpal::default_host().id())
	}

	fn devices(
		&self,
		kind: DeviceKind,
	) -> LocalBoxedFuture<'static, Result<Vec<DeviceInfo>>> {
		Box::pin(async move { Self::list(kind) })
	}

	fn open_audio_input(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioInput>> {
		let name = SmolStr::new(name);
		Box::pin(async move { Self::open_input(&name) })
	}

	fn open_audio_output(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioOutput>> {
		let name = SmolStr::new(name);
		Box::pin(async move { Self::open_output(&name) })
	}
}

/// Build a stream of whichever sample type the device speaks.
macro_rules! by_format {
	($format:expr, $build:ident, $($arg:expr),+) => {
		match $format {
			SampleFormat::I8 => $build::<i8>($($arg),+),
			SampleFormat::I16 => $build::<i16>($($arg),+),
			SampleFormat::I32 => $build::<i32>($($arg),+),
			SampleFormat::I64 => $build::<i64>($($arg),+),
			SampleFormat::U8 => $build::<u8>($($arg),+),
			SampleFormat::U16 => $build::<u16>($($arg),+),
			SampleFormat::U32 => $build::<u32>($($arg),+),
			SampleFormat::U64 => $build::<u64>($($arg),+),
			SampleFormat::F32 => $build::<f32>($($arg),+),
			SampleFormat::F64 => $build::<f64>($($arg),+),
			other => bevybail!("unsupported sample format {other}"),
		}
	};
}

impl CpalBackend {
	fn list(kind: DeviceKind) -> Result<Vec<DeviceInfo>> {
		let host = cpal::default_host();
		let default = Self::default_device(&host, kind)
			.and_then(|device| device.id().ok());
		Self::all_devices(&host, kind)?
			.into_iter()
			.filter_map(|device| {
				let id = device.id().ok()?;
				DeviceInfo {
					name: id.id().into(),
					description: device
						.description()
						.map(|description| description.name().to_string())
						.unwrap_or_default(),
					kind,
					is_default: default.as_ref() == Some(&id),
				}
				.xsome()
			})
			.collect::<Vec<_>>()
			.xok()
	}

	fn all_devices(
		host: &cpal::Host,
		kind: DeviceKind,
	) -> Result<Vec<cpal::Device>> {
		match kind {
			DeviceKind::AudioInput => host.input_devices()?.collect::<Vec<_>>(),
			DeviceKind::AudioOutput => host.output_devices()?.collect(),
		}
		.xok()
	}

	fn default_device(
		host: &cpal::Host,
		kind: DeviceKind,
	) -> Option<cpal::Device> {
		match kind {
			DeviceKind::AudioInput => host.default_input_device(),
			DeviceKind::AudioOutput => host.default_output_device(),
		}
	}

	/// The device named `name`, by its id or what a person calls it.
	fn device(kind: DeviceKind, name: &str) -> Result<cpal::Device> {
		let host = cpal::default_host();
		if name == DeviceInfo::DEFAULT {
			return Self::default_device(&host, kind).ok_or_else(|| {
				bevyhow!("{} has no default {kind:?}", host.id())
			});
		}
		Self::all_devices(&host, kind)?
			.into_iter()
			.find(|device| {
				device.id().is_ok_and(|id| id.id() == name)
					|| device
						.description()
						.is_ok_and(|description| description.name() == name)
			})
			.ok_or_else(|| {
				bevyhow!(
					"{} has no {kind:?} named `{name}`; list them with \
					 `AvBackend::devices`",
					host.id()
				)
			})
	}

	/// The device's default config, its callback asked to be short.
	fn stream_config(
		supported: &cpal::SupportedStreamConfig,
	) -> cpal::StreamConfig {
		let mut config = supported.config();
		let frames = AudioFormat::new(config.sample_rate, config.channels)
			.frames_in(CALLBACK) as u32;
		if let cpal::SupportedBufferSize::Range { min, max } =
			supported.buffer_size()
		{
			config.buffer_size =
				cpal::BufferSize::Fixed(frames.clamp(*min, *max));
		}
		config
	}

	fn open_input(name: &str) -> Result<AudioInput> {
		let device = Self::device(DeviceKind::AudioInput, name)?;
		let supported = device.default_input_config()?;
		let config = Self::stream_config(&supported);
		let ring = Arc::new(CaptureRing::new(AudioFormat::new(
			config.sample_rate,
			config.channels,
		)));
		let stream = by_format!(
			supported.sample_format(),
			build_input,
			&device,
			config,
			ring.clone()
		)?;
		stream.play()?;
		AudioInput::new(name, RingSource::new(ring, Some(Box::new(stream))))
			.xok()
	}

	fn open_output(name: &str) -> Result<AudioOutput> {
		let device = Self::device(DeviceKind::AudioOutput, name)?;
		let supported = device.default_output_config()?;
		let config = Self::stream_config(&supported);
		let ring = Arc::new(PlaybackRing::new(AudioFormat::new(
			config.sample_rate,
			config.channels,
		)));
		let stream = by_format!(
			supported.sample_format(),
			build_output,
			&device,
			config,
			ring.clone()
		)?;
		stream.play()?;
		AudioOutput::new(name, RingSink::new(ring, Some(Box::new(stream))))
			.xok()
	}
}

/// A device error other than an over or underrun ends the stream.
fn is_fatal(error: &cpal::Error) -> bool {
	error.kind() != cpal::ErrorKind::Xrun
}

fn build_input<T>(
	device: &cpal::Device,
	config: cpal::StreamConfig,
	ring: Arc<CaptureRing>,
) -> Result<cpal::Stream>
where
	T: SizedSample,
	f32: FromSample<T>,
{
	let failure = ring.clone();
	device
		.build_input_stream(
			config,
			move |data: &[T], info: &cpal::InputCallbackInfo| {
				// when the first sample was captured, on our clock
				let timestamp = info.timestamp();
				let age = timestamp
					.callback
					.checked_duration_since(timestamp.capture)
					.unwrap_or_default();
				let now = Instant::now();
				let at = now.checked_sub(age).unwrap_or(now);
				ring.push(
					at,
					data.iter().map(|sample| f32::from_sample(*sample)),
				);
			},
			move |error| {
				if is_fatal(&error) {
					failure.fail();
				}
			},
			None,
		)?
		.xok()
}

fn build_output<T>(
	device: &cpal::Device,
	config: cpal::StreamConfig,
	ring: Arc<PlaybackRing>,
) -> Result<cpal::Stream>
where
	T: SizedSample + FromSample<f32>,
{
	let failure = ring.clone();
	let mut cursor = RenderCursor::default();
	let mut scratch = [0f32; SCRATCH];
	let channels = config.channels.max(1) as usize;
	let chunk = SCRATCH - SCRATCH % channels;
	let format = AudioFormat::new(config.sample_rate, config.channels);
	device
		.build_output_stream(
			config,
			move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
				// when the first sample reaches the speaker, on our clock
				let timestamp = info.timestamp();
				let lead = timestamp
					.playback
					.checked_duration_since(timestamp.callback)
					.unwrap_or_default();
				let at = Instant::now() + lead;
				let mut offset = 0;
				for out in data.chunks_mut(chunk) {
					let scratch = &mut scratch[..out.len()];
					ring.render(
						scratch,
						at + format.duration_of(offset),
						&mut cursor,
					);
					for (out, sample) in out.iter_mut().zip(scratch.iter()) {
						*out = T::from_sample(*sample);
					}
					offset += out.len();
				}
			},
			move |error| {
				if is_fatal(&error) {
					failure.fail();
				}
			},
			None,
		)?
		.xok()
}
