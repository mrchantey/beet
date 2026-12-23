//! The designer's classes and their rules, colocated with the template that
//! emits them and registered into the global [`RuleSet`] at build.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::style::properties::*;
use crate::prelude::*;
use crate::style::*;
use crate::style::material::*;
use beet_core::prelude::CommittableRow;
use beet_core::prelude::RowMark;

// ── Class names ─────────────────────────────────────────────────────────────────

/// The designer: the stage beside the panel, wrapping where narrow.
pub(crate) const DESIGNER: ClassName = ClassName::new_static("designer");
/// The stage, the preview and the page's own drawings, held in view.
pub(crate) const DESIGNER_STAGE: ClassName = ClassName::new_static("designer-stage");
/// The panel: the designs, then the editor.
pub(crate) const DESIGNER_PANEL: ClassName = ClassName::new_static("designer-panel");
/// The editor of the open design.
pub(crate) const DESIGNER_EDITOR: ClassName = ClassName::new_static("designer-editor");
/// The labelled name field.
pub(crate) const DESIGNER_NAME: ClassName = ClassName::new_static("designer-name");
/// The draft's row of verbs.
pub(crate) const DESIGNER_ACTIONS: ClassName = ClassName::new_static("designer-actions");
/// The labelled changes field.
pub(crate) const DESIGNER_CHANGES: ClassName = ClassName::new_static("designer-changes");
/// The list of designs.
pub(crate) const DESIGNER_ROWS: ClassName = ClassName::new_static("designer-rows");
/// One design's controls.
pub(crate) const DESIGNER_ROW: ClassName = ClassName::new_static("designer-row");
/// A design's open control, its thumbnail and name.
pub(crate) const DESIGNER_OPEN: ClassName = ClassName::new_static("designer-open");
/// A design's thumbnail.
pub(crate) const DESIGNER_THUMBNAIL: ClassName = ClassName::new_static("designer-thumbnail");
/// A design's revert, a file the user changed alone.
pub(crate) const DESIGNER_REVERT: ClassName = ClassName::new_static("designer-revert");
/// A design's commit, a row its author may commit alone.
pub(crate) const DESIGNER_COMMIT: ClassName = ClassName::new_static("designer-commit");
/// A design's rename, the user's own alone.
pub(crate) const DESIGNER_RENAME: ClassName = ClassName::new_static("designer-rename");
/// A design's delete, the user's own alone.
pub(crate) const DESIGNER_DELETE: ClassName = ClassName::new_static("designer-delete");

/// Viewport width (px) at or below which the stage scrolls with the panel
/// rather than holding in view, as it then stacks above it.
const STAGE_STICKY_MIN_PX: u32 = 960;

// ── Rules ─────────────────────────────────────────────────────────────────────

/// Every rule the designer's classes need, in cascade order.
pub(crate) fn designer_rules() -> Vec<Rule> {
	let mut rules = vec![
		designer(),
		designer_panel(),
		designer_stage(),
		designer_stage_narrow(),
		designer_actions(),
		designer_column(DESIGNER_EDITOR, 1.),
		designer_column(DESIGNER_NAME, 0.3),
		designer_column(DESIGNER_CHANGES, 0.3),
		designer_column(DESIGNER_ROWS, 0.3),
		designer_row(),
		designer_open(),
		designer_thumbnail(),
		designer_changes_text(),
	];
	rules.extend(designer_verbs());
	rules
}

/// The stage beside the panel, wrapping below it where narrow.
fn designer() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER))
		.with_value(DisplayProp, Display::Flex)
		.with_value(FlexWrapProp, FlexWrap::Wrap)
		.with_value(AlignItemsProp, AlignItems::Start)
		.with_value(ColumnGapProp, Length::Rem(1.))
		.with_value(RowGapProp, Length::Rem(1.))
}

/// The panel: a column sharing the row with the stage.
fn designer_panel() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER_PANEL))
		.with_value(DisplayProp, Display::Flex)
		.with_value(FlexDirectionProp, Direction::Vertical)
		.with_value(AlignItemsProp, AlignItems::Stretch)
		.with_value(RowGapProp, Length::Rem(1.))
		.with_value(FlexGrowProp, 1_f32)
		.with_value(FlexBasisProp, Length::Rem(18.))
		.with_value(MinWidth, Length::Rem(0.))
}

/// The stage: a column held in view as the panel scrolls, scrolling itself
/// where the window is shorter than it is.
fn designer_stage() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER_STAGE))
		.with_value(DisplayProp, Display::Flex)
		.with_value(FlexDirectionProp, Direction::Vertical)
		.with_value(RowGapProp, Length::Rem(1.))
		.with_value(FlexGrowProp, 1_f32)
		.with_value(FlexBasisProp, Length::Rem(16.))
		.with_value(MinWidth, Length::Rem(0.))
		.with_value(PositionProp, Position::Sticky)
		.with_value(InsetTop, Length::Rem(1.))
		.with_value(MaxHeight, Length::ViewportHeight(90.))
		.with_value(OverflowYProp, Overflow::Auto)
}

/// Stacked above the panel, the stage scrolls with it, whole.
fn designer_stage_narrow() -> Rule {
	Rule::new()
		.with_media(MediaQuery::MaxWidth(STAGE_STICKY_MIN_PX))
		.with_selector(Selector::class(DESIGNER_STAGE))
		.with_value(PositionProp, Position::Static)
		.with_value(MaxHeight, Length::Percent(100.))
		.with_value(OverflowYProp, Overflow::Visible)
}

/// A row of buttons, spaced by the gap rather than a margin.
fn designer_actions() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER_ACTIONS))
		.with_value(DisplayProp, Display::Flex)
		.with_value(FlexWrapProp, FlexWrap::Wrap)
		.with_value(AlignItemsProp, AlignItems::Center)
		.with_value(ColumnGapProp, Length::Rem(0.5))
		.with_value(RowGapProp, Length::Rem(0.5))
}

/// A column of `class`'s children, `gap` rem apart.
fn designer_column(class: ClassName, gap: f32) -> Rule {
	Rule::new()
		.with_selector(Selector::class(class))
		.with_value(DisplayProp, Display::Flex)
		.with_value(FlexDirectionProp, Direction::Vertical)
		.with_value(RowGapProp, Length::Rem(gap))
}

/// One design's controls in a wrapping row.
fn designer_row() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER_ROW))
		.with_value(DisplayProp, Display::Flex)
		.with_value(FlexWrapProp, FlexWrap::Wrap)
		.with_value(AlignItemsProp, AlignItems::Center)
		.with_value(ColumnGapProp, Length::Rem(0.3))
}

/// The open control takes the row, its thumbnail beside its name.
fn designer_open() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER_OPEN))
		.with_value(DisplayProp, Display::Flex)
		.with_value(AlignItemsProp, AlignItems::Center)
		.with_value(ColumnGapProp, Length::Rem(0.5))
		.with_value(FlexGrowProp, 1_f32)
		.with_value(TextAlignProp, TextAlign::Left)
}

/// A thumbnail, a fixed square.
fn designer_thumbnail() -> Rule {
	Rule::new()
		.with_selector(Selector::class(DESIGNER_THUMBNAIL))
		.with_value(Width, Length::Rem(2.5))
		.with_value(Height, Length::Rem(2.5))
		.with_value(FlexShrinkProp, 0_f32)
}

/// The changes, one param per line, as wide as the panel.
fn designer_changes_text() -> Rule {
	Rule::new()
		.with_selector(Selector::descendant(
			Selector::class(DESIGNER_CHANGES),
			Selector::tag("textarea"),
		))
		.with_value(Width, Length::Percent(100.))
		.with_token(FontFamilyProp, typography::TypefaceMono).unwrap()
		.with_token(FontSize, typography::FontSizeBodySmall).unwrap()
}

/// A row offers what its mark allows: only the user's own renames and
/// deletes, only a file they changed reverts, and only a row its author may
/// commit commits.
fn designer_verbs() -> Vec<Rule> {
	let hidden = |mark: ClassName, verb: ClassName| {
		Rule::new()
			.with_selector(Selector::descendant(Selector::class(mark), Selector::class(verb)))
			.with_value(DisplayProp, Display::None)
	};
	vec![
		hidden(RowMark::Published.class(), DESIGNER_DELETE),
		hidden(RowMark::Changed.class(), DESIGNER_DELETE),
		hidden(RowMark::Published.class(), DESIGNER_RENAME),
		hidden(RowMark::Changed.class(), DESIGNER_RENAME),
		hidden(RowMark::Published.class(), DESIGNER_REVERT),
		hidden(RowMark::Created.class(), DESIGNER_REVERT),
		Rule::new()
			.with_selector(Selector::class(DESIGNER_COMMIT))
			.with_value(DisplayProp, Display::None),
		Rule::new()
			.with_selector(Selector::descendant(
				Selector::class(CommittableRow::CLASS),
				Selector::class(DESIGNER_COMMIT),
			))
			.with_value(DisplayProp, Display::Inline),
	]
}
