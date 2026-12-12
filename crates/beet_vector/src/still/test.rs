//! Stills of one fixture compared pixel for pixel against snapshots, `resvg`
//! repeating itself exactly.
use crate::prelude::*;
use beet_core::prelude::reflect_value_ext;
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

/// Two beetmania parts in a view: `bottom`, a rounded triangle growing from
/// nothing about its tip, its fill aging from one tone's token to another,
/// and `seed`, a circle at rest in the scheme's `Primary`, each keyed as a
/// document keys it.
fn fixture(world: &mut World) -> (Entity, TemplateEntityMap) {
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
	(
		view,
		TemplateEntityMap::from_pairs([
			(key("view"), view),
			(key("bottom"), bottom),
			(key("seed"), seed),
		]),
	)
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

/// The fixture's stills, `width` wide in `scheme`.
fn stills(world: &mut World, width: u32, scheme: ColorScheme) -> StillRenderer {
	let (view, keys) = fixture(world);
	let timeline = timeline(world);
	StillRenderer::new(view)
		.with_timeline(world, &timeline, keys)
		.unwrap()
		.with_frame(RasterFrame::Width(width))
		.with_scheme(scheme)
}

#[beet_core::test]
fn draws_each_instant_as_its_snapshot() {
	let mut world = world();
	let stills = stills(&mut world, 240, ColorScheme::Light);
	for (name, millis) in [("start", 0), ("growing", 300), ("end", 600)] {
		stills
			.still(&mut world, Duration::from_millis(millis))
			.unwrap()
			.xpect_file_snapshot_as(&format!("fixture-{name}"));
	}
	RaisedErrors::take().xpect_empty();
}

/// A still seeks back as well as forward, the timeline a pure function of
/// time.
#[beet_core::test]
fn seeks_back_to_an_earlier_instant() {
	let mut world = world();
	let stills = stills(&mut world, 120, ColorScheme::Light);
	let growing = stills
		.still(&mut world, Duration::from_millis(300))
		.unwrap();
	stills
		.still(&mut world, Duration::from_millis(600))
		.unwrap();
	stills
		.still(&mut world, Duration::from_millis(300))
		.unwrap()
		.xpect_eq(growing);
}

/// The seed is the scheme's `Primary`, so each scheme draws its own.
#[beet_core::test]
fn draws_in_its_scheme() {
	let at_rest = |scheme| {
		let mut world = world();
		let stills = stills(&mut world, 120, scheme);
		stills
			.still(&mut world, Duration::from_millis(600))
			.unwrap()
	};
	(at_rest(ColorScheme::Light) != at_rest(ColorScheme::Dark)).xpect_true();
}

#[beet_core::test]
fn draws_a_storyboard_at_its_boundaries() {
	let mut world = world();
	let stills = stills(&mut world, 120, ColorScheme::Light);
	let times = timeline(&world).boundaries();
	times
		.clone()
		.xpect_eq(vec![Duration::ZERO, Duration::from_millis(600)]);
	Storyboard::new(times.into_iter().chain([Duration::from_millis(300)]))
		.with_columns(2)
		.render(&mut world, &stills)
		.unwrap()
		.xpect_file_snapshot_as("storyboard");
}

/// A picture with no timeline is drawn as it is, at any instant.
#[beet_core::test]
fn draws_a_picture_with_no_timeline() {
	let mut world = world();
	let (view, _) = fixture(&mut world);
	let stills = StillRenderer::new(view).with_frame(RasterFrame::Width(120));
	stills
		.still(&mut world, Duration::from_secs(3))
		.unwrap()
		.xpect_eq(stills.still(&mut world, Duration::ZERO).unwrap());
}

/// Text needs a font of the package's, never the machine's.
#[beet_core::test]
fn refuses_text_with_no_font() {
	let mut world = world();
	let view = world
		.spawn((ShapeView::default(), children![TextShape {
			text: "Beetmania".into()
		}]))
		.id();
	StillRenderer::new(view)
		.still(&mut world, Duration::ZERO)
		.unwrap_err()
		.to_string()
		.xpect_contains("holds no font");
}
