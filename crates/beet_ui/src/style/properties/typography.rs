//! Typography properties: the typeface, its size, weight and style, line height and tracking.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

canonical_property!(FontStyleProp, FontStyle, "font-style");

css_property!(Font, Typography, "font-family");

// Just the `font-family`, set independently of the full [`Typography`] (eg
// pointing only the family at the monospace typeface). [`Typeface`] resolves to
// the same comma-joined family list, so a rule may also point this at a typeface
// ref token like `typography::TypefaceMono`.
css_property!(FontFamilyProp, Typeface, "font-family");

css_property!(FontSize, Length, "font-size");

canonical_property!(FontWeightProp, FontWeight, "font-weight");

css_property!(LineHeight, Length, "line-height");

css_property!(Tracking, Length, "letter-spacing");

css_property!(
	TypographyProps,
	Typography,
	"font-family",
	"font-weight",
	"font-size",
	"line-height",
	"letter-spacing"
);

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(Font)
		.insert(FontFamilyProp)
		.insert(FontSize)
		.insert(FontWeightProp)
		.insert(LineHeight)
		.insert(Tracking)
		.insert(FontStyleProp)
}
