//! The classes of panes and their rules, registered into the global
//! [`RuleSet`] at build.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::prelude::*;
use crate::style::material::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;

/// The box panes divide.
pub(super) const PANES: ClassName = ClassName::new_static("panes");
/// One pane, headed by its tabs and filled by the rest.
pub(super) const PANE: ClassName = ClassName::new_static("pane");
/// The pane last focused.
pub(super) const CURRENT_PANE: ClassName = ClassName::new_static("current-pane");
/// A pane's heading.
pub(super) const PANE_TABS: ClassName = ClassName::new_static("pane-tabs");
/// What a pane holds under its heading.
pub(super) const PANE_BODY: ClassName = ClassName::new_static("pane-body");
/// One tab of a heading.
pub(super) const PANE_TAB: ClassName = ClassName::new_static("pane-tab");
/// The tab whose pane is shown.
pub(super) const SHOWN_PANE_TAB: ClassName = ClassName::new_static("shown-pane-tab");

/// A column of what panes are opened from and the panes, filling what is left
/// of the page's own.
pub(super) const WORKSPACE: ClassName = ClassName::new_static("workspace");
/// What panes are opened from.
pub(super) const PANE_MENU: ClassName = ClassName::new_static("pane-menu");
/// What a pane says once its subject is gone.
pub(super) const PANE_GONE: ClassName = ClassName::new_static("pane-gone");
/// A pane whose subject is gone.
pub(super) const GONE_PANE: ClassName = ClassName::new_static("gone-pane");

/// Every rule panes need, in cascade order. A pane's insets are its own
/// declarations, written as it is arranged.
pub(super) fn pane_rules() -> Vec<Rule> {
	vec![
		Rule::new()
			.with_selector(Selector::class(WORKSPACE))
			.with_value(DisplayProp, Display::Flex)
			.with_value(FlexDirectionProp, Direction::Vertical)
			.with_value(AlignItemsProp, AlignItems::Stretch)
			.with_value(FlexGrowProp, 1_f32)
			.with_value(FlexShrinkProp, 1_f32)
			.with_value(FlexBasisProp, Length::Px(0.))
			.with_value(MinHeight, Length::Px(0.)),
		Rule::new()
			.with_selector(Selector::class(PANES))
			.with_value(PositionProp, Position::Relative)
			.with_value(Width, Length::Percent(100.))
			.with_value(Height, Length::Percent(100.))
			.with_value(FlexGrowProp, 1_f32)
			.with_value(FlexShrinkProp, 1_f32)
			.with_value(FlexBasisProp, Length::Px(0.))
			.with_value(MinHeight, Length::Px(0.))
			.with_value(OverflowXProp, Overflow::Hidden)
			.with_value(OverflowYProp, Overflow::Hidden),
		Rule::new()
			.with_selector(Selector::class(PANE))
			.with_value(PositionProp, Position::Absolute)
			.with_value(DisplayProp, Display::Flex)
			.with_value(FlexDirectionProp, Direction::Vertical)
			.with_value(AlignItemsProp, AlignItems::Stretch)
			.with_value(OverflowXProp, Overflow::Hidden)
			.with_value(OverflowYProp, Overflow::Hidden)
			.with_token(BorderColorProp, colors::OutlineVariant).unwrap(),
		// opened as a record of its list, which fills a row it opens
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::class(PANE),
				Selector::class(OpenRow::CLASS),
			]))
			.with_value(BackgroundColor, Color::NONE),
		Rule::new()
			.with_selector(Selector::class(PANE_BODY))
			.with_value(FlexGrowProp, 1_f32)
			.with_value(FlexShrinkProp, 1_f32)
			.with_value(FlexBasisProp, Length::Px(0.))
			.with_value(MinHeight, Length::Px(0.))
			.with_value(OverflowXProp, Overflow::Hidden)
			.with_value(OverflowYProp, Overflow::Auto),
		Rule::new()
			.with_selector(Selector::child(
				Selector::class(PANE_BODY),
				Selector::state(View::ANY),
			))
			.with_value(Width, Length::Percent(100.))
			.with_value(Height, Length::Percent(100.)),
		Rule::new()
			.with_selector(Selector::class(PANE_TABS))
			.with_value(DisplayProp, Display::Flex)
			.with_value(FlexDirectionProp, Direction::Horizontal)
			.with_value(FlexShrinkProp, 0_f32)
			.with_value(ColumnGapProp, Length::Rem(0.))
			.with_value(OverflowXProp, Overflow::Hidden)
			.with_token(BackgroundColor, colors::SurfaceContainer).unwrap(),
		Rule::new()
			.with_selector(Selector::class(PANE_MENU))
			.with_value(DisplayProp, Display::Flex)
			.with_value(FlexDirectionProp, Direction::Horizontal)
			.with_value(FlexShrinkProp, 0_f32)
			.with_value(ColumnGapProp, Length::Rem(0.5))
			.with_value(OverflowXProp, Overflow::Auto)
			.with_value(OverflowYProp, Overflow::Hidden),
		Rule::new()
			.with_selector(Selector::class(PANE_GONE))
			.with_value(DisplayProp, Display::None),
		Rule::new()
			.with_selector(Selector::child(
				Selector::class(GONE_PANE),
				Selector::class(PANE_GONE),
			))
			.with_value(DisplayProp, Display::Block)
			.with_value(FlexShrinkProp, 0_f32),
		// its view shows nothing, so what the pane says has its room
		Rule::new()
			.with_selector(Selector::child(
				Selector::class(GONE_PANE),
				Selector::class(PANE_BODY),
			))
			.with_value(FlexGrowProp, 0_f32),
		Rule::new()
			.with_selector(Selector::class(PANE_TAB))
			.with_value(BorderWidth, Length::Px(0.))
			.with_value(FlexShrinkProp, 0_f32)
			.with_value(Padding, Spacing { left: Length::Rem(0.5), right: Length::Rem(0.5), ..Default::default() })
			.with_token(BackgroundColor, colors::SurfaceContainer).unwrap()
			.with_token(ForegroundColor, colors::OnSurfaceVariant).unwrap(),
		Rule::new()
			.with_selector(Selector::class(SHOWN_PANE_TAB))
			.with_token(ForegroundColor, colors::OnSurface).unwrap(),
		Rule::new()
			.with_selector(Selector::descendant(
				Selector::class(CURRENT_PANE),
				Selector::class(SHOWN_PANE_TAB),
			))
			.with_token(BackgroundColor, colors::PrimaryContainer).unwrap()
			.with_token(ForegroundColor, colors::OnPrimaryContainer).unwrap(),
	]
}
