//! Svg properties: fill, stroke and text anchor.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

// A shape's looks, inherited as in svg, so a group's fill reaches the shapes
// within it. A width, offset or dash is in the view's units.
css_property!(FillProp, Paint, TokenInheritance::Inherited, "fill");

css_property!(
	FillOpacityProp,
	f32,
	TokenInheritance::Inherited,
	"fill-opacity"
);

css_property!(
	FillRuleProp,
	FillRule,
	TokenInheritance::Inherited,
	"fill-rule"
);

css_property!(StrokeProp, Paint, TokenInheritance::Inherited, "stroke");

css_property!(
	StrokeWidthProp,
	f32,
	TokenInheritance::Inherited,
	"stroke-width"
);

css_property!(
	StrokeCapProp,
	StrokeCap,
	TokenInheritance::Inherited,
	"stroke-linecap"
);

css_property!(
	StrokeJoinProp,
	StrokeJoin,
	TokenInheritance::Inherited,
	"stroke-linejoin"
);

css_property!(
	StrokeDashProp,
	DashArray,
	TokenInheritance::Inherited,
	"stroke-dasharray"
);

css_property!(
	StrokeDashOffsetProp,
	f32,
	TokenInheritance::Inherited,
	"stroke-dashoffset"
);

css_property!(
	StrokeOpacityProp,
	f32,
	TokenInheritance::Inherited,
	"stroke-opacity"
);

// The anchor of a line of svg text, reusing text-align's value: its left the
// line's start, its center the middle and its right the end.
token!(TextAnchorProp, TextAlign, TokenInheritance::Inherited);

impl AsCssRule for TextAnchorProp {
	fn as_css_rule(&self, value: &TokenValue) -> Result<CssRule> {
		let value = match value {
			TokenValue::Value(value) => value
				.into_typed::<TextAlign>()?
				.as_text_anchor()
				.xmap(CssValue::expression),
			TokenValue::Token(token) => {
				CssVariable::from_token_key(token.key()).into()
			}
		};
		CssRule::default()
			.with_declarations(
				[(CssKey::static_property("text-anchor"), value)]
					.into_iter()
					.collect(),
			)
			.xok()
	}
}

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(FillProp)
		.insert(FillOpacityProp)
		.insert(FillRuleProp)
		.insert(StrokeProp)
		.insert(StrokeWidthProp)
		.insert(StrokeCapProp)
		.insert(StrokeJoinProp)
		.insert(StrokeDashProp)
		.insert(StrokeDashOffsetProp)
		.insert(StrokeOpacityProp)
		.insert(TextAnchorProp)
}
