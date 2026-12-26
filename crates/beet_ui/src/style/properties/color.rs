//! Color properties: an element's foreground and background, a material color role pairing the two, and the colors a browser draws its own controls in.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

css_property!(ForegroundColor, Color, "color");

css_property!(
	BackgroundColor,
	Color,
	TokenInheritance::NotInherited,
	"background-color"
);

// The fill of a control the browser draws itself (a checkbox's tick box, a
// range's track), inherited as CSS does. Web only: the terminal draws its own.
css_property!(AccentColorProp, Color, "accent-color");

// The scheme the browser draws its own surfaces in (a native popup, a number
// spinner, a scrollbar), inherited as CSS does. Web only.
css_property!(ColorSchemeProp, ColorScheme, "color-scheme");

css_property!(ColorRoleProps, ColorRole, "background-color", "color");

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(ForegroundColor)
		.insert(BackgroundColor)
		.insert(ColorRoleProps)
		.insert(AccentColorProp)
		.insert(ColorSchemeProp)
}
