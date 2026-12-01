//! The scene editor: a full screen application editing one scene, outside
//! what it edits.
//!
//! **Edit the scene, never the world.** Every widget here reads and writes
//! the [`SceneDocument`](beet_scene::prelude::SceneDocument) the editor has
//! open, and every live use of the scene follows per component; nothing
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
//! The editor is no part of what it edits, never a toggle mounted over the
//! page: it serves on a route of its own (`<SceneEditor/>` on a page) and is
//! opened on a target ([`SceneTarget`](beet_scene::prelude::SceneTarget)) by
//! an [`EditButton`], the point and edit gesture or its [`DocumentPicker`], and
//! previews the running tree held [`Inert`](beet_core::prelude::Inert),
//! input on it selecting. Selection is a [`SceneSelection`] on the open
//! scene's host, per document rather than global.
mod document_picker;
mod edit_button;
mod entity_inspector;
mod scene_editor;
mod scene_tree;
mod style;
/// Harness for the scene editor tests.
#[cfg(test)]
pub(crate) mod test_ext;

pub use document_picker::*;
pub use edit_button::*;
pub use entity_inspector::*;
pub use scene_editor::*;
pub use scene_tree::*;
use style::*;

use beet_core::prelude::*;

/// Installs the scene editor into the widget set: its widgets by short type
/// path, the systems opening an editor on its target, previewing and
/// following the selection, and its rules.
pub(super) fn scene_editor_plugin(app: &mut App) {
	app.install_types::<(
		SceneEditor,
		SceneTree,
		EntityInspector,
		DocumentPicker,
		ScenePreview,
		EditButton,
	)>()
	.add_observer(open_scene_editors)
	.add_observer(select_in_preview)
	.add_observer(point_and_edit)
	.add_systems(
		Update,
		(
			open_scene_targets,
			clear_stale_selections,
			rebuild_inspectors,
			sync_tree_selection,
			rebuild_document_pickers,
			portal_previews,
		)
			.chain(),
	);
	app.world_mut()
		.get_resource_or_init::<crate::prelude::RuleSet>()
		.extend_rules(scene_editor_rules());
}
