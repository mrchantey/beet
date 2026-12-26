//! Visual properties: visibility, cursor, opacity and scrollbars.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

canonical_property!(VisibilityProp, Visibility, "visibility");

canonical_property!(
	CursorProp,
	Cursor,
	TokenInheritance::NotInherited,
	"cursor"
);

// Whole-element opacity, driving the interactive hover/active dim. A unitless
// `f32` in `[0,1]`; the charcell target approximates it by blending colors
// toward the element surface (see `VisualStyle::apply_opacity`). Inherited so a
// hovered element's dim reaches the glyphs it wraps in child elements (eg the
// menu button's `<span>` hamburger) — a char grid can't composite a subtree the
// way web `opacity` does. The web is unaffected: it keeps its native `opacity`
// composite from the serialized `:hover` rule.
// We may need to revisit this in the future with bevy native ui etc
css_property!(OpacityProp, f32, TokenInheritance::Inherited, "opacity");

canonical_property!(
	ScrollbarWidthProp,
	ScrollbarWidth,
	TokenInheritance::NotInherited,
	"scrollbar-width"
);

canonical_property!(
	ScrollbarColorProp,
	ScrollbarColor,
	TokenInheritance::NotInherited,
	"scrollbar-color"
);

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(ScrollbarWidthProp)
		.insert(ScrollbarColorProp)
		.insert(CursorProp)
		.insert(OpacityProp)
}
