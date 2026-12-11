//! Color properties: an element's foreground and background, a material
//! color role pairing the two, and the colors a browser draws its own
//! controls and surfaces in.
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

/// A background and foreground token pair, ie a material `*Container` and
/// its `On*Container`.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ColorRole {
	pub background: Token,
	pub foreground: Token,
}

impl AsCssValues for ColorRole {
	fn suffixes() -> Vec<CssKey> {
		vec![CssKey::static_property("bg"), CssKey::static_property("fg")]
	}

	fn as_css_values(&self) -> Result<Vec<CssValue>> {
		vec![
			CssVariable::from_token_key(self.background.key())
				.xinto::<CssValue>(),
			CssVariable::from_token_key(self.foreground.key())
				.xinto::<CssValue>(),
		]
		.xok()
	}
}

/// The css of each property this module declares.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(ForegroundColor)
		.insert(BackgroundColor)
		.insert(ColorRoleProps)
		.insert(AccentColorProp)
		.insert(ColorSchemeProp)
}
