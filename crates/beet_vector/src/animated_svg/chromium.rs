//! Animated svgs seeked in headless Chromium, each instant agreeing with the
//! sampler's frame at 1080 square, in both forms: every ease, every kind of
//! change, two css files on one page, and a css file following a theme
//! changed mid animation.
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

#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_for_every_ease() { every_ease(SvgAnimation::Smil).await; }

#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_for_every_ease_in_css() { every_ease(SvgAnimation::Css).await; }

#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_for_every_kind_of_change() {
	every_kind_of_change(SvgAnimation::Smil).await;
}

#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_for_every_kind_of_change_in_css() {
	every_kind_of_change(SvgAnimation::Css).await;
}

/// Every ease a spline says, then each jump of [`EaseFunction::Steps`],
/// each a dot sliding across its cell of a grid, beginning at 100ms and
/// lasting 600ms. The instants miss each step's jump, where a millisecond
/// either side is a whole step apart.
async fn every_ease(animation: SvgAnimation) {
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
	let seen = Seen::new(world, (view, site), timeline, animation);
	xpect_agrees_in_chromium("eases", animation, vec![seen], &[
		0, 100, 101, 175, 240, 330, 470, 610, 699, 700, 800,
	])
	.await;
}

/// How far each dot of [`every_ease`] slides either side of its cell's
/// middle.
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

/// A dot filled `#1b5e20`.
fn green() -> Fill { Fill::new(Paint::parse("#1b5e20").unwrap()) }

/// A square a quarter of the view wide.
fn square() -> RectShape {
	RectShape {
		half_size: Vec2::splat(0.12),
		round: 0.,
	}
}

/// A translation to `x`, `y`.
fn at(x: f32, y: f32) -> Transform { Transform::from_xyz(x, y, 0.) }

/// An ease from 100ms lasting 600ms.
fn ease(from: Value, to: Value, ease: EaseFunction) -> Segment<Value> {
	Segment::new(from, to)
		.starting(millis(100))
		.lasting(millis(600))
		.eased(ease)
}

/// `x`, `y` as a stored translation.
fn vec3(world: &World, x: f32, y: f32) -> Value {
	stored(world, &Vec3::new(x, y, 0.))
}

/// Every kind of change at once: a slide, a turn about Z past a full turn, a
/// turn off Z, a scale, a fill, a radius, a set, an ease taken over, an
/// insert, a removal, a move and an attribute.
async fn every_kind_of_change(animation: SvgAnimation) {
	let mut world = world();
	let dot = |radius| CircleShape { radius };
	let (view, site) = picture(&mut world, |world, view| {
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
		let mut timeline = Timeline::default();
		timeline
			.push_ease(
				translation("slide"),
				ease(
					vec3(world, -0.7, -0.7),
					vec3(world, -0.3, -0.7),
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
				ease(
					vec3(world, -0.1, 0.5),
					vec3(world, 0.2, 0.5),
					EaseFunction::Linear,
				),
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
						&at(0.75, 0.4),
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
				Segment::new(vec3(world, 0., 0.5), vec3(world, 0., 0.8))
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
	let seen = Seen::new(world, (view, site), timeline, animation);
	xpect_agrees_in_chromium("kinds", animation, vec![seen], &[
		0, 100, 101, 200, 250, 251, 300, 301, 350, 400, 401, 450, 499, 500,
		501, 600, 699, 700, 800,
	])
	.await;
}

/// Two different css files on one page, each placed inline as
/// `<InlineSvg/>` places it, keep to their own rules: a square sliding and
/// turning, and a dot swelling and tinted, each agreeing with its own frames.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn agrees_with_two_on_one_page() {
	let pictures = [
		(
			(square(), Fill::new(Paint::parse("#1b5e20").unwrap())),
			"translation",
			EaseFunction::CubicInOut,
		),
		(
			(square(), Fill::new(Paint::parse("#0d47a1").unwrap())),
			"scale",
			EaseFunction::BackOut,
		),
	]
	.into_iter()
	.map(|(bundle, field_name, eased)| {
		let mut world = world();
		let (view, site) = picture(&mut world, |world, view| {
			vec![part(world, view, "part", (bundle, at(-0.4, 0.)))]
		});
		let timeline = move |world: &World| {
			let to = match field_name {
				"translation" => vec3(world, 0.4, 0.3),
				_ => stored(world, &Vec3::new(2., 2., 1.)),
			};
			let from = match field_name {
				"translation" => vec3(world, -0.4, 0.),
				_ => stored(world, &Vec3::ONE),
			};
			let mut timeline = Timeline::default();
			timeline
				.push_ease(
					field::<Transform>(world, "part", field_name),
					ease(from, to, eased),
				)
				.extend_to(millis(800));
			timeline
		};
		Seen::new(world, (view, site), timeline, SvgAnimation::Css)
	})
	.collect::<Vec<_>>();
	xpect_agrees_in_chromium("two", SvgAnimation::Css, pictures, &[
		0, 100, 250, 400, 699, 800,
	])
	.await;
}

/// A css file inline on a themed page, a dot eased from the primary tone to
/// the secondary over a second, follows the page's tones as they change mid
/// animation, as a visitor's theme applied in the browser changes them.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn follows_a_theme_change_mid_animation() {
	let mut world = world();
	let (view, site) = picture(&mut world, |world, view| {
		vec![part(
			world,
			view,
			"dot",
			(
				CircleShape { radius: 0.8 },
				Fill::new(Paint::parse("$token:Primary").unwrap()),
			),
		)]
	});
	let baked = baked(
		&mut world,
		|world| {
			let mut timeline = Timeline::default();
			timeline.push_ease(
				field::<Fill>(world, "dot", "paint"),
				Segment::new(
					paint(world, "$token:Primary"),
					paint(world, "$token:Secondary"),
				)
				.lasting(millis(1000)),
			);
			timeline
		},
		site,
	);
	let svg = AnimatedSvg::new(view)
		.with_animation(SvgAnimation::Css)
		.with_timeline(&world, &baked, site)
		.unwrap()
		.write(&mut world)
		.unwrap();
	// the tones the svg names, read back from its keyframes
	let keyframes = svg.split("@keyframes").nth(1).unwrap();
	let tones = keyframes
		.split("var(")
		.skip(1)
		.filter_map(|rest| rest.split(',').next())
		.collect::<Vec<_>>();
	let (primary, secondary) = (tones[0], tones[tones.len() - 1]);
	let mut browser = page(&[svg.clone()], "theme").await;
	let tone = async |browser: &mut Browser, theme: [&str; 2], time: u64| {
		browser
			.evaluate(&format!(
				"document.documentElement.style.setProperty('{primary}', '{}');\
				 document.documentElement.style.setProperty('{secondary}', '{}');",
				theme[0], theme[1]
			))
			.await
			.unwrap();
		seek(browser, SvgAnimation::Css, time).await;
		let seen =
			Raster::from_png(&browser.screenshot().await.unwrap()).unwrap();
		seen.pixel(SIZE / 2, SIZE / 2)
	};
	let near = |seen: [u8; 4], expected: [u8; 3]| {
		seen[..3]
			.iter()
			.zip(expected)
			.all(|(seen, expected)| seen.abs_diff(expected) <= 2)
	};
	// half way from red to blue, then the theme turns them green and yellow
	let first = tone(&mut browser, ["#FF0000", "#0000FF"], 500).await;
	let changed = tone(&mut browser, ["#00FF00", "#FFFF00"], 500).await;
	let later = tone(&mut browser, ["#00FF00", "#FFFF00"], 750).await;
	browser.kill().await.unwrap();
	near(first, [128, 0, 128]).xpect_true();
	near(changed, [128, 255, 0]).xpect_true();
	near(later, [191, 255, 0]).xpect_true();
}

/// A picture seen in Chromium: its world, its sampler's frames and its
/// animated svg.
struct Seen {
	world: World,
	frames: TimelineRenderer,
	svg: String,
}

impl Seen {
	/// The picture `(view, site)` of `world` playing `timeline`, written in
	/// `animation`.
	fn new(
		mut world: World,
		(view, site): (Entity, Entity),
		timeline: impl FnOnce(&World) -> Timeline,
		animation: SvgAnimation,
	) -> Self {
		let baked = baked(&mut world, timeline, site);
		let svg = AnimatedSvg::new(view)
			.with_animation(animation)
			.with_timeline(&world, &baked, site)
			.unwrap()
			.write(&mut world)
			.unwrap();
		let frames = TimelineRenderer::new(view)
			.with_timeline(&world, &baked, site)
			.unwrap()
			.with_fit(RasterFit::Width(SIZE));
		Self { world, frames, svg }
	}
}

/// Asserts each of `pictures`, its animated svg in `animation` on one page
/// with the rest, seeked in headless Chromium to each of `times` in
/// milliseconds, agrees with its sampler's frame there, and that the page
/// logs no error or warning.
async fn xpect_agrees_in_chromium(
	name: &str,
	animation: SvgAnimation,
	mut pictures: Vec<Seen>,
	times: &[u64],
) {
	let svgs = pictures
		.iter()
		.map(|seen| seen.svg.clone())
		.collect::<Vec<_>>();
	let name = format!("{name}-{}", animation.keyword());
	let mut browser = page(&svgs, &name).await;
	let console = browser.console().await.unwrap();
	let fixtures = fixtures();
	let mut strays = Vec::new();
	for time in times {
		seek(&mut browser, animation, *time).await;
		for (index, seen) in pictures.iter_mut().enumerate() {
			// only this picture shows
			browser
				.evaluate(&format!(
					"document.querySelectorAll('.picture').forEach((picture, index) => \
					 picture.style.visibility = index == {index} ? 'visible' : 'hidden');\
					 new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"
				))
				.await
				.unwrap();
			let shown =
				Raster::from_png(&browser.screenshot().await.unwrap()).unwrap();
			let sampled =
				seen.frames.frame(&mut seen.world, millis(*time)).unwrap();
			let agreement = shown.agreement(&sampled).unwrap();
			if !agreement.agrees_as_shapes() {
				for (picture, raster) in
					[("chromium", &shown), ("sampler", &sampled)]
				{
					let path = fixtures.join(format!(
						"animated-svg-{name}-{index}-{time}-{picture}.png"
					));
					fs_ext::write(&path, raster.to_png().unwrap()).unwrap();
				}
				strays.push(format!("{index} at {time}ms: {agreement:?}"));
			}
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

/// Where a page and any picture that disagrees are left.
fn fixtures() -> AbsPath {
	AbsPath::workspace_root().join("target/webdriver-fixtures")
}

/// A browser showing `svgs` inline in a served page of their own, each
/// filling a [`SIZE`] square at its corner, one over another, held at its
/// start to be seeked: SMIL's clocks paused, and every css animation loaded
/// paused, since one that ends before it is paused shows its end past its
/// first seek.
async fn page(svgs: &[String], name: &str) -> Browser {
	let pictures = svgs
		.iter()
		.map(|svg| format!("<div class=\"picture\">{svg}</div>"))
		.collect::<String>();
	let page = fixtures().join(format!("animated-svg-{name}.html"));
	fs_ext::write(
		&page,
		format!(
			"<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>\
			 html,body{{margin:0;background:white}}\
			 .picture{{position:absolute;inset:0}}\
			 .picture>svg{{display:block;width:{SIZE}px;height:{SIZE}px}}\
			 .picture *{{animation-play-state:paused!important}}\
			 </style></head><body>{pictures}</body></html>"
		),
	)
	.unwrap();
	let mut browser =
		Browser::new_with(Client::unique().unwrap()).await.unwrap();
	browser.set_viewport(SIZE, SIZE).await.unwrap();
	browser.navigate(&format!("file://{page}")).await.unwrap();
	browser
		.evaluate(
			"document.querySelectorAll('svg').forEach(svg => svg.pauseAnimations());\
			 window.animations = document.getAnimations();\
			 window.animations.forEach(animation => animation.pause())",
		)
		.await
		.unwrap();
	browser
}

/// Seeks every picture of `browser`'s page to `time` milliseconds in
/// `animation`'s clock, then waits two frames for it to show.
async fn seek(browser: &mut Browser, animation: SvgAnimation, time: u64) {
	let seek = match animation {
		SvgAnimation::Smil => format!(
			"document.querySelectorAll('svg').forEach(svg => svg.setCurrentTime({}));",
			SvgNumber::seconds(millis(time))
		),
		SvgAnimation::Css => format!(
			"window.animations.forEach(animation => animation.currentTime = {time});"
		),
	};
	browser
		.evaluate(&format!(
			"{seek}new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"
		))
		.await
		.unwrap();
}
