//! The general render templates, so a scene `.bsx` names `<Scene3d>`,
//! `<Lighting3d/>` or `<Sprite2d/>` instead of a Rust `Startup` system.
//! Registered by [`BeetSpatialPlugins`](crate::prelude::BeetSpatialPlugins).
use beet_core::prelude::*;
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy::world_serialization::WorldAsset;
use bevy::world_serialization::WorldAssetRoot;
use std::f32::consts::PI;

/// A shadow-casting directional key light angled like late afternoon, so
/// `<Lighting3d/>` lights a `.bsx` scene.
#[template]
pub fn Lighting3d() -> impl Bundle {
	(
		DirectionalLight {
			shadow_maps_enabled: true,
			..default()
		},
		Transform::from_rotation(Quat::from_euler(
			EulerRot::ZYX,
			0.0,
			1.0,
			-PI / 4.,
		)),
		CascadeShadowConfigBuilder {
			first_cascade_far_bound: 20.0,
			maximum_distance: 40.0,
			..default()
		}
		.build(),
	)
}

/// A 100x100 muted-green ground plane. A `#[template(system)]` since the mesh +
/// material are assets minted at build time, so `<Ground3d/>` floors a scene.
#[template(system)]
pub fn Ground3d(
	mut meshes: ResMut<Assets<Mesh>>,
	mut materials: ResMut<Assets<StandardMaterial>>,
) -> impl Bundle {
	(
		Mesh3d(meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(50.)))),
		MeshMaterial3d(materials.add(Color::srgb(0.3, 0.5, 0.3))),
	)
}

/// Loads a glb/gltf scene by path and spawns its model as children, the markup
/// form of `WorldAssetRoot(assets.load(path))`, eg
/// `<WorldScene src="misc/fox.glb#Scene0" scale=0.1/>`. A `#[template(system)]`
/// loading through [`BuildAssets`] so `Ready` defers until the scene loads.
/// Named `WorldScene` (not `Scene`) to avoid bevy's `Scene` + beet's `Scene` trait.
///
/// `x`/`y`/`z`/`scale` set the model's transform in Rust because `Transform`
/// cannot be a markup spread (beet registers two `Transform` short paths, so it
/// resolves ambiguously) and a `Vec3` template prop coerces as a string. Other
/// markers (eg `FollowCursor3d`) still spread normally.
#[template(system)]
pub fn WorldScene(
	/// The asset path to load.
	#[prop]
	src: String,
	/// The x position.
	#[prop(default)]
	x: f32,
	/// The y position.
	#[prop(default)]
	y: f32,
	/// The z position.
	#[prop(default)]
	z: f32,
	/// The uniform scale.
	#[prop(default = 1.0_f32)]
	scale: f32,
	mut assets: BuildAssets,
) -> impl Bundle {
	(
		WorldAssetRoot(assets.load::<WorldAsset>(src)),
		Transform::from_xyz(x, y, z).with_scale(Vec3::splat(scale)),
	)
}

/// The runtime's main window, spawned from data: the render binary links winit
/// as a *capability*, so it opens a window only when a scene asks for one. A scene
/// `.bsx` declares `<MainWindow/>` to open the window its `Camera3d` renders to; a
/// headless CLI/server `.bsx` omits it and runs windowless (closing the window does
/// not exit the runtime, see `BeetPlugins`).
///
/// Spawns the [`Window`] as a *root* entity rather than returning it as a bundle,
/// because `<MainWindow/>` is authored inside a scene (eg `<Scene3d>`) and a returned
/// bundle would inherit that parent's [`ChildOf`]. bevy_picking's `PointerTraversal`
/// walks `ChildOf` up to a scene root then jumps to the pointer's window and stops
/// only if that window has no parent; a parented window cycles root<->window forever,
/// hanging the runtime on the first click/hover. Guarded so a scene reload reuses the
/// existing window instead of spawning a second [`PrimaryWindow`].
#[template(system)]
pub fn MainWindow(
	windows: Query<(), With<bevy::window::Window>>,
	mut commands: Commands,
) -> impl Bundle {
	if windows.is_empty() {
		commands.spawn((
			bevy::window::Window::default(),
			bevy::window::PrimaryWindow,
		));
	}
}

/// An identity-transform, visible scene root that hosts 3d scene entities as
/// children, eg `<Scene3d><Camera3d/><Ground3d/></Scene3d>`. The entry's store
/// entity has no transform, so a scene needs this root for child
/// `GlobalTransform`s to propagate. Carries the transform on its own entity
/// alongside the slot, so it emits no wrapper element.
#[template]
pub fn Scene3d() -> impl Bundle {
	rsx! { <span {(Transform::default(), Visibility::default())}><slot/></span> }
}

/// A `Camera3d` placed at `x`/`y`/`z` looking at the origin, eg
/// `<Camera3dLookAt x=0. y=7. z=7./>` for the inverse-kinematics scene. `Transform`
/// can't be a markup spread, so the look-at transform is built here in Rust.
#[template]
pub fn Camera3dLookAt(
	/// The x position.
	#[prop(default)]
	x: f32,
	/// The y position.
	#[prop(default)]
	y: f32,
	/// The z position.
	#[prop(default)]
	z: f32,
) -> impl Bundle {
	(
		Camera3d::default(),
		Transform::from_xyz(x, y, z).looking_at(Vec3::ZERO, Vec3::Y),
	)
}

/// The 2d counterpart of [`Scene3d`]: an identity-transform, visible root that hosts
/// 2d scene entities as children, eg `<Scene2d><Camera2d/><SpaceScene/></Scene2d>`.
/// Same role as [`Scene3d`] (a transform root the entry's transformless store entity
/// lacks), kept separate so a 2d `.bsx` reads in its own dimension.
#[template]
pub fn Scene2d() -> impl Bundle {
	rsx! { <span {(Transform::default(), Visibility::default())}><slot/></span> }
}

/// Loads an image by path into a [`Sprite`], the 2d counterpart of [`WorldScene`],
/// eg `<Sprite2d src="spaceship_pack/ship_2.png" scale=0.5/>`. A `#[template(system)]`
/// loading the image through [`BuildAssets`] so `Ready` defers until it loads;
/// `x`/`y`/`z`/`scale` set the transform in Rust (a `Vec3` markup prop coerces as a
/// string). Other markers (eg `FollowCursor2d`, `RotateToVelocity2d`) spread normally.
#[template(system)]
pub fn Sprite2d(
	/// The asset path to load.
	#[prop]
	src: String,
	/// The x position.
	#[prop(default)]
	x: f32,
	/// The y position.
	#[prop(default)]
	y: f32,
	/// The z position.
	#[prop(default)]
	z: f32,
	/// The uniform scale.
	#[prop(default = 1.0_f32)]
	scale: f32,
	mut assets: BuildAssets,
) -> impl Bundle {
	(
		Sprite {
			image: assets.load(src),
			..default()
		},
		Transform::from_xyz(x, y, z).with_scale(Vec3::splat(scale)),
	)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::window::Window;

	// `<MainWindow/>` is authored inside a scene, so a returned `Window` bundle would
	// inherit the scene root's `ChildOf`. bevy_picking's `PointerTraversal` walks
	// `ChildOf` up to a scene root then jumps to the pointer's window, halting only if
	// that window is itself a root; a parented window makes pointer propagation cycle
	// root<->window forever, hanging the runtime on the first click. So the window must be
	// a root regardless of where `<MainWindow/>` sits in the markup.
	#[beet_core::test]
	fn app_window_spawns_root_window() {
		let mut world = TemplatePlugin::world();
		// `<MainWindow/>` nested under a host, so its template entity has a `ChildOf`.
		world
			.spawn_template(rsx! { <span><MainWindow/></span> })
			.unwrap();
		world.flush();

		let mut windows = world.query_filtered::<Entity, With<Window>>();
		let window = windows
			.iter(&world)
			.next()
			.expect("MainWindow spawned a window");
		// the window is a root, so pointer propagation terminates at it.
		world.get::<ChildOf>(window).xpect_none();
		// guarded so a reload reuses the window rather than adding a second.
		windows.iter(&world).count().xpect_eq(1);
	}
}
