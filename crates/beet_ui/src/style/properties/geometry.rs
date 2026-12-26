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
	BorderWidth,
	Length,
	TokenInheritance::NotInherited,
	"border-width"
);

token!(
	/// The width of the ring drawn outside an element's border box, css's
	/// `outline-width`. It takes no space, so a focus ring never moves the
	/// page. A set width is drawn solid, where css's `outline-style` would
	/// default to none.
	OutlineWidth,
	Length,
	TokenInheritance::NotInherited
);

impl AsCssRule for OutlineWidth {
	fn as_css_rule(&self, value: &TokenValue) -> Result<CssRule> {
		CssRule::from_props_value::<Length>(
			vec![CssKey::static_property("outline-width")],
			value,
		)?
		.with_declaration(
			CssKey::static_property("outline-style"),
			CssValue::expression("solid"),
		)
		.xok()
	}

	fn variable_css(&self) -> Option<(ValueSchema, VariableCss)> {
		Some((
			ValueSchema::type_ref::<Length>(),
			CssRule::from_key_value::<Length>,
		))
	}
}

css_property!(
	OutlineColorProp,
	Color,
	TokenInheritance::NotInherited,
	"outline-color"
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
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(ElevationProp)
		.insert(BorderWidth)
		.insert(OutlineWidth)
		.insert(OutlineColorProp)
		.insert(OutlineOffset)
		.insert(BorderColorProp)
		.insert(BorderTopWidth)
		.insert(BorderRightWidth)
		.insert(BorderBottomWidth)
		.insert(BorderLeftWidth)
}
