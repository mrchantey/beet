//! The scene editor's classes and their rules, colocated with the widgets that
//! emit them and registered into the global [`RuleSet`] at build.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::style::properties::*;
use crate::prelude::*;
use crate::style::*;
use crate::style::material::*;
use beet_core::prelude::*;

// ── Class names ─────────────────────────────────────────────────────────────────

/// The editor's frame: the picker, the tree, and beside them the work.
pub(crate) const SCENE_EDITOR: ClassName = ClassName::new_static("scene-editor");
/// The work's column, the preview and the inspector.
pub(crate) const SCENE_EDITOR_WORK: ClassName = ClassName::new_static("scene-editor-work");
/// The picker's column.
pub(crate) const SCENE_EDITOR_PICKER: ClassName = ClassName::new_static("scene-editor-picker");
/// The tree's column.
pub(crate) const SCENE_EDITOR_TREE: ClassName = ClassName::new_static("scene-editor-tree");
/// The preview's column.
pub(crate) const SCENE_EDITOR_PREVIEW: ClassName = ClassName::new_static("scene-editor-preview");
/// The preview pane, the portal's holder.
pub(crate) const SCENE_PREVIEW: ClassName = ClassName::new_static("scene-preview");
/// The document picker.
pub(crate) const DOCUMENT_PICKER: ClassName = ClassName::new_static("document-picker");
/// One document of the picker, openable.
pub(crate) const DOCUMENT_PICKER_ROW: ClassName = ClassName::new_static("document-picker-row");
/// The picker's new document control.
pub(crate) const DOCUMENT_PICKER_NEW: ClassName = ClassName::new_static("document-picker-new");
/// The open scene's edit status, above the tree.
pub(crate) const SCENE_EDIT_STATUS: ClassName = ClassName::new_static("scene-edit-status");
/// The open scene's undo and redo, above the tree.
pub(crate) const SCENE_HISTORY: ClassName = ClassName::new_static("scene-history");
/// The inspector's column.
pub(crate) const SCENE_EDITOR_INSPECTOR: ClassName = ClassName::new_static("scene-editor-inspector");
/// The tree itself, the rows' holder.
pub(crate) const SCENE_TREE: ClassName = ClassName::new_static("scene-tree");
/// One row of the tree, selectable.
pub(crate) const SCENE_TREE_ROW: ClassName = ClassName::new_static("scene-tree-row");
/// The guide glyphs drawing a row's place in the tree.
pub(crate) const SCENE_TREE_GUIDES: ClassName = ClassName::new_static("scene-tree-guides");
/// The inspector itself, its generation's holder.
pub(crate) const SCENE_INSPECTOR: ClassName = ClassName::new_static("scene-inspector");
/// The inspector's header: the entity's title and the structural edits.
pub(crate) const SCENE_INSPECTOR_HEADER: ClassName = ClassName::new_static("scene-inspector-header");
/// The selected entity's title in the inspector's header.
pub(crate) const SCENE_INSPECTOR_TITLE: ClassName = ClassName::new_static("scene-inspector-title");
/// The header's row of structural edits.
pub(crate) const SCENE_INSPECTOR_ACTIONS: ClassName = ClassName::new_static("scene-inspector-actions");

// ── Rules ─────────────────────────────────────────────────────────────────────

/// Every rule the scene editor's classes need, in cascade order.
pub(super) fn scene_editor_rules() -> Vec<Rule> {
	let mut rules = vec![
		scene_editor(),
		scene_editor_work(),
		scene_editor_work_terminal(),
		scene_editor_picker(),
		scene_editor_picker_terminal(),
		scene_editor_tree(),
		scene_editor_tree_terminal(),
		scene_editor_preview(),
		scene_editor_preview_terminal(),
		scene_editor_inspector(),
		scene_editor_inspector_terminal(),
		document_picker(),
		document_picker_new(),
		document_picker_row(),
		scene_editor_panes(),
		scene_tree_row(),
		scene_tree_row_active(),
		scene_tree_row_selected(),
		scene_tree_guides(),
		scene_inspector_header(),
		scene_inspector_actions(),
		scene_inspector_title(),
		scene_edit_status(),
		scene_history(),
	];
	rules.extend(classes::focus_mark(Selector::class(DOCUMENT_PICKER_ROW)));
	rules
}

/// The editor frame: the rails beside the preview and the inspector, a column
/// with no room left on its row moving beneath, so a narrower surface keeps as
/// much of it side by side as fits.
fn scene_editor() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDITOR))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Horizontal)
		.with_value(style::properties::FlexWrapProp, FlexWrap::Wrap)
		.with_value(style::properties::AlignItemsProp, AlignItems::Stretch)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.))
		.with_value(style::properties::RowGapProp, Length::Rem(1.))
}

/// The preview and the inspector, side by side in what the rails leave where
/// both fit, else the inspector beneath the preview.
fn scene_editor_work() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDITOR_WORK))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Horizontal)
		.with_value(style::properties::FlexWrapProp, FlexWrap::Wrap)
		.with_value(style::properties::AlignItemsProp, AlignItems::Stretch)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.))
		.with_value(style::properties::RowGapProp, Length::Rem(1.))
		.with_value(style::properties::FlexGrowProp, 1_f32)
		.with_value(style::properties::FlexBasisProp, Length::Rem(20.))
		.with_value(style::properties::MinWidth, Length::Px(0.))
}

/// The terminal's work column, in cells: beside the rails with room for the
/// preview's prose.
fn scene_editor_work_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SCENE_EDITOR_WORK))
		.with_value(style::properties::FlexBasisProp, Length::Rem(40.))
}

/// The tree's column: a fixed rail on the web, on a low surface so the
/// selection reads against it. Inset horizontally only, so its first row
/// lines up with the inspector's title beside it.
fn scene_editor_tree() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDITOR_TREE))
		.with_value(style::properties::Width, Length::Rem(20.))
		.with_value(style::properties::MinWidth, Length::Rem(14.))
		.with_token(style::properties::BackgroundColor, colors::SurfaceContainerLow).unwrap()
		.with_token(ShapeProps, geometry::ShapeSmall).unwrap()
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(0.5),
			right: Length::Rem(0.5),
			..Spacing::DEFAULT
		})
}

/// The terminal's tree rail, in cells: wide enough for three guide columns
/// and a label keyed by its place before wrapping.
fn scene_editor_tree_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SCENE_EDITOR_TREE))
		.with_value(style::properties::Width, Length::Rem(42.))
		.with_value(style::properties::MinWidth, Length::Rem(28.))
}

/// The terminal's picker rail, in cells: wide enough for a document's path.
fn scene_editor_picker_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SCENE_EDITOR_PICKER))
		.with_value(style::properties::Width, Length::Rem(28.))
		.with_value(style::properties::MinWidth, Length::Rem(20.))
}

/// The picker's column: a narrow rail of the package's documents, never
/// narrower than its new document field.
fn scene_editor_picker() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDITOR_PICKER))
		.with_value(style::properties::Width, Length::Rem(16.))
		.with_value(style::properties::MinWidth, Length::Rem(15.))
}

/// The preview's column, the wider of the two: the running tree shown where it
/// stands.
fn scene_editor_preview() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDITOR_PREVIEW))
		.with_value(style::properties::FlexGrowProp, 2_f32)
		.with_value(style::properties::FlexBasisProp, Length::Rem(20.))
		.with_value(style::properties::MinWidth, Length::Px(0.))
		.with_token(style::properties::BackgroundColor, colors::SurfaceContainerLowest).unwrap()
}

/// The terminal's preview, in cells: a readable line of prose.
fn scene_editor_preview_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SCENE_EDITOR_PREVIEW))
		.with_value(style::properties::FlexBasisProp, Length::Rem(40.))
}

/// The picker: its rows, then a line apart, the new document control.
fn document_picker() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DOCUMENT_PICKER))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::RowGapProp, Length::Rem(1.))
}

/// The new document control: its labelled field above its button.
fn document_picker_new() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DOCUMENT_PICKER_NEW))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::AlignItemsProp, AlignItems::Start)
}

/// The tree, the preview and the inspector: each a block holding what it
/// generates, so its rows stack in document order.
fn scene_editor_panes() -> Rule {
	Rule::new()
		.with_selector(Selector::AnyOf(vec![
			Selector::class(SCENE_TREE),
			Selector::class(SCENE_PREVIEW),
			Selector::class(SCENE_INSPECTOR),
		]))
		.with_value(style::properties::DisplayProp, Display::Block)
}

/// A picker row, a tree row's look.
fn document_picker_row() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DOCUMENT_PICKER_ROW))
		.with_value(style::properties::DisplayProp, Display::Block)
		.with_value(style::properties::CursorProp, Cursor::Pointer)
		.with_token(style::properties::ForegroundColor, colors::OnSurfaceVariant).unwrap()
}

/// The inspector's column, never beside the preview with less room than a
/// component's card takes around a field.
fn scene_editor_inspector() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDITOR_INSPECTOR))
		.with_value(style::properties::FlexGrowProp, 1_f32)
		.with_value(style::properties::FlexBasisProp, Length::Rem(18.))
		.with_value(style::properties::MinWidth, Length::Px(0.))
}

/// The terminal's inspector, in cells: a component's card around a field.
fn scene_editor_inspector_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SCENE_EDITOR_INSPECTOR))
		.with_value(style::properties::FlexBasisProp, Length::Rem(28.))
}

/// A tree row: a full-width block so the whole row is the click target, the
/// muted ink of a navigation item, a pointer to say it is one.
fn scene_tree_row() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_TREE_ROW))
		.with_value(style::properties::DisplayProp, Display::Block)
		.with_value(style::properties::CursorProp, Cursor::Pointer)
		.with_token(style::properties::ForegroundColor, colors::OnSurfaceVariant).unwrap()
		.with_token(ShapeProps, geometry::ShapeExtraSmall).unwrap()
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(0.5),
			right: Length::Rem(0.5),
			..Spacing::DEFAULT
		})
}

/// A hovered or focused row, lifted so the keyboard's place in the tree is
/// visible.
fn scene_tree_row_active() -> Rule {
	let active = |state: ElementState| {
		Selector::AllOf(vec![
			Selector::class(SCENE_TREE_ROW),
			Selector::state(state),
		])
	};
	Rule::new()
		.with_selector(Selector::AnyOf(vec![
			active(ElementState::Focused),
			active(ElementState::Hovered),
		]))
		.with_token(style::properties::ForegroundColor, colors::OnSurface).unwrap()
		.with_token(style::properties::BackgroundColor, colors::SurfaceContainerHigh).unwrap()
}

/// The selected row: primary ink on a raised surface, the same treatment the
/// sidebar gives the current page. An attribute selector, so it works the
/// same on both targets.
fn scene_tree_row_selected() -> Rule {
	Rule::new()
		.with_selector(Selector::AllOf(vec![
			Selector::class(SCENE_TREE_ROW),
			Selector::attribute("aria-selected", Some("true".into())),
		]))
		.with_token(style::properties::ForegroundColor, colors::Primary).unwrap()
		.with_token(style::properties::BackgroundColor, colors::SurfaceContainerHighest).unwrap()
		.with_token(style::properties::FontWeightProp, typography::WeightMedium).unwrap()
}

/// The guide glyphs: faint, so the labels read first.
fn scene_tree_guides() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_TREE_GUIDES))
		.with_token(style::properties::ForegroundColor, colors::Outline).unwrap()
}

/// The inspector's header: the title over the row of structural edits, with
/// the form a gap below.
fn scene_inspector_header() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_INSPECTOR_HEADER))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::AlignItemsProp, AlignItems::Start)
		.with_value(style::properties::RowGapProp, Length::Rem(0.5))
		.with_value(style::properties::MarginProp, Spacing {
			bottom: Length::Rem(1.),
			..Spacing::DEFAULT
		})
}

/// The header's buttons, side by side.
fn scene_inspector_actions() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_INSPECTOR_ACTIONS))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Horizontal)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Px(0.))
}

/// The selected entity's title, at the weight of a group heading.
fn scene_inspector_title() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_INSPECTOR_TITLE))
		.with_token(TypographyProps, typography::TitleMedium).unwrap()
}

/// The edit status: its note above its button, the tree's column being
/// narrow, and a gap before the tree.
fn scene_edit_status() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_EDIT_STATUS))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::AlignItemsProp, AlignItems::Start)
}

/// The undo and redo buttons, side by side.
fn scene_history() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SCENE_HISTORY))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Horizontal)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
}
