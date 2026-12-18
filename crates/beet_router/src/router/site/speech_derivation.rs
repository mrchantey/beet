//! A spoken line derived from its text: a clip and the cue it carries.
use beet_av::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_vector::prelude::*;

/// `<SpeechDerivation text="Beet grows here" folder="assets/splash" name="intro"/>`:
/// the line `text` spoken by the [`SpeechSynth`] declared at or above this
/// declaration, written into `<folder>/<name>.wav`, and the cue it carries,
/// from the clip's start to the end of its last sound, into
/// `<folder>/<name>.vtt`, so a document plays the line with its caption:
///
/// ```html
/// <PlayAudio src="assets/splash/intro.wav" {Cues{src:"assets/splash/intro.vtt"}}/>
/// ```
///
/// One line a declaration, so each is its own clip and editing one line
/// regenerates only its clip. The declaration is its own producing action.
/// Its [`Derivation`] is `<folder>/<name>.derived.json`, its provenance the
/// text and the voice speaking it ([`SpeechVoice`]), so a changed line or
/// voice regenerates the files at the next `<Derive/>`, and `beet check`
/// reports a stale one. Declared in its package's entry, `folder` is its
/// output folder ([`DerivedFolder`]).
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(SpeechDerivation::declare_derivation))]
pub async fn SpeechDerivation(
	/// The line spoken.
	#[field]
	text: String,
	/// The folder the clip and its cue are written into.
	#[field]
	folder: FwdPath,
	/// The stem of each file written.
	#[field]
	name: SmolStr,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = SpeechDerivation { text, folder, name };
	// a provider's synthesis is a local future, so it runs on the world's
	// local executor
	let text = declaration.text.clone();
	let clip = cx
		.caller
		.run_async_local_then(async move |entity: AsyncEntity| {
			let synth = entity
				.with_state::<SpeechQuery, _>(|entity, speech| {
					speech.synth(entity)
				})
				.await??;
			synth.synthesize(text).await?.into_pcm()
		})
		.await?;
	let cue = declaration.cue(&clip);
	let mut outputs = DerivationOutputs::default();
	outputs
		.write(
			&cx.input,
			declaration.output("wav")?,
			AudioClip::Pcm(clip).into_wav()?.bytes().to_vec(),
		)
		.await?;
	outputs
		.write(
			&cx.input,
			declaration.output("vtt")?,
			Cues::new([cue]).to_webvtt().into_bytes(),
		)
		.await?;
	EntityBody::default()
		.with_typed(&Provenance::new([]))?
		.with_typed(&outputs)
}

impl SpeechDerivation {
	/// The line `text` spoken into `folder` as `name`.
	pub fn new(
		text: impl Into<String>,
		folder: FwdPath,
		name: impl Into<SmolStr>,
	) -> Self {
		Self {
			text: text.into(),
			folder,
			name: name.into(),
		}
	}

	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		Derivation::new(self.output("derived.json")?)
			.with_value(ProvenanceValue::new("text", self.text.as_bytes()))
			.with_resource_type::<SpeechVoice>()
			.xok()
	}

	/// The cue of `clip`, its line from the clip's start to the end of its
	/// last sound, the silence a synthesizer leaves after it left out.
	fn cue(&self, clip: &AudioFrame) -> Cue {
		let mono = clip.clone().into_mono();
		let end = signal_ext::active_range(&mono.samples).end;
		Cue::new(
			Duration::ZERO,
			mono.format.frames_duration(end),
			self.text.clone(),
		)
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

impl DerivedOutput for SpeechDerivation {
	fn derived_folder(&self) -> Result<DerivedFolder> {
		DerivedFolder::new(self.folder.clone(), self.output("derived.json")?)
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_vector::prelude::*;

	/// A world deriving files.
	fn world() -> World {
		(AsyncPlugin, RouterPlugin, VectorPlugin).into_world()
	}

	/// Ensures the declaration `entity`'s files in `store`.
	async fn ensure(
		world: &mut World,
		entity: Entity,
		store: &BlobStore,
	) -> Freshness {
		let store = store.clone();
		world
			.run_async_local_then(async move |world| {
				Derivation::ensure(&world, entity, &store).await
			})
			.await
			.unwrap()
	}

	/// Each line is its own clip and cue, timed to its last sound, and an
	/// edited line regenerates only its own.
	#[beet_core::test]
	async fn derives_a_clip_and_its_cue_per_line() {
		let mut world = world();
		let store = BlobStore::temp();
		let synth = MockSpeechSynth::default();
		let line = |text: &str, name: &str| {
			SpeechDerivation::new(text, fwd_path!("assets/splash"), name)
		};
		let parent = world
			.spawn((store.clone(), synth.clone(), children![
				line("Beet grows here", "intro"),
				line("Welcome", "welcome"),
			]))
			.flush();
		let children = world.entity(parent).get::<Children>().unwrap();
		let (intro, welcome) = (children[0], children[1]);
		ensure(&mut world, intro, &store)
			.await
			.xpect_eq(Freshness::Missing);
		ensure(&mut world, welcome, &store)
			.await
			.xpect_eq(Freshness::Missing);
		let clip = AudioClip::Encoded(MediaBytes::new(
			MediaType::Wav,
			store
				.get(&fwd_path!("assets/splash/intro.wav"))
				.await
				.unwrap()
				.to_vec(),
		))
		.into_pcm()
		.unwrap();
		// three words, a tenth of a second each
		clip.duration().xpect_eq(Duration::from_millis(300));
		let cues = store
			.get(&fwd_path!("assets/splash/intro.vtt"))
			.await
			.unwrap();
		let cues = Cues::parse_webvtt(str::from_utf8(&cues).unwrap()).unwrap();
		cues.cues.len().xpect_eq(1);
		cues.cues[0].text.as_str().xpect_eq("Beet grows here");
		cues.cues[0].start.xpect_eq(Duration::ZERO);
		// the tone's last sound, within its last cycle
		(cues.cues[0].end > Duration::from_millis(297)).xpect_true();
		(cues.cues[0].end <= Duration::from_millis(300)).xpect_true();
		synth
			.said()
			.xpect_eq(vec!["Beet grows here".to_string(), "Welcome".into()]);
		// the intro's line edited, as its document rebuilds it, the welcome
		// still fresh
		let edited = world
			.spawn((ChildOf(parent), line("Beet grows", "intro")))
			.flush();
		ensure(&mut world, edited, &store)
			.await
			.xpect_eq(Freshness::Revalued("text".into()));
		ensure(&mut world, welcome, &store)
			.await
			.xpect_eq(Freshness::Fresh);
		synth.said().len().xpect_eq(3);
	}

	/// With no synthesizer declared the derivation says to declare one.
	#[beet_core::test]
	async fn asks_for_a_synthesizer() {
		let mut world = world();
		let store = BlobStore::temp();
		let parent = world
			.spawn((store.clone(), children![SpeechDerivation::new(
				"Beet",
				fwd_path!("assets"),
				"beet"
			)]))
			.flush();
		let entity = world.entity(parent).get::<Children>().unwrap()[0];
		world
			.run_async_local_then(async move |world| {
				Derivation::ensure(&world, entity, &store).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no speech synthesizer is declared");
	}
}
