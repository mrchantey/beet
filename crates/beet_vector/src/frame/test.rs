//! Frames of one fixture compared pixel for pixel against snapshots,
//! `resvg` repeating itself exactly.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::reflect_value_ext;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::style::Fill;
use beet_ui::style::material::MaterialStylePlugin;
use beet_ui::style::material::StyleToken;
use core::time::Duration;

/// A world drawing shapes in the material tones, errors recorded rather than
/// raised.
fn world() -> World {
	let mut world =
		(MinimalPlugins, MaterialStylePlugin::default(), VectorPlugin)
			.into_world();
	RaisedErrors::record(&mut world);
	world
}

/// Declares Fira Sans for the whole world, its file from the workspace
/// assets (`just beet-shared pull`), loaded as a store would load it.
fn declare_face(world: &mut World) {
	let path = "assets/fonts/FiraSans-Bold.ttf";
	let bytes = AbsPath::workspace_root()
		.join(path)
		.xmap(fs_ext::read)
		.unwrap();
	world.spawn((
		FontFace::new("Fira Sans", [path]),
		FontFaceBytes(vec![Arc::new(bytes)]),
	));
}

/// Two beetmania parts in a view: `bottom`, a rounded triangle growing from
/// nothing about its tip, its fill aging from one tone's token to another,
/// and `seed`, a circle at rest in the scheme's `Primary`, each keyed as a
/// document keys it in the scene activated at the returned site.
fn fixture(world: &mut World) -> (Entity, Entity) {
	world.spawn(StyleToken::alias("LogoYoung", "Primary65"));
	world.spawn(StyleToken::alias("LogoOld", "Primary24"));
	let view = world
		.spawn(ShapeView {
			size: Vec2::splat(2.),
			min: None,
		})
		.id();
	let bottom = world
		.spawn((
			PolygonShape {
				vertices: vec![
					Vec2::ZERO,
					Vec2::new(-0.8, -0.2),
					Vec2::new(-0.2, -0.8),
				],
				round: 0.04,
			},
			Transform::from_xyz(0.4, 0.4, 0.).with_scale(Vec3::new(0., 0., 1.)),
			Fill::new(Paint::parse("$token:LogoYoung").unwrap()),
			ChildOf(view),
		))
		.id();
	let seed = world
		.spawn((
			CircleShape { radius: 0.25 },
			Transform::from_xyz(-0.4, -0.4, 0.),
			Fill::new(Paint::parse("$token:Primary").unwrap()),
			ChildOf(view),
		))
		.id();
	let key = |text: &str| EntityKey::parse(text).unwrap();
	let site = world
		.spawn(TransientScene {
			package: PackageKey::parse(
				"did:web:beetmania.beet.org/beetmania#main",
			)
			.unwrap(),
			path: fwd_path!("logo.bsx"),
			cid: Cid::raw(b"logo"),
			keys: TemplateEntityMap::from_pairs([
				(key("view"), view),
				(key("bottom"), bottom),
				(key("seed"), seed),
			]),
		})
		.id();
	(view, site)
}

/// The fixture's run: `bottom` grows over 600ms with `BackOut` while its
/// fill ages from `LogoYoung` to `LogoOld`.
fn timeline(world: &World) -> Timeline {
	let registry = world.resource::<AppTypeRegistry>().read();
	let def_ids = world.resource::<DefIds>();
	let field = |type_id, field: &str| {
		def_ids
			.of(&registry, type_id)
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_place([EntityKey::parse("bottom").unwrap()])
			.with_field(FieldPath::parse(field))
	};
	let scale = field(core::any::TypeId::of::<Transform>(), "scale");
	let paint = field(core::any::TypeId::of::<Fill>(), "paint");
	let token = |name: &str| {
		reflect_value_ext::reflect_to_value(
			&Some(Paint::parse(&format!("$token:{name}")).unwrap()),
			&registry,
		)
		.unwrap()
		.xmap(TimelineValue::Value)
	};
	let span = Duration::from_millis(600);
	let mut timeline = Timeline::default();
	timeline
		.insert_base(scale.clone(), TimelineValue::Value(value!([0., 0., 1.])))
		.insert_base(paint.clone(), token("LogoYoung"))
		.push_change(
			scale,
			Segment::new(
				value!([0., 0., 1.]).into(),
				value!([1., 1., 1.]).into(),
			)
			.lasting(span)
			.eased(EaseFunction::BackOut),
		)
		.unwrap()
		.push_change(
			paint,
			Segment::new(token("LogoYoung"), token("LogoOld")).lasting(span),
		)
		.unwrap();
	timeline
}

/// The fixture's frames, `width` wide in `scheme`.
fn frames(
	world: &mut World,
	width: u32,
	scheme: ColorScheme,
) -> TimelineRenderer {
	let (view, site) = fixture(world);
	let timeline = timeline(world);
	TimelineRenderer::new(view)
		.with_timeline(world, &timeline, site)
		.unwrap()
		.with_fit(RasterFit::Width(width))
		.with_scheme(scheme)
}

#[beet_core::test]
fn draws_each_instant_as_its_snapshot() {
	let mut world = world();
	let frames = frames(&mut world, 240, ColorScheme::Light);
	for (name, millis) in [("start", 0), ("growing", 300), ("end", 600)] {
		frames
			.frame(&mut world, Duration::from_millis(millis))
			.unwrap()
			.xpect_file_snapshot_as(&format!("fixture-{name}"));
	}
	RaisedErrors::take().xpect_empty();
}

/// A frame seeks back as well as forward, the timeline a pure function of
/// time.
#[beet_core::test]
fn seeks_back_to_an_earlier_instant() {
	let mut world = world();
	let frames = frames(&mut world, 120, ColorScheme::Light);
	let growing = frames
		.frame(&mut world, Duration::from_millis(300))
		.unwrap();
	frames
		.frame(&mut world, Duration::from_millis(600))
		.unwrap();
	frames
		.frame(&mut world, Duration::from_millis(300))
		.unwrap()
		.xpect_eq(growing);
}

/// The seed is the scheme's `Primary`, so each scheme draws its own.
#[beet_core::test]
fn draws_in_its_scheme() {
	let at_rest = |scheme| {
		let mut world = world();
		let frames = frames(&mut world, 120, scheme);
		frames
			.frame(&mut world, Duration::from_millis(600))
			.unwrap()
	};
	(at_rest(ColorScheme::Light) != at_rest(ColorScheme::Dark)).xpect_true();
}

/// A sheet at the timeline's boundaries and between, its labels set in the
/// face the world declares.
#[beet_core::test]
fn draws_a_sheet_at_its_boundaries() {
	let mut world = world();
	declare_face(&mut world);
	let frames = frames(&mut world, 120, ColorScheme::Light);
	let times = timeline(&world).boundaries();
	times
		.clone()
		.xpect_eq(vec![Duration::ZERO, Duration::from_millis(600)]);
	let sheet = TimelineFrameSheet::new(
		times.into_iter().chain([Duration::from_millis(300)]),
	)
	.with_columns(2);
	frames
		.sheet(&mut world, &sheet)
		.unwrap()
		.xpect_file_snapshot_as("sheet");
}

/// A sheet's labels are text, so with no face in scope it is refused.
#[beet_core::test]
fn refuses_a_sheet_with_no_face() {
	let mut world = world();
	frames(&mut world, 120, ColorScheme::Light)
		.sheet(&mut world, &TimelineFrameSheet::new([Duration::ZERO]))
		.unwrap_err()
		.to_string()
		.xpect_contains("holds no font");
}

/// A picture with no timeline is drawn as it is, at any instant.
#[beet_core::test]
fn draws_a_picture_with_no_timeline() {
	let mut world = world();
	let (view, _) = fixture(&mut world);
	let frames = TimelineRenderer::new(view).with_fit(RasterFit::Width(120));
	frames
		.frame(&mut world, Duration::from_secs(3))
		.unwrap()
		.xpect_eq(frames.frame(&mut world, Duration::ZERO).unwrap());
}

/// A picture of the word `Beetmania`.
fn text_view(world: &mut World) -> Entity {
	world
		.spawn((
			ShapeView {
				size: Vec2::new(8., 2.),
				min: None,
			},
			children![TextShape {
				text: "Beetmania".into()
			}],
		))
		.id()
}

/// Text needs a face the package declares, never one the machine holds.
#[beet_core::test]
fn refuses_text_with_no_face() {
	let mut world = world();
	let view = text_view(&mut world);
	TimelineRenderer::new(view)
		.frame(&mut world, Duration::ZERO)
		.unwrap_err()
		.to_string()
		.xpect_contains("holds no font");
}

/// Text is drawn in a face its scope declares.
#[beet_core::test]
fn draws_text_in_a_declared_face() {
	let mut world = world();
	declare_face(&mut world);
	let view = text_view(&mut world);
	let frame = TimelineRenderer::new(view)
		.with_fit(RasterFit::Width(160))
		.frame(&mut world, Duration::ZERO)
		.unwrap();
	(0..frame.height())
		.flat_map(|y| (0..frame.width()).map(move |x| (x, y)))
		.any(|(x, y)| frame.pixel(x, y)[3] > 0)
		.xpect_true();
}

/// A request accepting `image/png` of the fixture.
fn png_request(params: &[(&str, &str)]) -> RequestParts {
	params
		.iter()
		.fold(
			Request::get("/logo")
				.with_header::<header::Accept>(vec![MediaType::Png]),
			|request, (key, value)| request.with_param(key, value),
		)
		.parts()
		.clone()
}

/// `image/png` answers the tree's picture, one frame or a sheet.
#[beet_core::test]
fn answers_image_png() {
	let mut world = world();
	declare_face(&mut world);
	let (view, _) = fixture(&mut world);
	let root = world.spawn_empty().add_child(view).id();
	let png = DocRenderers::render(
		&mut world,
		root,
		&png_request(&[("width", "120")]),
	)
	.unwrap();
	png.media_type().xpect_eq(MediaType::Png);
	Raster::from_png(png.bytes()).unwrap().xpect_eq(
		TimelineRenderer::new(view)
			.with_fit(RasterFit::Width(120))
			.frame(&mut world, Duration::ZERO)
			.unwrap(),
	);
	let sheet = DocRenderers::render(
		&mut world,
		root,
		&png_request(&[("time", "0s"), ("time", "1s"), ("width", "60")]),
	)
	.unwrap();
	let sheet = Raster::from_png(sheet.bytes()).unwrap();
	let gap = TimelineFrameSheet::GAP;
	sheet.width().xpect_eq(gap + 2 * (60 + gap));
}

/// A tree with no picture refuses `image/png` with `406`.
#[beet_core::test]
fn refuses_image_png_with_no_picture() {
	let mut world = world();
	let root = world.spawn(Element::new("p")).id();
	DocRenderers::render(&mut world, root, &png_request(&[]))
		.unwrap_err()
		.xmap(HttpError::from)
		.status_code
		.xpect_eq(StatusCode::NOT_ACCEPTABLE);
}
