//! The demo agents' `#[template]` forms, so a scene `.bsx` names `<Foxie>` or
//! `<Flock/>`; the general render templates are `beet_spatial`'s. Registered by
//! [`beet_extra_bevy_default_plugin`](crate::prelude::beet_extra_bevy_default_plugin).
use crate::beet::prelude::*;
use crate::components::KeyboardController;
use crate::components::WrapAround;
use crate::components::spawn_ui_terminal;
use beet_core::prelude::*;
use bevy::prelude::*;





/// A terminal-style log UI. A `#[template(system)]` returning `()` since
/// [`spawn_ui_terminal`] spawns the UI tree top-level via [`Commands`] rather
/// than returning a bundle. `<UiTerminal/>` renders agent log output; pass
/// `input=true` (`<UiTerminal input=true/>`) to add the prompt row so the user
/// can type sentences that drive a [`TriggerWithUserSentence`] agent.
#[template(system)]
pub fn UiTerminal(
	#[prop(default)] input: bool,
	commands: Commands,
) -> impl Bundle {
	spawn_ui_terminal(commands, input);
}

/// The animated fox agent: loads `misc/fox.glb` and its idle (`Animation0`) + walk
/// (`Animation1`) `AnimationGraph` through the deferred [`BuildAssets`] path, so
/// `Ready` waits for every clip and the glb scene before the tree runs.
/// Hosts the behavior tree as children via `<slot/>` and carries the
/// [`AnimationGraphClips`] those children resolve clips against
/// (`<PlayAnimation clip="misc/fox.glb#Animation1"/>`). A `.bsx` authors
/// `<Foxie scale=0.1>`; the scene supplies the steer target as a spread
/// (`{SteerTarget::Entity($entity:cheese)}`), and steering components ride the same tag.
#[template(system)]
pub fn Foxie(
	#[prop(default = 1.0_f32)] scale: f32,
	mut graphs: ResMut<Assets<AnimationGraph>>,
	mut assets: BuildAssets,
) -> impl Bundle {
	let clips = vec![
		"misc/fox.glb#Animation0".to_string(),
		"misc/fox.glb#Animation1".to_string(),
	];
	// the `<span>` hosts the behavior-tree `<slot/>` children: `rsx!` has no
	// headless tag taking spreads (BSX's `<Entity>`, its `<>..</>` takes none),
	// and the inert `Element` is harmless on a render entity.
	rsx! {
		<span {(
			WorldAssetRoot(assets.load::<WorldAsset>("misc/fox.glb#Scene0")),
			Transform::from_scale(Vec3::splat(scale)),
			AnimationGraphClips::build(&clips, &mut graphs, &mut assets),
		)}><slot/></span>
	}
}



/// The keyboard-movable target for the inverse-kinematics arm: a blue sphere with a
/// [`KeyboardController`], the data form of the imperative `inverse_kinematics`
/// target spawn. A thin `#[template(system)]` because the sphere mints `Mesh` +
/// `StandardMaterial` assets, which are not markup values; the arm itself is authored
/// in `.bsx` (a `<WorldScene>` with `{(IkSpawner, TargetEntity::Other($entity:target))}`)
/// pointed at this target by `bx:ref`.
#[template(system)]
pub fn IkTarget(
	mut meshes: ResMut<Assets<Mesh>>,
	mut materials: ResMut<Assets<StandardMaterial>>,
) -> impl Bundle {
	(
		KeyboardController::default(),
		Transform::from_xyz(0., 1.5, 2.5).looking_to(-Vec3::Z, Vec3::Y),
		Mesh3d(meshes.add(Sphere::new(0.2))),
		MeshMaterial3d(materials.add(StandardMaterial {
			base_color: bevy::color::palettes::tailwind::BLUE_500.into(),
			unlit: true,
			..default()
		})),
	)
}



/// A 2d steering agent that seeks a target forever: a sprite with the force/steer
/// bundles, `RotateToVelocity2d`, a [`Seek`] action, and the [`RunOnReady`] that
/// kicks the action into `Running` once the deferred sprite image has loaded. The
/// data form of the imperative `seek` setup, so
/// `<SeekAgent2d src="..." {SteerTarget::Entity($entity:planet)}/>` flies a ship at a
/// markup-referenced target. The image loads through [`BuildAssets`] so the run
/// defers until it exists; the target rides a spread that resolves the ref into the
/// `SteerTarget::Entity` variant.
#[template(system)]
pub fn SeekAgent2d(
	#[prop] src: String,
	#[prop(default = 1.0_f32)] scale: f32,
	#[prop(default = 500.0_f32)] scaled_dist: f32,
	mut assets: BuildAssets,
) -> impl Bundle {
	(
		Sprite {
			image: assets.load(src),
			..default()
		},
		Transform::from_scale(Vec3::splat(scale)),
		RotateToVelocity2d,
		WrapAround,
		ForceBundle::default(),
		SteerBundle::default().scaled_dist(scaled_dist),
		// the seek runs on a behavior child wired back to this agent via `ActionOf`,
		// so it resolves its steering components here. A self-contained `Seek` on this
		// (child-of-scene) entity would instead resolve its agent to the scene root,
		// which has no steering (see `ActionOfQuery`); mirrors `FetchFox`'s wiring.
		OnSpawn::new(|agent| {
			let agent_id = agent.id();
			agent.world_scope(|world| {
				world.spawn((
					ChildOf(agent_id),
					ActionOf(agent_id),
					RunOnReady,
					Seek,
				));
			});
		}),
	)
}

/// Spawns a flock of `count` boids, the data form of the imperative `flock` spawn
/// loop, so `<Flock count=300/>` fills a 2d scene with group-steering agents. Markup
/// has no loop, so the per-boid bundle (sprite + force/steer bundles + the group
/// behaviors `Separate`/`Align`/`Cohere`/`Wander`, each called once spawned) is
/// built here in Rust. The boids spawn at world positions, so they are top-level (not
/// children of the inert template host).
#[template(system)]
pub fn Flock(
	#[prop(default = 300_usize)] count: usize,
	mut rand: ResMut<FastRandom>,
	mut assets: BuildAssets,
	mut commands: Commands,
) -> impl Bundle {
	let ship = assets.load::<Image>("spaceship_pack/ship_2.png");
	// pixel space, so scale the steering params up from their 0..1 defaults.
	const SCALE: f32 = 100.;
	for _ in 0..count {
		let position = Vec3::random_in_sphere(&mut rand.0).with_z(0.) * 500.;
		commands
			.spawn((
				Sprite {
					image: ship.clone(),
					..default()
				},
				Transform::from_translation(position)
					.with_scale(Vec3::splat(0.5)),
				RotateToVelocity2d,
				WrapAround,
				ForceBundle::default(),
				SteerBundle::default().scaled_dist(SCALE),
				VelocityScalar(Vec3::new(1., 1., 0.)),
				GroupSteerAgent,
				Separate::<GroupSteerAgent>::new(1.).scaled_dist(SCALE),
				Align::<GroupSteerAgent>::new(1.).scaled_dist(SCALE),
				Cohere::<GroupSteerAgent>::new(1.).scaled_dist(SCALE),
				Wander::new(1.).scaled_dist(SCALE),
			))
			.call::<(), Outcome>((), OutHandler::default());
	}
}

/// A tiled starfield backdrop behind a 2d scene, the data form of the imperative
/// `space_scene`, so `<SpaceScene/>` backs a 2d `.bsx`. A `#[template(system)]`
/// loading the image through [`BuildAssets`] so `Ready` defers until it loads.
#[template(system)]
pub fn SpaceScene(mut assets: BuildAssets) -> impl Bundle {
	(
		Transform::from_translation(Vec3::new(0., 0., -1.))
			.with_scale(Vec3::splat(100.)),
		Sprite {
			image: assets.load("space_background/Space_Stars2.png"),
			image_mode: SpriteImageMode::Tiled {
				tile_x: true,
				tile_y: true,
				stretch_value: 0.02,
			},
			..default()
		},
	)
}
