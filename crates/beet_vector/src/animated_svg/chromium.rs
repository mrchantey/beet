//! Animated svgs seeked in headless Chromium, each instant agreeing with the
//! sampler's frame at 1080 square: every ease, and every kind of change.
//!
//! Smoketests needing chromedriver, run by `just test-browser`. Where one
//! disagrees, both pictures of each instant it disagrees at are left in
//! `target/webdriver-fixtures/` to be looked at.
use super::test::*;
use crate::prelude::*;
use beet_net::prelude::webdriver::*;
use beet_scene::prelude::*;
use beet_ui::style::Fill;

/// The width and height each picture is compared at.
const SIZE: u32 = 1080;

/// Every ease a spline says, then each jump of [`EaseFunction::Steps`],
/// each a dot sliding across its cell of a grid, beginning at 100ms and
/// lasting 600ms. The instants miss each step's jump, where a millisecond
/// either side is a whole step apart.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_for_every_ease() {
	let eases = EaseSpline::EASES
		.into_iter()
		.chain(
			[JumpAt::Start, JumpAt::End, JumpAt::None, JumpAt::Both]
				.map(|jump| EaseFunction::Steps(4, jump)),
		)
		.collect::<Vec<_>>();
	let mut world = world();
	let (view, site) = picture(&mut world, |world, view| {
		(0..eases.len())
			.map(|index| {
				part(
					world,
					view,
					format!("ease.{index}"),
					(
						CircleShape { radius: 0.05 },
						Transform::from_translation(cell(index) - SLIDE),
						Fill::new(Paint::parse("#1b5e20").unwrap()),
					),
				)
			})
			.collect()
	});
	let timeline = |world: &World| {
		let mut timeline = Timeline::default();
		for (index, ease) in eases.iter().enumerate() {
			timeline.push_ease(
				field::<Transform>(
					world,
					&format!("ease.{index}"),
					"translation",
				),
				Segment::new(
					stored(world, &(cell(index) - SLIDE)),
					stored(world, &(cell(index) + SLIDE)),
				)
				.starting(millis(100))
				.lasting(millis(600))
				.eased(*ease),
			);
		}
		timeline.extend_to(millis(800));
		timeline
	};
	xpect_agrees_in_chromium(&mut world, (view, site), timeline, "eases", &[
		0, 100, 101, 175, 240, 330, 470, 610, 699, 700, 800,
	])
	.await;
}

/// How far each dot of [`agrees_for_every_ease`] slides either side of its
/// cell's middle.
const SLIDE: Vec3 = Vec3::new(0.08, 0., 0.);

/// The middle of the `index`th cell of a seven column grid filling the view.
fn cell(index: usize) -> Vec3 {
	let (column, row) = ((index % 7) as f32, (index / 7) as f32);
	Vec3::new(
		-1. + (column + 0.5) * 2. / 7.,
		-1. + (row + 0.5) * 2. / 6.,
		0.,
	)
}

/// Every kind of change at once: a slide, a turn about Z past a full turn, a
/// turn off Z, a scale, a fill, a radius, a set, an ease taken over, an
/// insert, a removal, a move and an attribute.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_for_every_kind_of_change() {
	let mut world = world();
	let green = || Fill::new(Paint::parse("#1b5e20").unwrap());
	let square = || RectShape {
		half_size: Vec2::splat(0.12),
		round: 0.,
	};
	let dot = |radius| CircleShape { radius };
	let (view, site) = picture(&mut world, |world, view| {
		let at = |x, y| Transform::from_xyz(x, y, 0.);
		let nest = world.spawn((GroupShape, at(0.3, 0.), ChildOf(view))).id();
		vec![
			("nest".into(), nest),
			part(world, view, "slide", (dot(0.1), at(-0.7, -0.7), green())),
			part(world, view, "spin", (square(), at(0., -0.7), green())),
			part(world, view, "tilt", (square(), at(0.6, -0.7), green())),
			part(world, view, "grow", (square(), at(-0.7, 0.), green())),
			part(world, view, "tint", (dot(0.15), at(0., 0.), green())),
			part(world, view, "swell", (dot(0.08), at(0.6, 0.), green())),
			part(world, view, "flash", (dot(0.1), at(-0.7, 0.6), green())),
			part(world, view, "takeover", (dot(0.1), at(-0.1, 0.5), green())),
			part(world, view, "gone", (dot(0.08), at(0.4, 0.4), green())),
			part(world, view, "hop", (dot(0.08), at(0.4, 0.75), green())),
			part(world, view, "fade", (square(), at(0.75, 0.75), green())),
		]
	});
	let timeline = |world: &World| {
		let translation =
			|place: &str| field::<Transform>(world, place, "translation");
		let vec3 = |x: f32, y: f32| stored(world, &Vec3::new(x, y, 0.));
		// an ease from 100ms lasting 600ms
		let ease = |from: Value, to: Value, ease: EaseFunction| {
			Segment::new(from, to)
				.starting(millis(100))
				.lasting(millis(600))
				.eased(ease)
		};
		let mut timeline = Timeline::default();
		timeline
			.push_ease(
				translation("slide"),
				ease(
					vec3(-0.7, -0.7),
					vec3(-0.3, -0.7),
					EaseFunction::CubicInOut,
				),
			)
			.push_ease(
				field::<Transform>(world, "spin", "rotation")
					.with_view_part("z"),
				ease(value!(0.), value!(400.), EaseFunction::QuadraticInOut),
			)
			.push_ease(
				field::<Transform>(world, "tilt", "rotation"),
				ease(
					stored(world, &Quat::IDENTITY),
					stored(world, &Quat::from_rotation_x(1.2)),
					EaseFunction::SineInOut,
				),
			)
			.push_ease(
				field::<Transform>(world, "grow", "scale"),
				ease(
					stored(world, &Vec3::new(0.5, 0.5, 1.)),
					stored(world, &Vec3::new(1.3, 1.3, 1.)),
					EaseFunction::BackOut,
				),
			)
			.push_ease(
				field::<Fill>(world, "tint", "paint"),
				ease(
					paint(world, "#ff0000"),
					paint(world, "#0000ff"),
					EaseFunction::Linear,
				),
			)
			.push_ease(
				field::<CircleShape>(world, "swell", "radius"),
				ease(value!(0.08), value!(0.2), EaseFunction::ElasticOut),
			)
			.push_ease(
				translation("takeover"),
				ease(vec3(-0.1, 0.5), vec3(0.2, 0.5), EaseFunction::Linear),
			)
			.push_ease(
				SceneAddress::of_attribute("opacity")
					.with_place([EntityKey::parse("fade").unwrap()]),
				ease(value!(1.), value!(0.2), EaseFunction::Linear),
			)
			.push(millis(250), TimelineEdit::Patch {
				target: place("view/+3lf2a7kq3xc2a"),
				op: PatchOp::Insert {
					after: None,
					components: body(world, &[
						&dot(0.08),
						&Transform::from_xyz(0.75, 0.4, 0.),
						&green(),
					]),
				},
			})
			.push(millis(300), TimelineEdit::Patch {
				target: field::<Fill>(world, "flash", "paint"),
				op: PatchOp::Set(paint(world, "#ffa000")),
			})
			.push_ease(
				translation("takeover"),
				Segment::new(vec3(0., 0.5), vec3(0., 0.8))
					.starting(millis(300))
					.lasting(millis(200))
					.eased(EaseFunction::CubicOut),
			)
			.push(millis(400), TimelineEdit::Patch {
				target: place("gone"),
				op: PatchOp::Remove,
			})
			.push(millis(500), TimelineEdit::Patch {
				target: place("hop"),
				op: PatchOp::Move {
					parent: Some(EntityKey::parse("nest").unwrap()),
					after: None,
				},
			})
			.extend_to(millis(800));
		timeline
	};
	xpect_agrees_in_chromium(&mut world, (view, site), timeline, "kinds", &[
		0, 100, 101, 200, 250, 251, 300, 301, 350, 400, 401, 450, 499, 500,
		501, 600, 699, 700, 800,
	])
	.await;
}

/// Asserts the animated svg of the picture `(view, site)` playing
/// `timeline`, seeked in headless Chromium to each of `times` in
/// milliseconds, agrees with the sampler's frame there, and that the page
/// logs no error or warning.
async fn xpect_agrees_in_chromium(
	world: &mut World,
	(view, site): (Entity, Entity),
	timeline: impl FnOnce(&World) -> Timeline,
	name: &str,
	times: &[u64],
) {
	let baked = baked(world, timeline, site);
	let svg = AnimatedSvg::new(view)
		.with_timeline(world, &baked, site)
		.unwrap()
		.write(world)
		.unwrap();
	let frames = TimelineRenderer::new(view)
		.with_timeline(world, &baked, site)
		.unwrap()
		.with_fit(RasterFit::Width(SIZE));
	let fixtures = AbsPath::workspace_root().join("target/webdriver-fixtures");
	let page = fixtures.join(format!("animated-svg-{name}.html"));
	fs_ext::write(&page, self::page(&svg)).unwrap();

	let mut browser =
		Browser::new_with(Client::unique().unwrap()).await.unwrap();
	let console = browser.console().await.unwrap();
	browser.set_viewport(SIZE, SIZE).await.unwrap();
	browser.navigate(&format!("file://{page}")).await.unwrap();
	browser
		.evaluate("document.querySelector('svg').pauseAnimations()")
		.await
		.unwrap();
	let mut strays = Vec::new();
	for time in times {
		browser
			.evaluate(&format!(
				"document.querySelector('svg').setCurrentTime({});\
				 new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))",
				SmilNumber::seconds(millis(*time))
			))
			.await
			.unwrap();
		let seen =
			Raster::from_png(&browser.screenshot().await.unwrap()).unwrap();
		let sampled = frames.frame(world, millis(*time)).unwrap();
		let agreement = seen.agreement(&sampled).unwrap();
		if agreement.unexplained >= Agreement::UNEXPLAINED
			|| agreement.smeared >= Agreement::SMEARED
		{
			for (picture, raster) in
				[("chromium", &seen), ("sampler", &sampled)]
			{
				let path = fixtures
					.join(format!("animated-svg-{name}-{time}-{picture}.png"));
				fs_ext::write(&path, raster.to_png().unwrap()).unwrap();
			}
			strays.push(format!("{time}ms: {agreement:?}"));
		}
	}
	let logged = console
		.drain()
		.into_iter()
		.filter(|entry| entry.is_warning() || entry.is_error())
		.map(|entry| entry.text)
		.collect::<Vec<_>>();
	browser.kill().await.unwrap();
	logged.xpect_empty();
	strays.xpect_empty();
}

/// `svg` inline in a page of its own, filling a [`SIZE`] square at its
/// corner, so Chromium plays it from load.
fn page(svg: &str) -> String {
	format!(
		"<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>\
		 html,body{{margin:0;background:white}}\
		 svg{{display:block;width:{SIZE}px;height:{SIZE}px}}\
		 </style></head><body>{svg}</body></html>"
	)
}
