//! `<ScriptPicture/>`: a drawing of a document's props, redrawn as they
//! change.
use super::script_call::ScriptCall;
use super::script_call::ScriptCaller;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// The svg a [`DrawingScript`] draws of the props of the document it sits in,
/// shown as an `<img>` and redrawn as its input changes.
///
/// ```html
/// <ScriptPicture src="scripts/logo.js" call="BeetLogo.svg"
/// 	resources=["ThemeTones"] alt="The beet logo"/>
/// ```
///
/// The drawing's `props` are the nearest instance's ([`RecordPath::Props`]),
/// what its [`Instance`] passed, with `overrides` merged over them, a map
/// recursively, so a comparison picture overrides one field of the same
/// value and never needs a second drawing:
/// `overrides={colors: {background_opacity: 0}}`. Each of
/// `resources` is handed beside `props` by name, read from the picture's
/// scope ([`ReflectName::read_scoped`]), so a picture under a themed subtree
/// draws in that subtree's tones.
///
/// The picture is a `data:` url, which the web shows as any image and a
/// graphics terminal rasterises through its kitty path. The first drawing is
/// part of the build, holding [`Ready`] until it lands, so a served page
/// carries the picture. After that a change to a consumed input (the props,
/// a named resource, this declaration) redraws it, the picture [`Loading`]
/// while it draws so a tab's first paint shows the drawing it adopts, and a
/// change leaving the input as it was draws nothing. Drawings never pile up: at most one is in
/// flight and one queued behind it, the queued one the newest input.
///
/// With `download` the drawing is a link saving it under that file name
/// rather than an image, its children the link's content, so what is shown
/// is what downloads:
///
/// ```html
/// <ScriptPicture src="scripts/logo.js" call="BeetLogo.svg"
/// 	resources=["ThemeTones"] download="beet-logo.svg">Download svg</ScriptPicture>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, NeedsRuntime)]
#[require(PictureDraws, ScriptCall)]
#[component(on_add = ScriptPicture::on_add)]
pub struct ScriptPicture {
	/// The drawing script, a file of the package.
	pub src: DocPath,
	/// The function the script draws with, ie `BeetLogo.svg`.
	pub call: SmolStr,
	/// The resources the script is handed, each by a short or full type path.
	#[reflect(default)]
	pub resources: Vec<ReflectName>,
	/// Values merged over the props, a map recursively and anything else
	/// replaced, so `{stem: {height: 0.8}}` overrides one field of `stem`.
	#[reflect(default)]
	pub overrides: Map,
	/// The picture's alternative text.
	#[reflect(default)]
	pub alt: SmolStr,
	/// The file name the drawing downloads as, a link in place of the
	/// image where set.
	#[reflect(default)]
	pub download: SmolStr,
}

/// What a [`ScriptPicture`] shows and holds.
#[derive(Debug, Default, Component)]
struct PictureDraws {
	/// The first drawing's hold on the build, until it lands.
	first: Option<PendingGuard>,
	/// The `<img>` showing the picture, or the `<a>` downloading it, once
	/// one has landed.
	shown: Option<Entity>,
}

/// Registers the picture and its redraws, made in each [`RecordSync`] pass
/// once the bindings valuing its props have synced, so a settle, and the
/// paint it precedes, waits on the drawing a record just changed.
impl TypeInstaller for ScriptPicture {
	fn install(app: &mut App) {
		app.install_types::<AsyncPlugin>()
			.register_type::<Self>()
			.add_systems(
				RecordSync,
				ScriptCall::recall::<Self>
					.run_if(any_with_component::<Self>)
					.in_set(RecordSyncSet::Apply),
			);
	}
}

/// It draws again as the props of its instance change, with no binding to say
/// so, so a page needs a full runtime only where something feeds them.
impl NeedsRuntime for ScriptPicture {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::NEVER }
	fn follows(&self) -> bool { true }
}

impl ScriptCaller for ScriptPicture {
	fn src(&self) -> &DocPath { &self.src }
	fn call(&self) -> &SmolStr { &self.call }
	fn resources(&self) -> &[ReflectName] { &self.resources }

	/// The nearest instance's props with the overrides merged, none until
	/// the picture is placed.
	fn props(
		&self,
		world: &mut World,
		entity: Entity,
	) -> Result<Option<Value>> {
		if !Self::is_placed(world, entity) {
			return Ok(None);
		}
		let instance = Self::props_entity(world, entity);
		let mut props = world
			.get::<Props>(instance)
			.map(|props| props.0.clone())
			.unwrap_or_else(|| Value::Map(default()));
		// a merge replaces a root that is no map, so a scalar or list design
		// is drawn whole where nothing overrides it
		if !self.overrides.is_empty() {
			props.merge(Value::Map(self.overrides.clone()));
		}
		props.xsome().xok()
	}

	fn props_changed(
		world: &mut World,
		entity: Entity,
		last_run: Tick,
		this_run: Tick,
	) -> bool {
		let instance = Self::props_entity(world, entity);
		world
			.entity(instance)
			.get_change_ticks::<Props>()
			.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
	}

	/// Marked [`Loading`] while it draws, so a settle and a paint wait for
	/// the drawing its props just asked for.
	fn started(world: &mut World, entity: Entity) {
		if let Ok(mut entity) = world.get_entity_mut(entity) {
			entity.insert(Loading::InFlight);
		}
	}

	/// Show the svg answered, resolving the first drawing's hold on the
	/// build. A failed first drawing is a failed build.
	fn land(world: &mut World, entity: Entity, answer: Result<Value>) {
		if let Ok(mut entity) = world.get_entity_mut(entity) {
			Loading::clear_on(&mut entity);
		}
		let first = world
			.get_mut::<PictureDraws>(entity)
			.and_then(|mut draws| draws.first.take());
		let call = world
			.get::<Self>(entity)
			.map(|picture| picture.call.clone())
			.unwrap_or_default();
		match answer
			.and_then(|value| Drawing::answered(&call, value)?.into_text())
		{
			Ok(svg) => {
				let url = Url::from_media_bytes(&MediaBytes::new(
					MediaType::Svg,
					svg.into_bytes(),
				));
				Self::show(world, entity, url.to_string());
			}
			Err(err) if first.is_some() => {
				if let Ok(mut entity) = world.get_entity_mut(entity) {
					entity.insert(TemplateError::new(err));
				}
			}
			Err(err) => world.handle_command_error::<Self>(err),
		}
		if let Some(first) = first {
			first.resolve(world);
		}
	}
}

impl ScriptPicture {
	/// Park the first drawing on the build root this declaration was built
	/// under, holding it until the drawing lands, and ask for it at once
	/// outside a build. A build still has to place it, so there the next
	/// [`RecordSync`] pass asks.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		let build_root =
			world.get_resource::<TemplateBuildRoot>().map(|root| **root);
		world.commands().queue(move |world: &mut World| {
			Self::park_first(world, entity, build_root.unwrap_or(entity));
			if build_root.is_none() {
				ScriptCall::request::<Self>(world, entity);
			}
		});
	}

	/// Park the first drawing on `root`.
	fn park_first(world: &mut World, entity: Entity, root: Entity) {
		let Some(picture) = world.get::<Self>(entity) else {
			return;
		};
		let label = format!("<ScriptPicture src=\"{}\">", picture.src);
		let guard =
			TemplatePending::park_on(world, root, PendingKind::Passive, label);
		match world.get_mut::<PictureDraws>(entity) {
			Some(mut draws) => draws.first = Some(guard),
			None => guard.resolve(world),
		}
	}

	/// Whether the content of each tree `entity` is in has landed: until
	/// then its slots are unresolved, so a picture passed to an instance is
	/// not within it yet and its nearest props are another's.
	fn is_placed(world: &mut World, entity: Entity) -> bool {
		world.with_state::<(Query<&ChildOf>, Query<&TemplatePending>), _>(
			|(parents, pending)| {
				core::iter::once(entity)
					.chain(parents.iter_ancestors(entity))
					.filter_map(|ancestor| pending.get(ancestor).ok())
					.all(TemplatePending::structural_empty)
			},
		)
	}

	/// The entity holding the props `entity` draws.
	fn props_entity(world: &mut World, entity: Entity) -> Entity {
		world.with_state::<RecordResolver, _>(|resolver| {
			resolver.entity(entity, &RecordPath::Props)
		})
	}

	/// Point the `<img>`, or the `<a>` of a download, at `url`, spawning it
	/// for the first picture.
	fn show(world: &mut World, entity: Entity, url: String) {
		let (Some(draws), Some(picture)) =
			(world.get::<PictureDraws>(entity), world.get::<Self>(entity))
		else {
			return;
		};
		let picture = picture.clone();
		let attribute = match picture.download.is_empty() {
			true => "src",
			false => "href",
		};
		// each picture a fresh url, so its insert observers see every draw
		let shown = draws.shown.and_then(|shown| {
			world.with_state::<ElementQuery, _>(|elements| {
				elements
					.get(shown)
					.ok()?
					.attribute(attribute)
					.map(|attribute| attribute.entity)
			})
		});
		if let Some(attribute) = shown {
			world.entity_mut(attribute).insert(Value::str(url));
			return;
		}
		let shown = match picture.download.is_empty() {
			true => {
				let alt = picture.alt.to_string();
				world
					.spawn((ChildOf(entity), rsx! { <img src=url alt=alt/> }))
					.id()
			}
			// the declaration's children become the link's content
			false => {
				let content = world
					.get::<Children>(entity)
					.map(|children| children.to_vec())
					.unwrap_or_default();
				let name = picture.download.to_string();
				let link = world
					.spawn((
						ChildOf(entity),
						rsx! { <a href=url download=name/> },
					))
					.id();
				for child in content {
					world.entity_mut(child).insert(ChildOf(link));
				}
				link
			}
		};
		if let Some(mut draws) = world.get_mut::<PictureDraws>(entity) {
			draws.shown = Some(shown);
		}
	}
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use super::*;
	use beet_net::prelude::*;
	use bevy::platform::sync::Arc;
	use core::sync::atomic::AtomicUsize;
	use core::sync::atomic::Ordering;

	/// A resource a drawing may take.
	#[derive(Debug, Clone, Resource, Reflect)]
	#[reflect(Resource)]
	struct Ink {
		color: SmolStr,
	}

	/// A resource no drawing takes.
	#[derive(Debug, Clone, Resource, Reflect)]
	#[reflect(Resource)]
	struct Paper {
		color: SmolStr,
	}

	/// Draws its props' `size` and `stem.height` in the `Ink` color, as
	/// `Draw.whole` the props themselves, or, as `Draw.blank`, nothing.
	const SCRIPT: &str = "const Draw = { svg: (input) => `<svg xmlns=\"http://www.w3.org/2000/svg\" data-size=\"${input.props.size}\" data-height=\"${input.props.stem?.height}\" fill=\"${input.Ink.color}\"/>`, whole: (input) => `<svg xmlns=\"http://www.w3.org/2000/svg\" data-props=\"${input.props}\"/>`, blank: () => '<svg xmlns=\"http://www.w3.org/2000/svg\"/>' };";

	/// A picture under an instance passing `props`, `overrides` assigned over
	/// them, and the number of pictures shown so far.
	struct Harness {
		world: World,
		site: Entity,
		picture: Entity,
		shown: Arc<AtomicUsize>,
	}

	impl Harness {
		async fn new(props: Value, overrides: Map) -> Self {
			let store = BlobStore::temp();
			store
				.insert(&fwd_path!("scripts/draw.js"), SCRIPT)
				.await
				.unwrap();
			let mut world =
				(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin).into_world();
			{
				let registry = world.resource::<AppTypeRegistry>().clone();
				let mut registry = registry.write();
				registry.register::<Ink>();
				registry.register::<Paper>();
			}
			world.insert_resource(Ink {
				color: "red".into(),
			});
			world.insert_resource(Paper {
				color: "white".into(),
			});
			// every `src` written, the first picture's and each redraw's
			let shown = Arc::new(AtomicUsize::new(0));
			let counter = shown.clone();
			world.add_observer(
				move |ev: On<Insert<Value>>, attributes: Query<&Attribute>| {
					if attributes
						.get(ev.entity)
						.is_ok_and(|attribute| attribute.as_str() == "src")
					{
						counter.fetch_add(1, Ordering::SeqCst);
					}
				},
			);
			let site = world.spawn((store, Props(props))).id();
			let picture = world
				.spawn((ChildOf(site), ScriptPicture {
					src: DocPath::parse("scripts/draw.js").unwrap(),
					call: "Draw.svg".into(),
					resources: vec!["Ink".into()],
					overrides,
					alt: "a drawing".into(),
					download: default(),
				}))
				.id();
			let mut harness = Self {
				world,
				site,
				picture,
				shown,
			};
			harness.settle().await;
			harness
		}

		async fn settle(&mut self) {
			AsyncRunner::settle_async_tasks(&mut self.world).await;
		}

		/// The svg the `<img>` shows.
		fn svg(&mut self) -> String {
			let image =
				self.world.get::<PictureDraws>(self.picture).unwrap().shown;
			let src =
				ElementWorldMut::new(self.world.entity_mut(image.unwrap()))
					.attribute("src")
					.unwrap()
					.to_string();
			let bytes = Url::coerce(&src).media_bytes().unwrap();
			bytes.media_type().xpect_eq(MediaType::Svg);
			String::from_utf8(bytes.bytes().to_vec()).unwrap()
		}

		fn shown(&self) -> usize { self.shown.load(Ordering::SeqCst) }

		/// Assign `value` to the props at `path`.
		fn set_prop(&mut self, path: &str, value: impl Into<Value>) {
			self.world
				.get_mut::<Props>(self.site)
				.unwrap()
				.0
				.set_path(&FieldPath::parse(path).into_inner(), value)
				.unwrap();
		}
	}

	#[beet_core::test]
	async fn draws_its_props_as_an_img() {
		let mut harness = Harness::new(value!({ "size": 2 }), default()).await;
		harness
			.svg()
			.xpect_contains("data-size=\"2\"")
			.xpect_contains("fill=\"red\"");
		harness.shown().xpect_eq(1);
		let html = HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut harness.world,
				harness.site,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string();
		html.xpect_contains("<img")
			.xpect_contains("src=\"data:image/svg+xml;base64,")
			.xpect_contains("alt=\"a drawing\"");
	}

	#[beet_core::test]
	async fn a_download_links_its_drawing() {
		let mut harness = Harness::new(value!({ "size": 2 }), default()).await;
		let store = harness
			.world
			.get::<BlobStore>(harness.site)
			.unwrap()
			.clone();
		let site = harness
			.world
			.spawn((store, Props(value!({ "size": 3 })), children![(
				ScriptPicture {
					src: DocPath::parse("scripts/draw.js").unwrap(),
					call: "Draw.svg".into(),
					resources: vec!["Ink".into()],
					overrides: default(),
					alt: default(),
					download: "drawing.svg".into(),
				},
				children![Value::str("Save it")]
			)]))
			.id();
		harness.settle().await;
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut harness.world,
				site,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
			.xpect_contains("<a href=\"data:image/svg+xml;base64,")
			.xpect_contains("download=\"drawing.svg\">Save it</a>")
			.xnot()
			.xpect_contains("<img");
	}

	/// Props that are no map, a scalar or a list design's, are drawn whole.
	#[beet_core::test]
	async fn draws_a_scalar_props_whole() {
		let mut harness = Harness::new(value!({ "size": 2 }), default()).await;
		let store = harness
			.world
			.get::<BlobStore>(harness.site)
			.unwrap()
			.clone();
		let site = harness
			.world
			.spawn((store, Props(Value::Uint(7)), children![ScriptPicture {
				src: DocPath::parse("scripts/draw.js").unwrap(),
				call: "Draw.whole".into(),
				resources: default(),
				overrides: default(),
				alt: "a seven".into(),
				download: default(),
			}]))
			.id();
		harness.settle().await;
		let html = HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut harness.world,
				site,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string();
		let src = html
			.split("src=\"")
			.nth(1)
			.and_then(|rest| rest.split('"').next())
			.unwrap()
			.to_string();
		let bytes = Url::coerce(&src).media_bytes().unwrap();
		String::from_utf8(bytes.bytes().to_vec())
			.unwrap()
			.xpect_contains("data-props=\"7\"");
	}

	#[beet_core::test]
	async fn redraws_a_nested_props_change() {
		let mut harness = Harness::new(
			value!({ "size": 2, "stem": { "height": 0.5 } }),
			default(),
		)
		.await;
		harness.svg().xpect_contains("data-height=\"0.5\"");
		harness.set_prop("stem.height", 0.8);
		harness.settle().await;
		harness.svg().xpect_contains("data-height=\"0.8\"");
		harness.shown().xpect_eq(2);
	}

	/// A sync settle alone, as a tab's paint gate runs, starts the redraw a
	/// props change asks for, the picture arriving until it lands.
	///
	/// REGRESSION: a redraw started only on a frame and marked nothing, so a
	/// tab adopting a shared url painted the published picture first.
	#[beet_core::test]
	async fn a_settle_waits_on_a_redraw() {
		let mut harness = Harness::new(value!({ "size": 2 }), default()).await;
		harness.world.get::<Loading>(harness.picture).xpect_none();
		harness.set_prop("size", 3);
		RecordSync::settle(&mut harness.world);
		harness
			.world
			.get::<Loading>(harness.picture)
			.xpect_eq(Some(&Loading::InFlight));
		harness.settle().await;
		harness.world.get::<Loading>(harness.picture).xpect_none();
		harness.svg().xpect_contains("data-size=\"3\"");
	}

	#[beet_core::test]
	async fn redraws_a_resource_change() {
		let mut harness = Harness::new(value!({ "size": 2 }), default()).await;
		harness.world.insert_resource(Ink {
			color: "green".into(),
		});
		harness.settle().await;
		harness.svg().xpect_contains("fill=\"green\"");
		harness.shown().xpect_eq(2);
	}

	#[beet_core::test]
	async fn an_unconsumed_change_draws_nothing() {
		let mut harness = Harness::new(
			value!({ "size": 2 }),
			Map::new([("size", Value::from(1))]),
		)
		.await;
		harness.svg().xpect_contains("data-size=\"1\"");
		// a resource it does not take
		harness.world.insert_resource(Paper {
			color: "grey".into(),
		});
		// the field its override hides
		harness.set_prop("size", 3);
		harness.settle().await;
		harness.shown().xpect_eq(1);
		// an override is a consumed input
		harness
			.world
			.get_mut::<ScriptPicture>(harness.picture)
			.unwrap()
			.overrides = Map::new([("size", Value::from(4))]);
		harness.settle().await;
		harness.svg().xpect_contains("data-size=\"4\"");
		harness.shown().xpect_eq(2);
	}

	#[beet_core::test]
	async fn a_nested_override_keeps_its_siblings() {
		Harness::new(
			value!({ "size": 2, "stem": { "height": 0.5 } }),
			Map::new([("stem", value!({ "height": 0.9 }))]),
		)
		.await
		.svg()
		.xpect_contains("data-size=\"2\"")
		.xpect_contains("data-height=\"0.9\"");
	}

	#[beet_core::test]
	async fn a_changed_declaration_draws_its_new_call() {
		let mut harness = Harness::new(value!({ "size": 2 }), default()).await;
		harness
			.world
			.get_mut::<ScriptPicture>(harness.picture)
			.unwrap()
			.call = "Draw.blank".into();
		harness.settle().await;
		harness
			.svg()
			.xpect_eq("<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
		harness.shown().xpect_eq(2);
	}

	#[beet_core::test]
	async fn coalesces_a_burst() {
		let mut harness = Harness::new(value!({ "size": 0 }), default()).await;
		// each change asks for a drawing before any lands
		for size in 1..=5 {
			harness.set_prop("size", size);
			ScriptCall::request::<ScriptPicture>(
				&mut harness.world,
				harness.picture,
			);
		}
		harness.settle().await;
		harness.svg().xpect_contains("data-size=\"5\"");
		// the first, the one in flight through the burst, and the newest
		harness.shown().xpect_eq(3);
	}

	/// A graphics terminal rasterises the picture, and again as it redraws.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	async fn a_terminal_rasterizes_each_drawing() {
		use crate::render::charcell::test_host::TestHost;
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("scripts/draw.js"),
				"const Draw = { svg: (input) => `<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"${input.props.size}\" height=\"10\"/>` };",
			)
			.await
			.unwrap();
		let mut host = TestHost::new();
		host.app.install_types::<ScriptPicture>();
		host.app
			.world_mut()
			.entity_mut(host.host)
			.insert(KittyGraphicsSupport { enabled: true });
		host.spawn_content((store, Props(value!({ "size": 10 })), children![
			ScriptPicture {
				src: DocPath::parse("scripts/draw.js").unwrap(),
				call: "Draw.svg".into(),
				resources: default(),
				overrides: default(),
				alt: "a drawing".into(),
				download: default(),
			}
		]));
		// an svg rasterises at 2x
		host.rasterizes_at(20).await.xpect_true();
		host.app
			.world_mut()
			.get_mut::<Props>(host.host)
			.unwrap()
			.0
			.set_path(&FieldPath::parse("size").into_inner(), 30)
			.unwrap();
		host.rasterizes_at(60).await.xpect_true();
	}

	/// A picture taking [`ThemeTones`] draws in the tones its user wears:
	/// its scope's off any surface, and drawn again in the user's once its
	/// page is shown on a surface whose user set a key.
	#[beet_core::test]
	async fn draws_in_its_users_tones() {
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("scripts/tones.js"),
				"const Tones = { svg: (input) => `<svg xmlns=\"http://www.w3.org/2000/svg\" fill=\"${input.ThemeTones.primary[40]}\"/>` };",
			)
			.await
			.unwrap();
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			BsxDefaultsPlugin,
			material::MaterialStylePlugin,
		)
			.into_world();
		let site = world.spawn((store, Props(value!({})))).id();
		let picture = world
			.spawn((ChildOf(site), ScriptPicture {
				src: DocPath::parse("scripts/tones.js").unwrap(),
				call: "Tones.svg".into(),
				resources: vec!["ThemeTones".into()],
				overrides: default(),
				alt: default(),
				download: default(),
			}))
			.id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		let svg = |world: &mut World| {
			let image = world.get::<PictureDraws>(picture).unwrap().shown;
			let src = ElementWorldMut::new(world.entity_mut(image.unwrap()))
				.attribute("src")
				.unwrap()
				.to_string();
			Url::coerce(&src).media_bytes().unwrap().bytes().to_vec()
		};
		let fill = |theme: &Theme| {
			format!(
				"fill=\"{}\"",
				ThemeTones::new(theme)
					.tone(ThemePalette::Primary, 40)
					.to_srgba()
					.to_hex()
			)
		};
		String::from_utf8(svg(&mut world))
			.unwrap()
			.xpect_contains(fill(&Theme::default()));
		let red = Color::srgb_u8(0xff, 0, 0);
		let keys = ThemeKeys {
			primary: Some(red),
			..default()
		}
		.fields(&world.resource::<AppTypeRegistry>().read())
		.unwrap();
		let surface = world.spawn(UserTheme::new(Value::Map(keys))).id();
		world.entity_mut(site).insert(SurfaceRef(surface));
		world.run_schedule(PreUpdate);
		AsyncRunner::settle_async_tasks(&mut world).await;
		String::from_utf8(svg(&mut world))
			.unwrap()
			.xpect_contains(fill(&Theme {
				primary: Some(red),
				..default()
			}));
	}

	#[beet_core::test]
	async fn a_failed_first_drawing_fails_the_build() {
		let mut harness = Harness::new(value!({}), default()).await;
		let picture = harness
			.world
			.spawn((ChildOf(harness.site), ScriptPicture {
				src: DocPath::parse("scripts/missing.js").unwrap(),
				call: "Draw.svg".into(),
				resources: default(),
				overrides: default(),
				alt: default(),
				download: default(),
			}))
			.id();
		harness.settle().await;
		harness.world.get::<TemplateError>(picture).xpect_some();
	}
}
