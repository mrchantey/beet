//! Text properties: alignment, decoration, wrapping and list markers.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

css_property!(DecorationColor, Color, "text-decoration-color");

canonical_property!(TextAlignProp, TextAlign, "text-align");

canonical_property!(BlinkStyleProp, BlinkStyle, "blink");

canonical_property!(DecorationLineProp, DecorationLine, "text-decoration-line");

canonical_property!(
	DecorationStyleProp,
	DecorationStyle,
	"text-decoration-style"
);

canonical_property!(WhiteSpaceProp, WhiteSpace, "white-space");

canonical_property!(WordBreakProp, WordBreak, "word-break");

canonical_property!(OverflowWrapProp, OverflowWrap, "overflow-wrap");

canonical_property!(ListStyleProp, ListStyle, "list-style-type");

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(TextAlignProp)
		.insert(DecorationLineProp)
		.insert(DecorationStyleProp)
		.insert(DecorationColor)
		.insert(WhiteSpaceProp)
		.insert(WordBreakProp)
		.insert(OverflowWrapProp)
		.insert(ListStyleProp)
}
