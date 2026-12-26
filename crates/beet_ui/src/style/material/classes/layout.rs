//! Document-layout classes and their Material Design 3 rules.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::style::properties::*;
use crate::prelude::*;
use crate::style::*;
use crate::style::material::*;

// ── Class names ─────────────────────────────────────────────────────────────────
pub const APP_BAR: ClassName = ClassName::new_static("app-bar");
pub const APP_BAR_SCROLLED: ClassName = ClassName::new_static("app-bar-scrolled");
pub const APP_BAR_NAV: ClassName = ClassName::new_static("app-bar-nav");
/// The app bar's leading cluster: an optional control (eg the sidebar menu
/// button) sitting immediately left of the title.
pub const APP_BAR_LEADING: ClassName = ClassName::new_static("app-bar-leading");
pub const CONTAINER: ClassName = ClassName::new_static("container");
pub const PAGE: ClassName = ClassName::new_static("page");
/// A footer side cell that grows to flank the centered copyright.
pub const FOOTER_SIDE: ClassName = ClassName::new_static("footer-side");
/// A 12-column grid container with square row tracks (see [`grid`]).
pub const GRID: ClassName = ClassName::new_static("grid");

/// The viewport width at or below which the app bar's nav links hide (see
/// [`app_bar_nav_hidden`]): a phone's, well under the sidebar's collapse, since
/// the links fit beside the title long after the rail has gone.
pub const APP_BAR_NAV_BREAKPOINT_PX: u32 = 480;
/// The web app bar's height, whatever it holds (see [`app_bar_web`]).
pub const APP_BAR_HEIGHT_REM: f32 = 3.5;

// ── Rules ─────────────────────────────────────────────────────────────────────

/// App bar / header - elevated surface suitable for navigation.
///
/// Reads as raised against the page: a `SurfaceContainer` fill plus a bottom
/// divider, the terminal stand-in for the web app bar's box-shadow elevation.
pub fn app_bar() -> Rule {
	Rule::new()
		.with_selector(Selector::class(APP_BAR))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainer).unwrap()
		.with_token(style::properties::ForegroundColor,colors::OnSurface).unwrap()
		.with_token(style::properties::ElevationProp,geometry::Elevation0).unwrap()
		.with_token(style::properties::BorderColorProp,colors::OutlineVariant).unwrap()
		.with_token(style::properties::BorderBottomWidth,geometry::OutlineWidthThin).unwrap()
		// title and nav sit side by side, spread across the bar
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::JustifyContentProp, JustifyContent::SpaceBetween)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.0))
		// padded on web and print; the terminal trims this to a single compact
		// line via `app_bar_terminal`.
		.with_value(style::properties::Padding, Spacing {
			top: Length::Rem(0.75),
			bottom: Length::Rem(0.75),
			left: Length::Rem(1.5),
			right: Length::Rem(1.5),
		})
}

/// Terminal app bar - trims the vertical padding so the bar stays a single row,
/// keeping a one-cell left inset so the title clears the edge.
pub fn app_bar_terminal() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Terminal)
		.with_selector(Selector::class(APP_BAR))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(1.0),
			..Spacing::DEFAULT
		})
}

/// Web app bar - one fixed height, [`APP_BAR_HEIGHT_REM`], its items centered
/// in it with no vertical padding, so no child sets the bar's height: a nav
/// button taller than the title line, or the nav hiding at
/// [`APP_BAR_NAV_BREAKPOINT_PX`], leaves the bar where it was. Wraps onto
/// extra rows only if its content genuinely no longer fits on one line,
/// rather than overflowing the page width. Screen-gated: the terminal keeps
/// its deliberately single-row app bar (see [`app_bar_terminal`]).
pub fn app_bar_web() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(APP_BAR))
		.with_value(style::properties::FlexWrapProp, FlexWrap::Wrap)
		.with_value(style::properties::MinHeight, Length::Rem(APP_BAR_HEIGHT_REM))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(1.5),
			right: Length::Rem(1.5),
			..Spacing::DEFAULT
		})
}

/// App bar nav on a phone - hidden at or below [`APP_BAR_NAV_BREAKPOINT_PX`]
/// on both targets, where navigation lives in the drawer behind the
/// [`MenuButton`](super::MENU_BUTTON) instead: a wrapped second row of header
/// links would spend an already-small screen's height duplicating it.
pub fn app_bar_nav_hidden() -> Rule {
	Rule::new()
		.with_media(MediaQuery::MaxWidth(APP_BAR_NAV_BREAKPOINT_PX))
		.with_selector(Selector::class(APP_BAR_NAV))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// App bar navigation - a flex row so its links are spaced rather than running
/// together as adjacent inline anchors. Centers on the cross axis so links of
/// differing heights (a bordered button beside a text link) sit on one line.
pub fn app_bar_nav() -> Rule {
	Rule::new()
		.with_selector(Selector::class(APP_BAR_NAV))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.0))
}

/// A screen's app bar navigation - drops the column gap, since the nav buttons carry
/// their own horizontal padding there. Screen-gated: the terminal keeps the
/// [`app_bar_nav`] gap, where the links render as bare inline runs that would
/// otherwise collide.
pub fn app_bar_nav_screen() -> Rule {
	Rule::new()
		.with_media(MediaQuery::Screen)
		.with_selector(Selector::class(APP_BAR_NAV))
		.with_value(style::properties::ColumnGapProp, Length::Rem(0.))
}

/// App bar nav link - a step up from the default button label ([`LabelLarge`],
/// 0.875rem) to [`FontSizeBodyLarge`](typography::FontSizeBodyLarge) (1rem) so the
/// header's Docs/Blog/GitHub read comfortably beside the wordmark. Higher
/// specificity than [`button_base`](super::button_base) (`.app-bar-nav .btn` vs
/// `.btn`), so it overrides only the font-size and keeps the button's label
/// weight, spacing, and line box.
pub fn app_bar_nav_link() -> Rule {
	Rule::new()
		.with_selector(Selector::descendant(
			Selector::class(APP_BAR_NAV),
			Selector::class(super::BTN),
		))
		.with_token(style::properties::FontSize, typography::FontSizeBodyLarge).unwrap()
}

/// App bar leading cluster - a flex row so a leading control (the menu button)
/// sits beside the title with a comfortable gap, the pair held to the left while
/// the nav stays right via the bar's `space-between`.
pub fn app_bar_leading() -> Rule {
	Rule::new()
		.with_selector(Selector::class(APP_BAR_LEADING))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.0))
}

/// App bar title link - the brand wordmark worn at title scale. The bar is not
/// the poster, so it takes the wordmark treatment
/// ([`text_wordmark`](super::text_wordmark)) rather than its size: the brand
/// typeface at the heaviest weight, tracked tight, filled with the primary
/// color and undecorated, over a title-large line box that leaves the bar's
/// height untouched.
///
/// Built from the ref tokens rather than a composite, since the composite that
/// carries the wordmark's weight and tracking also carries its display size.
pub fn app_bar_title() -> Rule {
	Rule::new()
		.with_selector(Selector::class("app-bar-title"))
		.with_token(style::properties::FontFamilyProp,typography::TypefaceBrand).unwrap()
		.with_token(style::properties::FontWeightProp,typography::WeightHeavy).unwrap()
		// the terminal scales the brand to fullwidth off `font-size` (the charcell
		// renderer scales by the longhand, not a composite token).
		.with_token(style::properties::FontSize,typography::FontSizeTitleLarge).unwrap()
		.with_token(style::properties::LineHeight,typography::LineHeightTitleLarge).unwrap()
		.with_token(style::properties::Tracking,typography::LetterSpacingTitleLarge).unwrap()
		.with_token(style::properties::ForegroundColor,colors::Primary).unwrap()
		.with_canonical(DecorationLine::DEFAULT)
}

/// Page `<footer>` - mirrors the app bar's elevation with a top divider.
///
/// A flex row so the centered copyright and the right-aligned build info sit on
/// one line, flanked by the growing [`footer_side`] cells. The row wraps, so on
/// a terminal too narrow for one line the build info drops to its own full-width
/// row and word-wraps rather than being squeezed into a sliver and broken
/// mid-word.
pub fn footer() -> Rule {
	Rule::new()
		.with_selector(Selector::tag("footer"))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainer).unwrap()
		.with_token(style::properties::ForegroundColor,colors::OnSurfaceVariant).unwrap()
		.with_token(style::properties::BorderColorProp,colors::OutlineVariant).unwrap()
		.with_token(style::properties::BorderTopWidth,geometry::OutlineWidthThin).unwrap()
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexWrapProp, FlexWrap::Wrap)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.0))
		.with_value(style::properties::Padding, Spacing {
			left: Length::Rem(1.),
			right: Length::Rem(1.),
			..Spacing::DEFAULT
		})
}

/// Footer side cell - grows to push the copyright to the center and the build
/// info to the right edge.
pub fn footer_side() -> Rule {
	Rule::new()
		.with_selector(Selector::class(FOOTER_SIDE))
		.with_value(style::properties::FlexGrowProp, 1_f32)
}

/// App bar in scrolled state - adds elevation shadow.
pub fn app_bar_scrolled() -> Rule {
	Rule::new()
		.with_selector(Selector::class(APP_BAR_SCROLLED))
		.with_token(style::properties::BackgroundColor,colors::SurfaceContainer).unwrap()
		.with_token(style::properties::ElevationProp,geometry::Elevation2).unwrap()
}

/// Container - the body's sidebar + main row.
///
/// A flex row (default [`Direction::Horizontal`]) so the `nav` sidebar and
/// `<main>` content sit side by side rather than stacking. Positioned so it is
/// the containing block of the narrow-viewport sidebar drawer (see
/// [`sidebar_overlay`](super::sidebar_overlay)), anchoring the drawer just
/// below the app bar on both targets.
pub fn container() -> Rule {
	Rule::new()
		.with_selector(Selector::class(CONTAINER))
		.with_token(style::properties::ForegroundColor,colors::OnSurface).unwrap()
		.with_value(style::properties::DisplayProp, Display::Flex)
		// stretch the sidebar to the row height so its right divider runs the
		// full height of the content, not just its own entries.
		.with_value(style::properties::AlignItemsProp, AlignItems::Stretch)
		.with_value(style::properties::PositionProp, Position::Relative)
}

/// Grid container - the default 12 columns of square tracks with a one-cell
/// gap. Adjust per usage with [`style::properties::GridTemplateColumnsProp`] /
/// [`style::properties::GridAutoRowsProp`] rules.
pub fn grid() -> Rule {
	Rule::new()
		.with_selector(Selector::class(GRID))
		.with_value(style::properties::DisplayProp, Display::Grid)
		.with_value(style::properties::ColumnGapProp, Length::Rem(1.0))
		.with_value(style::properties::RowGapProp, Length::Rem(1.0))
}

/// The readable measure the main content column is capped at.
const MAIN_MEASURE_REM: f32 = 70.;
/// The padding around the main content column, on every side.
const MAIN_PADDING_REM: f32 = 1.;

/// Main content column: a centered flex column that grows to fill the space
/// beside the sidebar. Paired with [`main_content_measure`], which caps each
/// child at [`MAIN_MEASURE_REM`], so page content (the index included) reads as
/// a centered column on both the web and the terminal.
///
/// `min-width: 0` lets the column shrink below its intrinsic content width. As a
/// flex item in [`container`], `<main>` would otherwise default to `min-width:
/// auto` (`min-content`), so a wide unbreakable child - a long code line in a
/// `<pre>`, a fixed-size embed - would force the column past the viewport on a
/// narrow screen instead of the child scrolling/scaling within it, on both
/// targets.
pub fn main_content() -> Rule {
	Rule::new()
		.with_selector(Selector::tag("main"))
		.with_value(style::properties::FlexGrowProp, 1_f32)
		.with_value(style::properties::MinWidth, Length::Px(0.))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		.with_value(style::properties::AlignItemsProp, AlignItems::Center)
		.with_value(style::properties::Padding, Spacing::all(Length::Rem(MAIN_PADDING_REM)))
}

/// Main column basis - in the [`container`] row `<main>` starts from its full
/// measure plus padding rather than its content, so the rail beside it and the
/// column split any shortfall by a fixed ratio. A content-sized basis let each
/// page's content width the rail: a page of short blocks kept the full 22rem
/// web rail, prose shrank it and a wide table drove it to its floor. The
/// terminal rail holds its width ([`sidebar_terminal`]), so there the column
/// takes the whole shortfall.
///
/// [`sidebar_terminal`]: super::sidebar_terminal
pub fn main_content_basis() -> Rule {
	Rule::new()
		.with_selector(Selector::child(Selector::class(CONTAINER), Selector::tag("main")))
		.with_value(style::properties::FlexBasisProp, Length::Rem(MAIN_MEASURE_REM + 2. * MAIN_PADDING_REM))
}

/// Cap each direct child of `<main>` at [`MAIN_MEASURE_REM`] so page content
/// reads as a centered column (see [`main_content`]). A direct-child combinator
/// so only top-level blocks are capped, not nested inline content; the charcell
/// cascade honors it too, so the cap applies on the terminal as well.
///
/// Each keeps its own height, the column scrolling instead: a child that
/// clips its overflow, ie a diagram or a code block scrolling sideways, has
/// no automatic minimum height as a flex item, so it would otherwise shrink
/// to a scroll box of its own.
pub fn main_content_measure() -> Rule {
	Rule::new()
		.with_selector(Selector::child(Selector::tag("main"), Selector::Any))
		.with_value(style::properties::Width, Length::Percent(100.))
		.with_value(style::properties::MaxWidth, Length::Rem(MAIN_MEASURE_REM))
		.with_value(style::properties::FlexShrinkProp, 0_f32)
}

/// Page - the full page background and foreground, with a comfortable large body
/// type as the default reading size.
///
/// Points at the conservative `Background` role (the base tone) rather than a
/// `Surface`, so the page paints the same neutral base on both the web and the
/// terminal: a card or app bar layered on top is what reads as a distinct
/// surface.
///
/// The family mirrors the composite as a longhand, read by the terminal's
/// svg rasters, which set their text in the page's face as the web does.
///
/// `overflow-wrap: break-word` (inherited) wraps a word wider than a phone
/// screen, ie a long path in inline code, that would otherwise push the page
/// wider than the viewport; a `<pre>` never wraps, a table scrolls instead (see
/// [`OverflowWrap`]).
pub fn page() -> Rule {
	Rule::new()
		.with_selector(Selector::class(PAGE))
		.with_token(style::properties::BackgroundColor,colors::Background).unwrap()
		.with_token(style::properties::ForegroundColor,colors::OnBackground).unwrap()
		.with_token(TypographyProps,typography::BodyLarge).unwrap()
		.with_token(style::properties::FontFamilyProp,typography::TypefacePlain).unwrap()
		.with_canonical(OverflowWrap::BreakWord)
}

// ── Viewport fill ─────────────────────────────────────────────────────────────

/// The `.page` body fills at least the viewport height as a flex column, so a
/// short page still pins its footer to the bottom — of the screen on the web, and
/// of the terminal window in charcell (the cell viewport resolves `100vh`).
/// Ungated so both targets fill the window.
pub fn page_fill_viewport() -> Rule {
	Rule::new()
		.with_selector(Selector::class(PAGE))
		.with_value(style::properties::DisplayProp, Display::Flex)
		.with_value(style::properties::FlexDirectionProp, Direction::Vertical)
		// stretch the header/content/footer to the full width (the web's flex
		// default; charcell's flex defaults to `start`, so a column would otherwise
		// shrink each row to its content and the app-bar divider wouldn't span).
		.with_value(style::properties::AlignItemsProp, AlignItems::Stretch)
		.with_value(style::properties::MinHeight, Length::ViewportHeight(100.))
}

/// The sidebar + main row grows to fill the space above the footer inside the
/// [`page_fill_viewport`] column, on both targets.
pub fn container_grow() -> Rule {
	Rule::new()
		.with_selector(Selector::class(CONTAINER))
		.with_value(style::properties::FlexGrowProp, 1_f32)
}
