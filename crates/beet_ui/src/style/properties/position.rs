//! Position properties: the positioning scheme, its insets, stacking and fallbacks.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

canonical_property!(
	PositionProp,
	Position,
	TokenInheritance::NotInherited,
	"position"
);

// inset properties; all four feed the same `Length` value type, so plain props.
css_property!(InsetTop, Length, TokenInheritance::NotInherited, "top");

css_property!(InsetRight, Length, TokenInheritance::NotInherited, "right");

css_property!(
	InsetBottom,
	Length,
	TokenInheritance::NotInherited,
	"bottom"
);

css_property!(InsetLeft, Length, TokenInheritance::NotInherited, "left");

css_property!(ZIndexProp, i32, TokenInheritance::NotInherited, "z-index");

canonical_property!(
	PositionTryProp,
	PositionTry,
	TokenInheritance::NotInherited,
	"position-try-fallbacks"
);

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(PositionProp)
		.insert(InsetTop)
		.insert(InsetRight)
		.insert(InsetBottom)
		.insert(InsetLeft)
		.insert(ZIndexProp)
		.insert(PositionTryProp)
}
