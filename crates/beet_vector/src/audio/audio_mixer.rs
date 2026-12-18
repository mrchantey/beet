//! [`AudioMixer`], clips placed in time and mixed to one, and
//! [`MixVoice`], one of them.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_av::prelude::*;
use core::time::Duration;

/// Clips placed in time, each a [`MixVoice`], answering the mixed samples of
/// any window of them in one [`AudioFormat`], each clip gained by a function
/// of time. It is what a baked timeline's sound is mixed down by
/// ([`Self::of_timeline`], [`Self::mix_down`]) and what a [`LiveMixer`]
/// plays, so what is heard and what is exported are one code path.
///
/// A clip is resampled and spread or mixed to the mixer's channels as it is
/// added. Gain is read every [`Self::GAIN_STEP`] frames and eased straight
/// between, so a fade is smooth whatever reads it. Voices are summed with no
/// limiting, so loud clips together can pass full scale, which a wav clips.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_av::prelude::*;
/// # use beet_core::prelude::*;
/// # use std::sync::Arc;
/// let format = AudioFormat::new(1000, 1);
/// let clip = |level| Arc::new(AudioFrame::new(format, vec![level; 100], Instant::now()));
/// let mut mixer = AudioMixer::new(format);
/// mixer.push(MixVoice::new(Duration::ZERO, clip(0.25))).unwrap();
/// mixer.push(MixVoice::new(Duration::from_millis(50), clip(0.5))).unwrap();
/// let mixed = mixer.mix(40, 20).samples;
/// mixed[..10].to_vec().xpect_eq(vec![0.25; 10]);
/// mixed[10..].to_vec().xpect_eq(vec![0.75; 10]);
/// ```
#[derive(Debug, Clone)]
pub struct AudioMixer {
	/// The format it mixes to.
	format: AudioFormat,
	/// Each clip placed, in the order added.
	voices: Vec<MixVoice>,
	/// How long a mix down lasts, silence included.
	duration: Duration,
	/// Each clip added, by the clip given, already in the mixer's format,
	/// so a clip played many times is resampled once.
	converted: Vec<(Arc<AudioFrame>, Arc<AudioFrame>)>,
}

/// One clip placed in an [`AudioMixer`]: from when it starts, until it is
/// cut or its clip ends, by its gain over time.
#[derive(Debug, Clone)]
pub struct MixVoice {
	/// When it starts.
	pub start: Duration,
	/// Where it was cut short, `None` to play its clip whole.
	pub end: Option<Duration>,
	/// The samples.
	pub clip: Arc<AudioFrame>,
	/// Its gain over time, read by [`AudioMixer::mix`].
	pub gain: Track<f32>,
}

impl MixVoice {
	/// `clip` from `start`, whole, at a gain of one.
	pub fn new(start: Duration, clip: Arc<AudioFrame>) -> Self {
		Self {
			start,
			end: None,
			clip,
			gain: Track::new(1.),
		}
	}

	/// This voice cut at `end`.
	pub fn ending(mut self, end: Duration) -> Self {
		self.end = Some(end);
		self
	}

	/// This voice gained by `gain`.
	pub fn with_gain(mut self, gain: Track<f32>) -> Self {
		self.gain = gain;
		self
	}

	/// When it stops, cut or at its clip's end.
	pub fn stops(&self) -> Duration {
		let whole = self.start + self.clip.duration();
		self.end.map_or(whole, |end| end.min(whole))
	}
}

impl AudioMixer {
	/// How many frames apart a voice's gain is read, eased straight between.
	pub const GAIN_STEP: usize = 32;

	/// The format a timeline is mixed down in, 48 kHz in as many channels as
	/// its widest clip.
	pub const RATE: u32 = 48_000;

	/// A mixer of no clips, mixing to `format`.
	pub fn new(format: AudioFormat) -> Self {
		Self {
			format,
			voices: Vec::new(),
			duration: Duration::ZERO,
			converted: Vec::new(),
		}
	}

	/// The format it mixes to.
	pub fn format(&self) -> AudioFormat { self.format }

	/// Each clip placed, in the order added.
	pub fn voices(&self) -> &[MixVoice] { &self.voices }

	/// Each clip placed, to cut or drop.
	pub fn voices_mut(&mut self) -> &mut Vec<MixVoice> { &mut self.voices }

	/// How long a mix down lasts: its timeline's length, else until the last
	/// voice stops.
	pub fn duration(&self) -> Duration {
		self.voices
			.iter()
			.map(MixVoice::stops)
			.fold(self.duration, Duration::max)
	}

	/// This mixer lasting `duration` at least, silence included.
	pub fn lasting(mut self, duration: Duration) -> Self {
		self.duration = duration;
		self
	}

	/// Places `voice`, its clip converted to the mixer's format.
	///
	/// ## Errors
	///
	/// Errors where the clip's rate differs and cannot be resampled.
	pub fn push(&mut self, mut voice: MixVoice) -> Result<&mut Self> {
		voice.clip = self.convert(voice.clip)?;
		self.voices.push(voice);
		self.xok()
	}

	/// Every [`PlayAudio`] a baked timeline called, each from when its call
	/// began until it ended, its clip as [`TimelineMedia`] holds it, gained
	/// by the timeline's track of its `PlayAudio.gain` over the gain its
	/// scene holds, mixed to [`Self::RATE`] in as many channels as the widest
	/// clip and lasting as long as the timeline.
	///
	/// ## Errors
	///
	/// Errors where the timeline cannot be sampled over its scenes, a gain is
	/// no number, or a clip cannot be resampled.
	pub fn of_timeline(
		baked: &BakedTimeline,
		types: &SampleTypes,
	) -> Result<Self> {
		let clips = baked.media().clips();
		let channels = clips
			.values()
			.map(|clip| clip.format.channels)
			.max()
			.unwrap_or(1);
		let mut mixer = Self::new(AudioFormat::new(Self::RATE, channels))
			.lasting(baked.timeline().duration());
		let sampler =
			TimelineSampler::new(baked.timeline(), baked.bodies(), types)?;
		let play_audio = {
			let registry = types.registry();
			types
				.def_ids()
				.of(&registry, core::any::TypeId::of::<PlayAudio>())?
		};
		for (began, edit) in baked.timeline().iter() {
			let TimelineEdit::Call { target, duration } = edit else {
				continue;
			};
			let Some(clip) = clips.get(target) else {
				continue;
			};
			let gain = SceneAddress::of_component(play_audio.clone())
				.with_place(target.place().to_vec())
				.with_field(FieldPath::parse("gain"));
			let base = sampler
				.sample(began)?
				.read::<f32>(&gain, types)?
				.unwrap_or(1.);
			let mut track = Track::new(base);
			for segment in Self::segments(&sampler, &gain) {
				track.push(Segment {
					start: segment.start,
					duration: segment.duration,
					from: Self::number(&segment.from, &gain)?,
					to: Self::number(&segment.to, &gain)?,
					ease: segment.ease,
				});
			}
			let mut voice = MixVoice::new(began, clip.clone()).with_gain(track);
			if let Some(duration) = duration {
				voice = voice.ending(began + *duration);
			}
			mixer.push(voice)?;
		}
		mixer.xok()
	}

	/// The mixed samples of `frames` frames from frame `first`, each voice
	/// gained by its own track.
	pub fn mix(&self, first: usize, frames: usize) -> AudioFrame {
		self.mix_with(first, frames, |voice, time| {
			self.voices[voice].gain.sample(time).unwrap_or(1.)
		})
	}

	/// The mixed samples of `frames` frames from frame `first`, the voice at
	/// each index gained by `gain` at each time, as a [`LiveMixer`] reads a
	/// run's gain from its clock's player.
	pub fn mix_with(
		&self,
		first: usize,
		frames: usize,
		gain: impl Fn(usize, Duration) -> f32,
	) -> AudioFrame {
		let channels = self.format.channels as usize;
		let mut out = vec![0.; frames * channels];
		let time = |frame: usize| self.format.frames_duration(frame);
		for (index, voice) in self.voices.iter().enumerate() {
			let start = self.format.frames_in(voice.start);
			let stop = start.max(self.format.frames_in(voice.stops()));
			let (from, to) = (start.max(first), stop.min(first + frames));
			let mut step = from;
			while step < to {
				let next = (step + Self::GAIN_STEP).min(to);
				let (begin, end) =
					(gain(index, time(step)), gain(index, time(next)));
				for frame in step..next {
					let share = (frame - step) as f32 / (next - step) as f32;
					let level = begin + (end - begin) * share;
					let source = (frame - start) * channels;
					let target = (frame - first) * channels;
					for channel in 0..channels {
						out[target + channel] +=
							voice.clip.samples[source + channel] * level;
					}
				}
				step = next;
			}
		}
		AudioFrame::new(self.format, out, Instant::now())
	}

	/// The whole mix, from the start for as long as [`Self::duration`].
	pub fn mix_down(&self) -> AudioFrame {
		self.mix(0, self.format.frames_in(self.duration()))
	}

	/// `clip` in the mixer's format, converted once.
	fn convert(&mut self, clip: Arc<AudioFrame>) -> Result<Arc<AudioFrame>> {
		if clip.format == self.format {
			return clip.xok();
		}
		if let Some((_, converted)) = self
			.converted
			.iter()
			.find(|(given, _)| Arc::ptr_eq(given, &clip))
		{
			return converted.clone().xok();
		}
		let converted = AudioClip::Pcm((*clip).clone())
			.into_format(self.format)?
			.xmap(Arc::new);
		self.converted.push((clip, converted.clone()));
		converted.xok()
	}

	/// The sets and eases of `address` a sampler holds, those of an
	/// instance's entity read from the sampler of the instance it enters.
	fn segments<'a>(
		sampler: &'a TimelineSampler,
		address: &SceneAddress,
	) -> &'a [Segment<Value>] {
		if let [first, _, ..] = address.place().as_slice() {
			return sampler
				.instances()
				.find(|(key, _)| *key == first)
				.map(|(_, instance)| {
					let place = address.place()[1..].to_vec();
					Self::segments(instance, &address.clone().with_place(place))
				})
				.unwrap_or_default();
		}
		sampler
			.tracks()
			.find(|(target, _)| *target == address)
			.map(|(_, segments)| segments)
			.unwrap_or_default()
	}

	/// A gain as a number.
	fn number(value: &Value, address: &SceneAddress) -> Result<f32> {
		match value {
			Value::Float(value) => Ok(*value as f32),
			Value::Int(value) => Ok(*value as f32),
			Value::Uint(value) => Ok(*value as f32),
			other => bevybail!("`{address}` holds `{other}`, which is no gain"),
		}
	}
}
