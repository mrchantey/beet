//! The values of a shape's looks beside its [`Paint`](super::Paint): which
//! parts of it are inside, and how its outline ends, turns its corners and
//! dashes.
use crate::style::AsCssValue;
use crate::style::CssValue;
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
