//! Box geometry properties: elevation, outline, border and corner shape.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

canonical_property!(
	ElevationProp,
	Elevation,
	TokenInheritance::NotInherited,
	"box-shadow"
);

css_property!(
	OutlineWidth,
	Length,
	TokenInheritance::NotInherited,
	"border-width"
);

css_property!(
	OutlineOffset,
	Length,
	TokenInheritance::NotInherited,
	"outline-offset"
);

css_property!(
	BorderColorProp,
	Color,
	TokenInheritance::NotInherited,
	"border-color"
);

css_property!(
	BorderTopWidth,
	Length,
	TokenInheritance::NotInherited,
	"border-top-width"
);

css_property!(
	BorderRightWidth,
	Length,
	TokenInheritance::NotInherited,
	"border-right-width"
);

css_property!(
	BorderBottomWidth,
	Length,
	TokenInheritance::NotInherited,
	"border-bottom-width"
);

css_property!(
	BorderLeftWidth,
	Length,
	TokenInheritance::NotInherited,
	"border-left-width"
);

// A box's corner radii, one [`Shape`] for all four corners; not inherited, as
// CSS's `border-radius` is not.
css_property!(
	ShapeProps,
	Shape,
	TokenInheritance::NotInherited,
	"border-top-left-radius",
	"border-top-right-radius",
	"border-bottom-right-radius",
	"border-bottom-left-radius"
);

/// The css of each property this module declares.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(ElevationProp)
		.insert(OutlineWidth)
		.insert(OutlineOffset)
		.insert(BorderColorProp)
		.insert(BorderTopWidth)
		.insert(BorderRightWidth)
		.insert(BorderBottomWidth)
		.insert(BorderLeftWidth)
}
