//! Generic utility classes (color, visibility, print, motion, accessibility) and
//! their Material Design 3 rules.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::style::properties::*;
use crate::prelude::*;
use beet_core::prelude::*;
use crate::style::*;
use crate::style::material::*;

// ── Class names ─────────────────────────────────────────────────────────────────
pub const COLOR_PRIMARY: ClassName = ClassName::new_static("color-primary");
pub const HIDDEN: ClassName = ClassName::new_static("hidden");
// Print utilities, styled by `@media print` rules.
pub const PRINT_HIDDEN: ClassName = ClassName::new_static("print-hidden");
pub const PAGE_BREAK: ClassName = ClassName::new_static("page-break");
// Target forks, styled by `@media` Terminal rules.
pub const TERMINAL_HIDDEN: ClassName = ClassName::new_static("terminal-hidden");
pub const TERMINAL_ONLY: ClassName = ClassName::new_static("terminal-only");
/// What stands in for a control a browser brings, on a surface beet paints
/// itself.
pub const PAINTED_ONLY: ClassName = ClassName::new_static("painted-only");
/// An [`Icon`](crate::prelude::Icon)'s box.
pub const ICON: ClassName = ClassName::new_static("icon");

// ── Color utility classes ─────────────────────────────────────────────────────

/// Primary color scheme - primary background with on-primary text.
pub fn color_primary() -> Rule {
	Rule::new()
		.with_selector(Selector::class(COLOR_PRIMARY))
		.with_token(ColorRoleProps,colors::PrimaryRole).unwrap()
}

// ── Visibility / print utilities ──────────────────────────────────────────────

/// `display: none` - removed from layout.
pub fn hidden() -> Rule {
	Rule::new()
		.with_selector(Selector::class(HIDDEN))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// Hides each icon of a [`ColorSchemeToggle`] naming the scheme `keyword` but
/// that scheme's.
pub fn scheme_icon(keyword: &'static str) -> Rule {
	Rule::new()
		.with_selector(Selector::descendant(
			Selector::attribute("data-color-scheme-toggle", Some(keyword.into())),
			Selector::other_attribute("data-color-scheme-icon", keyword),
		))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// Hides an element when printing (`@media print { display: none }`).
///
/// Emitted by `Sidebar`/`Header`/`Footer` so chrome drops out of print output.
pub fn print_hidden() -> Rule {
	Rule::new()
		.with_selector(Selector::class(PRINT_HIDDEN))
		.with_media(MediaQuery::Print)
		.with_value(style::properties::DisplayProp, Display::None)
}

/// Forces a page break after the element when printing
/// (`@media print { break-after: page }`).
pub fn page_break() -> Rule {
	Rule::new()
		.with_selector(Selector::class(PAGE_BREAK))
		.with_media(MediaQuery::Print)
		.with_value(style::properties::BreakAfterProp, BreakAfter::Page)
}

/// Hides an element on the terminal alone: a `Terminal`-gated `display: none`
/// never reaches the serialized CSS, so the web shows the element untouched.
/// Pairs with [`terminal_only_hidden`]/[`terminal_only_shown`] for per-target
/// content forks, eg an [`Icon`](crate::prelude::Icon)'s svg and glyph.
pub fn terminal_hidden() -> Rule {
	Rule::new()
		.with_selector(Selector::class(TERMINAL_HIDDEN))
		.with_media(MediaQuery::Terminal)
		.with_value(style::properties::DisplayProp, Display::None)
}

/// An [`Icon`](crate::prelude::Icon) on the web: a flex box, so its svg
/// centers in the control holding it rather than sitting on the text
/// baseline. Screen-gated: the terminal's glyph keeps inline flow.
pub fn icon() -> Rule {
	Rule::new()
		.with_selector(Selector::class(ICON))
		.with_media(MediaQuery::Screen)
		.with_value(style::properties::DisplayProp, Display::Flex)
}

/// The default half of the [`TERMINAL_ONLY`] pair: hidden everywhere. The
/// only rule of the pair the web serializes, so there the element stays gone.
pub fn terminal_only_hidden() -> Rule {
	Rule::new()
		.with_selector(Selector::class(TERMINAL_ONLY))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// The terminal half of the [`TERMINAL_ONLY`] pair: a `Terminal`-gated rule
/// restores inline flow (the utility targets inline content like glyph spans).
/// Registered after [`terminal_only_hidden`] so it wins the specificity tie in
/// the charcell cascade (later rule wins), while the web never receives it.
pub fn terminal_only_shown() -> Rule {
	Rule::new()
		.with_selector(Selector::class(TERMINAL_ONLY))
		.with_media(MediaQuery::Terminal)
		.with_value(style::properties::DisplayProp, Display::Inline)
}

/// The default half of the [`PAINTED_ONLY`] pair: hidden everywhere, the web
/// included.
pub fn painted_only_hidden() -> Rule {
	Rule::new()
		.with_selector(Selector::class(PAINTED_ONLY))
		.with_value(style::properties::DisplayProp, Display::None)
}

/// The shown half of the [`PAINTED_ONLY`] pair, as [`terminal_only_shown`] is
/// of its own.
pub fn painted_only_shown() -> Rule {
	Rule::new()
		.with_selector(Selector::class(PAINTED_ONLY))
		.with_media(MediaQuery::Painted)
		.with_value(style::properties::DisplayProp, Display::Inline)
}

/// Zeroes transition/animation duration when the user prefers reduced motion
/// (`@media (prefers-reduced-motion: reduce) { * { …-duration: 0ms } }`).
pub fn reduced_motion() -> Rule {
	Rule::new()
		.with_selector(Selector::Any)
		.with_media(MediaQuery::ReducedMotion)
		.with_value(style::properties::TransitionDurationProp, Duration::ZERO)
		.with_value(style::properties::AnimationDurationProp, Duration::ZERO)
}

// ── Interaction ─────────────────────────────────────────────────────────────

/// The set of interactive elements that share the hover affordance on every
/// target: every `<button>` (and `.btn`-styled link) and any `<a>`, so buttons,
/// prose links, and sidebar anchors all respond to hover identically.
fn interactive() -> Selector {
	Selector::AnyOf(vec![
		Selector::tag("button"),
		Selector::tag("a"),
	])
}

/// The terminal's link fallbacks: an `<img>`'s alt placeholder and an
/// `<iframe>`'s collapsed title render as links there, so they share the hover
/// affordance. Rules on this selector must be terminal-gated: on the web these
/// are a real image/frame, never hoverable.
fn interactive_fallback() -> Selector {
	Selector::AnyOf(vec![
		Selector::tag("img"),
		Selector::tag("iframe"),
	])
}

/// Gates a selector on the [`Hovered`](ElementState::Hovered) state. An
/// `AnyOf` distributes on serialization (`button:hover, a:hover`), so a whole
/// group gates at once.
fn hovered(selector: Selector) -> Selector {
	Selector::AllOf(vec![selector, Selector::state(ElementState::Hovered)])
}

/// Eases the [hover dim](hover_dim) in and out on every interactive element.
/// With no explicit `transition-property` the browser animates all changes, so
/// the same short duration also smooths the active state and focus ring.
pub fn interactive_transition() -> Rule {
	Rule::new()
		.with_selector(interactive())
		.with_token(style::properties::TransitionDurationProp,motion::Short4).unwrap()
}

/// Painted companion of [`interactive_transition`] for the `<img>`/`<iframe>`
/// link fallbacks.
pub fn interactive_fallback_transition() -> Rule {
	Rule::new()
		.with_selector(interactive_fallback())
		.with_media(MediaQuery::Painted)
		.with_token(style::properties::TransitionDurationProp,motion::Short4).unwrap()
}

/// The focus of a link and a disclosure's summary ([`focus_mark`]). A `.btn`
/// link rings as a button does.
pub fn link_focus() -> [Rule; 2] {
	focus_mark(Selector::AllOf(vec![
		Selector::tag("a").merge_any(Selector::tag("summary")),
		Selector::not(Selector::class(super::BTN)),
	]))
}

/// Marks what the keyboard is on where nothing else does: a ring on pixels,
/// and in a terminal, where text has no room for one, the primary color
/// filled behind it. A browser rings what it focuses itself.
pub(crate) fn focus_mark(selector: Selector) -> [Rule; 2] {
	let focused = || {
		Rule::new().with_selector(Selector::AllOf(vec![
			selector.clone(),
			Selector::state(ElementState::Focused),
		]))
	};
	[
		focused()
			.with_media(MediaQuery::Painted)
			.with_token(style::properties::OutlineColorProp,colors::Primary).unwrap()
			.with_token(style::properties::OutlineWidth,geometry::OutlineWidthMedium).unwrap(),
		focused()
			.with_media(MediaQuery::Terminal)
			.with_token(style::properties::ForegroundColor,colors::OnPrimary).unwrap()
			.with_token(style::properties::BackgroundColor,colors::Primary).unwrap(),
	]
}

/// Hover affordance - a slight whole-element dim on `button:hover`/`a:hover`,
/// animated by [`interactive_transition`]. On a filled element (or any dark
/// scheme) this reads as a subtle darkening; on a container-less element in a
/// light scheme it is invisible, so [`hover_state_layer`] adds a fill there.
pub fn hover_dim() -> Rule {
	Rule::new()
		.with_selector(hovered(interactive()))
		.with_value(style::properties::OpacityProp, 0.8_f32)
}

/// Painted companion of [`hover_dim`] for the `<img>`/`<iframe>` link
/// fallbacks, so a hovered alt/title placeholder dims like an `<a>`.
pub fn hover_dim_fallback() -> Rule {
	Rule::new()
		.with_selector(hovered(interactive_fallback()))
		.with_media(MediaQuery::Painted)
		.with_value(style::properties::OpacityProp, 0.8_f32)
}

/// The container-less interactives that need a hover *fill* (the opacity dim is
/// invisible on them in a light scheme): text/outline buttons, links, sidebar
/// rows, and disclosure summaries/carets — the latter so a `<details>` arrow
/// hovers like a text button. A sidebar group's summary is no target of its
/// own: its link and its caret each highlight alone, so the row never paints
/// two fills at once.
fn container_less_hover() -> Selector {
	hovered(Selector::AnyOf(vec![
		Selector::class(super::BTN_TEXT),
		Selector::class(super::BTN_OUTLINED),
		Selector::class(super::SIDEBAR_LINK),
		Selector::class(super::SIDEBAR_CARET),
		Selector::AllOf(vec![
			Selector::tag("summary"),
			Selector::not(Selector::class(super::SIDEBAR_SUMMARY)),
		]),
	]))
}

/// Hover state layer for container-less interactives - a faint surface fill on
/// hover, redirecting to the [`HoverSurface`](colors::HoverSurface) token.
///
/// That token is set only under `.light-scheme` (see [`hover_surface_light`]),
/// so in a dark scheme it fails to resolve and the background stays unset — the
/// hover there is the [`hover_dim`] text darkening alone, matching how the dark
/// theme is meant to read. (A backgroundless hovered row stays its own hit target
/// regardless: the hit-test resolves the row's box, not its fill.)
pub fn hover_state_layer() -> Rule {
	Rule::new()
		.with_selector(container_less_hover())
		.with_token(style::properties::BackgroundColor, colors::HoverSurface).unwrap()
}

/// Binds the light scheme's [`HoverSurface`](colors::HoverSurface) to a raised
/// surface tone. A standalone `.light-scheme` rule (not baked into the `:root`
/// defaults) so the token is genuinely absent in the dark scheme.
pub fn hover_surface_light() -> Rule {
	Rule::new()
		.with_selector(Selector::class(super::LIGHT_SCHEME))
		.with_token(colors::HoverSurface, colors::SurfaceContainerHigh).unwrap()
}

// ── Accessibility ─────────────────────────────────────────────────────────────

/// Disabled elements (`:disabled`) - the whole control at the Material 3
/// disabled opacity, so a filled button keeps a legible label where a faint
/// foreground alone sank into its fill. Outranks [`hover_dim`] while hovered,
/// so a disabled control never reacts, and drops the pointer cursor.
pub fn disabled_state() -> Rule {
	let disabled = Selector::state(ElementState::Disabled);
	Rule::new()
		.with_selector(disabled.clone().merge_any(hovered(disabled)))
		.with_value(style::properties::OpacityProp, 0.38_f32)
		.with_value(style::properties::CursorProp, Cursor::Auto)
}
