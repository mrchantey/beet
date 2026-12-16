//! `<ScriptPicture/>`: a drawing of a document's props, redrawn as they
//! change.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::change_detection::ComponentTicks;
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
/// what its [`Instance`] passed, with each of `overrides` assigned over them
/// by field path, so a comparison picture overrides one field of the same
/// value and never needs a second drawing: `overrides={gap: 0}`. Each of
/// `resources` is handed beside `props` by name, read from the picture's
/// scope ([`ReflectName::read_scoped`]), so a picture under a themed subtree
/// draws in that subtree's tones.
///
/// The picture is a `data:` url, which the web shows as any image and a
/// graphics terminal rasterises through its kitty path. The first drawing is
/// part of the build, holding [`Ready`] until it lands, so a served page
/// carries the picture. After that a change to a consumed input (the props,
/// a named resource, this declaration) redraws it, and a change leaving the
/// input as it was draws nothing. Drawings never pile up: at most one is in
/// flight and one queued behind it, the queued one the newest input.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
#[require(PictureDraws)]
#[component(on_add = ScriptPicture::on_add)]
pub struct ScriptPicture {
	/// The drawing script, a file of the package.
	pub src: DocPath,
	/// The function the script draws with, ie `BeetLogo.svg`.
	pub call: SmolStr,
	/// The resources the script is handed, each by a short or full type path.
	#[reflect(default)]
	pub resources: Vec<ReflectName>,
	/// Values assigned over the props by dotted field path, ie `stem.height`.
	#[reflect(default)]
	pub overrides: Map,
	/// The picture's alternative text.
	#[reflect(default)]
	pub alt: SmolStr,
}

/// What a [`ScriptPicture`] has drawn and is drawing.
#[derive(Debug, Default, Component)]
struct PictureDraws {
	/// The newest input asked for, drawn, in flight or queued, `None` until
	/// the first drawing is asked for. An input equal to it draws nothing.
	latest: Option<Value>,
	/// One drawing in flight, and whether another was asked for meanwhile,
	/// drawn from [`latest`](Self::latest) once it lands.
	drawing: CoalescingTrigger,
	/// The script last read.
	script: Option<ReadScript>,
	/// The `<img>` showing the picture, once one has landed.
	image: Option<Entity>,
}

/// A drawing script as read for a declaration's `src` and `call`.
#[derive(Debug, Clone)]
struct ReadScript {
	src: DocPath,
	call: SmolStr,
	script: DrawingScript,
}

impl ReadScript {
	/// Whether this is the script `picture` draws with.
	fn draws(&self, picture: &ScriptPicture) -> bool {
		self.src == picture.src && self.call == picture.call
	}
}

/// Registers the picture and its redraws, served at the async sync point
/// its drawings land at.
impl TypeInstaller for ScriptPicture {
	fn install(app: &mut App) {
		app.install_types::<AsyncPlugin>()
			.register_type::<Self>()
			.add_systems(
				Update,
				redraw_pictures.run_if(any_with_component::<Self>),
			);
	}
}

impl ScriptPicture {
	/// Ask for the first drawing, holding the build root this declaration
	/// was built under until it lands.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		let root = world
			.get_resource::<TemplateBuildRoot>()
			.map(|root| **root)
			.unwrap_or(entity);
		world.commands().queue(move |world: &mut World| {
			Self::first_draw(world, entity, root)
		});
	}

	/// Park the first drawing on `root` and start it.
	fn first_draw(world: &mut World, entity: Entity, root: Entity) {
		let Some(picture) = world.get::<Self>(entity) else {
			return;
		};
		let guard = TemplatePending::park_on(
			world,
			root,
			PendingKind::Passive,
			format!("<ScriptPicture src=\"{}\">", picture.src),
		);
		match Self::input(world, entity) {
			Ok(input) => {
				if let Some(mut draws) = world.get_mut::<PictureDraws>(entity) {
					draws.latest = Some(input.clone());
					draws.drawing.start();
				}
				Self::start(world, entity, input, Some(guard));
			}
			Err(err) => {
				world.entity_mut(entity).insert(TemplateError::new(err));
				guard.resolve(world);
			}
		}
	}

	/// Draw again if the input changed since the newest asked for, queueing
	/// behind a drawing in flight.
	fn request(world: &mut World, entity: Entity) {
		let input = match Self::input(world, entity) {
			Ok(input) => input,
			Err(err) => {
				world.handle_command_error::<Self>(err);
				return;
			}
		};
		let Some(mut draws) = world.get_mut::<PictureDraws>(entity) else {
			return;
		};
		if draws.latest.as_ref() == Some(&input) {
			return;
		}
		draws.latest = Some(input.clone());
		if draws.drawing.start() {
			Self::start(world, entity, input, None);
		}
	}

	/// The input `entity` draws now: its props with the overrides assigned,
	/// and each resource beside them.
	fn input(world: &mut World, entity: Entity) -> Result<Value> {
		let picture = world
			.get::<Self>(entity)
			.cloned()
			.ok_or_else(|| bevyhow!("the picture {entity:?} is gone"))?;
		let instance = Self::props_entity(world, entity);
		let mut props = world
			.get::<Props>(instance)
			.map(|props| props.0.clone())
			.unwrap_or_else(|| Value::Map(default()));
		for (path, value) in picture.overrides.iter() {
			props.set_path(
				&FieldPath::parse(path).into_inner(),
				value.clone(),
			)?;
		}
		let resources = picture
			.resources
			.iter()
			.map(|name| {
				(name.clone(), Self::resource(world, entity, name)?).xok()
			})
			.collect::<Result<Vec<_>>>()?;
		// an `<img>` reads no variable of the page, so its colors are literal
		DrawingScript::input(props, DrawingFills::Literal, resources)
	}

	/// The resource `name` names for `entity`, read from its scope, but for
	/// [`ThemeTones`], which are its user's ([`UserTonesQuery`]), so a
	/// picture on a session's surface draws in the colors that session
	/// sees.
	fn resource(
		world: &mut World,
		entity: Entity,
		name: &ReflectName,
	) -> Result<Value> {
		if !Self::names_tones(world, name) {
			return name.read_scoped(world, entity);
		}
		let tones = world.with_state::<UserTonesQuery, _>(|user| {
			user.tones(entity).cloned()
		});
		let Some(tones) = tones else {
			return Value::Null.xok();
		};
		let registry = world.resource::<AppTypeRegistry>().read();
		reflect_value_ext::reflect_to_value(&tones, &registry)
			.ok_or_else(|| bevyhow!("`{name}` does not serialize"))
	}

	/// Whether `name` names [`ThemeTones`].
	fn names_tones(world: &World, name: &ReflectName) -> bool {
		name.carried_registration(&world.resource::<AppTypeRegistry>().read())
			.is_some_and(|registration| {
				registration.type_id() == core::any::TypeId::of::<ThemeTones>()
			})
	}

	/// The entity holding the props `entity` draws.
	fn props_entity(world: &mut World, entity: Entity) -> Entity {
		world.with_state::<RecordResolver, _>(|resolver| {
			resolver.entity(entity, &RecordPath::Props)
		})
	}

	/// Draw `input` off a task of `entity`, landing it when done.
	fn start(
		world: &mut World,
		entity: Entity,
		input: Value,
		guard: Option<PendingGuard>,
	) {
		let Some(picture) = world.get::<Self>(entity).cloned() else {
			return;
		};
		let script = world
			.get::<PictureDraws>(entity)
			.and_then(|draws| draws.script.clone())
			.filter(|script| script.draws(&picture));
		world.entity_mut(entity).run_async_local(
			async move |entity: AsyncEntity| {
				let drawn = Self::draw(&entity, picture, script, input).await;
				let id = entity.id();
				entity
					.world()
					.with(move |world: &mut World| {
						Self::land(world, id, drawn, guard)
					})
					.await;
			},
		);
	}

	/// The script, read through the package unless already read, and the
	/// picture it draws of `input` as a `data:` url.
	async fn draw(
		entity: &AsyncEntity,
		picture: ScriptPicture,
		script: Option<ReadScript>,
		input: Value,
	) -> Result<(ReadScript, String)> {
		let script = match script {
			Some(script) => script,
			None => {
				let src = picture.src.clone();
				let source = entity
					.with_state::<PackageFilesQuery, Result<Blob>>(
						move |entity, packages| packages.resolve(entity, &src),
					)
					.await??
					.get()
					.await?;
				ReadScript {
					script: DrawingScript::new(
						str::from_utf8(&source)?,
						picture.call.clone(),
					),
					src: picture.src,
					call: picture.call,
				}
			}
		};
		let svg = script
			.script
			.draw(input, entity.world().clone())
			.await?
			.into_text()?;
		let url = Url::from_media_bytes(&MediaBytes::new(
			MediaType::Svg,
			svg.into_bytes(),
		));
		(script, url.to_string()).xok()
	}

	/// Show what landed, resolve the first drawing's hold on the build, and
	/// start the drawing queued behind it.
	fn land(
		world: &mut World,
		entity: Entity,
		drawn: Result<(ReadScript, String)>,
		guard: Option<PendingGuard>,
	) {
		let queued = world.get::<PictureDraws>(entity).and_then(|draws| {
			let queued = draws
				.drawing
				.finish()
				.then(|| draws.latest.clone())
				.flatten();
			if queued.is_none() {
				// asked for with no input left to draw: release it
				draws.drawing.finish();
			}
			queued
		});
		match drawn {
			Ok((script, url)) => {
				if let Some(mut draws) = world.get_mut::<PictureDraws>(entity) {
					draws.script = Some(script);
				}
				Self::show(world, entity, url);
			}
			// a failed first drawing is a failed build
			Err(err) if guard.is_some() => {
				if let Ok(mut entity) = world.get_entity_mut(entity) {
					entity.insert(TemplateError::new(err));
				}
			}
			Err(err) => world.handle_command_error::<Self>(err),
		}
		if let Some(guard) = guard {
			guard.resolve(world);
		}
		if let Some(input) = queued {
			Self::start(world, entity, input, None);
		}
	}

	/// Point the `<img>` at `url`, spawning it for the first picture.
	fn show(world: &mut World, entity: Entity, url: String) {
		let Some(draws) = world.get::<PictureDraws>(entity) else {
			return;
		};
		// each picture a fresh `src`, so its insert observers see every draw
		let src = draws.image.and_then(|image| {
			world.with_state::<ElementQuery, _>(|elements| {
				elements
					.get(image)
					.ok()?
					.attribute("src")
					.map(|src| src.entity)
			})
		});
		match src {
			Some(src) => {
				world.entity_mut(src).insert(Value::str(url));
			}
			None => {
				let alt = world
					.get::<Self>(entity)
					.map(|picture| picture.alt.to_string())
					.unwrap_or_default();
				let image = world
					.spawn((ChildOf(entity), rsx! { <img src=url alt=alt/> }))
					.id();
				if let Some(mut draws) = world.get_mut::<PictureDraws>(entity) {
					draws.image = Some(image);
				}
			}
		}
	}

	/// Whether an input of `entity` changed between `last_run` and
	/// `this_run`: the declaration, its props or a resource it names. A
	/// changed declaration draws again whatever its input, since its script
	/// may be another, while its addition is the first drawing's, asked for
	/// by its hook.
	fn input_changed(
		world: &mut World,
		entity: Entity,
		last_run: Tick,
		this_run: Tick,
	) -> bool {
		let changed = |ticks: Option<ComponentTicks>| {
			ticks.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
		};
		let declaration = world.entity(entity).get_change_ticks::<Self>();
		if changed(declaration)
			&& !declaration
				.is_some_and(|ticks| ticks.is_added(last_run, this_run))
		{
			if let Some(mut draws) = world.get_mut::<PictureDraws>(entity) {
				draws.latest = None;
			}
			return true;
		}
		let instance = Self::props_entity(world, entity);
		if changed(world.entity(instance).get_change_ticks::<Props>()) {
			return true;
		}
		let resources = world
			.get::<Self>(entity)
			.map(|picture| picture.resources.clone())
			.unwrap_or_default();
		resources
			.iter()
			.any(|name| changed(name.scoped_change_ticks(world, entity)))
			|| resources.iter().any(|name| Self::names_tones(world, name))
				&& UserTonesQuery::changed(world, entity, last_run, this_run)
	}
}

/// Redraw each picture an input of which changed since the last run, once
/// its first drawing was asked for.
fn redraw_pictures(world: &mut World, mut last_run: Local<Tick>) {
	let this_run = world.change_tick();
	let last = core::mem::replace(&mut *last_run, this_run);
	let pictures = world
		.query::<(Entity, &PictureDraws)>()
		.iter(world)
		.filter(|(_, draws)| draws.latest.is_some())
		.map(|(entity, _)| entity)
		.collect::<Vec<_>>();
	for entity in pictures {
		if ScriptPicture::input_changed(world, entity, last, this_run) {
			ScriptPicture::request(world, entity);
		}
	}
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use super::*;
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

	/// Draws its props' `size` and `stem.height` in the `Ink` color, or, as
	/// `Draw.blank`, nothing.
	const SCRIPT: &str = "const Draw = { svg: (input) => `<svg xmlns=\"http://www.w3.org/2000/svg\" data-size=\"${input.props.size}\" data-height=\"${input.props.stem?.height}\" fill=\"${input.Ink.color}\"/>`, blank: () => '<svg xmlns=\"http://www.w3.org/2000/svg\"/>' };";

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
				self.world.get::<PictureDraws>(self.picture).unwrap().image;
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
			ScriptPicture::request(&mut harness.world, harness.picture);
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
			}))
			.id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		let svg = |world: &mut World| {
			let image = world.get::<PictureDraws>(picture).unwrap().image;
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
			}))
			.id();
		harness.settle().await;
		harness.world.get::<TemplateError>(picture).xpect_some();
	}
}
