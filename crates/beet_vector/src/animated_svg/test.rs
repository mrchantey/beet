//! Animated svgs of one beetmania fixture, each timeline written as SMIL and
//! its still end drawn as the sampler's.
use super::*;
use crate::prelude::*;
use beet_core::prelude::reflect_value_ext;
use beet_scene::prelude::*;
use beet_ui::style::Fill;
use beet_ui::style::material::MaterialStylePlugin;
use core::any::TypeId;
use core::time::Duration;

pub(super) fn millis(millis: u64) -> Duration { Duration::from_millis(millis) }

/// A world drawing shapes in the material tones, its attributes
/// registered as a runtime's are, errors recorded rather than raised.
pub(super) fn world() -> World {
	let mut world = (
		MinimalPlugins,
		TemplatePlugin,
		MaterialStylePlugin::default(),
		VectorPlugin,
	)
		.into_world();
	RaisedErrors::record(&mut world);
	world
}

/// Two beetmania parts in a view: `bottom`, a rounded triangle at no scale
/// about its tip, and `seed`, a red circle, beside `nest`, an empty group.
pub(super) fn fixture(world: &mut World) -> (Entity, Entity) {
	picture(world, |world, view| {
		vec![
			part(
				world,
				view,
				"bottom",
				(
					PolygonShape {
						vertices: vec![
							Vec2::ZERO,
							Vec2::new(-0.8, -0.2),
							Vec2::new(-0.2, -0.8),
						],
						round: 0.04,
					},
					Transform::from_xyz(0.4, 0.4, 0.)
						.with_scale(Vec3::new(0., 0., 1.)),
					Fill::new(Paint::parse("#2e7d32").unwrap()),
				),
			),
			part(
				world,
				view,
				"seed",
				(
					CircleShape { radius: 0.25 },
					Transform::from_xyz(-0.4, -0.4, 0.),
					Fill::new(Paint::parse("#ff0000").unwrap()),
				),
			),
			part(
				world,
				view,
				"nest",
				(GroupShape, Transform::from_xyz(0.5, -0.5, 0.)),
			),
		]
	})
}

/// A two unit square view holding what `parts` spawns in it, each part
/// keyed as a document keys it in the scene activated at the returned site,
/// answering the view and the site.
pub(super) fn picture(
	world: &mut World,
	parts: impl FnOnce(&mut World, Entity) -> Vec<(String, Entity)>,
) -> (Entity, Entity) {
	let view = world
		.spawn(ShapeView {
			size: Vec2::splat(2.),
			min: None,
		})
		.id();
	let parts = parts(world, view);
	let key = |text: &str| EntityKey::parse(text).unwrap();
	let site = TransientScene::hold(
		world,
		PackageKey::parse("did:web:beetmania.beet.org/beetmania#main").unwrap(),
		fwd_path!("logo.bsx"),
		[(key("view"), view)]
			.into_iter()
			.chain(parts.iter().map(|(name, entity)| (key(name), *entity))),
	)
	.unwrap();
	(view, site)
}

/// `bundle` spawned in `view` as the part `name`.
pub(super) fn part(
	world: &mut World,
	view: Entity,
	name: impl Into<String>,
	bundle: impl Bundle,
) -> (String, Entity) {
	(name.into(), world.spawn((bundle, ChildOf(view))).id())
}

/// The address of `field` of the component `T` on `place`.
pub(super) fn field<T: 'static>(
	world: &World,
	place: &str,
	field: &str,
) -> SceneAddress {
	let registry = world.resource::<AppTypeRegistry>().read();
	world
		.resource::<DefIds>()
		.of(&registry, TypeId::of::<T>())
		.unwrap()
		.xmap(SceneAddress::of_component)
		.with_place([EntityKey::parse(place).unwrap()])
		.with_field(FieldPath::parse(field))
}

/// `value` in its stored form.
pub(super) fn stored(world: &World, value: &dyn PartialReflect) -> Value {
	let registry = world.resource::<AppTypeRegistry>().read();
	reflect_value_ext::reflect_to_value(value, &registry).unwrap()
}

/// `paint` in its stored form, as a [`Fill`] holds it.
pub(super) fn paint(world: &World, paint: &str) -> Value {
	stored(world, &Some(Paint::parse(paint).unwrap()))
}

/// The fixture's place `place` alone.
pub(super) fn place(place: &str) -> SceneAddress {
	SceneAddress::of_place([EntityKey::parse(place).unwrap()])
}

/// An entity body of `components`, each in its stored form.
pub(super) fn body(
	world: &World,
	components: &[&dyn PartialReflect],
) -> EntityBody {
	let registry = world.resource::<AppTypeRegistry>().read();
	let def_ids = world.resource::<DefIds>();
	let mut body = EntityBody::default();
	for component in components {
		let type_id = component.get_represented_type_info().unwrap().type_id();
		let def = def_ids.of(&registry, type_id).unwrap();
		let value =
			reflect_value_ext::reflect_to_value(*component, &registry).unwrap();
		body.insert(def.as_str(), value);
	}
	body
}

/// `timeline` played by the fixture, its animated svg's tree, `world` left
/// showing its end.
fn animate(
	world: &mut World,
	timeline: impl FnOnce(&World) -> Timeline,
) -> Result<SvgElement> {
	let (view, site) = fixture(world);
	let baked = baked(world, timeline, site);
	AnimatedSvg::new(view)
		.with_timeline(world, &baked, site)?
		.element(world)
}

/// `timeline` baked for the scene at `site`.
pub(super) fn baked(
	world: &mut World,
	timeline: impl FnOnce(&World) -> Timeline,
	site: Entity,
) -> BakedTimeline {
	let timeline = timeline(world);
	BakedTimeline::new(timeline, TimelineSampler::bodies(world, site).unwrap())
}

/// The fixture's run: `bottom` grows over 600ms with `BackOut` while the
/// seed's fill eases from red to blue.
fn grow(world: &World) -> Timeline {
	let mut timeline = Timeline::default();
	timeline
		.push_ease(
			field::<Transform>(world, "bottom", "scale"),
			Segment::new(value!([0., 0., 1.]), value!([1., 1., 1.]))
				.lasting(millis(600))
				.eased(EaseFunction::BackOut),
		)
		.push_ease(
			field::<Fill>(world, "seed", "paint"),
			Segment::new(paint(world, "#ff0000"), paint(world, "#0000ff"))
				.lasting(millis(600)),
		);
	timeline
}

/// Every element tagged `tag` in `element`, depth first.
fn tagged<'a>(element: &'a SvgElement, tag: &str) -> Vec<&'a SvgElement> {
	let mut found = Vec::new();
	if element.tag == tag {
		found.push(element);
	}
	for child in &element.children {
		if let SvgNode::Element(child) = child {
			found.extend(tagged(child, tag));
		}
	}
	found
}

#[beet_core::test]
fn writes_smil_numbers() {
	SmilNumber::of(0.5).xpect_eq(".5");
	SmilNumber::of(-0.25).xpect_eq("-.25");
	SmilNumber::of(1. / 3.).xpect_eq(".3333");
	SmilNumber::of(-0.00001).xpect_eq("0");
	SmilNumber::of(2.).xpect_eq("2");
	SmilNumber::scale(Vec2::splat(1.5)).xpect_eq("1.5");
	SmilNumber::scale(Vec2::new(1., 2.)).xpect_eq("1 2");
	SmilNumber::seconds(Duration::from_micros(1_234_567)).xpect_eq("1.235");
	SmilNumber::seconds(millis(600)).xpect_eq(".6");
	SmilNumber::key_time(1. / 3., millis(600)).xpect_eq(".3333");
	SmilNumber::key_time(1. / 3., Duration::from_secs(60)).xpect_eq(".333333");
}

/// A picture with no timeline is written as it is, with no animation.
#[beet_core::test]
fn writes_a_still_picture() {
	let mut world = world();
	let (view, _) = fixture(&mut world);
	AnimatedSvg::new(view)
		.write(&mut world)
		.unwrap()
		.xpect_contains(r##"fill="#FF0000""##)
		.xnot()
		.xpect_contains("<animate")
		.xnot()
		.xpect_contains("<style")
		.xpect_snapshot();
}

/// The fixture's run as SMIL: one animation per ease, its start written.
#[beet_core::test]
fn writes_each_ease_as_an_animation() {
	let mut world = world();
	let svg = animate(&mut world, grow).unwrap();
	let scale = tagged(&svg, "animateTransform")
		.into_iter()
		.find(|element| element.attribute("type") == Some("scale"))
		.unwrap();
	scale.attribute("begin").xpect_eq(Some("0"));
	scale.attribute("dur").xpect_eq(Some(".6"));
	scale.attribute("calcMode").xpect_eq(Some("spline"));
	scale.attribute("values").unwrap().xpect_starts_with("0;");
	let fill = tagged(&svg, "animate")
		.into_iter()
		.find(|element| element.attribute("attributeName") == Some("fill"))
		.unwrap();
	fill.attribute("values").xpect_eq(Some("#FF0000;#0000FF"));
	fill.attribute("fill").xpect_eq(Some("freeze"));
	svg.write().xpect_snapshot();
}

/// The still end, which reduced motion and a rasterizer show, draws as the
/// sampler's last frame.
#[beet_core::test]
fn draws_its_still_end_as_the_last_frame() {
	let mut world = world();
	let (view, site) = fixture(&mut world);
	let baked = baked(&mut world, grow, site);
	let svg = AnimatedSvg::new(view)
		.with_timeline(&world, &baked, site)
		.unwrap()
		.write(&mut world)
		.unwrap();
	let fit = RasterFit::Width(240);
	SvgRasterizer::default()
		.parse(&svg)
		.unwrap()
		.render(fit)
		.unwrap()
		.xpect_agrees_with(
			&TimelineRenderer::new(view)
				.with_timeline(&world, &baked, site)
				.unwrap()
				.with_fit(fit)
				.frame(&mut world, millis(600))
				.unwrap(),
		);
}

/// An ease between two theme tones is refused, naming its address.
#[beet_core::test]
fn refuses_an_ease_between_tones() {
	let mut world = world();
	animate(&mut world, |world| {
		let mut timeline = Timeline::default();
		timeline.push_ease(
			field::<Fill>(world, "seed", "paint"),
			Segment::new(
				paint(world, "$token:Primary"),
				paint(world, "$token:Secondary"),
			)
			.lasting(millis(600)),
		);
		timeline
	})
	.unwrap_err()
	.to_string()
	.xpect_contains("theme tones");
}

/// A set is a `<set>` at its time, an inserted element is hidden until its
/// time, a removed one shown until its time, and a moved one is two, each
/// shown for its time.
#[beet_core::test]
fn writes_a_set_and_each_structural_edit() {
	let mut world = world();
	let svg = animate(&mut world, |world| {
		let mut timeline = Timeline::default();
		timeline
			.push(millis(100), TimelineEdit::Patch {
				target: place("view/+3lf2a7kq3xc2a"),
				op: PatchOp::Insert {
					after: Some(EntityKey::parse("seed").unwrap()),
					components: body(world, &[
						&CircleShape { radius: 0.1 },
						&Transform::from_xyz(0.5, 0.5, 0.),
						&Fill::new(Paint::parse("#00ff00").unwrap()),
					]),
				},
			})
			.push(millis(200), TimelineEdit::Patch {
				target: field::<Fill>(world, "seed", "paint"),
				op: PatchOp::Set(paint(world, "#0000ff")),
			})
			.push(millis(400), TimelineEdit::Patch {
				target: place("bottom"),
				op: PatchOp::Remove,
			})
			.push(millis(500), TimelineEdit::Patch {
				target: place("seed"),
				op: PatchOp::Move {
					parent: Some(EntityKey::parse("nest").unwrap()),
					after: None,
				},
			});
		timeline
	})
	.unwrap();
	let sets = tagged(&svg, "set");
	sets.iter()
		.any(|set| {
			set.attribute("attributeName") == Some("fill")
				&& set.attribute("to") == Some("#0000FF")
				&& set.attribute("begin") == Some(".2")
		})
		.xpect_true();
	sets.iter()
		.any(|set| {
			set.attribute("attributeName") == Some("display")
				&& set.attribute("to") == Some("none")
				&& set.attribute("begin") == Some(".4")
		})
		.xpect_true();
	svg.write().xpect_snapshot();
}

/// An attribute eased is an `<animate>` of it, and the picture's frames
/// write it once.
#[beet_core::test]
fn eases_an_attribute() {
	let mut world = world();
	let (view, site) = fixture(&mut world);
	let baked = baked(
		&mut world,
		|_| {
			let mut timeline = Timeline::default();
			timeline.push_ease(
				SceneAddress::of_attribute("opacity")
					.with_place([EntityKey::parse("seed").unwrap()]),
				Segment::new(value!(1.), value!(0.2))
					.starting(millis(100))
					.lasting(millis(600)),
			);
			timeline
		},
		site,
	);
	let svg = AnimatedSvg::new(view)
		.with_timeline(&world, &baked, site)
		.unwrap()
		.element(&mut world)
		.unwrap();
	let opacity = tagged(&svg, "animate")[0];
	opacity.attribute("attributeName").xpect_eq(Some("opacity"));
	opacity.attribute("values").xpect_eq(Some("1;0.2"));
	let frames = TimelineRenderer::new(view)
		.with_timeline(&world, &baked, site)
		.unwrap();
	for time in [0, 100, 400, 700, 0] {
		frames.frame(&mut world, millis(time)).unwrap();
	}
}

/// A text that steps is one element per text, each shown for its time.
#[beet_core::test]
fn writes_each_text_as_its_own_element() {
	let mut world = world();
	let caption = "view/+3lf2a7kq3xc2a";
	let svg = animate(&mut world, |world| {
		let text = |text: &str| TimelineEdit::Patch {
			target: field::<TextShape>(world, caption, "text"),
			op: PatchOp::Set(Value::str(text)),
		};
		let mut timeline = Timeline::default();
		timeline
			.push(millis(100), TimelineEdit::Patch {
				target: place(caption),
				op: PatchOp::Insert {
					after: None,
					components: body(world, &[&TextShape {
						text: "sow".into(),
					}]),
				},
			})
			.push(millis(300), text("grow"))
			.push(millis(500), text("reap"));
		timeline
	})
	.unwrap();
	let [motion, still] = tagged(&svg, "g")
		.into_iter()
		.filter(|group| group.attribute("class").is_some())
		.collect::<Vec<_>>()
		.try_into()
		.unwrap();
	tagged(motion, "text")
		.into_iter()
		.map(|text| {
			let shown = tagged(text, "set")
				.into_iter()
				.map(|set| {
					format!(
						"{}@{}",
						set.attribute("to").unwrap(),
						set.attribute("begin").unwrap()
					)
				})
				.collect::<Vec<_>>()
				.join(" ");
			let written = text
				.children
				.iter()
				.filter_map(|child| match child {
					SvgNode::Text(text) => Some(text.as_str()),
					SvgNode::Element(_) => None,
				})
				.collect::<String>();
			format!("{written} {shown}")
		})
		.collect::<Vec<_>>()
		.join("\n")
		.xpect_eq(
			"sow inline@.1 none@.3\ngrow inline@.3 none@.5\nreap inline@.5",
		);
	tagged(still, "text")[0]
		.children
		.xpect_eq(vec![SvgNode::Text("reap".into())]);
}

/// A turn off Z is read densely, as a turn, a skew and a scale.
#[beet_core::test]
fn reads_a_turn_off_z_densely() {
	let mut world = world();
	let svg = animate(&mut world, |world| {
		let mut timeline = Timeline::default();
		timeline.push_ease(
			field::<Transform>(world, "seed", "rotation"),
			Segment::new(
				stored(world, &Quat::IDENTITY),
				stored(world, &Quat::from_rotation_x(1.)),
			)
			.lasting(millis(160)),
		);
		timeline
	})
	.unwrap();
	let transforms = tagged(&svg, "animateTransform");
	for kind in ["rotate", "skewX", "scale"] {
		let animation = transforms
			.iter()
			.find(|element| element.attribute("type") == Some(kind))
			.unwrap();
		// a read every 16ms, its ends included
		animation
			.attribute("values")
			.unwrap()
			.split(';')
			.count()
			.xpect_eq(11);
	}
}

/// A turn, skew and scale make up the matrix they were read from.
#[beet_core::test]
fn splits_a_matrix_into_parts() {
	let linear = Mat2::from_cols(Vec2::new(0.8, 0.3), Vec2::new(-0.5, 1.4));
	let parts = LinearParts::of(linear);
	let angle = parts.angle.to_radians();
	let rebuilt = Mat2::from_angle(angle)
		* Mat2::from_cols(
			Vec2::X,
			Vec2::new(parts.skew.to_radians().tan(), 1.),
		) * Mat2::from_diagonal(parts.scale);
	rebuilt.abs_diff_eq(linear, 1e-4).xpect_true();
}
