//! Form-control classes and their Material Design 3 rules.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::style::properties::*;
use crate::prelude::*;
use beet_core::prelude::*;
use crate::style::*;
use crate::style::material::*;

// ── Class names ─────────────────────────────────────────────────────────────────
pub const INPUT: ClassName = ClassName::new_static("input");
pub const INPUT_OUTLINED: ClassName = ClassName::new_static("input-outlined");
pub const INPUT_FILLED: ClassName = ClassName::new_static("input-filled");
pub const INPUT_TEXT: ClassName = ClassName::new_static("input-text");
pub const CHECKBOX: ClassName = ClassName::new_static("checkbox");
pub const SLIDER: ClassName = ClassName::new_static("slider");
/// A generated form's ranged number: a [`SLIDER`] beside its typed field.
pub const SLIDER_FIELD: ClassName = ClassName::new_static("slider-field");
/// A [`ColorField`](crate::prelude::ColorField)'s row, its picker and hex.
pub const COLOR_FIELD: ClassName = ClassName::new_static("color-field");
/// The browser's color picker, the terminal's swatch.
pub const COLOR_SWATCH: ClassName = ClassName::new_static("color-swatch");
/// The terminal's hex text field beside the swatch.
pub const COLOR_HEX: ClassName = ClassName::new_static("color-hex");
pub const SELECT: ClassName = ClassName::new_static("select");
pub const SELECT_OUTLINED: ClassName = ClassName::new_static("select-outlined");
pub const SELECT_FILLED: ClassName = ClassName::new_static("select-filled");
pub const SELECT_TEXT: ClassName = ClassName::new_static("select-text");
pub const SELECT_DROPDOWN: ClassName = ClassName::new_static("select-dropdown");
pub const SELECT_OPTION: ClassName = ClassName::new_static("select-option");
/// The open panel's filter line, what its rows are refined by.
pub const SELECT_FILTER: ClassName = ClassName::new_static("select-filter");
/// A [`NarrowList`](crate::prelude::NarrowList), its controls and entries.
pub const NARROW_LIST: ClassName = ClassName::new_static("narrow-list");
/// The controls narrowing a [`NARROW_LIST`].
pub const NARROW_FORM: ClassName = ClassName::new_static("narrow-form");
pub const ERROR_TEXT: ClassName = ClassName::new_static("error-text");
/// Named for the box rather than the `error` color role, which author content
/// names freely, ie a palette swatch.
pub const ERROR_BOX: ClassName = ClassName::new_static("error-box");

// ── Rules ─────────────────────────────────────────────────────────────────────

/// `<form>` layout - a vertical stack whose fields stretch to the form width, so
/// a bare `<form>` of labels and inputs reads as key-over-value rows with a gap
/// between each field. Works on both targets.
pub fn form_layout() -> Rule {
	Rule::new()
		.with_selector(Selector::tag("form"))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::AlignItemsProp, AlignItems::Stretch)
		.with_value(style::properties::RowGapProp, Length::Rem(1.0))
}

/// Narrowing controls - a row above the list they narrow, wrapping where it is
/// too narrow for them, rather than [`form_layout`]'s stack, which would push
/// the list off the screen.
pub fn narrow_form() -> Rule {
	Rule::new()
		.with_selector(Selector::class(NARROW_FORM))
		.with_value(style::properties::FlexDirectionProp, Direction::Horizontal)
		.with_value(style::properties::FlexWrapProp, FlexWrap::Wrap)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.0))
		.with_value(style::properties::MarginProp, Spacing {
			bottom: Length::Rem(1.0),
			..Spacing::DEFAULT
		})
}

/// Field `<label>` - the key sitting just above its control, medium weight so
/// the key reads as a heading for its value.
///
/// A column rather than a block, because a `<label>` here *wraps* its control
/// (the association HTML gives without a `for` attribute, and the shape
/// [`DynamicForm`](crate::prelude::DynamicForm) generates): as a block its key
/// text and its input are two inline items on one line, so the key runs
/// straight into the value. `start` rather than the flex default, so an
/// unsized control (a checkbox) stays its own width instead of stretching to
/// the field's.
pub fn label_field() -> Rule {
	Rule::new()
		.with_selector(Selector::tag("label"))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::AlignItemsProp, AlignItems::Start)
		.with_token(style::properties::FontWeightProp,typography::WeightMedium).unwrap()
		.with_value(style::properties::MarginProp, Spacing {
			bottom: Length::Rem(0.25),
			..Spacing::DEFAULT
		})
}

/// A `<button>` inside a form shrink-wraps instead of stretching to the field
/// width.
///
/// [`form_layout`]'s stretch is for *fields*, which read as full-width rows; a
/// button is a target the user aims at, and stretched it reads as a colored
/// band across the form rather than as a control. A descendant selector, since
/// a generated form nests its structural buttons (a list's `add`, a row's
/// `remove`) inside the collection they edit.
pub fn form_button() -> Rule {
	Rule::new()
		.with_selector(Selector::descendant(
			Selector::tag("form"),
			Selector::tag("button"),
		))
		.with_value(style::properties::AlignSelfProp, AlignSelf::Start)
}

/// Shared baseline for `.input` text fields and text areas. A fixed `15rem`
/// width gives a consistent, comfortable measure on both targets rather than
/// the browser's `size`-derived default (and the terminal's content-hugging
/// box); a `<form>`'s stretch still grows wider fields when needed.
pub fn input_base() -> Rule {
	Rule::new()
		.with_selector(Selector::class(INPUT))
		.with_token(style::properties::ForegroundColor,colors::OnSurface).unwrap()
		.with_token(TypographyProps,typography::BodyLarge).unwrap()
		.with_token(ShapeProps,geometry::ShapeExtraSmall).unwrap()
		.with_value(style::properties::Width, Length::Rem(15.))
		.with_value(style::properties::Padding, Spacing::all(Length::Rem(0.5)))
}

/// Terminal controls - trims the vertical padding so a text field or a select is
/// three rows (border, value, border) rather than five.
///
/// The same trade [`app_bar_terminal`](super::app_bar_terminal) makes: `0.5rem`
/// rounds to a whole cell row on each side, and a form of five-row fields
/// pushes everything below it off a terminal window for padding no one reads.
/// The horizontal inset is kept, since that is what separates the value from
/// its border.
pub fn control_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(
			Selector::class(INPUT).merge_any(Selector::class(SELECT)),
		)
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(0.5),
			right: Length::Rem(0.5),
			..Spacing::DEFAULT
		})
}

/// Outlined input - visible border, transparent fill.
pub fn input_outlined() -> Rule {
	Rule::new()
		.with_selector(Selector::class(INPUT_OUTLINED))
		.with_token(style::properties::BorderColorProp,colors::Outline).unwrap()
		.with_token(style::properties::BorderWidth,geometry::OutlineWidthThin).unwrap()
}

/// Filled input - shaded container, no border.
pub fn input_filled() -> Rule {
	Rule::new()
		.with_selector(Selector::class(INPUT_FILLED))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerHighest).unwrap()
}

/// Text input - lowest emphasis, underline only (no container).
pub fn input_text() -> Rule {
	Rule::new()
		.with_selector(Selector::class(INPUT_TEXT))
		.with_token(style::properties::BorderColorProp,colors::OutlineVariant).unwrap()
}

/// Focused input - primary-colored border. Compound selector `.input:focus`.
pub fn input_focus() -> Rule {
	Rule::new()
		.with_selector(Selector::AllOf(vec![
			Selector::class(INPUT),
			Selector::state(ElementState::Focused),
		]))
		.with_token(style::properties::BorderColorProp,colors::Primary).unwrap()
}

/// Checkbox control. The browser draws its own native box, sized in
/// `browser_overrides.css`, and a surface beet paints sets a `[x]`/`[ ]` marker
/// from the bound value, so the base rule only pins the foreground the marker
/// inherits.
pub fn checkbox_base() -> Rule {
	Rule::new()
		.with_selector(Selector::class(CHECKBOX))
		.with_token(style::properties::ForegroundColor,colors::OnSurface).unwrap()
}

/// A focused checkbox or radio, a page's own `<input>` as much as a
/// `<Checkbox>`. The marker *is* the control on the terminal, with no border to
/// tint, so it is filled as a link is ([`focus_mark`](super::focus_mark)).
pub fn checkbox_focus() -> [Rule; 2] {
	super::focus_mark(Selector::AllOf(vec![
		Selector::tag("input"),
		Selector::AnyOf(vec![
			Selector::attribute("type", Some("checkbox".into())),
			Selector::attribute("type", Some("radio".into())),
		]),
	]))
}

/// Slider control. The browser's track and thumb are painted in the theme
/// by `browser_overrides.css`, which pseudo elements no rule selects can
/// reach; the terminal paints a track marker, which this tints.
pub fn slider_base() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SLIDER))
		.with_token(style::properties::ForegroundColor,colors::OnSurfaceVariant).unwrap()
}

/// Focused slider - the track marker in primary, the terminal's focus ring.
pub fn slider_focus() -> Rule {
	Rule::new()
		.with_selector(Selector::AllOf(vec![
			Selector::class(SLIDER),
			Selector::state(ElementState::Focused),
		]))
		.with_token(style::properties::ForegroundColor,colors::Primary).unwrap()
}

/// A generated ranged number's row: the slider, then its typed field.
pub fn slider_field() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SLIDER_FIELD))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.))
}

/// The typed field beside a slider, sized to a number rather than to prose.
pub fn slider_field_number() -> Rule {
	Rule::new()
		.with_selector(Selector::descendant(
			Selector::class(SLIDER_FIELD),
			Selector::class(INPUT),
		))
		.with_value(style::properties::Width, Length::Rem(7.))
		.with_value(style::properties::FlexShrinkProp, 0_f32)
}

/// The slider of a slider field grows into the row's room from a narrow
/// base, rather than the lone slider's fixed width, which would hold a phone's
/// row wider than its screen. Screen only: the terminal's track is a fixed run
/// of cells.
pub fn slider_field_slider_screen() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::descendant(
			Selector::class(SLIDER_FIELD),
			Selector::class(SLIDER),
		))
		.with_value(style::properties::Width, Length::Rem(6.))
		.with_value(style::properties::FlexGrowProp, 1_f32)
		.with_value(style::properties::MinWidth, Length::Px(0.))
}

/// A color field's row: its picker, and on the terminal the swatch beside
/// its hex.
pub fn color_field() -> Rule {
	Rule::new()
		.with_selector(Selector::class(COLOR_FIELD))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Rem(0.5))
}

/// The hex beside a color swatch, sized to a hex rather than to prose.
pub fn color_hex() -> Rule {
	Rule::new()
		.with_selector(Selector::class(COLOR_HEX))
		.with_value(style::properties::Width, Length::Rem(9.))
}

/// Shared baseline for `.select` elements, matching the `.input` width so a
/// form's controls line up at a consistent measure. Positioned so the open
/// control's `.select-dropdown` anchors to it.
pub fn select_base() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT))
		.with_token(style::properties::ForegroundColor,colors::OnSurface).unwrap()
		.with_token(TypographyProps,typography::BodyLarge).unwrap()
		.with_token(ShapeProps,geometry::ShapeExtraSmall).unwrap()
		.with_value(style::properties::Width, Length::Rem(15.))
		.with_value(style::properties::Padding, Spacing::all(Length::Rem(0.5)))
		.with_value(style::properties::PositionProp, Position::Relative)
}

/// Outlined select - visible border, transparent fill.
pub fn select_outlined() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT_OUTLINED))
		.with_token(style::properties::BorderColorProp,colors::Outline).unwrap()
		.with_token(style::properties::BorderWidth,geometry::OutlineWidthThin).unwrap()
}

/// Filled select - shaded container, no border.
pub fn select_filled() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT_FILLED))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerHighest).unwrap()
}

/// Text select - lowest emphasis.
pub fn select_text() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT_TEXT))
		.with_token(style::properties::BorderColorProp,colors::OutlineVariant).unwrap()
}

/// Focused select - primary-colored border. Compound selector `.select:focus`.
pub fn select_focus() -> Rule {
	Rule::new()
		.with_selector(Selector::AllOf(vec![
			Selector::class(SELECT),
			Selector::state(ElementState::Focused),
		]))
		.with_token(style::properties::BorderColorProp,colors::Primary).unwrap()
}

/// The open select's floating option panel: absolutely positioned just below
/// the control (its positioned `.select` is the containing block), stretched
/// to its width, and lifted above subsequent content.
///
/// It never opens off the screen: `position-try-fallbacks: flip-block` reopens
/// it above the control when it does not fit below, and the layout caps it to
/// the room on its side, where `overflow-y: auto` scrolls the rows that were
/// trimmed. The rule every native select and completion popup follows, so it
/// belongs here rather than to any picker that happens to sit low on a page.
pub fn select_dropdown() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT_DROPDOWN))
		.with_value(style::properties::PositionProp, Position::Absolute)
		.with_value(style::properties::InsetTop, Length::Percent(100.))
		.with_value(style::properties::InsetLeft, Length::Rem(0.))
		.with_value(style::properties::InsetRight, Length::Rem(0.))
		.with_value(style::properties::ZIndexProp, 1000)
		.with_value(style::properties::PositionTryProp, PositionTry::FlipBlock)
		.with_value(style::properties::OverflowYProp, Overflow::Auto)
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerHigh).unwrap()
		.with_token(style::properties::BorderColorProp,colors::Outline).unwrap()
		.with_token(style::properties::BorderWidth,geometry::OutlineWidthThin).unwrap()
}

/// A `.select-dropdown` row.
pub fn select_option() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT_OPTION))
		.with_value(style::properties::DisplayProp, Display::Block)
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(1.),
			right: Length::Rem(1.),
			..Spacing::DEFAULT
		})
}

/// The active dropdown row (keyboard `:focus` or pointer `:hover`), inverted
/// to the primary role for prominence.
pub fn select_option_active() -> Rule {
	let active = |state: ElementState| {
		Selector::AllOf(vec![
			Selector::class(SELECT_OPTION),
			Selector::state(state),
		])
	};
	Rule::new()
		.with_selector(Selector::AnyOf(vec![
			active(ElementState::Focused),
			active(ElementState::Hovered),
		]))
		.with_token(ColorRoleProps,colors::PrimaryRole).unwrap()
}

/// The panel's filter line: the muted voice of a hint, so it reads as what the
/// rows are refined by rather than as a row to choose. Sticky at the panel's
/// top, on the panel's own surface, so it stays in view (and covers the row
/// beneath) as a capped panel scrolls its rows.
pub fn select_filter() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SELECT_FILTER))
		.with_value(style::properties::DisplayProp, Display::Block)
		.with_value(style::properties::PositionProp, Position::Sticky)
		.with_value(style::properties::InsetTop, Length::Rem(0.))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(1.),
			right: Length::Rem(1.),
			..Spacing::DEFAULT
		})
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerHigh).unwrap()
		.with_token(style::properties::ForegroundColor,colors::OnSurfaceVariant).unwrap()
		.with_value(style::properties::FontStyleProp, FontStyle::Italic)
}

/// The currently selected dropdown row, bold so it reads at a glance.
pub fn select_option_selected() -> Rule {
	Rule::new()
		.with_selector(Selector::AllOf(vec![
			Selector::class(SELECT_OPTION),
			Selector::state(ElementState::Selected),
		]))
		.with_token(style::properties::FontWeightProp,typography::WeightBold).unwrap()
}

/// Error message text, ie validation feedback below an input.
pub fn error_text() -> Rule {
	Rule::new()
		.with_selector(Selector::class(ERROR_TEXT))
		.with_token(style::properties::ForegroundColor,colors::Error).unwrap()
		.with_token(TypographyProps,typography::BodySmall).unwrap()
}

/// An error box: the [`Error`](crate::prelude::Error) container painted on the
/// material `ErrorContainer`/`OnErrorContainer` pair, the one meant to be read
/// at the size of a sentence, for surfacing a failure inline (eg a render error
/// beside a broken widget).
pub fn error_box() -> Rule {
	Rule::new()
		.with_selector(Selector::class(ERROR_BOX))
		.with_token(style::properties::BackgroundColor,colors::ErrorContainer).unwrap()
		.with_token(style::properties::ForegroundColor,colors::OnErrorContainer).unwrap()
		.with_token(TypographyProps,typography::BodyMedium).unwrap()
		.with_token(ShapeProps,geometry::ShapeSmall).unwrap()
		.with_value(style::properties::Padding, Spacing {
			top: Length::Rem(0.75),
			bottom: Length::Rem(0.75),
			left: Length::Rem(1.),
			right: Length::Rem(1.),
		})
}

/// The [`error_box`] of a terminal, whose rows are a gap already and whose
/// columns are few - a cell to each side.
pub fn error_box_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(ERROR_BOX))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(0.5),
			right: Length::Rem(0.5),
			..Spacing::DEFAULT
		})
}

/// The paragraphs of an [`error_box`], a line each, whose padding is the box's.
pub fn error_box_text() -> Rule {
	Rule::new()
		.with_selector(Selector::descendant(
			Selector::class(ERROR_BOX),
			Selector::tag("p"),
		))
		.with_value(style::properties::MarginProp, Spacing::DEFAULT)
}
