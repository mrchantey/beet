//! A short tone derived from its pitch, length and envelope.
use beet_av::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<ToneDerivation folder="assets/splash" name="boop" pitch=440 duration="150ms"/>`:
/// a sine at `pitch` Hz lasting `duration` at half scale, rising from
/// silence over `attack` and falling back over `release`
/// ([`signal_ext::envelope`]) so it starts and stops without a click,
/// written as a 48 kHz mono wav into `<folder>/<name>.wav`, ie each of a
/// splash's boops.
///
/// The declaration is its own producing action. Its [`Derivation`] is
/// `<folder>/<name>.derived.json`, its provenance the tone's pitch, length
/// and envelope, so changing any regenerates the file at the next
/// `<Derive/>`, and `beet check` reports a stale one. Declared in its
/// package's entry, `folder` is its output folder ([`DerivedFolder`]).
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(ToneDerivation::declare_derivation))]
pub async fn ToneDerivation(
	/// The folder the wav is written into.
	#[field]
	folder: FwdPath,
	/// The stem of the wav written.
	#[field]
	name: SmolStr,
	/// The pitch in Hz.
	#[field]
	pitch: f32,
	/// How long the tone lasts, its envelope included.
	#[field]
	duration: Duration,
	/// How long it rises from silence, 5ms unless set.
	#[field]
	#[reflect(default)]
	attack: Option<Duration>,
	/// How long it falls back to silence, a third of its length unless set.
	#[field]
	#[reflect(default)]
	release: Option<Duration>,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = ToneDerivation {
		folder,
		name,
		pitch,
		duration,
		attack,
		release,
	};
	let mut outputs = DerivationOutputs::default();
	outputs
		.write(
			&cx.input,
			declaration.output("wav")?,
			AudioClip::Pcm(declaration.clip())
				.into_wav()?
				.bytes()
				.to_vec(),
		)
		.await?;
	EntityBody::default()
		.with_typed(&Provenance::new([]))?
		.with_typed(&outputs)
}

impl ToneDerivation {
	/// The rate the tone is written at.
	pub const RATE: u32 = 48_000;

	/// A tone of `pitch` Hz lasting `duration`, written into `folder` as
	/// `name`.
	pub fn new(
		folder: FwdPath,
		name: impl Into<SmolStr>,
		pitch: f32,
		duration: Duration,
	) -> Self {
		Self {
			folder,
			name: name.into(),
			pitch,
			duration,
			attack: None,
			release: None,
		}
	}

	/// This tone rising from silence over `attack`.
	pub fn with_attack(mut self, attack: Duration) -> Self {
		self.attack = Some(attack);
		self
	}

	/// This tone falling back to silence over `release`.
	pub fn with_release(mut self, release: Duration) -> Self {
		self.release = Some(release);
		self
	}

	/// How long the tone rises.
	fn attack(&self) -> Duration {
		self.attack.unwrap_or(Duration::from_millis(5))
	}

	/// How long the tone falls.
	fn release(&self) -> Duration { self.release.unwrap_or(self.duration / 3) }

	/// The tone, its envelope applied.
	pub fn clip(&self) -> AudioFrame {
		let mut samples =
			signal_ext::tone(self.pitch, Self::RATE, self.duration);
		signal_ext::envelope(
			&mut samples,
			Self::RATE,
			self.attack(),
			self.release(),
		);
		AudioFrame::new(
			AudioFormat::new(Self::RATE, 1),
			samples,
			Instant::now(),
		)
	}

	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		let millis = |duration: Duration| duration.as_millis().to_le_bytes();
		Derivation::new(self.output("derived.json")?)
			.with_value(ProvenanceValue::new(
				"pitch",
				&self.pitch.to_le_bytes(),
			))
			.with_value(ProvenanceValue::new(
				"duration",
				&millis(self.duration),
			))
			.with_value(ProvenanceValue::new("attack", &millis(self.attack())))
			.with_value(ProvenanceValue::new(
				"release",
				&millis(self.release()),
			))
			.xok()
	}

	/// The file `<folder>/<name>.<extension>`.
	fn output(&self, extension: &str) -> Result<FwdPath> {
		self.folder.try_join(format!("{}.{extension}", self.name))
	}

	/// The hook landing this declaration's [`Derivation`] on its entity.
	fn declare_derivation(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		Derivation::declare::<Self>(self.derivation())
	}
}

impl DerivedOutput for ToneDerivation {
	fn derived_folder(&self) -> Result<DerivedFolder> {
		DerivedFolder::new(self.folder.clone(), self.output("derived.json")?)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A boop is its pitch for its length, silent at both ends, and a
	/// changed pitch makes it stale.
	#[beet_core::test]
	async fn derives_a_tone() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = BlobStore::temp();
		let boop = ToneDerivation::new(
			fwd_path!("assets/splash"),
			"boop",
			440.,
			Duration::from_millis(150),
		);
		let parent = world
			.spawn((store.clone(), children![boop.clone()]))
			.flush();
		let entity = world.entity(parent).get::<Children>().unwrap()[0];
		let ensure = async |world: &mut World| {
			let store = store.clone();
			world
				.run_async_local_then(async move |world| {
					Derivation::ensure(&world, entity, &store).await
				})
				.await
				.unwrap()
		};
		ensure(&mut world).await.xpect_eq(Freshness::Missing);
		let clip = AudioClip::Encoded(MediaBytes::new(
			MediaType::Wav,
			store
				.get(&fwd_path!("assets/splash/boop.wav"))
				.await
				.unwrap()
				.to_vec(),
		))
		.into_pcm()
		.unwrap();
		clip.format
			.xpect_eq(AudioFormat::new(ToneDerivation::RATE, 1));
		clip.duration().xpect_eq(Duration::from_millis(150));
		clip.samples[0].xpect_eq(0.);
		clip.samples.last().unwrap().xpect_close_within(0., 1e-4);
		signal_ext::frequency(&clip.samples, ToneDerivation::RATE)
			.xpect_close_within(440., 5.);
		ensure(&mut world).await.xpect_eq(Freshness::Fresh);
		// a pitch changed, as its document rebuilds it
		let higher = world
			.spawn((ChildOf(parent), ToneDerivation {
				pitch: 660.,
				..boop
			}))
			.flush();
		let store = store.clone();
		world
			.run_async_local_then(async move |world| {
				Derivation::ensure(&world, higher, &store).await
			})
			.await
			.unwrap()
			.xpect_eq(Freshness::Revalued("pitch".into()));
	}
}
