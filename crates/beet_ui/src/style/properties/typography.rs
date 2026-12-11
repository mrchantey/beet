//! Type: the typeface, weight, size, line height, tracking and style a
//! text is set in, singly or as one [`Typography`].
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;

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

/// The typeface family list to use, with the first match selected
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deref, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Typeface(Vec<SmolStr>);

impl Typeface {
	pub fn new<T: Into<SmolStr>>(
		families: impl IntoIterator<Item = T>,
	) -> Self {
		Self(families.into_iter().map(Into::into).collect())
	}

	pub fn iter(&self) -> impl Iterator<Item = &SmolStr> { self.0.iter() }
}

impl AsCssValue for Typeface {
	fn as_css_value(&self) -> Result<CssValue> {
		// system font keywords must not be quoted
		const SYSTEM_FONT_KEYWORDS: LazyLock<HashSet<&'static str>> =
			LazyLock::new(|| {
				HashSet::from([
					// Official W3C Standard Keywords
					"system-ui",
					"ui-sans-serif",
					"ui-serif",
					"ui-monospace",
					"ui-rounded",
					"sans-serif",
					"serif",
					"monospace",
					"cursive",
					"fantasy",
					"emoji",
					"math",
					"fangsong",
					"nastaliq",
					// Vendor-Specific / Legacy Prefixed Keywords
					"-apple-system",      // Safari/iOS legacy
					"BlinkMacSystemFont", // Chrome on macOS legacy
					// Global CSS Identifiers
					"inherit",
					"initial",
					"unset",
					"revert",
					"revert-layer",
				])
			});

		let mut out = Vec::with_capacity(self.len());

		for family in self.iter() {
			if family.starts_with("'")
				|| family.starts_with("\"")
				|| SYSTEM_FONT_KEYWORDS.contains(family.as_str())
			{
				out.push(family.to_string());
			} else {
				out.push(format!("\"{}\"", family));
			}
		}
		out.join(", ").xmap(CssValue::expression).xok()
	}
}

/// Font weight token, mapping semantic names to numeric CSS values.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FontWeight {
	#[default]
	Normal,
	Bold,
	Absolute(u16),
}

impl FontWeight {
	/// Whether this weight renders as bold (`Bold`, or `Absolute(>= 700)`).
	pub fn is_bold(&self) -> bool {
		match self {
			Self::Normal => false,
			Self::Bold => true,
			Self::Absolute(value) => *value >= 700,
		}
	}
}

impl AsCssValue for FontWeight {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Normal => "normal".into(),
			Self::Bold => "bold".into(),
			Self::Absolute(val) => val.to_string(),
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// A complete typography style combining typeface, size, weight, line height, and letter spacing.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Typography {
	/// [`Token`] pointing to the [`Typeface`] token.
	pub typeface: Token,
	/// [`Token`] pointing to the [`FontWeight`] token.
	pub weight: Token,
	/// [`Token`] pointing to the font size [`Length`] token.
	pub size: Token,
	/// [`Token`] pointing to the line height [`Length`] token.
	pub line_height: Token,
	/// [`Token`] pointing to the letter spacing [`Length`] token.
	pub letter_spacing: Token,
}

impl AsCssValues for Typography {
	fn suffixes() -> Vec<CssKey> {
		vec![
			CssKey::static_property("family"),
			CssKey::static_property("weight"),
			CssKey::static_property("size"),
			CssKey::static_property("lh"),
			CssKey::static_property("ls"),
		]
	}

	fn as_css_values(&self) -> Result<Vec<CssValue>> {
		vec![
			CssVariable::from_token_key(self.typeface.key())
				.xinto::<CssValue>(),
			CssVariable::from_token_key(self.weight.key()).xinto::<CssValue>(),
			CssVariable::from_token_key(self.size.key()).xinto::<CssValue>(),
			CssVariable::from_token_key(self.line_height.key())
				.xinto::<CssValue>(),
			CssVariable::from_token_key(self.letter_spacing.key())
				.xinto::<CssValue>(),
		]
		.xok()
	}
}

/// Slant of a run of text, mapping to the CSS `font-style` property.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum FontStyle {
	/// Upright text.
	#[default]
	Normal,
	/// Italic (slanted) text.
	Italic,
}

impl AsCssValue for FontStyle {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Normal => "normal",
			Self::Italic => "italic",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// The css of each property this module declares.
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
