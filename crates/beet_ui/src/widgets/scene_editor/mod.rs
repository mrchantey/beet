//! The scene editor: a full screen tool editing one scene, outside
//! what it edits.
//!
//! **Edit the scene, never the world.** Every widget here reads and writes
//! the [`SceneDocument`](beet_scene::prelude::SceneDocument) the editor has
//! open, and every live instance of the scene follows per component; nothing
//! reaches into a live entity. The editor is therefore the same generated
//! machinery as any other document editor: the [`EntityInspector`] is a
//! [`DynamicForm`](super::DynamicForm) over the keyed component map the
//! selected entity is, at its path, the [`SceneTree`] a generation over the
//! document's entities, and a reparent is the `ChildOf` entry's entity picker.
//! *When* a control's edit lands is its
//! [`WritePolicy`](beet_core::prelude::WritePolicy): text as typed, so the
//! preview follows each key; a reference or a number on blur, so a pick
//! refined key by key restructures the scene once.
//!
//! The editor is no part of what it edits: it serves on a route of its own,
//! whose url names its target, a scene and an entity in it
//! ([`SceneTarget`](beet_scene::prelude::SceneTarget)). An [`EditButton`],
//! the point and edit gesture and its [`DocumentPicker`] open it by
//! navigating there ([`OpenSceneEditor`]), and it previews the running tree
//! held [`Inert`](beet_core::prelude::Inert), input on it selecting. Selection is a [`SceneSelection`] on the open
//! scene's host, per document rather than global.
//!
//! Every edit the editor applies is kept in the open scene's
//! [`EditHistory`](beet_scene::prelude::EditHistory), a timeline of its
//! edits in wall time, so [`SceneHistory`]'s undo and redo, and the keys
//! ctrl+z, ctrl+shift+z and ctrl+y, step back and forth along it, one edit
//! at a time however many fields it wrote. A field whose type has a
//! [`FieldView`](beet_core::prelude::FieldView), ie a rotation or a color,
//! is inspected by its parts, yaw, pitch and roll or lightness, chroma, hue
//! and alpha, a part's edit writing the whole field, so one undo reverts it.
//! Any type gains this by registering its `ReflectFieldView`, with no widget
//! of its own.
//!
//! One inspector leaves the editor: the [`ComponentInspector`], placed in a
//! page, is one component as its user wears it, the nearest carrying it, a
//! form of its fields whose edits are the user's own ([`UserFields`](beet_scene::prelude::UserFields)), at
//! the reach they choose, this site or everywhere. It is the color schemes
//! page's palette editor, aimed at the site's `Theme`.
mod component_inspector;
mod document_picker;
mod edit_button;
mod edit_status;
mod entity_inspector;
mod scene_editor;
mod scene_history;
mod scene_tree;
mod style;
/// Harness for the scene editor tests.
#[cfg(test)]
pub(crate) mod test_ext;

pub use component_inspector::*;
pub use document_picker::*;
pub use edit_button::*;
pub use edit_status::*;
pub use entity_inspector::*;
pub use scene_editor::*;
pub use scene_history::*;
pub use scene_tree::*;
use style::*;

use beet_core::prelude::*;
use beet_scene::prelude::SceneTarget;

/// Installs the scene editor into the widget set: its widgets by short type
/// path, the systems opening an editor on its target, previewing and
/// following the selection, and its rules.
pub(super) fn scene_editor_plugin(app: &mut App) {
	app.install_types::<(
		CorePlugin,
		beet_scene::prelude::TimelinePlugin,
		SceneHistory,
		SceneEditor,
		SceneTree,
		EntityInspector,
		DocumentPicker,
		ScenePreview,
		EditButton,
		SceneEditStatus,
		ComponentInspector,
	)>()
	// reaching for one boots a page's runtime ([`PreBoot::INTENT`])
	.register_type_data::<EditButton, ReflectNeedsRuntime>()
	// its form is generated in the runtime, from the component it finds
	.register_type_data::<ComponentInspector, ReflectNeedsRuntime>()
	// a color inspected by its perceptual parts, a rotation, by
	// `TimelinePlugin`, by its angles
	.register_type::<bevy::color::Oklcha>()
	// a picker's row, cloned from its `<template>` as the package lists
	.register_type::<DocumentPickerRow>()
	.register_type_data::<bevy::color::Color, ReflectFieldView>()
	.add_observer(select_in_preview)
	.install_types::<(
		crate::prelude::IntentTokensPlugin,
		scene_history::HistoryIntents,
	)>()
	.add_observer(step_on_intent)
	.add_observer(point_and_edit)
	.add_observer(land_typed_edits)
	.add_observer(follow_package_reload)
	// an inspector is aimed once what it inspects is built, then sends its
	// edits and follows its component, before its controls follow it
	.add_systems(
		Update,
		(
			(Inspection::aim, Inspection::sync)
				.chain()
				.before(crate::prelude::FormSyncSet),
			// a page renders once its controls hold what the aim filled
			Inspection::release.after(crate::prelude::FormSyncSet),
		)
			.run_if(any_with_component::<Inspection>),
	)
	// generations of the open scene, run in the document sync's rebuild phase
	// so a control's edit and the widgets reading it agree within a pass, and
	// in a schedule of their own a route runs once it opened an editor
	// ([`SceneEditorSync`])
	.add_systems(RecordSync, editor_systems().in_set(RecordSyncSet::Rebuild))
	.add_systems(SceneEditorSync, editor_systems())
	.add_message::<RequestFrame>()
	.add_systems(PostUpdate, request_moved_frame);
	app.world_mut()
		.global_mut()
		.get_or_init::<crate::prelude::RuleSet>()
		.extend_rules(scene_editor_rules())
		.insert_rule(history_bindings());
}

/// Requests the next frame while this one moved an editor's selection or its
/// target, which the widgets following it read in the next frame's record sync:
/// a row picked by a key or a click would else show in the inspector only once
/// something more was pressed.
fn request_moved_frame(
	moved: Query<(), Or<(Changed<SceneSelection>, Changed<SceneTarget>)>>,
	mut frames: MessageWriter<RequestFrame>,
) {
	if !moved.is_empty() {
		frames.write(RequestFrame);
	}
}

/// The editor's systems in order: each editor opened on its target, then the
/// widgets generated from what is open.
fn editor_systems()
-> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
	(
		open_scene_targets,
		clear_stale_selections,
		rebuild_inspectors,
		sync_tree_selection,
		rebuild_edit_statuses,
		mark_unwritten_edits,
		disable_history_ends,
		portal_previews,
	)
		.chain()
		.into_configs()
}
