//! Reusable `#[template]` function components.
//!
//! These emit *semantic* classes via [`Classes`]
//! (never `class="…"` strings); the active rule set (Material Design 3 via
//! `MaterialStylePlugin` today) maps those classes to design tokens.
//!
//! Gated behind the `template` feature; rendering targets and styling come from
//! the same DOM + rule machinery as parsed HTML.
//!
//! Grouped by what a widget *is*: [`Icon`] the line icons every control
//! shares, [`controls`] the authored form controls,
//! [`schema_ui`] the ones a schema generates, [`scene_editor`] the ones that
//! edit the scene a page is, [`chrome`] the page frame,
//! [`panes`] a page divided between what it holds, [`browser`] the
//! web-target `<style>`/`<script>` emitters, [`debug`] the ones that
//! surface the running runtime to whoever is working on it, and, with
//! `scripting`, `ScriptPicture` the picture a drawing script draws,
//! `ScriptRecord` a record a drawing script answers, and
//! `InlineSvg` an svg of the package placed inline. Everything is
//! re-exported flat, so an author names a widget, not its domain.
//!
//! **Reactive substrate.** State lives in documents:
//! [`TypedFieldRef`](beet_core::prelude::TypedFieldRef) for a single typed atom and
//! [`ReactiveChildren`](beet_core::prelude::ReactiveChildren) for a list field that
//! materializes one child per item. The full loop — native event then document
//! mutation then change-detected rebuild — is proven by `native_event_drives_list`
//! in `document/reactive_children.rs`, with zero render-target coupling.
//!
//! A DOM widget or a `BlobStore`-backed list is a render-target / storage
//! binding layered on top, not a gap in the substrate: a render backend triggers
//! the native events (see `input/pointer.rs`), and an async store can sync
//! `BlobStore::list()` into a `Vec<_>` field via
//! [`AsyncWorld`](beet_core::prelude::AsyncWorld) when that integration is wanted.
//!
//! **Schema-driven widgets.** Two widgets take a
//! [`ValueSchema`](beet_core::prelude::ValueSchema) rather than authored
//! children: [`DynamicForm`] generates one control per editable leaf and
//! [`DynamicView`] the read side of the same walk. The schema itself is edited
//! as any scene is: it is the fields a document declares, so the scene editor
//! adds, retypes and removes them.
//!
//! A form or view that names no schema takes the one its document declares, so
//! a document read out of a store describes its own widgets.
//!
//! Their reactivity has three independent grains: a leaf's value through its own
//! binding, the layout the *schema* decides (so an edit to its fields
//! regenerates every form and view of that schema), and the controls the *value*
//! decides (a list's rows, a map's entries, an enum's payload, a field whose
//! schema a sibling names). The two rebuild engines behind the last two are
//! internal to the widget set: an author names a widget, never a rebuild.

mod browser;
mod chrome;
mod clipboard;
// a component's values as its type's collection's records, over `beet_scene`
#[cfg(feature = "scene")]
mod component_in_reach;
#[cfg(feature = "scene")]
mod component_record;
// `code_snippet` calls `SyntaxHighlighting`, which is native-only (tree-sitter),
// so mirror its `not(wasm32)` gate.
#[cfg(all(
	feature = "net",
	feature = "syntax_highlighting",
	not(target_arch = "wasm32")
))]
mod code_snippet;
mod controls;
mod debug;
// a tool built from a document, over `beet_scene`'s `RecordRows` and `Draft`
#[cfg(feature = "scene")]
mod designer;
// a group is its page's package's where none is named, `beet_scene`'s
#[cfg(feature = "scene")]
mod group_controls;
#[cfg(feature = "scene")]
mod group_view;
mod icon;
mod listed_members;
#[cfg(feature = "scene")]
mod moderation_controls;
mod roster_view;
// `<InlineSvg src>` reads through `beet_net`'s package files.
#[cfg(all(feature = "net", feature = "scene"))]
mod inline_svg;
// `<Mermaid src>` reads through `beet_net`'s `BlobStore`.
#[cfg(all(feature = "net", feature = "mermaid"))]
mod mermaid;
// what divides a box between terminals, windows and pages
#[cfg(feature = "views")]
mod panes;
// a package's `PermissionRequest` for a record of the user's, `beet_scene`'s
#[cfg(feature = "scene")]
mod permission_prompt;
// which settings are on this device alone, `beet_scene`'s `HomeUnsynced`
#[cfg(feature = "records")]
mod home_notice;
// what a runtime asks its user, `beet_scene`'s `UserRequest`
#[cfg(feature = "scene")]
mod request_prompt;
// a list of records' widgets, `beet_scene`'s `RecordRows`
mod record_action;
#[cfg(feature = "scene")]
mod record_focus;
#[cfg(feature = "scene")]
mod record_list;
#[cfg(feature = "scene")]
mod record_told;
#[cfg(feature = "scene")]
mod row_name;
#[cfg(feature = "scene")]
mod save_place_told;
#[cfg(feature = "scene")]
pub(crate) mod scene_editor;
mod schema_ui;
mod user_account_control;
#[cfg(feature = "records")]
mod user_records_control;
// a drawing script runs on beet_action's `Script`
#[cfg(feature = "scripting")]
mod script_call;
#[cfg(feature = "scripting")]
mod script_picture;
#[cfg(feature = "scripting")]
mod script_record;
/// Shared harness for the widget tests.
#[cfg(test)]
pub(crate) mod test_ext;
mod toast;
// a user's own fields of a component, over `beet_scene`'s layers
#[cfg(feature = "scene")]
mod user_place;
mod widget_plugin;

pub use browser::*;
pub use chrome::*;
pub use clipboard::*;
#[cfg(all(
	feature = "net",
	feature = "syntax_highlighting",
	not(target_arch = "wasm32")
))]
pub use code_snippet::*;
pub use controls::*;
pub use debug::*;
#[cfg(feature = "scene")]
pub use designer::*;
#[cfg(feature = "scene")]
pub use group_controls::*;
pub use icon::*;
#[cfg(all(feature = "net", feature = "scene"))]
pub use inline_svg::*;
#[cfg(all(feature = "net", feature = "mermaid"))]
pub use mermaid::*;
#[cfg(feature = "scene")]
pub use moderation_controls::*;
#[cfg(feature = "views")]
pub use panes::*;
#[cfg(feature = "scene")]
pub use permission_prompt::*;
pub use record_action::*;
#[cfg(feature = "scene")]
pub use record_list::*;
#[cfg(feature = "scene")]
pub use request_prompt::*;
pub use roster_view::*;
#[cfg(feature = "scene")]
pub use row_name::*;
#[cfg(feature = "scene")]
pub use save_place_told::*;
#[cfg(feature = "scene")]
pub use scene_editor::*;
pub use schema_ui::*;
#[cfg(feature = "scripting")]
pub use script_picture::*;
#[cfg(feature = "scripting")]
pub use script_record::*;
pub use toast::*;
pub use user_account_control::*;
#[cfg(feature = "scene")]
pub use user_place::*;
#[cfg(feature = "records")]
pub use user_records_control::*;
pub use widget_plugin::ChromePlugin;
pub use widget_plugin::ControlsPlugin;
#[cfg(feature = "scene")]
pub use widget_plugin::EditorsPlugin;
#[cfg(feature = "scene")]
pub use widget_plugin::GroupsPlugin;
pub(crate) use widget_plugin::widget_plugin;
// `button::Button` collides with bevy's deprecated `bevy::ui::widget::Button`,
// which leaks in via the `beet_core::prelude` glob under `bevy_default`; the
// explicit re-export pins the public `Button`, and downstream `prelude::Button`,
// to this crate's widget.
// A widget file authoring `<Button>` pins it the same way, with its own
// `use crate::prelude::Button`, since two globs offering the name are ambiguous.
pub use controls::button::Button;
// `Icon` likewise, beside the window icon a bevy glob may bring
pub use icon::Icon;
