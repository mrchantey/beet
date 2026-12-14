//! Files a drawing script derives from resources of the world, ie a logo
//! drawn in the brand colors.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<ScriptDerivation src="scripts/logo.js" call="BeetLogo.files"
/// folder="assets/logo" resources={["ThemeTones"]}/>`: the text files a
/// [`DrawingScript`] answers, derived into `folder` in the store this entity
/// resolves by ancestry.
///
/// The drawing is called with an empty `props`, so it draws its defaults,
/// `fills` ([`DrawingFills`], literal unless set), and each of `resources`
/// beside it, and answers an object of file path, relative
/// to `folder`, to text. A page can load the same script with `<script src>` and
/// draw live what is derived here, or show it as a `ScriptPicture`. Each
/// resource is read from the declaration's scope, never from a page, so a
/// file is drawn in the published colors whatever a page shows; a file drawn
/// in variable fills carries them as its fallbacks.
///
/// The declaration is its own producing action. Its [`Derivation`] is
/// `<folder>/<src stem>.derived.json`, listing every file written, its input the
/// script, its values `call` and `fills`, and its resources the ones handed
/// to it, read as the file's freshness is checked, so editing the script or
/// the declaration, or a change to a resource, regenerates the files at the
/// next `<Derive/>`. Two declarations drawing one script write into two
/// `folder`s, since each keeps its record there. Declare it before a
/// declaration reading its files (an [`IconSet`](crate::prelude::IconSet)
/// drawn from the svg), since `<Derive/>` ensures in document order.
///
/// Declared in its package's entry, `folder` is its output folder ([`DerivedFolder`]), its
/// record the manifest, so a document names a file it draws before the
/// first `<Derive/>` writes it: `<InlineSvg src="assets/logo/logo.svg"/>`.
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(ScriptDerivation::declare_derivation))]
pub async fn ScriptDerivation(
	/// The drawing script, a classic script of the package answering `call`.
	#[field]
	src: DocPath,
	/// The function the script draws with, ie `BeetLogo.files`.
	#[field]
	call: SmolStr,
	/// The folder the files are written into.
	#[field]
	folder: FwdPath,
	/// The resources the script is handed, each by a short or full type path.
	#[field]
	#[reflect(default)]
	resources: Vec<ReflectName>,
	/// How the drawing writes its colors, literal unless the files are
	/// placed inline in a page.
	#[field]
	#[reflect(default)]
	fills: DrawingFills,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = ScriptDerivation {
		src,
		call,
		folder,
		resources,
		fills,
	};
	let source = cx.input.get(&declaration.src.fwd_path()?).await?;
	let derivation = declaration.derivation()?;
	let entity = cx.id();
	let input = cx
		.world()
		.with(move |world: &mut World| derivation.read_resources(world, entity))
		.await?
		.xmap(|resources| {
			DrawingScript::input(Value::Map(default()), fills, resources)
		})?;
	let files =
		DrawingScript::new(str::from_utf8(&source)?, declaration.call.clone())
			.draw(input, cx.world().clone())
			.await?
			.into_files()?;
	let mut outputs = DerivationOutputs::default();
	for (path, text) in files {
		outputs
			.write(&cx.input, declaration.output(&path)?, text.into_bytes())
			.await?;
	}
	EntityBody::default()
		.with_typed(&Provenance::new([ProvenanceSource::file(
			declaration.src.fwd_path()?,
			&source,
		)]))?
		.with_typed(&outputs)
}

impl ScriptDerivation {
	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		let src = self.src.fwd_path()?;
		self.resources
			.iter()
			.fold(
				Derivation::new(self.manifest()?)
					.with_input(src)
					.with_value(ProvenanceValue::new(
						"call",
						self.call.as_bytes(),
					))
					.with_value(ProvenanceValue::new(
						"fills",
						self.fills.name().as_bytes(),
					)),
				|derivation, resource| {
					derivation.with_resource(resource.clone())
				},
			)
			.xok()
	}

	/// The derivation's record, `<folder>/<src stem>.derived.json`, which lists
	/// what it drew. Read off the script's last segment, so a reference
	/// relative to its document names the same record.
	fn manifest(&self) -> Result<FwdPath> {
		let src = self.src.to_string();
		let stem = SmolPath::new(src.as_str())
			.file_stem()
			.map(str::to_string)
			.ok_or_else(|| bevyhow!("script `{src}` has no file name"))?;
		self.folder.try_join(format!("{stem}.derived.json"))
	}

	/// The store path of the file at `path` in `folder` the script answered. A
	/// [`FwdPath`] cannot climb out of `folder`, and an empty one names no file.
	fn output(&self, path: &FwdPath) -> Result<FwdPath> {
		if path.as_str().is_empty() {
			bevybail!(
				"script `{}` answered a file with no path within `{}`",
				self.src,
				self.folder
			);
		}
		self.folder.join(path).xok()
	}

	/// The hook landing this declaration's [`Derivation`] on its entity.
	fn declare_derivation(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let derivation = self.derivation();
		move |entity: &mut EntityCommands| match derivation {
			Ok(derivation) => {
				entity.insert(derivation);
			}
			Err(error) => entity.commands().queue(move |world: &mut World| {
				world.handle_command_error::<Self>(error)
			}),
		}
	}
}

impl DerivedOutput for ScriptDerivation {
	fn derived_folder(&self) -> Result<DerivedFolder> {
		DerivedFolder::new(self.folder.clone(), self.manifest()?)
	}
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	const SRC: FwdPath = fwd_path!("scripts/swatch.js");

	/// The script as a declaration names it.
	fn src() -> DocPath { SRC.into() }

	/// A world with the theme's tones, declaring a derivation of `script` into
	/// `out` handed them, in a temp store.
	fn setup(script: &str) -> (World, Entity, BlobStore) {
		setup_with(
			Theme {
				primary: Some(Color::srgb_u8(0x00, 0x6c, 0x4f)),
				..default()
			},
			script,
			"Swatch.files",
		)
	}

	/// [`setup`] in `theme`, the derivation drawing with `call`.
	fn setup_with(
		theme: Theme,
		script: &str,
		call: &str,
	) -> (World, Entity, BlobStore) {
		let mut world =
			(AsyncPlugin, material::MaterialStylePlugin).into_world();
		world.global_mut().insert(theme);
		world.flush();
		let store = BlobStore::temp();
		let entity = world
			.spawn(ScriptDerivation {
				src: src(),
				call: call.into(),
				folder: fwd_path!("out"),
				resources: vec!["ThemeTones".into()],
				fills: default(),
			})
			.flush();
		let inserted = store.clone();
		let script = script.to_string();
		async_ext::block_on(async move { inserted.insert(&SRC, script).await })
			.unwrap();
		(world, entity, store)
	}

	async fn ensure(
		world: &mut World,
		entity: Entity,
		store: &BlobStore,
	) -> Result<Freshness> {
		let store = store.clone();
		world
			.run_async_then(async move |world| {
				Derivation::ensure(&world, entity, &store).await
			})
			.await
	}

	#[beet_core::test]
	async fn derives_files_in_the_theme() {
		let (mut world, entity, store) = setup(
			"const Swatch = { files: (input) => ({ 'swatch.svg': `<rect fill=\"${input.ThemeTones.primary[40]}\"/>` }) };",
		);
		ensure(&mut world, entity, &store)
			.await
			.unwrap()
			.xpect_eq(Freshness::Missing);
		str::from_utf8(&store.get(&fwd_path!("out/swatch.svg")).await.unwrap())
			.unwrap()
			.xpect_eq("<rect fill=\"#006C4F\"/>");
		ensure(&mut world, entity, &store)
			.await
			.unwrap()
			.xpect_eq(Freshness::Fresh);
		// a new theme is new tones, read as the freshness is checked
		world.global_mut().insert(Theme::default());
		world.flush();
		ensure(&mut world, entity, &store).await.unwrap().xpect_eq(
			Freshness::Revalued(DefId::of::<ThemeTones>().as_str().into()),
		);
	}

	/// A declaration under a subtree declaring its own theme draws in that
	/// theme's tones, not the root's, and a change to the root's leaves it
	/// fresh.
	#[beet_core::test]
	async fn derives_in_its_scope() {
		let (mut world, _, store) = setup(
			"const Swatch = { files: (input) => ({ 'swatch.svg': `<rect fill=\"${input.ThemeTones.primary[40]}\"/>` }) };",
		);
		let theme = Theme {
			primary: Some(Color::srgb_u8(0xaa, 0x22, 0x00)),
			..default()
		};
		let fill = ThemeTones::new(&theme)
			.tone(ThemePalette::Primary, 40)
			.to_srgba()
			.to_hex();
		let scoped = world
			.spawn((theme, children![ScriptDerivation {
				src: src(),
				call: "Swatch.files".into(),
				folder: fwd_path!("scoped"),
				resources: vec!["ThemeTones".into()],
				fills: default(),
			}]))
			.flush();
		let entity = world.entity(scoped).get::<Children>().unwrap()[0];
		ensure(&mut world, entity, &store).await.unwrap();
		str::from_utf8(
			&store.get(&fwd_path!("scoped/swatch.svg")).await.unwrap(),
		)
		.unwrap()
		.xpect_eq(format!("<rect fill=\"{fill}\"/>"));
		world.global_mut().insert(Theme::default());
		world.flush();
		ensure(&mut world, entity, &store)
			.await
			.unwrap()
			.xpect_eq(Freshness::Fresh);
	}

	/// A derivation leaves the page, so it draws in its scope's tones even
	/// on a surface whose user wears others.
	#[beet_core::test]
	async fn derives_in_its_scope_whatever_a_viewer_wears() {
		let (mut world, _, store) = setup(
			"const Swatch = { files: (input) => ({ 'swatch.svg': `<rect fill=\"${input.ThemeTones.primary[40]}\"/>` }) };",
		);
		let keys = ThemeKeys {
			primary: Some(Color::srgb_u8(0xff, 0, 0)),
			..default()
		}
		.fields(&world.resource::<AppTypeRegistry>().read())
		.unwrap();
		let surface = world.spawn(UserTheme::new(Value::Map(keys))).id();
		let page = world
			.spawn((RenderSurface(surface), children![ScriptDerivation {
				src: src(),
				call: "Swatch.files".into(),
				folder: fwd_path!("viewed"),
				resources: vec!["ThemeTones".into()],
				fills: default(),
			}]))
			.flush();
		world.run_schedule(PreUpdate);
		world.get::<UserTheme>(surface).xpect_some();
		let entity = world.entity(page).get::<Children>().unwrap()[0];
		ensure(&mut world, entity, &store).await.unwrap();
		str::from_utf8(
			&store.get(&fwd_path!("viewed/swatch.svg")).await.unwrap(),
		)
		.unwrap()
		.xpect_eq("<rect fill=\"#006C4F\"/>");
	}

	/// The logo the site publishes, drawn by its own script in its own theme
	/// (`site/main.bsx`), with the pair a page places inline drawn in
	/// variable fills beside it, so a change to `logo.js` that moves a
	/// published byte fails here.
	#[beet_core::test]
	async fn draws_the_site_logo_unchanged() {
		let hex = |hex: &str| Some(Color::from(Srgba::hex(hex).unwrap()));
		let (mut world, entity, store) = setup_with(
			Theme {
				color: Color::from(Srgba::hex("#006c4f").unwrap()),
				primary: hex("#006c4f"),
				secondary: hex("#f028a8"),
				tertiary: hex("#ea8a0c"),
				neutral_light: hex("#f7edcf"),
				neutral_dark: hex("#1b1c1c"),
				neutral_variant: hex("#6a7772"),
				error: hex("#de3730"),
				..default()
			},
			include_str!("../../../../../site/scripts/logo.js"),
			"BeetLogo.files",
		);
		let page = world
			.spawn(ScriptDerivation {
				src: src(),
				call: "BeetLogo.files".into(),
				folder: fwd_path!("out/page"),
				resources: vec!["ThemeTones".into()],
				fills: DrawingFills::Variables,
			})
			.flush();
		ensure(&mut world, entity, &store).await.unwrap();
		ensure(&mut world, page, &store).await.unwrap();
		let mut drawn = Vec::new();
		for name in [
			"logo.svg",
			"logo-light.svg",
			"logo-dark.svg",
			"tab-light.svg",
			"tab-dark.svg",
			"page/logo-light.svg",
			"page/logo-dark.svg",
		] {
			let bytes = store
				.get(&fwd_path!("out").join(&FwdPath::new(name).unwrap()))
				.await
				.unwrap();
			drawn.push(format!("{name}\n{}", str::from_utf8(&bytes).unwrap()));
		}
		drawn.join("\n").xpect_snapshot();
	}

	#[beet_core::test]
	async fn writes_nested_files() {
		let (mut world, entity, store) =
			setup("const Swatch = { files: () => ({ 'icons/a.svg': '' }) };");
		ensure(&mut world, entity, &store).await.unwrap();
		store
			.exists(&fwd_path!("out/icons/a.svg"))
			.await
			.unwrap()
			.xpect_true();
	}

	#[beet_core::test]
	async fn refuses_a_path_climbing_out() {
		let (mut world, entity, store) =
			setup("const Swatch = { files: () => ({ '../escape.svg': '' }) };");
		ensure(&mut world, entity, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("climbs out");
		store
			.exists(&fwd_path!("escape.svg"))
			.await
			.unwrap()
			.xpect_false();
	}

	#[beet_core::test]
	async fn refuses_one_text() {
		let (mut world, entity, store) =
			setup("const Swatch = { files: () => '<svg/>' };");
		ensure(&mut world, entity, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("object of file path to text was wanted");
	}

	#[beet_core::test]
	async fn refuses_a_file_with_no_path() {
		let (mut world, entity, store) =
			setup("const Swatch = { files: () => ({ '': '' }) };");
		ensure(&mut world, entity, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a file with no path");
	}
}
