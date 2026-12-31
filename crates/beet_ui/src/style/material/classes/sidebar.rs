//! Sidebar and disclosure (`<details>`) classes and their Material Design 3 rules.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::style::properties::*;
use crate::prelude::*;
use beet_core::prelude::*;
// the css transform, not bevy's component
use crate::style::Transform;
use crate::style::*;
use crate::style::material::*;

/// Viewport width (px) at or below which the sidebar collapses behind the
/// [`MENU_BUTTON`] toggle, on both targets: the width-gated rules here are
/// evaluated by the browser (as serialized `@media`) and by the charcell
/// cascade (against its surface's `MediaViewport`, whose cell→px density
/// `SurfaceMetrics::CHARCELL` lands this collapse at 90 columns). Also injected into
/// the `sidebar.js` resize handler and read by its native twin
/// `sync_sidebar_breakpoint`, so every evaluator agrees.
pub const SIDEBAR_BREAKPOINT_PX: u32 = 1024;

// ── Class names ─────────────────────────────────────────────────────────────────
pub const SIDEBAR: ClassName = ClassName::new_static("sidebar");
/// The header toggle that shows/hides the sidebar on narrow screens.
pub const MENU_BUTTON: ClassName = ClassName::new_static("menu-button");
pub const SIDEBAR_LINK: ClassName = ClassName::new_static("sidebar-link");
pub const SIDEBAR_LABEL: ClassName = ClassName::new_static("sidebar-label");
pub const SIDEBAR_GROUP: ClassName = ClassName::new_static("sidebar-group");
/// A `<summary>` row in the sidebar: label on the left, disclosure caret right.
pub const SIDEBAR_SUMMARY: ClassName = ClassName::new_static("sidebar-summary");
/// The disclosure caret on a sidebar group's summary.
pub const SIDEBAR_CARET: ClassName = ClassName::new_static("sidebar-caret");
/// The caret's down glyph, an open group's, which the web rotates.
pub const SIDEBAR_CARET_OPEN: ClassName = ClassName::new_static("sidebar-caret-open");
/// The caret's right glyph, a collapsed group's on the terminal.
pub const SIDEBAR_CARET_CLOSED: ClassName = ClassName::new_static("sidebar-caret-closed");
/// The label/link of a `<summary>` branch row, grown to fill the row so its
/// (active) highlight reaches the right-hand caret.
pub const SIDEBAR_BRANCH: ClassName = ClassName::new_static("sidebar-branch");
/// A `<ul>` of sidebar items, the root list or a group's, with no list block
/// spacing.
pub const SIDEBAR_LIST: ClassName = ClassName::new_static("sidebar-list");
/// A non-root sidebar item, indented one level under its parent group.
pub const SIDEBAR_ITEM: ClassName = ClassName::new_static("sidebar-item");
/// A root (top-level) sidebar item, flush with the rail's left edge.
pub const SIDEBAR_ITEM_ROOT: ClassName =
	ClassName::new_static("sidebar-item-root");

// ── Rules ─────────────────────────────────────────────────────────────────────

/// Sidebar group summary - a flex row on both targets: the label/link grows to
/// fill the row (see [`sidebar_branch`]) and the disclosure caret sits at the
/// right edge. `list-style: none` drops the browser's default left disclosure
/// triangle (replaced by the right-hand caret). The generic `<details>`/
/// `<summary>` block + cursor rules live in `style::elements`.
pub fn sidebar_summary() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_SUMMARY))
		.with_canonical(ListStyle::None)
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
}

/// Sidebar branch label/link - grows to fill its `<summary>` row so its padded
/// block (and active highlight) runs full-width up to the right-hand caret,
/// matching how a leaf link fills its row.
pub fn sidebar_branch() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_BRANCH))
		.with_value(style::properties::FlexGrowProp, 1_f32)
}

/// Sidebar disclosure caret - faint, sitting at the right edge of its summary,
/// larger than the row text so it reads as a clear affordance. It holds a down
/// glyph and a right one (the `Sidebar` widget's `sidebar_caret_glyphs`): the web shows
/// the down glyph alone and rotates it to point right when the group is
/// collapsed (see [`sidebar_caret_collapsed`]), the transition smoothing the
/// turn, and a surface beet paints, which can't rotate, shows the right glyph instead
/// ([`sidebar_caret_collapsed_painted`]).
pub fn sidebar_caret() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_CARET))
		.with_token(style::properties::ForegroundColor,colors::OnSurfaceVariant).unwrap()
		.with_token(ShapeProps,geometry::ShapeExtraSmall).unwrap()
		.with_value(style::properties::FontSize, Length::Rem(1.5))
		.with_value(style::properties::TransitionDurationProp, Duration::from_millis(150))
}

/// A screen's caret - a square toggle button as tall as its row, the glyph centered,
/// so its hover highlight is one tidy square whether or not it is rotated, its
/// own beside the link's. Screen-gated: a terminal cell is the caret's box.
pub fn sidebar_caret_screen() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(SIDEBAR_CARET))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::JustifyContentProp, JustifyContent::Center)
		.with_value(style::properties::Width, Length::Rem(2.))
		.with_value(style::properties::Height, Length::Rem(2.))
}

/// The caret's right glyph - hidden on every target but a painted surface's
/// collapsed group, see [`sidebar_caret_collapsed_painted`].
pub fn sidebar_caret_closed() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_CARET_CLOSED))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// A painted surface's caret of a collapsed group - the right glyph shown and
/// the down glyph hidden, its stand-in for [`sidebar_caret_collapsed`]'s
/// rotation. The web keeps its single rotating glyph.
pub fn sidebar_caret_collapsed_painted() -> [Rule; 3] {
	let collapsed = |glyph: ClassName| {
		Selector::descendant(
			Selector::AllOf(vec![
				Selector::tag("details"),
				Selector::not(Selector::attribute("open", None)),
			]),
			Selector::class(glyph),
		)
	};
	[
		Rule::new()
			.with_media(MediaQuery::Painted)
			.with_selector(collapsed(SIDEBAR_CARET_OPEN))
			.with_value(style::properties::DisplayProp, Display::None),
		Rule::new()
			.with_media(MediaQuery::Painted)
			.with_selector(collapsed(SIDEBAR_CARET_CLOSED))
			.with_value(style::properties::DisplayProp, Display::Inline),
		Rule::new()
			.with_media(MediaQuery::Painted)
			.with_selector(collapsed(SIDEBAR_CARET))
			.with_value(style::properties::TransformProp, Transform::None),
	]
}

/// Web caret rotation - a collapsed `<details>` (no `open` attribute) points its
/// caret right via a 90° rotation. A surface beet paints rotates no glyph, so it
/// shows the right glyph instead ([`sidebar_caret_collapsed_painted`]), which
/// undoes this on a screen of its own.
pub fn sidebar_caret_collapsed() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::descendant(
			Selector::AllOf(vec![
				Selector::tag("details"),
				Selector::not(Selector::attribute("open", None)),
			]),
			Selector::class(SIDEBAR_CARET),
		))
		.with_value(style::properties::TransformProp, Transform::Rotate(-90.))
}

/// Sidebar `<ul>`, the root list and each group's - drops the prose list's
/// block spacing so the tree's rows sit flush (overriding the `ul` block-gap
/// margin on both targets).
pub fn sidebar_list() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_LIST))
		.with_value(style::properties::MarginProp, Spacing::DEFAULT)
}

/// Sidebar nav container - a left rail divided from the main column by a
/// right border, with padding so its links clear the divider.
pub fn sidebar() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerLow).unwrap()
		.with_token(style::properties::ForegroundColor,colors::OnSurface).unwrap()
		.with_token(TypographyProps,typography::TitleMedium).unwrap()
		.with_token(style::properties::BorderColorProp,colors::OutlineVariant).unwrap()
		.with_token(style::properties::BorderRightWidth,geometry::OutlineWidthThin).unwrap()
		.with_value(style::properties::Padding, Spacing {
			right: Length::Rem(1.),
			..Spacing::DEFAULT
		})
}

/// A screen's sidebar - a responsive rail that prefers a comfortable 22rem but shrinks
/// toward a 16rem floor while the viewport is too narrow for it beside the main
/// column's full measure (the rail is a flex item beside it, so `min-width` is
/// the floor and `max-width` the ceiling). The column's fixed basis
/// ([`main_content_basis`](super::main_content_basis)) makes the rail's width a
/// function of the viewport alone, the same on every page whatever its content.
/// Screen-gated; the terminal uses the fixed [`sidebar_terminal`].
pub fn sidebar_screen() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(SIDEBAR))
		.with_value(style::properties::Width, Length::Rem(22.))
		.with_value(style::properties::MinWidth, Length::Rem(16.))
		.with_value(style::properties::MaxWidth, Length::Rem(22.))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(0.5),
			right: Length::Rem(1.),
			top: Length::Rem(0.5),
			bottom: Length::Rem(0.5),
		})
}

/// Terminal sidebar - a fixed 20rem rail, so the nav is a stable column rather
/// than sizing to its widest label. Long anchors wrap within it (the links are
/// full-width blocks). Fixed rather than the web's responsive range: on a cell
/// grid a stable rail reads better than one that shifts with the main column,
/// so `flex-shrink: 0` leaves an overflowing row to the main column alone.
pub fn sidebar_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SIDEBAR))
		.with_value(style::properties::Width, Length::Rem(20.))
		.with_value(style::properties::FlexShrinkProp, 0_f32)
}

/// Narrow-viewport drawer - at or below [`SIDEBAR_BREAKPOINT_PX`] the rail
/// leaves the container's flex row and overlays the content as a modal drawer:
/// absolute against the (relative) container, stretched to its full height and
/// lifted above the page. Without this, an opened rail re-entered the row and
/// squeezed `<main>` to a sliver, spilling any unshrinkable content under the
/// rail and past the viewport edge (the "Mind your step" card regression).
///
/// Anchored to the container — just below the app bar — rather than fixed over
/// the whole viewport, so the [`MENU_BUTTON`] stays reachable to close the
/// drawer. `max-width: 100%` caps the rail on viewports narrower than its
/// widths ([`sidebar_screen`] / [`sidebar_terminal`], which this rule follows in
/// the cascade), and `overflow-y: auto` scrolls a nav list taller than the
/// drawer within it — an overflowing list would otherwise spill past the box,
/// painting over the footer and inflating the page height. Applies whether or
/// not the rail is shown ([`sidebar_hidden`] still collapses it), so it stays
/// one width-gated rule both targets evaluate, like the collapse.
pub fn sidebar_overlay() -> Rule {
	Rule::new()
		.with_media(MediaQuery::MaxWidth(SIDEBAR_BREAKPOINT_PX))
		.with_selector(Selector::class(SIDEBAR))
		.with_token(style::properties::ElevationProp, geometry::Elevation1).unwrap()
		.with_value(style::properties::PositionProp, Position::Absolute)
		.with_value(style::properties::InsetTop, Length::Px(0.))
		.with_value(style::properties::InsetBottom, Length::Px(0.))
		.with_value(style::properties::InsetLeft, Length::Px(0.))
		.with_value(style::properties::MaxWidth, Length::Percent(100.))
		.with_value(style::properties::OverflowYProp, Overflow::Auto)
		.with_value(style::properties::ZIndexProp, 100)
}

/// Responsive sidebar collapse - at or below [`SIDEBAR_BREAKPOINT_PX`] the
/// rail is taken out of flow unless something has marked it
/// `aria-hidden="false"` (the [`MENU_BUTTON`] toggle): `sidebar.js` on the
/// web, the `aria-controls` disclosure observer plus `sync_sidebar_breakpoint`
/// on the terminal. The served nav carries no `aria-hidden` attribute, so a
/// narrow load is hidden by this rule alone with no flash before any runtime
/// acts. One width-gated rule, both targets: the browser evaluates the
/// serialized `@media`, the charcell cascade its surface's `MediaViewport`.
pub fn sidebar_hidden() -> Rule {
	Rule::new()
		.with_media(MediaQuery::MaxWidth(SIDEBAR_BREAKPOINT_PX))
		.with_selector(Selector::AllOf(vec![
			Selector::class(SIDEBAR),
			Selector::not(Selector::attribute("aria-hidden", Some("false".into()))),
		]))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// Menu button - hidden by default on every target; the wide-viewport sidebar
/// is always visible so the toggle is unnecessary. Both targets reveal it
/// below the breakpoint via [`menu_button_visible`]. No horizontal padding, so
/// it reads as a compact icon affordance flush against the title.
pub fn menu_button() -> Rule {
	// The box is the bare line box (line-height pinned to the title's, zero
	// padding) around its [`Icon`](crate::prelude::Icon), so it's exactly the
	// title's height and never taller than the app bar's other content.
	Rule::new()
		.with_selector(Selector::class(MENU_BUTTON))
		.with_value(style::properties::DisplayProp, Display::None)
		.with_token(style::properties::LineHeight, typography::LineHeightTitleLarge).unwrap()
		.with_value(style::properties::Padding, Spacing::DEFAULT)
}

/// A screen's menu button - its box grown to 2.5rem each way around the icon,
/// room for a thumb, the margin taking back what the padding adds so the icon
/// and everything beside it stay where the bare box puts them.
pub fn menu_button_screen() -> Rule {
	const REACH_REM: f32 = 0.625;
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(MENU_BUTTON))
		.with_value(style::properties::Padding, Spacing::all(Length::Rem(REACH_REM)))
		.with_value(style::properties::MarginProp, Spacing::all(Length::Rem(-REACH_REM)))
}

/// Menu button on narrow viewports - shown at or below
/// [`SIDEBAR_BREAKPOINT_PX`] on both targets, where the sidebar collapses and
/// needs a toggle.
pub fn menu_button_visible() -> Rule {
	Rule::new()
		.with_media(MediaQuery::MaxWidth(SIDEBAR_BREAKPOINT_PX))
		.with_selector(Selector::class(MENU_BUTTON))
		.with_value(style::properties::DisplayProp, Display::Flex)
}

/// Sidebar link - an undecorated link in the faint surface-variant foreground,
/// lifting to the active highlight via [`sidebar_active`]. Fills the rail width
/// as a padded block so the active highlight reads as a full-width pill; the
/// terminal collapses it back to an inline run via [`sidebar_link_terminal`].
pub fn sidebar_link() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_LINK))
		.with_token(style::properties::ForegroundColor,colors::OnSurfaceVariant).unwrap()
		// a base background matching the rail (invisible at rest), so the hover
		// highlight eases opaque->opaque like the active row, rather than snapping
		// in from an unset color the transition can't interpolate through.
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerLow).unwrap()
		.with_token(ShapeProps,geometry::ShapeExtraSmall).unwrap()
		.with_canonical(DecorationLine::DEFAULT)
		// full-width block so the whole row is the click/hover target (the
		// hit-test resolves the row's rect, not just the painted text) and the
		// hover state layer fills the rail.
		.with_value(style::properties::DisplayProp, Display::Block)
		.with_value(style::properties::Padding, Spacing {
			top: Length::Rem(0.25),
			bottom: Length::Rem(0.25),
			left: Length::Rem(0.5),
			right: Length::Rem(0.5),
		})
}

/// Terminal sidebar row - drops the web block padding from links and labels so a
/// row adds no per-item left inset to the terminal nav tree (the padding is a web
/// affordance). The row stays a full-width `display: block`, so the active
/// highlight fills the rail rather than hugging the text.
pub fn sidebar_link_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(SIDEBAR_LINK).merge_any(Selector::class(SIDEBAR_LABEL)))
		.with_value(style::properties::Padding, Spacing::DEFAULT)
}

/// The current page in the sidebar - primary text on a raised surface, matching
/// the `aria-current="page"` leaf or branch link. An attribute selector, so it
/// works the same on both targets.
pub fn sidebar_active() -> Rule {
	Rule::new()
		.with_selector(Selector::attribute("aria-current", Some("page".into())))
		.with_token(style::properties::ForegroundColor,colors::Primary).unwrap()
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerHigh).unwrap()
		.with_token(style::properties::FontWeightProp,typography::WeightMedium).unwrap()
		.with_token(ShapeProps,geometry::ShapeExtraSmall).unwrap()
}

/// The current page while hovered - keeps its raised pill. The shared
/// [`hover_state_layer`](super::hover_state_layer) redirects a hovered row's
/// background to the [`HoverSurface`](colors::HoverSurface) token, which is unset
/// in the dark scheme and would otherwise resolve to nothing and *clear* the
/// active row's fill (dropping the highlight on hover). This higher-specificity
/// rule (class + `aria-current` + `:hover`, outweighing the `:hover` state layer)
/// re-asserts the active surface, so the dark-mode hover dims the text alone and
/// the pill stays. The light scheme already resolves an equal hover surface, so
/// this only restores the dark case.
pub fn sidebar_active_hover() -> Rule {
	Rule::new()
		.with_selector(Selector::AllOf(vec![
			Selector::class(SIDEBAR_LINK),
			Selector::attribute("aria-current", Some("page".into())),
			Selector::state(ElementState::Hovered),
		]))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainerHigh).unwrap()
}

/// Nested sidebar item - indented under its parent group. Each nesting level's
/// padding insets the level below it, so the tree steps in per depth. Only the
/// non-root `sidebar-item` carries it; `sidebar-item-root` stays flush left.
pub fn sidebar_item() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_ITEM))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(1.),
			..Spacing::DEFAULT
		})
}

/// Sidebar group label - faint, for non-navigable headers. Carries the same
/// padded block as [`sidebar_link`] so an anchorless row (a group with no route)
/// lines its text up with the link rows beside it rather than sitting a padding
/// step to the left. The terminal strips the padding via [`sidebar_link_terminal`].
pub fn sidebar_label() -> Rule {
	Rule::new()
		.with_selector(Selector::class(SIDEBAR_LABEL))
		.with_token(style::properties::ForegroundColor,colors::OnSurfaceVariant).unwrap()
		.with_token(style::properties::FontWeightProp,typography::WeightMedium).unwrap()
		.with_value(style::properties::DisplayProp, Display::Block)
		.with_value(style::properties::Padding, Spacing {
			top: Length::Rem(0.25),
			bottom: Length::Rem(0.25),
			left: Length::Rem(0.5),
			right: Length::Rem(0.5),
		})
}
