//! The render scene layer: the general templates a scene `.bsx` names
//! (`<Scene3d>`, `<Lighting3d/>`, `<Sprite2d/>`, ..), the [`CharacterDrive`]
//! body a `<SetDrive>` moves, and the rule that keeps a loaded scene's
//! transforms propagating.
mod character_drive;
pub use character_drive::*;
mod templates;
use beet_core::prelude::*;
use bevy::prelude::*;
pub use templates::*;

/// Registers the render templates, the [`CharacterDrive`] body and its
/// systems, and the transform-propagation rule. Installs
/// [`AssetTemplatePlugin`], which the templates' asset loads defer `Ready`
/// through.
pub(crate) fn scene_plugin(app: &mut App) {
	app.install_types::<(
		AssetTemplatePlugin,
		MainWindow,
		Scene3d,
		Scene2d,
		WorldScene,
		Sprite2d,
		Lighting3d,
		Ground3d,
		Camera3dLookAt,
	)>()
	.add_plugins(CharacterDrivePlugin)
	.add_observer(propagate_through_ancestors);
}

/// Registers [`CharacterDrive`] and the systems integrating its commanded
/// velocity and crossfading its gait, so a scene spreads `{CharacterDrive}`
/// onto a model to make it follow the agent's `<SetDrive>`.
#[derive(Default)]
pub struct CharacterDrivePlugin;

impl Plugin for CharacterDrivePlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<CharacterDrive>()
			.add_message::<RequestFrame>()
			.add_systems(Update, (drive_character, drive_character_animation));
	}
}

/// Observer: give every transformless ancestor of a newly spatial entity a
/// [`Transform`] and [`Visibility`], up to the first that has one.
///
/// A scene `.bsx` builds under the entry's package-store root, which carries no
/// transform, and bevy's propagation skips any subtree broken by a
/// transformless link, leaving a scene at identity `GlobalTransform`s (a camera
/// stuck at the origin renders nothing). Inert for non-spatial markup, which
/// never adds a `Transform`.
fn propagate_through_ancestors(
	ev: On<Add<Transform>>,
	parents: Query<&ChildOf>,
	transforms: Query<(), With<Transform>>,
	mut commands: Commands,
) {
	for ancestor in parents
		.iter_ancestors(ev.entity)
		.take_while(|ancestor| !transforms.contains(*ancestor))
	{
		commands
			.entity(ancestor)
			.insert((Transform::default(), Visibility::default()));
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn a_spatial_child_propagates_through_its_ancestors() {
		let mut world = World::new();
		world.add_observer(propagate_through_ancestors);
		let root = world.spawn_empty().id();
		let mid = world.spawn(ChildOf(root)).id();
		let leaf = world.spawn((ChildOf(mid), Transform::default())).id();
		world.flush();
		world.entity(root).contains::<Transform>().xpect_true();
		world.entity(mid).contains::<Visibility>().xpect_true();
		world.entity(leaf).contains::<Transform>().xpect_true();
	}

	#[beet_core::test]
	fn non_spatial_markup_stays_transformless() {
		let mut world = World::new();
		world.add_observer(propagate_through_ancestors);
		let root = world.spawn_empty().id();
		world.spawn(ChildOf(root));
		world.flush();
		world.entity(root).contains::<Transform>().xpect_false();
	}
}
