//! Files a drawing script derives from resources of the world, ie a logo
//! drawn in the brand colors.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use std::sync::Arc;

/// `<ScriptDerivation src="scripts/logo.js" call="BeetLogo.files"
/// folder="assets/logo" resources=["ThemeTones"]/>`: the text files a
/// [`DrawingScript`] answers, derived into `folder` in the store this entity
/// resolves by ancestry.
///
/// The drawing is called with `props`, the design it draws: the published
/// file `props` names, a [`SeedDocument`] of the package, completed against
/// the fields of `document`, or `document`'s defaults alone where `props`
/// names no file, and nothing where neither is named. A record never reaches
/// it, since what it writes is published (design items 316 and 347). Beside
/// the props it is handed `fills` ([`DrawingFills`], literal unless set) and
/// each of `resources`, and answers an object of file path, relative to
/// `folder`, to text.
///
/// ```html
/// <ScriptDerivation src="scripts/logo.js" call="BeetLogo.files" folder="assets/logo"
/// 	document="design/Logo.bsx" props="design/logo/default.json" resources=["ThemeTones"]/>
/// ```
///
/// A page can load the same script with `<script src>` and draw live what
/// is derived here, or show it as a `ScriptPicture`. Each
/// resource is read from the declaration's scope, never from a page, so a
/// file is drawn in the published colors whatever a page shows; a file drawn
/// in variable fills carries them as its fallbacks.
///
/// The declaration is its own producing action. Its [`Derivation`] is
/// `<folder>/<src stem>.derived.json`, listing every file written, its inputs the
/// script, the design file, the document and every document its fields name,
/// its values `call` and `fills`, and its resources the ones handed to it,
/// read as the file's freshness is checked, so editing the script, the
/// design, its fields, a part they name or the declaration, or a change to a
/// resource, regenerates the files at the next `<Derive/>`. Two declarations drawing one script write into two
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
	/// The document whose fields the props are, ie `design/Logo.bsx`, which
	/// completes them, its defaults the props where `props` names no file.
	#[field]
	#[reflect(default)]
	document: Option<DocPath>,
	/// The published design drawn, a [`SeedDocument`] of the package whose
	/// schema is `document`'s, ie `design/logo/default.json`.
	#[field]
	#[reflect(default)]
	props: Option<FwdPath>,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let declaration = ScriptDerivation {
		src,
		call,
		folder,
		resources,
		fills,
		document,
		props,
	};
	let source = cx.input.get(&declaration.src.fwd_path()?).await?;
	let derivation = declaration.derivation()?;
	let entity = cx.id();
	let (props, mut read) = declaration.read_props(&cx).await?;
	let input = cx
		.world()
		.with(move |world: &mut World| derivation.read_resources(world, entity))
		.await?
		.xmap(|resources| DrawingScript::input(props, fills, resources))?;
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
	read.insert(
		0,
		ProvenanceSource::file(declaration.src.fwd_path()?, &source),
	);
	EntityBody::default()
		.with_typed(&Provenance::new(read))?
		.with_typed(&outputs)
}

impl ScriptDerivation {
	/// The props the drawing draws and the files they were read from: the
	/// design `props` names completed against `document`'s fields, its
	/// defaults where it names none, an empty object where neither is named.
	async fn read_props(
		&self,
		cx: &ActionContext<BlobStore>,
	) -> Result<(Value, Vec<ProvenanceSource>)> {
		let Some(document) = &self.document else {
			if let Some(props) = &self.props {
				bevybail!(
					"`<ScriptDerivation props=\"{props}\">` names its design \
					 without the document whose fields complete it: add \
					 `document`"
				);
			}
			return (Value::Map(default()), Vec::new()).xok();
		};
		let linked = cx
			.world()
			.entity(cx.id())
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)
			})
			.await??;
		let prefab = linked.prefab(&cx.world(), document).await?;
		let mut read = Self::read_documents(cx, &linked, &prefab).await?;
		let props = match &self.props {
			Some(path) => {
				let bytes = cx.input.get(path).await?;
				read.push(ProvenanceSource::file(path.clone(), &bytes));
				let seed = SeedFile::decode(path, bytes)?;
				if seed.schema != ValueSchema::document(prefab.path().clone()) {
					bevybail!(
						"the design `{path}` names a schema other than the \
						 fields of `{}`, the document the derivation names",
						prefab.path()
					);
				}
				Some(seed.value)
			}
			None => None,
		};
		let design = self
			.props
			.as_ref()
			.map(|path| format!("`{path}`"))
			.unwrap_or_else(|| "of defaults".into());
		let props = prefab.complete_design(&cx.world(), design, props).await?;
		(props, read).xok()
	}

	/// `prefab`'s file and that of every document its fields name, at any
	/// depth, as read: a shared part's edit changes the props as surely as
	/// the document's own.
	async fn read_documents(
		cx: &ActionContext<BlobStore>,
		linked: &LinkedPackage,
		prefab: &Arc<InstancePrefab>,
	) -> Result<Vec<ProvenanceSource>> {
		let mut read = Vec::new();
		let mut seen = HashSet::<FwdPath>::default();
		let mut named = vec![prefab.clone()];
		while let Some(prefab) = named.pop() {
			if !seen.insert(prefab.path().clone()) {
				continue;
			}
			read.push(ProvenanceSource::file(
				prefab.path().clone(),
				&cx.input.get(prefab.path()).await?,
			));
			for document in prefab
				.schema()
				.into_iter()
				.flat_map(|schema| schema.schema.documents())
			{
				let path: DocPath = document.resolve(prefab.path())?.into();
				named.push(linked.prefab(&cx.world(), &path).await?);
			}
		}
		read.xok()
	}

	/// The [`Derivation`] this declaration declares.
	pub fn derivation(&self) -> Result<Derivation> {
		let src = self.src.fwd_path()?;
		let inputs = self
			.document
			.iter()
			.map(DocPath::fwd_path)
			.chain(self.props.iter().cloned().map(Ok))
			.collect::<Result<Vec<_>>>()?;
		self.resources
			.iter()
			.fold(
				inputs
					.into_iter()
					.fold(
						Derivation::new(self.manifest()?).with_input(src),
						Derivation::with_input,
					)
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
		self.folder
			.try_join(format!("{}.derived.json", self.src.file_stem()?))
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
		Derivation::declare::<Self>(self.derivation())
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

	/// A declaration drawing [`SRC`] with `call` into `folder`, handed the
	/// theme's tones.
	fn declaration(call: &str, folder: FwdPath) -> ScriptDerivation {
		ScriptDerivation {
			src: src(),
			call: call.into(),
			folder,
			resources: vec!["ThemeTones".into()],
			fills: default(),
			document: None,
			props: None,
		}
	}

	/// A world with the theme's tones, declaring a derivation of `script` into
	/// `out` handed them, in a temp store.
	fn setup(script: &str) -> (World, Entity, BlobStore) {
		let mut world =
			(AsyncPlugin, material::MaterialStylePlugin).into_world();
		world.global_mut().insert(Theme {
			primary: Some(Color::srgb_u8(0x00, 0x6c, 0x4f)),
			..default()
		});
		world.flush();
		let store = BlobStore::temp();
		let entity = world
			.spawn(declaration("Swatch.files", fwd_path!("out")))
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
			.spawn((theme, children![declaration(
				"Swatch.files",
				fwd_path!("scoped")
			)]))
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
		let surface = world.spawn(UserTheme::new(keys)).id();
		let page = world
			.spawn((SurfaceRef(surface), children![declaration(
				"Swatch.files",
				fwd_path!("viewed")
			)]))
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

	/// The site's theme, `site/main.bsx`'s, on `world`.
	#[cfg(feature = "compile")]
	fn site_theme(world: &mut World) {
		let hex = |hex: &str| Some(Color::from(Srgba::hex(hex).unwrap()));
		world.global_mut().insert(Theme {
			color: Color::from(Srgba::hex("#006c4f").unwrap()),
			primary: hex("#006c4f"),
			secondary: hex("#f028a8"),
			tertiary: hex("#ea8a0c"),
			neutral_light: hex("#f7edcf"),
			neutral_dark: hex("#1b1c1c"),
			neutral_variant: hex("#6a7772"),
			error: hex("#de3730"),
			..default()
		});
		world.flush();
	}

	/// The site's logo files: its design, the parts it is drawn as and the
	/// script drawing both.
	#[cfg(feature = "compile")]
	const SITE_LOGO: &[(&str, &str)] = &[
		(
			"design/Logo.bsx",
			include_str!("../../../../../site/design/Logo.bsx"),
		),
		(
			"design/LogoPart.bsx",
			include_str!("../../../../../site/design/LogoPart.bsx"),
		),
		(
			"design/LogoParts.bsx",
			include_str!("../../../../../site/design/LogoParts.bsx"),
		),
		(
			"design/LogoShape.bsx",
			include_str!("../../../../../site/design/LogoShape.bsx"),
		),
		(
			"design/LogoSplash.bsx",
			include_str!("../../../../../site/design/LogoSplash.bsx"),
		),
		(
			"design/logo/default.json",
			include_str!("../../../../../site/design/logo/default.json"),
		),
		(
			"scripts/logo.js",
			include_str!("../../../../../site/scripts/logo.js"),
		),
	];

	/// The logo the site publishes, its published design drawn by its own
	/// script in its own theme (`site/main.bsx`), with the pair a page places
	/// inline drawn in variable fills beside it, so a change to `logo.js` or
	/// the design that moves a published byte fails here.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn draws_the_site_logo_unchanged() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		site_theme(&mut world);
		let (store, linked) =
			test_package::link_files(&mut world, SITE_LOGO).await;
		let logo = ScriptDerivation {
			src: fwd_path!("scripts/logo.js").into(),
			document: Some(fwd_path!("design/Logo.bsx").into()),
			props: Some(fwd_path!("design/logo/default.json")),
			..declaration("BeetLogo.files", fwd_path!("out"))
		};
		let page = ScriptDerivation {
			folder: fwd_path!("out/page"),
			fills: DrawingFills::Variables,
			..logo.clone()
		};
		let root = world.spawn((linked, children![logo, page])).flush();
		let children = world.entity(root).get::<Children>().unwrap().to_vec();
		for entity in children {
			ensure(&mut world, entity, &store).await.unwrap();
		}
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

	/// The fields the props tests draw, their edge a part of its own.
	#[cfg(feature = "compile")]
	const SWATCH: &str = r#"<StringField name="fill" default="black"/>
<DocumentField name="edge" document="./Edge.bsx"/>"#;

	/// The part the swatch's edge is.
	#[cfg(feature = "compile")]
	const EDGE: &str = r#"<StringField name="color" default="white"/>"#;

	/// A declaration of `Swatch.bsx`'s design `props`, its script drawing the
	/// fill, under a package of the two and `files`.
	#[cfg(feature = "compile")]
	async fn setup_props(
		files: &[(&str, &str)],
		props: Option<FwdPath>,
	) -> (World, Entity, BlobStore) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let files = [
			("Swatch.bsx", SWATCH),
			("Edge.bsx", EDGE),
			(
				"scripts/swatch.js",
				"const Swatch = { files: (input) => ({ 'swatch.svg': `<rect fill=\"${input.props.fill}\"/>` }) };",
			),
		]
		.iter()
		.chain(files)
		.copied()
		.collect::<Vec<_>>();
		let (store, linked) =
			test_package::link_files(&mut world, &files).await;
		let entity = world
			.spawn((linked, ScriptDerivation {
				resources: default(),
				document: Some(fwd_path!("Swatch.bsx").into()),
				props,
				..declaration("Swatch.files", fwd_path!("out"))
			}))
			.flush();
		(world, entity, store)
	}

	/// The swatch the derivation drew.
	async fn drawn(store: &BlobStore) -> String {
		store
			.get(&fwd_path!("out/swatch.svg"))
			.await
			.unwrap()
			.xmap(|bytes| String::from_utf8(bytes.to_vec()))
			.unwrap()
	}

	/// The design `red.json` holds, of `Swatch.bsx`'s fields.
	#[cfg(feature = "compile")]
	fn design(schema: &str, fill: &str) -> String {
		format!(
			r#"{{"schema":{{"Ref":{{"Document":"{schema}"}}}},"value":{{"fill":{fill}}}}}"#
		)
	}

	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn draws_a_documents_defaults() {
		let (mut world, entity, store) = setup_props(&[], None).await;
		ensure(&mut world, entity, &store).await.unwrap();
		drawn(&store).await.xpect_eq("<rect fill=\"black\"/>");
	}

	/// The design file is read as it is published and its edit redraws it.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn draws_its_design_and_follows_an_edit() {
		let red = design("Swatch.bsx", "\"red\"");
		let (mut world, entity, store) = setup_props(
			&[("swatch/red.json", &red)],
			Some(fwd_path!("swatch/red.json")),
		)
		.await;
		ensure(&mut world, entity, &store).await.unwrap();
		drawn(&store).await.xpect_eq("<rect fill=\"red\"/>");
		store
			.insert(
				&fwd_path!("swatch/red.json"),
				design("Swatch.bsx", "\"blue\""),
			)
			.await
			.unwrap();
		ensure(&mut world, entity, &store).await.unwrap().xpect_eq(
			Freshness::Changed(ProvenanceSource::file(
				fwd_path!("swatch/red.json"),
				red.as_bytes(),
			)),
		);
		drawn(&store).await.xpect_eq("<rect fill=\"blue\"/>");
	}

	/// A part the fields name is read as a document's own fields are, so
	/// its edit redraws.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn an_edit_of_a_part_redraws() {
		let (mut world, entity, store) = setup_props(&[], None).await;
		ensure(&mut world, entity, &store).await.unwrap();
		store
			.insert(
				&fwd_path!("Edge.bsx"),
				r#"<StringField name="color" default="gray"/>"#,
			)
			.await
			.unwrap();
		ensure(&mut world, entity, &store).await.unwrap().xpect_eq(
			Freshness::Changed(ProvenanceSource::file(
				fwd_path!("Edge.bsx"),
				EDGE.as_bytes(),
			)),
		);
	}

	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn refuses_a_design_of_other_fields() {
		let other = design("Other.bsx", "\"red\"");
		let (mut world, entity, store) = setup_props(
			&[("Other.bsx", SWATCH), ("swatch/red.json", &other)],
			Some(fwd_path!("swatch/red.json")),
		)
		.await;
		ensure(&mut world, entity, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"names a schema other than the fields of `Swatch.bsx`",
			);
	}

	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn refuses_a_design_its_fields_refuse() {
		let wrong = design("Swatch.bsx", "3");
		let (mut world, entity, store) = setup_props(
			&[("swatch/red.json", &wrong)],
			Some(fwd_path!("swatch/red.json")),
		)
		.await;
		ensure(&mut world, entity, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the design `swatch/red.json` of `Swatch.bsx`");
	}

	#[beet_core::test]
	async fn refuses_props_without_a_document() {
		let (mut world, _, store) =
			setup("const Swatch = { files: () => ({}) };");
		let entity = world
			.spawn(ScriptDerivation {
				props: Some(fwd_path!("swatch/red.json")),
				..declaration("Swatch.files", fwd_path!("out"))
			})
			.flush();
		ensure(&mut world, entity, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("without the document");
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

	/// The splash as phase 5 first wrote it by hand from `logo.js`'s
	/// geometry: each part's tip and its vertices from that tip.
	#[cfg(feature = "compile")]
	const SPLASH_PARTS: &[(&str, [f64; 2], &[[f64; 2]])] = &[
		("bottom", [0.598, 0.322], &[
			[-0.705, 0.85],
			[-1.089, 0.185],
			[-0.982, 0.],
			[0., 0.],
			[-0.491, 0.85],
		]),
		("left", [-0.577, 0.357], &[
			[0., 0.],
			[-0.491, -0.85],
			[-0.384, -1.035],
			[0.384, -1.035],
			[0.491, -0.85],
		]),
		("right", [-0.297, 0.172], &[
			[0.981, 0.],
			[0., 0.],
			[0.491, -0.85],
			[0.704, -0.85],
			[1.088, -0.185],
		]),
		("stem", [0.621, -0.309], &[
			[0.003, -0.039],
			[0.041, -0.473],
			[0.277, -0.48],
			[0.389, -0.272],
			[0.032, -0.022],
		]),
	];

	/// `BeetLogo.parts` answers the published design as typed shapes, one of
	/// `design/LogoParts.bsx`, its tips and vertices the splash's first
	/// hand written numbers, and refuses a design with a stroke, a gradient
	/// or stripes, naming the knob.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn answers_the_logos_parts() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let (_store, linked) =
			test_package::link_files(&mut world, SITE_LOGO).await;
		let published =
			include_str!("../../../../../site/design/logo/default.json");
		// the value of a design's text
		let value = |text: &str| {
			MediaBytes::new_json(text)
				.deserialize::<SeedDocument>()
				.unwrap()
				.value
		};
		// `design` completed against `document`'s fields
		let completed =
			async |world: &mut World, document: &str, design: Value| {
				let (linked, document) =
					(linked.clone(), DocPath::parse(document).unwrap());
				world
					.run_async_local_then(async move |world| {
						linked
							.prefab(&world, &document)
							.await?
							.complete_design(&world, "under test", Some(design))
							.await
					})
					.await
			};
		let parts = async |world: &mut World, design: Value| {
			let props =
				completed(world, "design/Logo.bsx", design).await.unwrap();
			world
				.run_async_local_then(async move |world| {
					let input =
						DrawingScript::input(props, DrawingFills::Literal, [])
							.unwrap();
					DrawingScript::new(
						include_str!("../../../../../site/scripts/logo.js"),
						"BeetLogo.parts",
					)
					.answer(input, world)
					.await
				})
				.await
		};
		let answer = parts(&mut world, value(published)).await.unwrap();

		// the answer is one of `LogoParts.bsx`, its numbers taking the
		// fields' types
		let answer = completed(&mut world, "design/LogoParts.bsx", answer)
			.await
			.unwrap();

		// its numbers those phase 5 wrote by hand
		let near = |value: &Value, expected: f64| {
			value.as_f64().unwrap().xpect_close_within(expected, 0.001);
		};
		let view = answer.field("view").unwrap().as_list().unwrap();
		near(&view[0], 2.704);
		near(&view[1], 2.704);
		near(answer.field("round").unwrap(), 0.04);
		for (name, tip, vertices) in SPLASH_PARTS {
			let part = answer.field("parts").unwrap().field(name).unwrap();
			let found = part.field("tip").unwrap().as_list().unwrap();
			near(&found[0], tip[0]);
			near(&found[1], tip[1]);
			near(&found[2], 0.);
			let found = part.field("vertices").unwrap().as_list().unwrap();
			found.len().xpect_eq(vertices.len());
			for (found, expected) in found.iter().zip(vertices.iter()) {
				let found = found.as_list().unwrap();
				near(&found[0], expected[0]);
				near(&found[1], expected[1]);
			}
		}
		answer
			.field("parts")
			.unwrap()
			.field("bottom")
			.unwrap()
			.field("light")
			.unwrap()
			.xpect_eq(Value::str("$token:Primary24"));

		// a knob only an svg draws is refused by name
		for (from, to, refusal) in [
			(
				r#""stroke": 0.0"#,
				r#""stroke": 0.02"#,
				"`style.stroke` must be 0, not 0.02",
			),
			(
				r#""gradient": 0"#,
				r#""gradient": 10"#,
				"`colors.gradient` must be 0, not 10",
			),
			(
				r#""stripes": 0"#,
				r#""stripes": 5"#,
				"`style.stripes` must be 0, not 5",
			),
		] {
			parts(&mut world, value(&published.replace(from, to)))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("`BeetLogo.parts` refused")
				.xpect_contains(refusal);
		}
	}

	/// The splash's typed shapes drawn from a design (a `ScriptRecord` of the
	/// parts call over the design's `SeedFile`), rasterized as the frame its
	/// render bakes past the splash's end in each scheme, against the svg the
	/// published files are drawn as from the same design, which
	/// `draws_the_site_logo_unchanged` holds byte for byte: the splash ends on
	/// the logo, the published design's and an edited one's, whose gap and
	/// tone move the shapes and change the tokens. The bake waits on the
	/// answered record, so its frame samples it.
	#[cfg(all(feature = "compile", feature = "vector_audio"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn the_splash_ends_on_the_published_logo() {
		use beet_av::prelude::*;
		use beet_vector::prelude::*;
		let edited =
			include_str!("../../../../../site/design/logo/default.json")
				.replace("\"gap\": 0.15", "\"gap\": 0.3")
				.replace("\"tone_light\": 24", "\"tone_light\": 35");
		let splash = |design: &str| {
			format!(
				r#"<SeedFile path="{design}"><div {{ScriptRecord{{src:"scripts/logo.js", call:"BeetLogo.parts", input:$record}}}}><Instance document="design/LogoSplash.bsx" props=$record/></div></SeedFile>"#
			)
		};
		let mut world =
			(AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
				.into_world();
		site_theme(&mut world);
		let files = SITE_LOGO
			.iter()
			.map(|(path, text)| (*path, text.to_string()))
			.chain([
				("design/logo/edited.json", edited.clone()),
				("Published.bsx", splash("design/logo/default.json")),
				("Edited.bsx", splash("design/logo/edited.json")),
			])
			.collect::<Vec<_>>();
		let files = files
			.iter()
			.map(|(path, text)| (*path, text.as_str()))
			.collect::<Vec<_>>();
		let (store, linked) =
			test_package::link_files(&mut world, &files).await;
		// the splash's sounds, a tenth of a second each, and its words
		let sound = AudioClip::Pcm(AudioFrame::new(
			AudioFormat::VOICE,
			vec![0.; 4_800],
			Instant::now(),
		))
		.into_wav()
		.unwrap()
		.bytes()
		.to_vec();
		for name in ["root", "third", "fifth", "octave", "narration"] {
			store
				.insert(
					&FwdPath::new(format!("assets/splash/{name}.wav")).unwrap(),
					sound.clone(),
				)
				.await
				.unwrap();
		}
		store
			.insert(
				&fwd_path!("assets/splash/narration.vtt"),
				"WEBVTT\n\n00:00.000 --> 00:00.100\nBeet\n",
			)
			.await
			.unwrap();
		// the svg files of each design, as the site derives them
		let derive = |design: &str, folder: FwdPath| ScriptDerivation {
			src: fwd_path!("scripts/logo.js").into(),
			document: Some(fwd_path!("design/Logo.bsx").into()),
			props: Some(FwdPath::new(design).unwrap()),
			..declaration("BeetLogo.files", folder)
		};
		let root = world
			.spawn((
				store.clone(),
				PackageFiles::new(store.clone()),
				linked,
				children![
					derive("design/logo/default.json", fwd_path!("published")),
					derive("design/logo/edited.json", fwd_path!("edited")),
				],
			))
			.flush();
		let children = world.entity(root).get::<Children>().unwrap().to_vec();
		for entity in children {
			ensure(&mut world, entity, &store).await.unwrap();
		}
		let fit = RasterFit::Width(480);
		let mut frames = Vec::new();
		for (document, folder) in
			[("Published.bsx", "published"), ("Edited.bsx", "edited")]
		{
			for scheme in [ColorScheme::Light, ColorScheme::Dark] {
				let request = Request::get("/")
					.with_header::<header::Accept>(vec![MediaType::Png])
					.with_param(ColorSchemeParams::KEY, scheme.keyword())
					.with_param("width", "480")
					// past the splash's end, which is its last frame
					.with_param("time", "10s");
				let png = world
					.run_async_local_then(async move |world| {
						DocumentRender::new(DocPath::parse(document).unwrap())
							.with_parent(root)
							.render(&world, [request.parts().clone()])
							.await
					})
					.await
					.unwrap()
					.media
					.remove(0);
				let svg = store
					.get(
						&FwdPath::new(format!(
							"{folder}/logo-{}.svg",
							scheme.keyword()
						))
						.unwrap(),
					)
					.await
					.unwrap();
				// drawn off the thread every test shares
				let frame = async_ext::unblock(move || {
					let frame = Raster::from_png(png.bytes()).unwrap();
					SvgRasterizer::default()
						.parse(str::from_utf8(&svg).unwrap())
						.unwrap()
						.render(fit)
						.unwrap()
						.xpect_agrees_with(&frame);
					frame
				})
				.await;
				frames.push(frame);
			}
		}
		// the edit moved the shapes and changed the tokens
		let moved = frames[0].agreement(&frames[2]).unwrap();
		(moved.unexplained >= Agreement::UNEXPLAINED).xpect_true();
	}
}
