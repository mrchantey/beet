//! Tweens played live and baked, each a run of actions on one document.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::time::TimeUpdateStrategy;
use core::any::TypeId;
use core::time::Duration;

pub(crate) fn millis(millis: u64) -> Duration { Duration::from_millis(millis) }

/// How far a live test's world moves each update.
const STEP: Duration = Duration::from_millis(16);

/// A world playing tweens of `Transform` and building instances, its time
/// stepped by [`STEP`].
pub(crate) fn world() -> World {
	let mut world =
		(MinimalPlugins, RecordPlugin, VectorPlugin, SceneStorePlugin)
			.into_world();
	world
		.resource::<AppTypeRegistry>()
		.write()
		.register::<Transform>();
	world.insert_resource(TimeUpdateStrategy::ManualDuration(STEP));
	world
}

/// A document's site keying `leaf`, an element at no scale, and the run
/// `actions` makes of it, each of its actions keyed beside the leaf, beneath
/// the site as its load verb, answering the site, the leaf and the run's
/// root.
pub(crate) fn picture<B: Bundle>(
	world: &mut World,
	actions: impl FnOnce(Entity) -> B,
) -> (Entity, Entity, Entity) {
	picture_of(world, Transform::from_scale(Vec3::ZERO), actions)
}

/// [`picture`] with the leaf an element holding `leaf`.
fn picture_of<B: Bundle>(
	world: &mut World,
	leaf: impl Bundle,
	actions: impl FnOnce(Entity) -> B,
) -> (Entity, Entity, Entity) {
	let leaf = world.spawn((Element::new("rect"), leaf)).id();
	let root = world.spawn(actions(leaf)).id();
	let run = world
		.run_system_once(move |children: Query<&Children>| {
			[root]
				.into_iter()
				.chain(children.iter_descendants_depth_first(root))
				.collect::<Vec<_>>()
		})
		.unwrap();
	let key = |text: &str| EntityKey::parse(text).unwrap();
	let site = TransientScene::hold(
		world,
		PackageKey::parse("did:web:beetmania.beet.org/beetmania#main").unwrap(),
		fwd_path!("garden.bsx"),
		[(key("leaf"), leaf)].into_iter().chain(
			run.into_iter()
				.enumerate()
				.map(|(i, action)| (key(&format!("run.{i}")), action)),
		),
	)
	.unwrap();
	world.entity_mut(root).insert((ChildOf(site), RunOnReady));
	(site, leaf, root)
}

/// A scale growing `leaf` from nothing to `to` over `duration`, linearly.
fn grow(leaf: Entity, to: f32, duration: u64) -> impl Bundle {
	(
		Tween::new("Transform.scale", value!([to, to, to]))
			.unwrap()
			.lasting(millis(duration))
			.eased(EaseFunction::Linear),
		ActionOf(leaf),
	)
}

/// Bakes the document at `site`.
pub(crate) async fn bake(
	world: &mut World,
	site: Entity,
) -> Result<BakedTimeline> {
	bake_with(world, site, TimelineBaker::default()).await
}

/// Bakes the document at `site` with `baker`.
async fn bake_with(
	world: &mut World,
	site: Entity,
	baker: TimelineBaker,
) -> Result<BakedTimeline> {
	world
		.run_async_local_then(move |world: AsyncWorld| async move {
			baker.bake(&world, site).await
		})
		.await
}

/// The address a stored timeline holds for `field` of `T` on `leaf`.
fn address<T: 'static>(world: &World, field: &str) -> SceneAddress {
	let registry = world.resource::<AppTypeRegistry>().read();
	world
		.resource::<DefIds>()
		.of(&registry, TypeId::of::<T>())
		.unwrap()
		.xmap(SceneAddress::of_component)
		.with_place([EntityKey::parse("leaf").unwrap()])
		.with_field(FieldPath::parse(field))
}

/// `baked`'s value of `address` at `time`, as `T`.
fn sample<T: 'static + FromReflect>(
	world: &World,
	baked: &BakedTimeline,
	address: &SceneAddress,
	time: Duration,
) -> T {
	baked
		.sampler(world)
		.unwrap()
		.sample(time)
		.unwrap()
		.read::<T>(address, &SampleTypes::of(world))
		.unwrap()
		.unwrap()
}

/// The scale `baked` gives the leaf at `time`.
fn scale_at(world: &World, baked: &BakedTimeline, time: u64) -> f32 {
	let scale = address::<Transform>(world, "scale");
	sample::<Vec3>(world, baked, &scale, millis(time)).x
}

/// Each set's and ease's start and duration, in milliseconds, a set lasting
/// none.
fn changes(baked: &BakedTimeline) -> Vec<(u128, u128)> {
	baked
		.timeline()
		.edits()
		.iter()
		.flat_map(|(start, edits)| {
			edits
				.iter()
				.filter(|edit| !matches!(edit, TimelineEdit::Call { .. }))
				.map(move |edit| {
					(
						start.as_millis(),
						edit.duration().unwrap_or_default().as_millis(),
					)
				})
		})
		.collect()
}

/// The site of `document`, saved as `garden.bsx` in `store` beside what it
/// holds, loaded held inert as `beet render` loads one, so only the bake
/// calls its load verbs.
pub(crate) async fn load(
	world: &mut World,
	store: BlobStore,
	document: &'static str,
) -> Entity {
	store
		.insert(&fwd_path!("garden.bsx"), document)
		.await
		.unwrap();
	let linked = linked(world, &store).await;
	let root = world.spawn((Inert, store, linked)).id();
	let site = world
		.spawn((
			ChildOf(root),
			Instance::new(DocPath::parse("garden.bsx").unwrap()),
		))
		.id();
	TemplatePending::settle_owned(world).await;
	site
}

/// The package `store` holds, compiled and linked in `world`.
pub(crate) async fn linked(
	world: &mut World,
	store: &BlobStore,
) -> LinkedPackage {
	let store = store.clone();
	world
		.run_async_local_then(async move |world| {
			LinkedPackage::compile_documents(&world, &store).await
		})
		.await
		.unwrap()
}

/// Calls `root`, answering a store set once its run ends.
pub(crate) fn call(world: &mut World, root: Entity) -> Store<Option<Outcome>> {
	let ended = Store::<Option<Outcome>>::default();
	let store = ended.clone();
	world.commands().entity(root).call(
		(),
		OutHandler::<Outcome>::new(move |_, result| {
			store.set(Some(result?));
			Ok(())
		}),
	);
	ended
}

/// Steps `world` `updates` times, letting its tasks run between.
pub(crate) async fn step(world: &mut World, updates: usize) {
	for _ in 0..updates {
		world.update_local();
		AsyncRunner::tick(world).await;
	}
}

/// The leaf's scale on one axis.
fn scale_of(world: &World, leaf: Entity) -> f32 {
	world.get::<Transform>(leaf).unwrap().scale.x
}

#[beet_core::test]
async fn plays_live_with_no_setup() {
	let mut world = world();
	let (_, leaf, root) = picture(&mut world, |leaf| grow(leaf, 1., 160));
	let ended = call(&mut world, root);
	step(&mut world, 4).await;
	let midway = scale_of(&world, leaf);
	(midway > 0. && midway < 1.).xpect_true();
	step(&mut world, 16).await;
	ended.get().xpect_eq(Some(Outcome::PASS));
	scale_of(&world, leaf).xpect_eq(1.);
	// the live player is beside the clock, the global entity's
	world.global().contains::<TimelinePlayer>().xpect_true();
}

#[beet_core::test]
async fn bakes_a_tween() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| grow(leaf, 1., 1000));
	let timeline = bake(&mut world, site).await.unwrap();
	timeline.timeline().duration().xpect_eq(millis(1000));
	changes(&timeline).xpect_eq(vec![(0, 1000)]);
	scale_at(&world, &timeline, 0).xpect_eq(0.);
	scale_at(&world, &timeline, 250).xpect_close(0.25);
	scale_at(&world, &timeline, 1000).xpect_eq(1.);
	// a bake leaves no clock of its own behind
	world.get::<RunClock>(site).xpect_none();
}

/// A tween with only its field and `to` lasts a second, eased in and out,
/// from the value there.
#[beet_core::test]
async fn defaults() {
	let mut world = world();
	let (site, leaf, _) = picture(&mut world, |leaf| {
		(
			Tween::new("Transform.scale", value!([1., 1., 1.])).unwrap(),
			ActionOf(leaf),
		)
	});
	world.get_mut::<Transform>(leaf).unwrap().scale = Vec3::splat(0.5);
	let timeline = bake(&mut world, site).await.unwrap();
	changes(&timeline).xpect_eq(vec![(0, 1000)]);
	let Some(TimelineEdit::Ease { ease, from, .. }) =
		timeline.timeline().edits()[0]
			.1
			.iter()
			.find(|edit| matches!(edit, TimelineEdit::Ease { .. }))
	else {
		panic!("an ease");
	};
	ease.xpect_eq(EaseFunction::CubicInOut);
	from.clone().xpect_eq(value!([0.5, 0.5, 0.5]));
}

/// A turn of the rotation's `z` passes a full turn, which a rotation's own
/// interpolation cannot, and its part reads back as eased.
#[beet_core::test]
async fn turns_past_a_full_turn() {
	let mut world = world();
	let (site, leaf, _) = picture(&mut world, |leaf| {
		(
			Tween::by("Transform.rotation:z", 450.)
				.unwrap()
				.lasting(millis(1000))
				.eased(EaseFunction::Linear),
			ActionOf(leaf),
		)
	});
	let timeline = bake(&mut world, site).await.unwrap();
	let rotation = address::<Transform>(&world, "rotation");
	sample::<Quat>(&world, &timeline, &rotation, millis(400))
		.angle_between(Quat::from_rotation_z(180f32.to_radians()))
		.xpect_close_within(0., 1e-3);
	// a part read from the whole value, which wraps
	sample::<f32>(
		&world,
		&timeline,
		&rotation.clone().with_view_part("z"),
		millis(900),
	)
	.xpect_close_within(45., 1e-3);
	// its part eased as given, past a full turn, on its own track
	let turn = rotation.clone().with_view_part("z");
	let sampler = timeline.sampler(&world).unwrap();
	let (_, segments) = sampler
		.tracks()
		.find(|(target, _)| **target == turn)
		.unwrap();
	segments
		.iter()
		.map(|segment| (segment.from.clone(), segment.to.clone()))
		.collect::<Vec<_>>()
		.xpect_eq(vec![(Value::from(0.), Value::from(450.))]);
	world
		.get::<Transform>(leaf)
		.unwrap()
		.rotation
		.angle_between(Quat::from_rotation_z(90f32.to_radians()))
		.xpect_close_within(0., 1e-3);
}

/// A color a test's leaf holds.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
struct Tint {
	color: Color,
}

/// A turn of a color's hue passes the whole wheel at an even lightness and
/// chroma, composed into the space the color was authored in.
#[beet_core::test]
async fn turns_a_hue_round_the_wheel() {
	let mut world = world();
	world
		.resource::<AppTypeRegistry>()
		.write()
		.register::<Tint>();
	let authored = Color::srgb(0.8, 0.4, 0.2);
	let (site, ..) = picture_of(&mut world, Tint { color: authored }, |leaf| {
		(
			Tween::by("Tint.color:hue", 360.)
				.unwrap()
				.lasting(millis(1000))
				.eased(EaseFunction::Linear),
			ActionOf(leaf),
		)
	});
	let timeline = bake(&mut world, site).await.unwrap();
	let color = address::<Tint>(&world, "color");
	let start = Oklcha::from(authored);
	for quarter in 0..=4u64 {
		let sampled =
			sample::<Color>(&world, &timeline, &color, millis(quarter * 250));
		matches!(sampled, Color::Srgba(_)).xpect_true();
		let sampled = Oklcha::from(sampled);
		sampled.lightness.xpect_close_within(start.lightness, 1e-3);
		sampled.chroma.xpect_close_within(start.chroma, 1e-3);
		let turned = (start.hue + 90. * quarter as f32).rem_euclid(360.);
		// a hue reads back within the wheel, either side of its seam
		let apart = (sampled.hue.rem_euclid(360.) - turned).abs();
		apart.min(360. - apart).xpect_close_within(0., 1e-2);
	}
}

/// A yaw and a pitch eased together compose, and a later tween of the whole
/// rotation takes over both.
#[beet_core::test]
async fn parts_compose_and_the_whole_takes_over() {
	let mut world = world();
	let (site, ..) = picture(&mut world, |leaf| {
		let turn = |part: &str, by: f32| {
			(
				Tween::by(&format!("Transform.rotation:{part}"), by)
					.unwrap()
					.lasting(millis(1000))
					.eased(EaseFunction::Linear),
				ActionOf(leaf),
			)
		};
		(Sequence::new(), children![
			(Parallel::new(), children![turn("y", 90.), turn("x", 30.)]),
			(
				Tween::new("Transform.rotation", value!([0., 0., 0., 1.]))
					.unwrap()
					.lasting(millis(1000))
					.eased(EaseFunction::Linear),
				ActionOf(leaf)
			),
		])
	});
	let timeline = bake(&mut world, site).await.unwrap();
	let rotation = address::<Transform>(&world, "rotation");
	let euler = |yaw: f32, pitch: f32| {
		Quat::from_euler(
			EulerRot::YXZ,
			yaw.to_radians(),
			pitch.to_radians(),
			0.,
		)
	};
	sample::<Quat>(&world, &timeline, &rotation, millis(500))
		.angle_between(euler(45., 15.))
		.xpect_close_within(0., 1e-3);
	sample::<Quat>(&world, &timeline, &rotation, millis(1500))
		.angle_between(euler(90., 30.).slerp(Quat::IDENTITY, 0.5))
		.xpect_close_within(0., 1e-3);
	// a part no change holds reads from the whole value
	sample::<f32>(
		&world,
		&timeline,
		&rotation.with_view_part("y"),
		millis(2000),
	)
	.xpect_close_within(0., 1e-3);
}

/// A list is added to its own as long, each number to the one there.
#[beet_core::test]
async fn adds_a_list_to_the_value_there() {
	let mut world = world();
	let (site, ..) =
		picture_of(&mut world, Transform::from_xyz(1., 2., 0.), |leaf| {
			(
				Tween::by("Transform.translation", value!([2., -4., 0.]))
					.unwrap()
					.lasting(millis(1000))
					.eased(EaseFunction::Linear),
				ActionOf(leaf),
			)
		});
	let timeline = bake(&mut world, site).await.unwrap();
	let translation = address::<Transform>(&world, "translation");
	for (time, expected) in [
		(0, vec3(1., 2., 0.)),
		(500, vec3(2., 0., 0.)),
		(1000, vec3(3., -2., 0.)),
	] {
		sample::<Vec3>(&world, &timeline, &translation, millis(time))
			.distance(expected)
			.xpect_close_within(0., 1e-5);
	}
}

/// What a tween cannot reach or add is refused, naming the tween.
#[beet_core::test]
async fn refuses_what_it_cannot_change() {
	for (tween, expected) in [
		(
			Tween::new("Transform.scale.x", 1.).unwrap(),
			"points within `scale`, a `Vec3` stored whole",
		),
		(
			Tween::new("Transform.rotation:w", 1.).unwrap(),
			"which `Quat`'s view has not, its parts `x`, `y`, `z`",
		),
		(
			Tween::by("Transform.translation:z", 1.).unwrap(),
			"of `Vec3`, which has no view",
		),
		(
			Tween::by("@fill", "blue").unwrap().from("red"),
			"cannot be changed by `blue` from `red`",
		),
		(
			Tween {
				by: Some(1.into()),
				..Tween::new("Transform.scale", value!([1., 1., 1.])).unwrap()
			},
			"holds both `to` and `by`",
		),
		(
			Tween {
				to: None,
				..Tween::new("Transform.scale", value!([1., 1., 1.])).unwrap()
			},
			"holds neither `to` nor `by`",
		),
	] {
		let mut world = world();
		let (site, ..) =
			picture(&mut world, |leaf| (tween.clone(), ActionOf(leaf)));
		bake(&mut world, site)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the tween at")
			.xpect_contains(expected);
	}
}

/// A set passes at the instant it starts, the next change starting there.
#[beet_core::test]
async fn a_set_passes_at_once() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Sequence::new(), children![
			(
				Tween::new("Transform.scale", value!([0.5, 0.5, 0.5]))
					.unwrap()
					.lasting(Duration::ZERO),
				ActionOf(leaf)
			),
			grow(leaf, 1., 100),
		])
	});
	let timeline = bake(&mut world, site).await.unwrap();
	changes(&timeline).xpect_eq(vec![(0, 0), (0, 100)]);
	scale_at(&world, &timeline, 50).xpect_close(0.75);
}

/// Of two changes of one value at once, the later called wins, and the
/// older still completes at its own end, changing nothing.
#[beet_core::test]
async fn the_newest_change_wins() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Parallel::new(), children![
			grow(leaf, 1., 400),
			grow(leaf, 2., 200)
		])
	});
	let timeline = bake(&mut world, site).await.unwrap();
	timeline.timeline().duration().xpect_eq(millis(400));
	scale_at(&world, &timeline, 100).xpect_close(1.);
	scale_at(&world, &timeline, 300).xpect_close(2.);
	scale_at(&world, &timeline, 400).xpect_close(2.);
}

/// Tweens compose with every control flow action: a sequence, a fallback
/// past a failure, a parallel and a loop.
#[beet_core::test]
async fn nests_under_control_flow() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Sequence::new(), children![
			grow(leaf, 1., 100),
			(Fallback::new(), children![
				EndWith::new(Outcome::FAIL),
				grow(leaf, 2., 100)
			]),
			(Parallel::new(), children![
				grow(leaf, 3., 100),
				EndInDuration::pass(millis(150)),
			]),
			(RepeatTimes::new(3), children![grow(leaf, 4., 50)]),
		])
	});
	let timeline = bake(&mut world, site).await.unwrap();
	changes(&timeline).xpect_eq(vec![
		(0, 100),
		(100, 100),
		(200, 100),
		(350, 50),
		(400, 50),
		(450, 50),
	]);
	timeline.timeline().duration().xpect_eq(millis(500));
}

/// Every call of the run is recorded at its action's place, from when it
/// began for as long as it ran, one ending as it is called lasting none.
#[beet_core::test]
async fn records_every_call() {
	let mut world = world();
	let (site, ..) = picture(&mut world, |leaf| {
		(Sequence::new(), children![
			(Parallel::new(), children![
				grow(leaf, 1., 100),
				EndInDuration::pass(millis(150)),
			]),
			EndWith::new(Outcome::PASS),
		])
	});
	bake(&mut world, site)
		.await
		.unwrap()
		.timeline()
		.edits()
		.iter()
		.flat_map(|(start, edits)| {
			edits.iter().filter_map(move |edit| match edit {
				TimelineEdit::Call { target, duration } => Some((
					target.to_string(),
					start.as_millis(),
					duration.map(|duration| duration.as_millis()),
				)),
				_ => None,
			})
		})
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			// the sequence, the parallel, the tween and the wait
			("run.0".into(), 0, Some(150)),
			("run.1".into(), 0, Some(150)),
			("run.2".into(), 0, Some(100)),
			("run.3".into(), 0, Some(150)),
			// the instant end
			("run.4".into(), 150, Some(0)),
		]);
}

/// A marker a branch reads.
#[derive(Component)]
struct Ripe;

/// A run branching on the world, growing only a ripe leaf.
#[beet_core::test]
async fn branches_on_world_state() {
	for ripe in [false, true] {
		let mut world = world();
		let (site, leaf, _) = picture(&mut world, |leaf| {
			(Sequence::new(), children![
				Action::<(), Outcome>::new_system(
					|_: In<ActionContext>, ripe: Query<(), With<Ripe>>| {
						match ripe.is_empty() {
							true => Outcome::FAIL,
							false => Outcome::PASS,
						}
					}
				),
				grow(leaf, 1., 100),
			])
		});
		if ripe {
			world.entity_mut(leaf).insert(Ripe);
		}
		bake(&mut world, site)
			.await
			.unwrap()
			.xmap(|baked| changes(&baked))
			.len()
			.xpect_eq(ripe as usize);
	}
}

/// A tween interrupted, here by a race, freezes where it was.
#[beet_core::test]
async fn an_interrupted_tween_freezes() {
	let mut world = world();
	let (site, leaf, _) = picture(&mut world, |leaf| {
		(Race::new(), children![
			grow(leaf, 1., 1000),
			EndInDuration::pass(millis(400)),
		])
	});
	let timeline = bake(&mut world, site).await.unwrap();
	changes(&timeline).xpect_eq(vec![(0, 1000), (400, 0)]);
	scale_at(&world, &timeline, 400).xpect_close(0.4);
	scale_at(&world, &timeline, 1000).xpect_close(0.4);
	step(&mut world, 2).await;
	scale_of(&world, leaf).xpect_close(0.4);
}

/// A tween of an attribute not there yet adds it, from the value it gives.
#[beet_core::test]
async fn sets_an_absent_attribute() {
	let mut world = world();
	let (site, leaf, _) = picture(&mut world, |leaf| {
		(
			Tween::new("@opacity", "1")
				.unwrap()
				.from("0")
				.lasting(millis(100)),
			ActionOf(leaf),
		)
	});
	let timeline = bake(&mut world, site).await.unwrap();
	let opacity =
		SceneAddress::parse("leaf/@opacity", AddressRoot::Compiled).unwrap();
	// absent from the scene, and from the timeline's start
	timeline
		.bodies()
		.scene()
		.attribute(&EntityKey::parse("leaf").unwrap(), "opacity")
		.xpect_none();
	let sampler = timeline.sampler(&world).unwrap();
	let at = |time| sampler.sample(millis(time)).unwrap().value(&opacity);
	at(0).xpect_eq(Some(Value::str("0")));
	at(100).xpect_eq(Some(Value::str("1")));
	ElementWorldMut::new(world.entity_mut(leaf))
		.attribute("opacity")
		.cloned()
		.xpect_eq(Some(Value::str("1")));
}

/// One with no `from` is refused, there being nothing to start from.
#[beet_core::test]
async fn refuses_an_absent_attribute_with_no_from() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Tween::new("@opacity", "1").unwrap(), ActionOf(leaf))
	});
	bake(&mut world, site)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("of `@opacity`")
		.xpect_contains("needs a `from`");
}

/// The entity changed is the one `ActionOf` relates the tween, or a group
/// above it, to.
#[beet_core::test]
async fn targets_by_action_of() {
	let mut world = world();
	let (site, leaf, _) = picture(&mut world, |leaf| {
		(Sequence::new(), ActionOf(leaf), children![
			Tween::new("Transform.scale", value!([2., 2., 2.]))
				.unwrap()
				.lasting(millis(100))
		])
	});
	bake(&mut world, site).await.unwrap();
	scale_of(&world, leaf).xpect_eq(2.);
}

/// A type or field that does not exist is named with its tween.
#[beet_core::test]
async fn names_an_unknown_type_or_field() {
	for (field, refusal) in [
		("Nothing.scale", "names a component nothing registers"),
		(
			"Transform.girth",
			"names `girth`, which the component has not",
		),
	] {
		let mut world = world();
		let (site, _, _) = picture(&mut world, |leaf| {
			(Tween::new(field, 1.).unwrap(), ActionOf(leaf))
		});
		bake(&mut world, site)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(format!("of `{field}`"))
			.xpect_contains(refusal);
	}
}

/// Two pictures on the global clock, one paused by its own clock while the
/// other plays on.
#[beet_core::test]
async fn pauses_by_its_own_clock() {
	let mut world = world();
	let (_, playing, playing_root) =
		picture(&mut world, |leaf| grow(leaf, 1., 1000));
	let (_, paused, paused_root) = picture(&mut world, |leaf| {
		(Sequence::new(), RunClock::paused(), children![grow(
			leaf, 1., 1000
		)])
	});
	call(&mut world, playing_root);
	call(&mut world, paused_root);
	step(&mut world, 10).await;
	(scale_of(&world, playing) > 0.).xpect_true();
	scale_of(&world, paused).xpect_eq(0.);
	world
		.entity_mut(paused_root)
		.get_mut::<RunClock>()
		.unwrap()
		.speed = 1.;
	step(&mut world, 4).await;
	(scale_of(&world, paused) > 0.).xpect_true();
}

/// Work beside an animation on the global clock that never settles, ie a
/// busy server, never holds it.
#[beet_core::test]
async fn a_busy_server_never_holds_an_animation() {
	let mut world = world();
	let server = world
		.spawn(Action::<(), Outcome>::new_async(|_: ActionContext| async {
			loop {
				async_ext::yield_now().await;
			}
			#[allow(unreachable_code)]
			Outcome::PASS
		}))
		.id();
	let (_, leaf, root) = picture(&mut world, |leaf| {
		(Sequence::new(), children![
			grow(leaf, 1., 48),
			grow(leaf, 2., 48)
		])
	});
	call(&mut world, server);
	let ended = call(&mut world, root);
	step(&mut world, 12).await;
	ended.get().xpect_eq(Some(Outcome::PASS));
	scale_of(&world, leaf).xpect_eq(2.);
}

/// A run waiting on what a bake cannot supply is refused naming it.
#[beet_core::test]
async fn refuses_a_wait_on_a_person() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Sequence::new(), children![
			grow(leaf, 1., 100),
			ContinueRun::<(), Outcome>::default(),
		])
	});
	bake(&mut world, site)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("nothing left to wake")
		.xpect_contains("ContinueRun");
}

/// Work that never settles, ie a network answer, is refused naming it.
#[beet_core::test]
async fn refuses_work_that_never_settles() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |_| {
		Action::<(), Outcome>::new_async(|_: ActionContext| async {
			time_ext::sleep_millis(5000).await;
			Outcome::PASS
		})
	});
	bake_with(
		&mut world,
		site,
		TimelineBaker::default().with_work_limit(millis(50)),
	)
	.await
	.unwrap_err()
	.to_string()
	.xpect_contains("never settled");
}

/// A timeline with no end is refused naming its loop.
#[beet_core::test]
async fn refuses_an_endless_timeline() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Repeat::new(), children![grow(leaf, 1., 60_000)])
	});
	bake(&mut world, site)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("never ends")
		.xpect_contains("Repeat");
}

/// An entity no scene keys, ie one the run spawned, is refused naming the
/// action that changed it.
#[beet_core::test]
async fn refuses_an_entity_with_no_key() {
	let mut world = world();
	let stray = world.spawn(Transform::default()).id();
	let (site, _, _) = picture(&mut world, |_| grow(stray, 1., 100));
	bake(&mut world, site)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`Tween`")
		.xpect_contains("has no place in the document")
		.xpect_contains("other than by `<InsertInstance>`");
}

/// Minutes of timeline bake without waiting on them.
#[beet_core::test]
async fn bakes_a_long_timeline_at_once() {
	let mut world = world();
	let (site, _, _) = picture(&mut world, |leaf| {
		(Sequence::new(), children![
			grow(leaf, 1., 5 * 60_000),
			grow(leaf, 2., 4 * 60_000),
		])
	});
	let started = Instant::now();
	bake(&mut world, site)
		.await
		.unwrap()
		.timeline()
		.duration()
		.xpect_eq(millis(9 * 60_000));
	// far under the nine it lasts, with room for the tests sharing its thread
	(started.elapsed() < Duration::from_secs(60)).xpect_true();
}

/// The live player and a bake of one run agree at every instant the live
/// clock showed.
#[beet_core::test]
async fn a_bake_and_a_live_run_agree() {
	let run = |leaf: Entity| {
		(Sequence::new(), children![
			(
				Tween::new("Transform.scale", value!([1., 1., 1.]))
					.unwrap()
					.lasting(millis(200))
					.eased(EaseFunction::BackOut),
				ActionOf(leaf)
			),
			(Parallel::new(), children![
				(
					Tween::by("Transform.rotation:z", 90.)
						.unwrap()
						.lasting(millis(130)),
					ActionOf(leaf)
				),
				EndInDuration::pass(millis(70)),
			]),
			grow(leaf, 0.5, 90),
		])
	};
	let mut baked_world = world();
	let (site, _, _) = picture(&mut baked_world, run);
	let timeline = bake(&mut baked_world, site).await.unwrap();

	let mut world = world();
	let (site, leaf, root) = picture(&mut world, run);
	// its own clock, recording, so the instant its first change began is known
	world
		.entity_mut(site)
		.insert((RunClock::default(), TimelinePlayer::recording()));
	let ended = call(&mut world, root);
	let scale = address::<Transform>(&baked_world, "scale");
	let rotation = address::<Transform>(&baked_world, "rotation");
	let mut compared = 0;
	for _ in 0..80 {
		step(&mut world, 1).await;
		let Some(started) = world
			.get::<TimelinePlayer>(site)
			.and_then(TimelinePlayer::recorded)
			.and_then(|recording| recording.timeline().edits().first())
			.map(|(start, _)| *start)
		else {
			continue;
		};
		let time = world.get::<RunClock>(site).unwrap().now() - started;
		let transform = world.get::<Transform>(leaf).unwrap();
		sample::<Vec3>(&baked_world, &timeline, &scale, time)
			.distance(transform.scale)
			.xpect_close_within(0., 1e-4);
		sample::<Quat>(&baked_world, &timeline, &rotation, time)
			.angle_between(transform.rotation)
			.xpect_close_within(0., 1e-3);
		compared += 1;
		if ended.get().is_some() {
			break;
		}
	}
	ended.get().xpect_eq(Some(Outcome::PASS));
	(compared > 10).xpect_true();
}

/// A field a binding values keeps its bound value as a baked timeline is
/// shown at any instant, and after the sync that follows: the leaf's
/// translation, bound to its instance's props, stands while the scale of
/// the same `Transform` is sampled.
#[beet_core::test]
async fn a_sample_keeps_a_bound_field() {
	let mut world =
		(MinimalPlugins, VectorPlugin, SceneStorePlugin, RecordPlugin)
			.into_world();
	world
		.resource::<AppTypeRegistry>()
		.write()
		.register::<Transform>();
	world.insert_resource(TimeUpdateStrategy::ManualDuration(STEP));
	let store = BlobStore::temp();
	store
		.insert(
			&fwd_path!("leaf.bsx"),
			r#"<ListField name="tip"><F64Field/></ListField>
<rect bx:ref="leaf" {Transform{translation: $prop:tip, scale: [0, 0, 1]}}/>
<Tween field="Transform.scale" to=[1, 1, 1] duration="100ms" ease=EaseFunction::Linear {(RunOnReady, ActionOf($entity:leaf))}/>"#,
		)
		.await
		.unwrap();
	let site = load(
		&mut world,
		store,
		r#"<Instance document="leaf.bsx" props={tip: [1, 2, 0]}/>"#,
	)
	.await;
	world
		.run_async_local_then(async move |world| {
			TimelineBaker::default().bake_at(&world, site).await
		})
		.await
		.unwrap();
	let baked = world.get::<BakedTimeline>(site).unwrap().clone();
	let leaf = world
		.query_filtered::<Entity, (With<Element>, With<Transform>)>()
		.single(&world)
		.unwrap();
	let tip = Vec3::new(1., 2., 0.);
	world
		.get::<Transform>(leaf)
		.unwrap()
		.translation
		.xpect_eq(tip);
	let sampler = baked.sampler(&world).unwrap();
	for time in [0, 50, 100, 25] {
		sampler.apply(&mut world, site, millis(time)).unwrap();
		let transform = world.get::<Transform>(leaf).unwrap();
		transform.translation.xpect_eq(tip);
		transform
			.scale
			.x
			.xpect_close_within(time as f32 / 100., 1e-4);
	}
	// the next sync reads the bound value back, so it stands
	step(&mut world, 2).await;
	world
		.get::<Transform>(leaf)
		.unwrap()
		.translation
		.xpect_eq(tip);
}
