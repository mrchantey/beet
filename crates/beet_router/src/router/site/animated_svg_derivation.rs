//! An animated svg derived from a document, its picture carrying the
//! timeline its actions make.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use beet_vector::prelude::*;

/// `<AnimatedSvgDerivation src="pictures/logo.bsx" folder="assets/logo"/>`:
/// the document `src` built in this declaration's scope, its actions baked into
/// its timeline, and its picture, the outermost `<svg>`, written as an
/// animated svg (the glossary's Animated svg, [`AnimatedSvgRenderer`]) into
/// `<folder>/<src stem>.svg` in the store this entity resolves by ancestry,
/// in `scheme`, light unless set, and animating itself in `animation`, SMIL
/// unless set, css being the form a themed page uses ([`SvgAnimation`]).
///
/// ```html
/// <AnimatedSvgDerivation src="pictures/logo.bsx" folder="assets/logo" animation=SvgAnimation::Css/>
/// ```
///
/// The declaration is its own producing action. Its [`Derivation`] is
/// `<folder>/<src stem>.derived.json`, its input the document and its
/// provenance every document of the package the picture built, so editing
/// the document or a part it instances regenerates the file at the next
/// `<Derive/>`, and `beet check` reports a stale one. Declared in its
/// package's entry, `folder` is its output folder ([`DerivedFolder`]).
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(AnimatedSvgDerivation::declare_derivation))]
pub async fn AnimatedSvgDerivation(
	/// The document drawn, its picture its outermost `<svg>`.
	#[field]
	src: DocPath,
	/// The folder the svg is written into.
	#[field]
	folder: FwdPath,
	/// The scheme its tones are resolved in, light unless set.
	#[field]
	#[reflect(default)]
	scheme: Option<ColorScheme>,
	/// The form it animates itself in, SMIL unless set.
	#[field]
	#[reflect(default)]
	animation: Option<SvgAnimation>,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = AnimatedSvgDerivation {
		src,
		folder,
		scheme,
		animation,
	};
	let request = Request::get("/")
		.with_header::<header::Accept>(vec![MediaType::Svg])
		.with_param(ColorSchemeParams::KEY, declaration.scheme().keyword())
		.with_param(SvgAnimationParams::KEY, declaration.animation().keyword());
	let rendered = DocumentRender::new(declaration.src.clone())
		.with_scope(cx.id())
		.render(&cx.world(), [request.parts().clone()])
		.await?;
	// every document of the package the picture built, the drawn first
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
	outputs
		.write(
			&cx.input,
			declaration.output()?,
			rendered.media[0].bytes().to_vec(),
		)
		.await?;
	EntityBody::default()
		.with_typed(&Provenance::new(read))?
		.with_typed(&outputs)
}

impl AnimatedSvgDerivation {
	/// The scheme the svg's tones are resolved in.
	fn scheme(&self) -> ColorScheme {
		self.scheme.unwrap_or(ColorScheme::Light)
	}

	/// The form the svg animates itself in.
	fn animation(&self) -> SvgAnimation { self.animation.unwrap_or_default() }

	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		Derivation::new(self.manifest()?)
			.with_input(self.src.fwd_path()?)
			.with_value(ProvenanceValue::new(
				"scheme",
				self.scheme().keyword().as_bytes(),
			))
			.with_value(ProvenanceValue::new(
				"animation",
				self.animation().keyword().as_bytes(),
			))
			.xok()
	}

	/// The derivation's record, `<folder>/<src stem>.derived.json`.
	fn manifest(&self) -> Result<FwdPath> {
		self.folder
			.try_join(format!("{}.derived.json", self.src.file_stem()?))
	}

	/// The svg written, `<folder>/<src stem>.svg`.
	fn output(&self) -> Result<FwdPath> {
		self.folder
			.try_join(format!("{}.svg", self.src.file_stem()?))
	}

	/// The hook landing this declaration's [`Derivation`] on its entity.
	fn declare_derivation(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		Derivation::declare::<Self>(self.derivation())
	}
}

impl DerivedOutput for AnimatedSvgDerivation {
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

	/// `grow.bsx`, a dot whose fill a tween turns from black to `to` over its
	/// first second.
	fn grow(to: &str) -> String {
		format!(
			r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.8 bx:ref="dot" {{Fill{{paint: "#000000"}}}}/>
</ShapeView>
<Tween field="Fill.paint" to="{to}" duration="1s"
	ease=EaseFunction::Linear {{(RunOnReady, ActionOf($entity:dot))}}/>"##
		)
	}

	/// A package of [`grow`] turning white, linked beneath a declaration of
	/// its animated svg into `assets/grow` in `animation`, answering the
	/// declaration and the store.
	async fn setup(
		world: &mut World,
		animation: Option<SvgAnimation>,
	) -> (Entity, BlobStore) {
		let (store, linked) =
			test_package::link_files(world, &[("grow.bsx", &grow("#FFFFFF"))])
				.await;
		let declaration = world
			.spawn((store.clone(), linked, children![AnimatedSvgDerivation {
				src: DocPath::parse("grow.bsx").unwrap(),
				folder: fwd_path!("assets/grow"),
				scheme: None,
				animation,
			}]))
			.flush();
		let declaration =
			world.entity(declaration).get::<Children>().unwrap()[0];
		(declaration, store)
	}

	/// Ensures the declaration `entity`'s file in `store`.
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

	/// A world deriving files.
	fn world() -> World {
		(AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
			.into_world()
	}

	/// The document's tween is written as SMIL, and an edit to the document
	/// makes the file stale.
	#[beet_core::test]
	async fn derives_an_animated_svg() {
		let mut world = world();
		let (declaration, store) = setup(&mut world, None).await;
		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Missing);
		let svg = store.get(&fwd_path!("assets/grow/grow.svg")).await.unwrap();
		str::from_utf8(&svg)
			.unwrap()
			.xpect_contains(r##"<animate attributeName="fill" values="#000000;#FFFFFF" begin="0" dur="1" fill="freeze"/>"##);
		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Fresh);
		store
			.insert(&fwd_path!("grow.bsx"), grow("#FF0000"))
			.await
			.unwrap();
		// named as it was read
		ensure(&mut world, declaration, &store).await.xpect_eq(
			Freshness::Changed(ProvenanceSource::file(
				fwd_path!("grow.bsx"),
				grow("#FFFFFF").as_bytes(),
			)),
		);
	}

	/// The css form writes the tween as keyframes.
	#[beet_core::test]
	async fn derives_the_css_form() {
		let mut world = world();
		let (declaration, store) =
			setup(&mut world, Some(SvgAnimation::Css)).await;
		ensure(&mut world, declaration, &store)
			.await
			.xpect_eq(Freshness::Missing);
		let svg = store.get(&fwd_path!("assets/grow/grow.svg")).await.unwrap();
		str::from_utf8(&svg)
			.unwrap()
			.xpect_contains("{fill:#000000}to{fill:#FFFFFF}}")
			.xnot()
			.xpect_contains("<animate");
	}
}
