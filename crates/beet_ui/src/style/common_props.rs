#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::prelude::*;
use crate::style::FontStyle;
use crate::style::FontWeight;
use crate::style::Transform;
use crate::style::AlignSelf;
use crate::style::AlignItems;
use crate::style::JustifyContent;
use crate::style::Display;
use crate::style::Direction;
use crate::style::AlignContent;
use crate::style::FlexWrap;
use crate::style::Visibility;
use crate::style::Overflow;
use crate::style::DiagramRender;
use crate::style::*;
use beet_core::prelude::*;

pub(crate) fn token_map()->CssTokenMap{
	CssTokenMap::default()
		.insert(ForegroundColor)
		.insert(BackgroundColor)
		.insert(ColorRoleProps)
		.insert(Font)
		.insert(FontFamilyProp)
		.insert(Height)
		.insert(MinHeight)
		.insert(MaxHeight)
		.insert(Width)
		.insert(MinWidth)
		.insert(MaxWidth)
		.insert(Padding)
		.insert(GapProp)
		.insert(ElevationProp)
		.insert(OutlineWidth)
		.insert(OutlineOffset)
		.insert(FontSize)
		.insert(FontWeightProp)
		.insert(LineHeight)
		.insert(Tracking)
		.insert(TextAlignProp)
		.insert(FontStyleProp)
		.insert(DecorationLineProp)
		.insert(AccentColorProp)
		.insert(ColorSchemeProp)
		.insert(WhiteSpaceProp)
		.insert(WordBreakProp)
		.insert(OverflowWrapProp)
		.insert(MarginProp)
		.insert(FlexGrowProp)
		.insert(FlexShrinkProp)
		.insert(FlexBasisProp)
		.insert(FlexOrderProp)
		.insert(AlignItemsProp)
		.insert(AlignSelfProp)
		.insert(AlignContentProp)
		.insert(JustifyContentProp)
		.insert(FlexDirectionProp)
		.insert(FlexWrapProp)
		.insert(ColumnGapProp)
		.insert(RowGapProp)
		.insert(DisplayProp)
		.insert(GridTemplateColumnsProp)
		.insert(GridAutoRowsProp)
		.insert(ListStyleProp)
		.insert(OverflowXProp)
		.insert(OverflowYProp)
		.insert(PositionProp)
		.insert(InsetTop)
		.insert(InsetRight)
		.insert(InsetBottom)
		.insert(InsetLeft)
		.insert(ZIndexProp)
		.insert(PositionTryProp)
		.insert(ScrollbarWidthProp)
		.insert(ScrollbarColorProp)
		.insert(BorderColorProp)
		.insert(BorderTopWidth)
		.insert(BorderRightWidth)
		.insert(BorderBottomWidth)
		.insert(BorderLeftWidth)
		.insert(BreakAfterProp)
		.insert(CursorProp)
		.insert(TransitionDurationProp)
		.insert(TransitionEaseProp)
		.insert(AnimationDurationProp)
		.insert(TransformProp)
		.insert(OpacityProp)
		.insert(DiagramRenderProp)
		.insert(DiagramSurfaceProp)
		.insert(DiagramNodeFillProp)
		.insert(DiagramNodeTextProp)
		.insert(DiagramOutlineProp)
		.insert(DiagramLineProp)
		.insert(DiagramTextProp)
		.insert(DiagramSecondaryFillProp)
		.insert(DiagramTertiaryFillProp)
		.insert(DiagramTertiaryTextProp)
		.insert(DiagramClusterFillProp)
		.insert(DiagramClusterOutlineProp)
		.insert(DiagramFontProp)
		.insert(DiagramRampProp)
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
		.insert(JustifySelfProp)
}


// Inheritance mirrors CSS: layout/box props (padding, margin, width/height,
// border-*, border-radius, box-shadow, gap, outline, display, flex-*, transform)
// are NOT inherited; text props (color, font-*, line-height, letter-spacing,
// text-align, white-space, list-style, visibility) are. The exception is the
// text-decoration trio: CSS doesn't inherit it but paints it through in-flow
// descendants, which this renderer models as inheritance so an underline reaches
// nested spans.
css_property!(ForegroundColor, Color, "color");
css_property!(BackgroundColor, Color, TokenInheritance::NotInherited, "background-color");
css_property!(DecorationColor, Color, "text-decoration-color");
// The fill of a control the browser draws itself (a checkbox's tick box, a
// range's track), inherited as CSS does. Web only: the terminal draws its own.
css_property!(AccentColorProp, Color, "accent-color");
// The scheme the browser draws its own surfaces in (a native popup, a number
// spinner, a scrollbar), inherited as CSS does. Web only.
css_property!(ColorSchemeProp, ColorScheme, "color-scheme");
canonical_property!(TextAlignProp, TextAlign, "text-align");
canonical_property!(FontStyleProp, FontStyle, "font-style");
canonical_property!(BlinkStyleProp, BlinkStyle, "blink");
canonical_property!(VisibilityProp, Visibility, "visibility");
canonical_property!(DecorationLineProp, DecorationLine, "text-decoration-line");
canonical_property!(DecorationStyleProp, DecorationStyle, "text-decoration-style");

css_property!(Font, Typography, "font-family");
// Just the `font-family`, set independently of the full [`Typography`] (eg
// pointing only the family at the monospace typeface). [`Typeface`] resolves to
// the same comma-joined family list, so a rule may also point this at a typeface
// ref token like `typography::TypefaceMono`.
css_property!(FontFamilyProp, Typeface, "font-family");

css_property!(Height, Length, TokenInheritance::NotInherited, "height");
css_property!(MinHeight, Length, TokenInheritance::NotInherited, "min-height");
css_property!(MaxHeight, Length, TokenInheritance::NotInherited, "max-height");
css_property!(Width, Length, TokenInheritance::NotInherited, "width");
css_property!(MinWidth, Length, TokenInheritance::NotInherited, "min-width");
css_property!(MaxWidth, Length, TokenInheritance::NotInherited, "max-width");
css_property!(Padding, Spacing, TokenInheritance::NotInherited, "padding");
css_property!(GapProp, Length, TokenInheritance::NotInherited, "gap");
canonical_property!(ElevationProp, Elevation, TokenInheritance::NotInherited, "box-shadow");
css_property!(OutlineWidth, Length, TokenInheritance::NotInherited, "border-width");
css_property!(OutlineOffset, Length, TokenInheritance::NotInherited, "outline-offset");
css_property!(FontSize, Length, "font-size");
canonical_property!(FontWeightProp, FontWeight, "font-weight");
css_property!(LineHeight, Length, "line-height");
css_property!(Tracking, Length, "letter-spacing");

// The flex factors: a unitless `f32`, as CSS `<number>`. Absent, an item grows
// by 0 and shrinks by 1, the CSS initial values.
css_property!(FlexGrowProp, f32, TokenInheritance::NotInherited, "flex-grow");
css_property!(FlexShrinkProp, f32, TokenInheritance::NotInherited, "flex-shrink");
// The size a flex item starts from before growing or shrinking; absent is
// `auto`, its `width` or content size.
css_property!(FlexBasisProp, Length, TokenInheritance::NotInherited, "flex-basis");
css_property!(FlexOrderProp, i32, TokenInheritance::NotInherited, "order");
canonical_property!(AlignSelfProp, AlignSelf, TokenInheritance::NotInherited, "align-self");
canonical_property!(DisplayProp, Display, TokenInheritance::NotInherited, "display");
canonical_property!(BreakAfterProp, BreakAfter, TokenInheritance::NotInherited, "break-after");
canonical_property!(CursorProp, Cursor, TokenInheritance::NotInherited, "cursor");
canonical_property!(TransformProp, Transform, TokenInheritance::NotInherited, "transform");
css_property!(TransitionDurationProp, Duration, TokenInheritance::NotInherited, "transition-duration");
// Easing for style transitions; pairs with `TransitionDurationProp` to drive
// the charcell `VisualTransition` (see `style::animate`).
css_property!(TransitionEaseProp, EaseFunction, TokenInheritance::NotInherited, "transition-timing-function");
// Whole-element opacity, driving the interactive hover/active dim. A unitless
// `f32` in `[0,1]`; the charcell target approximates it by blending colors
// toward the element surface (see `VisualStyle::apply_opacity`). Inherited so a
// hovered element's dim reaches the glyphs it wraps in child elements (eg the
// menu button's `<span>` hamburger) — a char grid can't composite a subtree the
// way web `opacity` does. The web is unaffected: it keeps its native `opacity`
// composite from the serialized `:hover` rule.
// We may need to revisit this in the future with bevy native ui etc
css_property!(OpacityProp, f32, TokenInheritance::Inherited, "opacity");
css_property!(AnimationDurationProp, Duration, TokenInheritance::NotInherited, "animation-duration");
// The form a diagram takes (see `DiagramRender`), read by the diagram pass
// rather than a layout engine. Inherited so a package rule or a page root sets it
// for every diagram below; serialized as a custom property, inert in the
// stylesheet and readable from JS.
canonical_property!(DiagramRenderProp, DiagramRender, TokenInheritance::Inherited, "--diagram-render");
// The colors and typeface a diagram is drawn with, one per `DiagramPaint`
// role: custom properties on the figure, which the stylesheet builder never
// renames as it does a token variable, so an inline svg's
// `fill="var(--diagram-node-fill)"` resolves against whatever the cascade
// declares for its figure: the material `:root` defaults (`formats/mermaid`), a
// page root's `bx:style`, or a `<Rule>`. Inherited, like every text prop.
css_property!(DiagramSurfaceProp, Color, TokenInheritance::Inherited, "--diagram-surface");
css_property!(DiagramNodeFillProp, Color, TokenInheritance::Inherited, "--diagram-node-fill");
css_property!(DiagramNodeTextProp, Color, TokenInheritance::Inherited, "--diagram-node-text");
css_property!(DiagramOutlineProp, Color, TokenInheritance::Inherited, "--diagram-outline");
css_property!(DiagramLineProp, Color, TokenInheritance::Inherited, "--diagram-line");
css_property!(DiagramTextProp, Color, TokenInheritance::Inherited, "--diagram-text");
css_property!(DiagramSecondaryFillProp, Color, TokenInheritance::Inherited, "--diagram-secondary-fill");
css_property!(DiagramTertiaryFillProp, Color, TokenInheritance::Inherited, "--diagram-tertiary-fill");
css_property!(DiagramTertiaryTextProp, Color, TokenInheritance::Inherited, "--diagram-tertiary-text");
css_property!(DiagramClusterFillProp, Color, TokenInheritance::Inherited, "--diagram-cluster-fill");
css_property!(DiagramClusterOutlineProp, Color, TokenInheritance::Inherited, "--diagram-cluster-outline");
css_property!(DiagramFontProp, Typeface, TokenInheritance::Inherited, "--diagram-font");
// the ramp writes one fill/text pair per step, named by the value type
token!(DiagramRampProp, DiagramRamp, TokenInheritance::Inherited);
impl AsCssRule for DiagramRampProp {
	fn as_css_rule(&self, value: &TokenValue) -> Result<CssRule> {
		CssRule::from_props_value::<DiagramRamp>(DiagramRamp::suffixes(), value)
	}
}
canonical_property!(WhiteSpaceProp, WhiteSpace, "white-space");
canonical_property!(WordBreakProp, WordBreak, "word-break");
canonical_property!(OverflowWrapProp, OverflowWrap, "overflow-wrap");
canonical_property!(ListStyleProp, ListStyle, "list-style-type");
// overflow-x/-y share the `Overflow` value type, so neither can be the single
// canonical token for it; author rules with `with_value(OverflowXProp, ..)`.
css_property!(OverflowXProp, Overflow, TokenInheritance::NotInherited, "overflow-x");
css_property!(OverflowYProp, Overflow, TokenInheritance::NotInherited, "overflow-y");
canonical_property!(PositionProp, Position, TokenInheritance::NotInherited, "position");
// inset properties; all four feed the same `Length` value type, so plain props.
css_property!(InsetTop, Length, TokenInheritance::NotInherited, "top");
css_property!(InsetRight, Length, TokenInheritance::NotInherited, "right");
css_property!(InsetBottom, Length, TokenInheritance::NotInherited, "bottom");
css_property!(InsetLeft, Length, TokenInheritance::NotInherited, "left");
css_property!(ZIndexProp, i32, TokenInheritance::NotInherited, "z-index");
canonical_property!(PositionTryProp, PositionTry, TokenInheritance::NotInherited, "position-try-fallbacks");
canonical_property!(ScrollbarWidthProp, ScrollbarWidth, TokenInheritance::NotInherited, "scrollbar-width");
canonical_property!(ScrollbarColorProp, ScrollbarColor, TokenInheritance::NotInherited, "scrollbar-color");
css_property!(MarginProp, Spacing, TokenInheritance::NotInherited, "margin");
css_property!(BorderColorProp, Color, TokenInheritance::NotInherited, "border-color");
css_property!(BorderTopWidth, Length, TokenInheritance::NotInherited, "border-top-width");
css_property!(BorderRightWidth, Length, TokenInheritance::NotInherited, "border-right-width");
css_property!(BorderBottomWidth, Length, TokenInheritance::NotInherited, "border-bottom-width");
css_property!(BorderLeftWidth, Length, TokenInheritance::NotInherited, "border-left-width");

canonical_property!(GridTemplateColumnsProp, GridColumns, TokenInheritance::NotInherited, "grid-template-columns");
canonical_property!(GridAutoRowsProp, GridRows, TokenInheritance::NotInherited, "grid-auto-rows");
canonical_property!(JustifyContentProp, JustifyContent, TokenInheritance::NotInherited, "justify-content");
canonical_property!(AlignItemsProp, AlignItems, TokenInheritance::NotInherited, "align-items");
canonical_property!(AlignContentProp, AlignContent, TokenInheritance::NotInherited, "align-content");
canonical_property!(FlexDirectionProp, Direction, TokenInheritance::NotInherited, "flex-direction");
canonical_property!(FlexWrapProp, FlexWrap, TokenInheritance::NotInherited, "flex-wrap");
css_property!(RowGapProp, Length, TokenInheritance::NotInherited, "row-gap");
css_property!(ColumnGapProp, Length, TokenInheritance::NotInherited, "column-gap");

// A shape's looks, inherited as in svg, so a group's fill reaches the shapes
// within it. A width, offset or dash is in the view's units.
css_property!(FillProp, Paint, TokenInheritance::Inherited, "fill");
css_property!(FillOpacityProp, f32, TokenInheritance::Inherited, "fill-opacity");
css_property!(FillRuleProp, FillRule, TokenInheritance::Inherited, "fill-rule");
css_property!(StrokeProp, Paint, TokenInheritance::Inherited, "stroke");
css_property!(StrokeWidthProp, f32, TokenInheritance::Inherited, "stroke-width");
css_property!(StrokeCapProp, StrokeCap, TokenInheritance::Inherited, "stroke-linecap");
css_property!(StrokeJoinProp, StrokeJoin, TokenInheritance::Inherited, "stroke-linejoin");
css_property!(StrokeDashProp, DashArray, TokenInheritance::Inherited, "stroke-dasharray");
css_property!(StrokeDashOffsetProp, f32, TokenInheritance::Inherited, "stroke-dashoffset");
css_property!(StrokeOpacityProp, f32, TokenInheritance::Inherited, "stroke-opacity");
// how an absolutely placed box, or a shape, aligns across its containing
// block, beside `align-self` down it
css_property!(JustifySelfProp, AlignSelf, TokenInheritance::NotInherited, "justify-self");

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
			TokenValue::Token(token) => CssVariable::from_token_key(token.key()).into(),
		};
		CssRule::default()
			.with_declarations(
				[(CssKey::static_property("text-anchor"), value)].into_iter().collect(),
			)
			.xok()
	}
}
