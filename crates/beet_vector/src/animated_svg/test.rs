//! Animated svgs of one beetmania fixture, each timeline written as SMIL and
//! as css, and each end drawn as the sampler's.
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

/// `timeline` played by the fixture, its animated svg's tree as SMIL, `world`
/// left showing its end.
fn animate(
	world: &mut World,
	timeline: impl FnOnce(&World) -> Timeline,
) -> Result<SvgElement> {
	animate_in(world, SvgAnimation::Smil, timeline)
}

/// `timeline` played by the fixture, its animated svg's tree in `animation`,
/// `world` left showing its end.
fn animate_in(
	world: &mut World,
	animation: SvgAnimation,
	timeline: impl FnOnce(&World) -> Timeline,
) -> Result<SvgElement> {
	let (view, site) = fixture(world);
	let baked = baked(world, timeline, site);
	AnimatedSvg::new(view)
		.with_animation(animation)
		.with_timeline(world, &baked, site)?
		.element(world)
}

/// The text of the `<style>` of `svg`.
fn sheet(svg: &SvgElement) -> String {
	tagged(svg, "style")
		.first()
		.and_then(|style| match style.children.first() {
			Some(SvgNode::Text(text)) => Some(text.to_string()),
			_ => None,
		})
		.unwrap_or_default()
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
fn writes_svg_numbers() {
	SvgNumber::of(0.5).xpect_eq(".5");
	SvgNumber::of(-0.25).xpect_eq("-.25");
	SvgNumber::of(1. / 3.).xpect_eq(".3333");
	SvgNumber::of(-0.00001).xpect_eq("0");
	SvgNumber::of(2.).xpect_eq("2");
	SvgNumber::scale(Vec2::splat(1.5)).xpect_eq("1.5");
	SvgNumber::scale(Vec2::new(1., 2.)).xpect_eq("1 2");
	SvgNumber::seconds(Duration::from_micros(1_234_567)).xpect_eq("1.235");
	SvgNumber::seconds(millis(600)).xpect_eq(".6");
	SvgNumber::key_time(1. / 3., millis(600)).xpect_eq(".3333");
	SvgNumber::key_time(1. / 3., Duration::from_secs(60)).xpect_eq(".333333");
	SvgNumber::millis(Duration::from_micros(1_234_567)).xpect_eq("1235ms");
	SvgNumber::percent(1. / 3., millis(600)).xpect_eq("33.33%");
	SvgNumber::percent(1. / 3., Duration::from_secs(60)).xpect_eq("33.3333%");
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

/// The seed's fill eased between two theme tones over 600ms.
fn between_tones(world: &World) -> Timeline {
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
}

/// An ease between two theme tones is refused in SMIL, naming its address
/// and the css form.
#[beet_core::test]
fn refuses_an_ease_between_tones() {
	let mut world = world();
	animate(&mut world, between_tones)
		.unwrap_err()
		.to_string()
		.xpect_contains("theme tones")
		.xpect_contains("SvgAnimation::Css");
}

/// The fixture's structural edits: a dot inserted at 100ms, the seed's fill
/// set at 200ms, the bottom removed at 400ms and the seed moved into the
/// nest at 500ms.
fn structural(world: &World) -> Timeline {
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
}

/// A set is a `<set>` at its time, an inserted element is hidden until its
/// time, a removed one shown until its time, and a moved one is two, each
/// shown for its time.
#[beet_core::test]
fn writes_a_set_and_each_structural_edit() {
	let mut world = world();
	let svg = animate(&mut world, structural).unwrap();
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

/// The fixture's run as css: plain styles the end, each change a keyframes
/// animation filling backward, `BackOut` one bezier past one, and the
/// shape's transform as css's parts about its origin.
#[beet_core::test]
fn writes_each_ease_as_keyframes() {
	let mut world = world();
	let svg = animate_in(&mut world, SvgAnimation::Css, grow).unwrap();
	tagged(&svg, "animate").xpect_empty();
	let sheet = sheet(&svg);
	sheet
		.clone()
		.xpect_contains("{scale:0}to{scale:1}}")
		.xpect_contains("{fill:#FF0000}to{fill:#0000FF}}")
		.xpect_contains(
			"transform-origin:0 0;translate:.4px .4px;transform:none",
		)
		.xpect_contains("600ms cubic-bezier(.3333,1.5672,.6667,1) 0ms");
	// the plain styles are the end
	tagged(&svg, "circle")[0]
		.attribute("fill")
		.xpect_eq(Some("#0000FF"));
	svg.write().xpect_snapshot();
}

/// The css form's plain styles, which reduced motion and a rasterizer show,
/// draw as the sampler's last frame.
#[beet_core::test]
fn draws_its_css_end_as_the_last_frame() {
	let mut world = world();
	let (view, site) = fixture(&mut world);
	let baked = baked(&mut world, grow, site);
	let svg = AnimatedSvg::new(view)
		.with_animation(SvgAnimation::Css)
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

/// Every class and keyframes name begins with a digest of the file, so two
/// different files share none, and nothing is selected by id or bare
/// element, which `<InlineSvg/>` would leave unprefixed.
#[beet_core::test]
fn names_its_rules_by_a_digest() {
	let names = |timeline: fn(&World) -> Timeline| {
		let mut world = world();
		let svg = animate_in(&mut world, SvgAnimation::Css, timeline).unwrap();
		let sheet = sheet(&svg);
		let prefix = sheet
			.split('.')
			.nth(1)
			.and_then(|rest| rest.split('-').next())
			.unwrap()
			.to_string();
		// each selector, what precedes a block, is a class under the prefix,
		// a keyframe or an at-rule, never an id or a bare element
		let segments = sheet.split('{').collect::<Vec<_>>();
		for segment in &segments[..segments.len() - 1] {
			let selector = segment.rsplit(['}', ';']).next().unwrap();
			let keyframe = selector.split(',').all(|part| {
				["from", "to"].contains(&part) || part.ends_with('%')
			});
			(selector.starts_with(&format!(".{prefix}-"))
				|| selector.starts_with('@')
				|| keyframe)
				.xpect_true();
			for name in sheet
				.split("@keyframes ")
				.skip(1)
				.map(|rest| rest.split('{').next().unwrap())
			{
				name.xpect_starts_with(&format!("{prefix}-"));
			}
		}
		prefix
	};
	let first = names(grow);
	first.len().xpect_eq(8);
	first.clone().xpect_eq(names(grow));
	(first == names(between_tones)).xpect_false();
}

/// An ease between two theme tones in css writes each tone as its variable,
/// its hex the fallback, so the page's theme reaches it, while the plain
/// attribute is the end's hex, as a rasterizer reads it.
#[beet_core::test]
fn follows_tones_in_css() {
	let mut world = world();
	let svg = animate_in(&mut world, SvgAnimation::Css, between_tones).unwrap();
	let sheet = sheet(&svg);
	sheet
		.xpect_contains("{fill:var(--org-beet-ui-themeTones-primary-40, #")
		.xpect_contains("to{fill:var(--org-beet-ui-themeTones-secondary-40, #")
		.xpect_contains("@media all{");
	tagged(&svg, "circle")[0]
		.attribute("fill")
		.unwrap()
		.xpect_starts_with("#");
}

/// A change css has no property for, ie a `viewBox`, is refused naming the
/// SMIL form.
#[beet_core::test]
fn refuses_a_view_box_in_css() {
	let mut world = world();
	animate_in(&mut world, SvgAnimation::Css, |_| {
		let mut timeline = Timeline::default();
		timeline.push_ease(
			SceneAddress::of_attribute("viewBox")
				.with_place([EntityKey::parse("view").unwrap()]),
			Segment::new(Value::str("-1 -1 2 2"), Value::str("-2 -2 4 4"))
				.lasting(millis(600)),
		);
		timeline
	})
	.unwrap_err()
	.to_string()
	.xpect_contains("`viewBox`")
	.xpect_contains("SvgAnimation::Smil");
}

/// A polygon whose points change is written as a path, whose `d` css eases.
#[beet_core::test]
fn writes_a_moving_polygon_as_a_path() {
	let mut world = world();
	let triangle =
		|tip: f32| vec![Vec2::ZERO, Vec2::new(0.5, 0.), Vec2::new(0., tip)];
	let (view, site) = picture(&mut world, |world, view| {
		vec![part(world, view, "tri", PolygonShape {
			vertices: triangle(0.5),
			round: 0.,
		})]
	});
	let baked = baked(
		&mut world,
		|world| {
			let mut timeline = Timeline::default();
			timeline.push_ease(
				field::<PolygonShape>(world, "tri", "vertices"),
				Segment::new(
					stored(world, &triangle(0.5)),
					stored(world, &triangle(0.9)),
				)
				.lasting(millis(600)),
			);
			timeline
		},
		site,
	);
	let svg = AnimatedSvg::new(view)
		.with_animation(SvgAnimation::Css)
		.with_timeline(&world, &baked, site)
		.unwrap()
		.element(&mut world)
		.unwrap();
	tagged(&svg, "polygon").xpect_empty();
	tagged(&svg, "path")[0]
		.attribute("d")
		.unwrap()
		.xpect_starts_with("M")
		.xpect_ends_with("Z");
	sheet(&svg).xpect_contains("{d:path(\"M0 0L");
}

/// Structural edits in css: an inserted element hidden until its time, a
/// removed one hidden at the end and from its time, a moved one two copies,
/// and a set a keyframes animation of no duration.
#[beet_core::test]
fn writes_each_structural_edit_in_css() {
	let mut world = world();
	let svg = animate_in(&mut world, SvgAnimation::Css, structural).unwrap();
	let sheet = sheet(&svg);
	sheet
		.clone()
		.xpect_contains("{visibility:hidden}")
		.xpect_contains("0ms linear 400ms forwards")
		.xpect_contains("display:inline;animation:");
	svg.write().xpect_snapshot();
}
