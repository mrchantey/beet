//! [`SpokenCall`], the person's side of a spoken thread heard on the audio
//! rig, and the [`CallReport`] of what was heard.
use crate::prelude::*;
use beet_av::prelude::*;
use beet_core::prelude::*;
use std::collections::BTreeMap;

/// The person's side of a spoken thread running in this process on the
/// audio rig (`.agents/skills/audio-rig`, [`AudioRig`]), its agent's native
/// connection on the rig's virtual microphone and speaker: a mouth speaking
/// into the microphone by espeak-ng, the `App` pumped in real time so the
/// [`Probe`] hears both, and a [`CallReport`] of the posts and the speaker
/// kept under [`AudioRig::out_dir`]'s `voice/`.
///
/// It takes the `App` holding the thread, whoever built it, so any crate's
/// rig test drives its own: a fixed thread started by a request, or a held
/// one a page sits in.
pub struct SpokenCall {
	mouth: AudioOutput,
	said: Vec<String>,
}

/// A post of a call, as the records hold it.
#[derive(Debug, Clone)]
pub struct SaidPost {
	/// Its author's id, ie `coach`.
	pub author: String,
	/// Its author's kind.
	pub author_kind: ThreadActorKind,
	/// What it is, ie a text or a tool call.
	pub content: DefId,
	/// What it says.
	pub text: String,
	/// Whether it is in progress, completed or cut short.
	pub status: PostStatus,
}

/// What a scenario heard, kept as `voice/<name>.report.md` under
/// [`AudioRig::out_dir`].
pub struct CallReport {
	/// The scenario's name.
	pub name: String,
	/// The call's posts that are not logs.
	pub posts: Vec<SaidPost>,
	/// What the speaker played, transcribed.
	pub transcript: String,
	/// What the scenario measured, and what the person said.
	pub measurements: Vec<String>,
}

impl SpokenCall {
	/// How long a reply plays before a scenario speaks over it.
	pub const PLAYED: Duration = Duration::from_secs(5);

	/// The person's side, its mouth the rig's microphone, which must be up.
	pub async fn new() -> Self {
		fs_ext::create_dir_all(AudioRig::out_dir().join("voice")).unwrap();
		Self {
			mouth: AudioOutput::open(AudioRig::MIC).await.unwrap(),
			said: Vec::new(),
		}
	}

	/// What the person has said, in order.
	pub fn said(&self) -> &[String] { &self.said }

	/// Speak `text` into the microphone as the person, keeping it as
	/// `voice/<name>.wav`, pumping `app` while it plays out.
	pub async fn say(&mut self, app: &mut App, name: &str, text: &str) {
		self.said.push(text.into());
		let samples = AudioRig::say(&format!("voice/{name}"), text);
		let format = self.mouth.format();
		let frame = AudioFrame::new(format.mono(), samples, Instant::now())
			.into_channels(format.channels);
		let accepted = self.mouth.write(&frame).unwrap();
		assert_eq!(accepted, frame.samples.len(), "the mouth's ring is full");
		Self::pump_for(app, format.duration_of(frame.samples.len())).await;
	}

	/// Update `app` for `duration`, yielding so the probe records.
	pub async fn pump_for(app: &mut App, duration: Duration) {
		let start = Instant::now();
		while start.elapsed() < duration {
			app.update();
			time_ext::sleep(Duration::from_millis(2)).await;
		}
	}

	/// Update `app` until its posts hold `what`, failing past `limit`.
	pub async fn pump_until(
		app: &mut App,
		what: &str,
		limit: Duration,
		holds: impl Fn(&[SaidPost]) -> bool,
	) {
		let start = Instant::now();
		while start.elapsed() < limit {
			if holds(&Self::posts(app.world_mut())) {
				return;
			}
			app.update();
			time_ext::sleep(Duration::from_millis(2)).await;
		}
		panic!("never {what}: {:#?}", Self::posts(app.world_mut()));
	}

	/// The posts that are not logs of every thread in `world`, each once
	/// however many windows show it, in order.
	pub fn posts(world: &mut World) -> Vec<SaidPost> {
		let mut posts = BTreeMap::new();
		let mut threads =
			world.query_filtered::<&ThreadRecords, With<Thread>>();
		for records in threads.iter(world) {
			for view in records.content_posts() {
				let post = view.post;
				let author_kind = records
					.actor(post.author())
					.map(ThreadActor::kind)
					.unwrap_or(ThreadActorKind::System);
				posts.insert(post.id(), SaidPost {
					author: post.author().to_string(),
					author_kind,
					content: post.content_def().clone(),
					text: post.to_string(),
					status: post.status(),
				});
			}
		}
		posts.into_values().collect()
	}

	/// What `world`'s threads posted and the speaker played, the probe's
	/// recordings kept as `voice/<name>`.
	pub fn report(
		&self,
		world: &mut World,
		name: &str,
		heard: &Probe,
	) -> CallReport {
		let speaker = heard.save(&format!("voice/{name}"));
		CallReport {
			name: name.into(),
			posts: Self::posts(world),
			transcript: AudioRig::transcribe(&speaker),
			measurements: self
				.said
				.iter()
				.map(|text| format!("said: {text}"))
				.collect(),
		}
	}
}

impl SaidPost {
	/// The fewest words five seconds of a reply holds.
	pub const TOLD: usize = 8;

	/// Whether an agent said it.
	pub fn is_agent(&self) -> bool {
		self.author_kind == ThreadActorKind::Agent
	}
	/// Whether a person said it.
	pub fn is_person(&self) -> bool {
		self.author_kind == ThreadActorKind::User
	}
	/// Whether it is said text, rather than a tool call or its output.
	pub fn is_text(&self) -> bool { self.content == PostText::DEF }
	/// How many words it holds.
	pub fn words(&self) -> usize { self.text.split_whitespace().count() }
	/// Whether it was said in full.
	pub fn completed(&self) -> bool { self.status == PostStatus::Completed }
	/// Whether it was cut short.
	pub fn interrupted(&self) -> bool { self.status == PostStatus::Interrupted }
}

impl CallReport {
	/// The speaker's level below which it is silent.
	pub const QUIET: f32 = 0.005;
	/// How long a silence ends a reply.
	pub const CUT: Duration = Duration::from_millis(1500);

	/// How long after `interrupted`, when the person began speaking over the reply,
	/// the speaker fell silent and stayed so for [`Self::CUT`], longer than
	/// any pause between a reply's sentences.
	pub fn silenced_after(
		&self,
		heard: &Probe,
		interrupted: Instant,
	) -> Option<Duration> {
		let format = AudioFormat::new(heard.rate, 1);
		let from = format
			.frames_in(interrupted.saturating_duration_since(heard.started));
		let window = format.frames_in(Duration::from_millis(20));
		let quiet = |start: usize| {
			heard.speaker[start..(start + window).min(heard.speaker.len())]
				.xmap(signal_ext::rms)
				< Self::QUIET
		};
		let hold = Self::CUT.as_millis() as usize / 20;
		(from..heard.speaker.len().saturating_sub(window * hold))
			.step_by(window)
			.find(|start| (0..hold).all(|index| quiet(start + index * window)))
			.map(|start| format.frames_duration(start - from))
	}

	/// How long after the person last stopped speaking the speaker began.
	pub fn answered_after(&self, heard: &Probe) -> Duration {
		let threshold = |samples: &[f32]| signal_ext::peak(samples) * 0.1;
		let mic = threshold(&heard.mic);
		let ended = heard
			.mic
			.iter()
			.rposition(|sample| sample.abs() > mic)
			.unwrap();
		let speaker = threshold(&heard.speaker);
		let began = heard.speaker[ended..]
			.iter()
			.position(|sample| sample.abs() > speaker)
			.unwrap();
		AudioFormat::new(heard.rate, 1).frames_duration(began)
	}

	/// How long the speaker stayed silent from `since`.
	pub fn quiet_for(&self, heard: &Probe, since: Instant) -> Duration {
		let format = AudioFormat::new(heard.rate, 1);
		let from =
			format.frames_in(since.saturating_duration_since(heard.started));
		let window = format.frames_in(Duration::from_millis(20));
		heard.speaker[from.min(heard.speaker.len())..]
			.chunks(window)
			.take_while(|chunk| signal_ext::rms(chunk) < Self::QUIET)
			.count()
			.xmap(|windows| format.frames_duration(windows * window))
	}

	/// The person's posts hold what the person said and nothing else, by
	/// their words: an echo of the agent heard as speech would add words of
	/// its own. Voice detection may split one utterance into two posts, so
	/// the posts are read together.
	pub fn only_the_person_said(&self, said: &[String]) {
		let said = Self::words(&said.join(" "));
		let heard = self
			.posts
			.iter()
			.filter(|post| post.is_person())
			.flat_map(|post| Self::words(&post.text))
			.collect::<Vec<_>>();
		info!("{}: said {said:?}, heard {heard:?}", self.name);
		let foreign = heard
			.iter()
			.filter(|word| !said.contains(word))
			.collect::<Vec<_>>();
		// a word or two a transcription mishears, never a sentence
		foreign.len().xpect_less_or_equal_to(2);
		(heard.len() <= said.len() + 2).xpect_true();
	}

	/// The words of `text`, lowercase and unpunctuated.
	pub fn words(text: &str) -> Vec<String> {
		text.split_whitespace()
			.map(|word| {
				word.trim_matches(|c: char| !c.is_alphanumeric())
					.to_lowercase()
			})
			.filter(|word| !word.is_empty())
			.collect()
	}

	/// Note `measurement`, logged and kept in the report.
	pub fn measure(&mut self, measurement: String) {
		info!("{}: {measurement}", self.name);
		self.measurements.push(measurement);
	}

	/// Keep the posts, the transcript and the measurements as
	/// `voice/<name>.report.md`.
	pub fn save(&self) {
		let mut out = format!("# {}\n\n## Measured\n\n", self.name);
		for measurement in &self.measurements {
			out.push_str(&format!("- {measurement}\n"));
		}
		out.push_str("\n## Posts\n\n");
		for post in &self.posts {
			out.push_str(&format!(
				"- {} ({:?}): {}\n",
				post.author, post.status, post.text
			));
		}
		out.push_str(&format!(
			"\n## The speaker, transcribed\n\n{}\n",
			self.transcript
		));
		info!("{out}");
		fs_ext::write(
			AudioRig::out_dir().join(format!("voice/{}.report.md", self.name)),
			out,
		)
		.unwrap();
	}
}
