//! A document's sound and its cues, derived from its timeline.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<AudioMixDerivation src="pictures/splash.bsx" folder="assets/splash"/>`:
/// the document `src` built in this declaration's scope, its actions baked
/// into its timeline, and that timeline's sound mixed down and written as
/// Ogg Opus into `<folder>/<src stem>.ogg`
/// ([`OggOpusRenderer`](beet_vector::prelude::OggOpusRenderer)), and its
/// cues as WebVTT into `<folder>/<src stem>.vtt`
/// ([`WebVttRenderer`](beet_vector::prelude::WebVttRenderer)), in
/// the store this entity resolves by ancestry. Beside an
/// [`AnimatedSvgDerivation`] of the same `src` and `folder`, these are the
/// files a [`StaticPlayer`](beet_vector::prelude::StaticPlayer) plays:
///
/// ```html
/// <AnimatedSvgDerivation src="pictures/splash.bsx" folder="assets/splash" animation=SvgAnimation::Css/>
/// <AudioMixDerivation src="pictures/splash.bsx" folder="assets/splash"/>
/// ```
///
/// One bake answers both files, so the sound and its words never disagree.
/// The declaration is its own producing action. Its [`Derivation`] is
/// `<folder>/<src stem>.mix.derived.json`, beside the animated svg's own,
/// its input the document and its provenance every document of the package
/// the timeline built, so editing the document or a part it instances
/// regenerates the files at the next `<Derive/>`, and `beet check` reports a
/// stale one. Declared in its package's entry, `folder` is its output folder
/// ([`DerivedFolder`]).
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(AudioMixDerivation::declare_derivation))]
pub async fn AudioMixDerivation(
	/// The document mixed, its sound every `PlayAudio` its timeline calls.
	#[field]
	src: DocPath,
	/// The folder the sound and its cues are written into.
	#[field]
	folder: FwdPath,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = AudioMixDerivation { src, folder };
	let request = |media_type: MediaType| {
		Request::get("/")
			.with_header::<header::Accept>(vec![media_type])
			.parts()
			.clone()
	};
	let rendered = DocumentRender::new(declaration.src.clone())
		.with_scope(cx.id())
		.render(&cx.world(), [
			request(MediaType::Ogg),
			request(MediaType::Vtt),
		])
		.await?;
	// every document of the package the timeline built, the mixed first
	let mut read = Vec::new();
	let package = rendered.documents.first().map(|(package, _)| package);
	for (_, path) in rendered
		.documents
		.iter()
		.filter(|(of, _)| Some(of) == package)
	{
		read.push(ProvenanceSource::file(
			path.clone(),
			&cx.input.get(path).await?,
		));
	}
	let mut outputs = DerivationOutputs::default();
	for (media, extension) in rendered.media.into_iter().zip(["ogg", "vtt"]) {
		outputs
			.write(
				&cx.input,
				declaration.output(extension)?,
				media.bytes().to_vec(),
			)
			.await?;
	}
	EntityBody::default()
		.with_typed(&Provenance::new(read))?
		.with_typed(&outputs)
}

impl AudioMixDerivation {
	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		Derivation::new(self.output("mix.derived.json")?)
			.with_input(self.src.fwd_path()?)
			.xok()
	}

	/// The file `<folder>/<src stem>.<extension>`.
	fn output(&self, extension: &str) -> Result<FwdPath> {
		self.folder
			.try_join(format!("{}.{extension}", self.src.file_stem()?))
	}

	/// The hook landing this declaration's [`Derivation`] on its entity.
	fn declare_derivation(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		Derivation::declare::<Self>(self.derivation())
	}
}

impl DerivedOutput for AudioMixDerivation {
	fn derived_folder(&self) -> Result<DerivedFolder> {
		DerivedFolder::new(
			self.folder.clone(),
			self.output("mix.derived.json")?,
		)
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_av::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;
	use beet_vector::prelude::*;

	/// `call.bsx`, a clip played at `gain` with its words.
	fn call(gain: f32) -> String {
		format!(
			r#"<PlayAudio src="tone.wav" gain={gain} {{(RunOnReady, Cues{{src:"words.vtt"}})}}/>"#
		)
	}

	/// A 440 Hz tone at full scale, 48 kHz mono, half a second long.
	fn tone() -> Vec<u8> {
		let samples = (0..24_000)
			.map(|i| (i as f32 / 48_000. * 440. * core::f32::consts::TAU).sin())
			.collect();
		AudioClip::Pcm(AudioFrame::new(
			AudioFormat::VOICE,
			samples,
			Instant::now(),
		))
		.into_wav()
		.unwrap()
		.bytes()
		.to_vec()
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

	/// The document's sound is written as Ogg Opus as long as its timeline,
	/// its words as WebVTT, and an edit to the document makes both stale.
	#[beet_core::test]
	async fn derives_a_mix_and_its_cues() {
		let mut world =
			(AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
				.into_world();
		let (store, linked) = test_package::link_files(&mut world, &[
			("call.bsx", &call(0.5)),
			("words.vtt", "WEBVTT\n\n00:00.000 --> 00:00.250\nHello\n"),
		])
		.await;
		store.insert(&fwd_path!("tone.wav"), tone()).await.unwrap();
		let parent = world
			.spawn((store.clone(), linked, children![AudioMixDerivation {
				src: DocPath::parse("call.bsx").unwrap(),
				folder: fwd_path!("assets/call"),
			}]))
			.flush();
		let declaration = world.entity(parent).get::<Children>().unwrap()[0];
		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Missing);

		let sound =
			store.get(&fwd_path!("assets/call/call.ogg")).await.unwrap();
		let sound =
			AudioClip::Encoded(MediaBytes::new(MediaType::Ogg, sound.to_vec()))
				.into_pcm()
				.unwrap();
		sound.duration().xpect_eq(Duration::from_millis(500));
		// gained by half, a sine's level its peak over root two
		let level = (sound
			.samples
			.iter()
			.map(|sample| sample * sample)
			.sum::<f32>()
			/ sound.samples.len() as f32)
			.sqrt();
		level.xpect_close_within(0.5 / 2f32.sqrt(), 0.03);
		let cues = store.get(&fwd_path!("assets/call/call.vtt")).await.unwrap();
		str::from_utf8(&cues)
			.unwrap()
			.xpect_contains("00:00:00.000 --> 00:00:00.250\nHello");

		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Fresh);
		store
			.insert(&fwd_path!("call.bsx"), call(0.25))
			.await
			.unwrap();
		ensure(&mut world, declaration, &store).await.xpect_eq(
			Freshness::Changed(ProvenanceSource::file(
				fwd_path!("call.bsx"),
				call(0.5).as_bytes(),
			)),
		);
	}
}
