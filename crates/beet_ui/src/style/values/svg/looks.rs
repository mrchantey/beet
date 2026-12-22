//! How an svg element's inside is filled and its outline stroked: the values
//! beside its [`Paint`], and [`Fill`] and [`Stroke`], the typed inline tokens
//! declaring them.
use crate::prelude::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;

/// Which parts of a shape crossing itself are inside, the `fill-rule`
/// property.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default)]
pub enum FillRule {
	/// Inside where the outline winds around more one way than the other.
	#[default]
	NonZero,
	/// Inside where a ray out crosses the outline an odd number of times.
	EvenOdd,
}

impl AsCssValue for FillRule {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::NonZero => "nonzero",
			Self::EvenOdd => "evenodd",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// How an open end of an outline is drawn, the `stroke-linecap` property.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default)]
pub enum StrokeCap {
	/// Square, ending where the line does.
	#[default]
	Butt,
	/// A half circle past the end.
	Round,
	/// A half square past the end.
	Square,
}

impl AsCssValue for StrokeCap {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Butt => "butt",
			Self::Round => "round",
			Self::Square => "square",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// How a corner of an outline is drawn, the `stroke-linejoin` property.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default)]
pub enum StrokeJoin {
	/// A sharp point.
	#[default]
	Miter,
	/// A rounded corner.
	Round,
	/// The point cut off.
	Bevel,
}

impl AsCssValue for StrokeJoin {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Miter => "miter",
			Self::Round => "round",
			Self::Bevel => "bevel",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// The lengths of each dash and gap of an outline in turn, solid where
/// empty, the `stroke-dasharray` property.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Deref,
	DerefMut,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Default)]
pub struct DashArray(pub Vec<f32>);

impl AsCssValue for DashArray {
	fn as_css_value(&self) -> Result<CssValue> {
		match self.is_empty() {
			true => CssValue::expression("none"),
			false => self
				.iter()
				.map(|length| length.to_string())
				.collect::<Vec<_>>()
				.join(" ")
				.xmap(CssValue::expression),
		}
		.xok()
	}
}

/// How the inside of an element is painted, its `fill` declarations. A shape
/// declaring no fill is black, as in svg.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(InlineTokens)]
#[component(on_insert = Self::declare_hook, on_remove = Self::retract_hook)]
pub struct Fill {
	/// What the inside is painted with, `fill`.
	pub paint: Option<Paint>,
	/// How much of the paint shows, zero to one, `fill-opacity`.
	pub opacity: Option<f32>,
	/// Which parts of a shape crossing itself are inside, `fill-rule`.
	pub rule: Option<FillRule>,
}

impl Fill {
	/// A fill of `paint`.
	pub fn new(paint: impl Into<Paint>) -> Self {
		Self {
			paint: Some(paint.into()),
			..default()
		}
	}
}

impl TypedInlineTokens for Fill {
	fn declarations(&self) -> Result<Vec<(Token, Option<TokenValue>)>> {
		vec![
			Self::declaration(FillProp, &self.paint)?,
			Self::declaration(FillOpacityProp, &self.opacity)?,
			Self::declaration(FillRuleProp, &self.rule)?,
		]
		.xok()
	}
}

/// How the outline of an element is painted, its `stroke` declarations. A
/// shape declaring no stroke has no outline, as in svg.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(InlineTokens)]
#[component(on_insert = Self::declare_hook, on_remove = Self::retract_hook)]
pub struct Stroke {
	/// What the outline is painted with, `stroke`.
	pub paint: Option<Paint>,
	/// How wide the outline is, in view units, `stroke-width`.
	pub width: Option<f32>,
	/// How an open end is drawn, `stroke-linecap`.
	pub cap: Option<StrokeCap>,
	/// How a corner is drawn, `stroke-linejoin`.
	pub join: Option<StrokeJoin>,
	/// The lengths of each dash and gap in turn, `stroke-dasharray`.
	pub dash: Option<DashArray>,
	/// How far into the dashes the outline starts, `stroke-dashoffset`.
	pub dash_offset: Option<f32>,
	/// How much of the paint shows, zero to one, `stroke-opacity`.
	pub opacity: Option<f32>,
}

impl Stroke {
	/// An outline of `paint`, `width` wide.
	pub fn new(paint: impl Into<Paint>, width: f32) -> Self {
		Self {
			paint: Some(paint.into()),
			width: Some(width),
			..default()
		}
	}
}

impl TypedInlineTokens for Stroke {
	fn declarations(&self) -> Result<Vec<(Token, Option<TokenValue>)>> {
		vec![
			Self::declaration(StrokeProp, &self.paint)?,
			Self::declaration(StrokeWidthProp, &self.width)?,
			Self::declaration(StrokeCapProp, &self.cap)?,
			Self::declaration(StrokeJoinProp, &self.join)?,
			Self::declaration(StrokeDashProp, &self.dash)?,
			Self::declaration(StrokeDashOffsetProp, &self.dash_offset)?,
			Self::declaration(StrokeOpacityProp, &self.opacity)?,
		]
		.xok()
	}
}
