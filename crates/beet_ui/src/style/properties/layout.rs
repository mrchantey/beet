//! Layout properties: size, padding, margin, gap, flex, grid, alignment, display, overflow and fragmentation.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

css_property!(Height, Length, TokenInheritance::NotInherited, "height");

css_property!(
	MinHeight,
	Length,
	TokenInheritance::NotInherited,
	"min-height"
);

css_property!(
	MaxHeight,
	Length,
	TokenInheritance::NotInherited,
	"max-height"
);

css_property!(Width, Length, TokenInheritance::NotInherited, "width");

css_property!(
	MinWidth,
	Length,
	TokenInheritance::NotInherited,
	"min-width"
);

css_property!(
	MaxWidth,
	Length,
	TokenInheritance::NotInherited,
	"max-width"
);

css_property!(Padding, Spacing, TokenInheritance::NotInherited, "padding");

css_property!(GapProp, Length, TokenInheritance::NotInherited, "gap");

// The flex factors: a unitless `f32`, as CSS `<number>`. Absent, an item grows
// by 0 and shrinks by 1, the CSS initial values.
css_property!(
	FlexGrowProp,
	f32,
	TokenInheritance::NotInherited,
	"flex-grow"
);

css_property!(
	FlexShrinkProp,
	f32,
	TokenInheritance::NotInherited,
	"flex-shrink"
);

// The size a flex item starts from before growing or shrinking; absent is
// `auto`, its `width` or content size.
css_property!(
	FlexBasisProp,
	Length,
	TokenInheritance::NotInherited,
	"flex-basis"
);

css_property!(FlexOrderProp, i32, TokenInheritance::NotInherited, "order");

canonical_property!(
	AlignSelfProp,
	AlignSelf,
	TokenInheritance::NotInherited,
	"align-self"
);

canonical_property!(
	DisplayProp,
	Display,
	TokenInheritance::NotInherited,
	"display"
);

canonical_property!(
	BreakAfterProp,
	BreakAfter,
	TokenInheritance::NotInherited,
	"break-after"
);

// overflow-x/-y share the `Overflow` value type, so neither can be the single
// canonical token for it; author rules with `with_value(OverflowXProp, ..)`.
css_property!(
	OverflowXProp,
	Overflow,
	TokenInheritance::NotInherited,
	"overflow-x"
);

css_property!(
	OverflowYProp,
	Overflow,
	TokenInheritance::NotInherited,
	"overflow-y"
);

// the box's width over its height, a unitless `f32`, ie `1.0` for a square;
// the web's alone, a terminal sizing each box by its content and its tracks
css_property!(
	AspectRatioProp,
	f32,
	TokenInheritance::NotInherited,
	"aspect-ratio"
);

css_property!(
	MarginProp,
	Spacing,
	TokenInheritance::NotInherited,
	"margin"
);

canonical_property!(
	GridTemplateColumnsProp,
	GridColumns,
	TokenInheritance::NotInherited,
	"grid-template-columns"
);

canonical_property!(
	GridAutoRowsProp,
	GridRows,
	TokenInheritance::NotInherited,
	"grid-auto-rows"
);

canonical_property!(
	JustifyContentProp,
	JustifyContent,
	TokenInheritance::NotInherited,
	"justify-content"
);

canonical_property!(
	AlignItemsProp,
	AlignItems,
	TokenInheritance::NotInherited,
	"align-items"
);

canonical_property!(
	AlignContentProp,
	AlignContent,
	TokenInheritance::NotInherited,
	"align-content"
);

canonical_property!(
	FlexDirectionProp,
	Direction,
	TokenInheritance::NotInherited,
	"flex-direction"
);

canonical_property!(
	FlexWrapProp,
	FlexWrap,
	TokenInheritance::NotInherited,
	"flex-wrap"
);

css_property!(
	RowGapProp,
	Length,
	TokenInheritance::NotInherited,
	"row-gap"
);

css_property!(
	ColumnGapProp,
	Length,
	TokenInheritance::NotInherited,
	"column-gap"
);

// how an absolutely placed box, or a shape, aligns across its containing
// block, beside `align-self` down it
css_property!(
	JustifySelfProp,
	AlignSelf,
	TokenInheritance::NotInherited,
	"justify-self"
);

canonical_property!(
	ScrollTargetGroupProp,
	ScrollTargetGroup,
	TokenInheritance::NotInherited,
	"scroll-target-group"
);

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(Height)
		.insert(MinHeight)
		.insert(MaxHeight)
		.insert(Width)
		.insert(MinWidth)
		.insert(MaxWidth)
		.insert(Padding)
		.insert(GapProp)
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
		.insert(OverflowXProp)
		.insert(OverflowYProp)
		.insert(AspectRatioProp)
		.insert(ScrollTargetGroupProp)
		.insert(BreakAfterProp)
		.insert(JustifySelfProp)
}
