//! A document's timeline exported as an mp4 with its sound and words.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use beet_vector::prelude::*;

/// `<VideoDerivation src="pictures/splash.bsx" folder="assets/splash"/>`:
/// the document `src` built in this declaration's scope, its actions baked
/// into its timeline, and its picture exported as an mp4 with the
/// timeline's sound and its cues as a subtitle track ([`VideoExport`]) into
/// `<folder>/<src stem>.mp4`, in the store this entity resolves by
/// ancestry. It is `width` by `height` at `fps`, unless set the
/// [`VideoExport`] defaults, and its tones are resolved in `scheme`, light
/// unless set, since a file leaving the page wears the published tones.
///
/// ```html
/// <VideoDerivation src="pictures/splash.bsx" folder="assets/splash" width=1280 height=720/>
/// ```
///
/// Encoding runs `ffmpeg`, so deriving one where it is not installed is
/// refused naming it ([`Ffmpeg`]). The declaration is its own producing
/// action. Its [`Derivation`] is `<folder>/<src stem>.video.derived.json`,
/// its input the document, its values the size, rate and scheme, and its
/// provenance every document of the package the timeline built, so editing
/// the document or a part it instances regenerates the file at the next
/// `<Derive/>`, and `beet check` reports a stale one. Declared in its
/// package's entry, `folder` is its output folder ([`DerivedFolder`]).
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(VideoDerivation::declare_derivation))]
pub async fn VideoDerivation(
	/// The document exported, its picture its outermost `<svg>`.
	#[field]
	src: DocPath,
	/// The folder the mp4 is written into.
	#[field]
	folder: FwdPath,
	/// The width in pixels, [`VideoExport::WIDTH`] unless set.
	#[field]
	#[reflect(default)]
	width: Option<u32>,
	/// The height in pixels, [`VideoExport::HEIGHT`] unless set.
	#[field]
	#[reflect(default)]
	height: Option<u32>,
	/// Frames a second, [`VideoExport::FPS`] unless set.
	#[field]
	#[reflect(default)]
	fps: Option<u32>,
	/// The scheme its tones are resolved in, light unless set.
	#[field]
	#[reflect(default)]
	scheme: Option<ColorScheme>,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = VideoDerivation {
		src,
		folder,
		width,
		height,
		fps,
		scheme,
	};
	let world = cx.world();
	let (mp4, read) = DocumentRender::new(declaration.src.clone())
		.with_scope(cx.id())
		.build_then(&world, async |built| {
			let mp4 = declaration.export().export(&world, built.site).await?;
			(mp4, built.provenance(&cx.input).await?).xok()
		})
		.await?;
	let mut outputs = DerivationOutputs::default();
	outputs
		.write(&cx.input, declaration.output()?, mp4.bytes().to_vec())
		.await?;
	EntityBody::default()
		.with_typed(&Provenance::new(read))?
		.with_typed(&outputs)
}

impl VideoDerivation {
	/// The export this declaration asks for.
	fn export(&self) -> VideoExport {
		VideoExport::default()
			.with_width(self.width())
			.with_height(self.height())
			.with_fps(self.fps())
			.with_scheme(self.scheme())
	}

	/// The width in pixels.
	fn width(&self) -> u32 { self.width.unwrap_or(VideoExport::WIDTH) }

	/// The height in pixels.
	fn height(&self) -> u32 { self.height.unwrap_or(VideoExport::HEIGHT) }

	/// Frames a second.
	fn fps(&self) -> u32 { self.fps.unwrap_or(VideoExport::FPS) }

	/// The scheme the video's tones are resolved in.
	fn scheme(&self) -> ColorScheme {
		self.scheme.unwrap_or(ColorScheme::Light)
	}

	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		Derivation::new(self.manifest()?)
			.with_input(self.src.fwd_path()?)
			.with_value(ProvenanceValue::new(
				"size",
				format!("{}x{}", self.width(), self.height()).as_bytes(),
			))
			.with_value(ProvenanceValue::new(
				"fps",
				self.fps().to_string().as_bytes(),
			))
			.with_value(ProvenanceValue::new(
				"scheme",
				self.scheme().keyword().as_bytes(),
			))
			.xok()
	}

	/// The derivation's record, `<folder>/<src stem>.video.derived.json`.
	fn manifest(&self) -> Result<FwdPath> {
		self.folder
			.try_join(format!("{}.video.derived.json", self.src.file_stem()?))
	}

	/// The mp4 written, `<folder>/<src stem>.mp4`.
	fn output(&self) -> Result<FwdPath> {
		self.folder
			.try_join(format!("{}.mp4", self.src.file_stem()?))
	}

	/// The hook landing this declaration's [`Derivation`] on its entity.
	fn declare_derivation(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		Derivation::declare::<Self>(self.derivation())
	}
}

impl DerivedOutput for VideoDerivation {
	fn derived_folder(&self) -> Result<DerivedFolder> {
		DerivedFolder::new(self.folder.clone(), self.manifest()?)
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;
	use beet_vector::prelude::*;

	/// `grow.bsx`, a dot whose radius a tween grows over its first 300ms.
	fn grow(to: f32) -> String {
		format!(
			r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.2 bx:ref="dot" {{Fill{{paint: "#006C4F"}}}}/>
</ShapeView>
<Tween field="CircleShape.radius" to={to} duration="300ms"
	ease=EaseFunction::Linear {{(RunOnReady, ActionOf($entity:dot))}}/>"##
		)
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

	/// The document is written as an mp4 at its size, fresh until the
	/// document changes.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "needs ffmpeg: just test-video"]
	async fn derives_a_video() {
		let mut world =
			(AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
				.into_world();
		let (store, linked) =
			test_package::link_files(&mut world, &[("grow.bsx", &grow(0.8))])
				.await;
		let parent = world
			.spawn((store.clone(), linked, children![VideoDerivation {
				src: DocPath::parse("grow.bsx").unwrap(),
				folder: fwd_path!("assets/grow"),
				width: Some(64),
				height: Some(64),
				fps: Some(10),
				scheme: None,
			}]))
			.flush();
		let declaration = world.entity(parent).get::<Children>().unwrap()[0];
		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Missing);
		let mp4 = store.get(&fwd_path!("assets/grow/grow.mp4")).await.unwrap();
		// an mp4's first box names its brand
		(&mp4[4..8] == b"ftyp").xpect_true();

		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Fresh);
		store
			.insert(&fwd_path!("grow.bsx"), grow(0.6))
			.await
			.unwrap();
		ensure(&mut world, declaration, &store).await.xpect_eq(
			Freshness::Changed(ProvenanceSource::file(
				fwd_path!("grow.bsx"),
				grow(0.8).as_bytes(),
			)),
		);
	}
}
