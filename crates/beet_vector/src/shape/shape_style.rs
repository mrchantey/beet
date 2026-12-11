//! What is spread beside any shape: how it is painted, how see-through it is
//! and the point it turns and scales about.
use crate::prelude::*;

/// How the inside of a shape is painted, spread beside it. A shape with none
/// is black, as in svg.
///
/// The paint is written to the element's `style`, since a variable is no
/// presentation attribute's value.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = ShapeWriter::on_change, on_remove = ShapeWriter::on_change)]
pub struct Fill {
	/// What the inside is painted with, black by default.
	pub paint: Paint,
	/// How much of the paint shows, zero to one.
	pub opacity: f32,
	/// Which parts of a shape crossing itself are inside.
	pub rule: FillRule,
}

impl Default for Fill {
	fn default() -> Self {
		Self {
			paint: Paint::Color(Srgba::BLACK),
			opacity: 1.,
			rule: FillRule::default(),
		}
	}
}

impl Fill {
	/// A fill of `paint`.
	pub fn new(paint: impl Into<Paint>) -> Self {
		Self {
			paint: paint.into(),
			..default()
		}
	}

	/// Declares this fill in `element`'s style.
	pub(crate) fn write(&self, element: &mut ShapeElement) {
		element.declare("fill", &self.paint);
		if self.opacity != 1. {
			element.declare("fill-opacity", self.opacity);
		}
		if self.rule != FillRule::NonZero {
			element.declare("fill-rule", self.rule.as_str());
		}
	}
}

/// Which parts of a shape crossing itself are inside, svg's `fill-rule`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum FillRule {
	/// Inside where the outline winds around more one way than the other.
	#[default]
	NonZero,
	/// Inside where a ray out crosses the outline an odd number of times.
	EvenOdd,
}

impl FillRule {
	/// The rule as svg writes it.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::NonZero => "nonzero",
			Self::EvenOdd => "evenodd",
		}
	}
}

/// How the outline of a shape is painted, spread beside it. A shape with
/// none has no outline, as in svg.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = ShapeWriter::on_change, on_remove = ShapeWriter::on_change)]
pub struct Stroke {
	/// What the outline is painted with, black by default.
	pub paint: Paint,
	/// How wide the outline is, in view units.
	pub width: f32,
	/// How an open end is drawn.
	pub cap: StrokeCap,
	/// How a corner is drawn.
	pub join: StrokeJoin,
	/// The lengths of each dash and gap in turn, solid where empty.
	pub dash: Vec<f32>,
	/// How far into the dashes the outline starts.
	pub dash_offset: f32,
	/// How much of the paint shows, zero to one.
	pub opacity: f32,
}

impl Default for Stroke {
	fn default() -> Self {
		Self {
			paint: Paint::Color(Srgba::BLACK),
			width: 1.,
			cap: StrokeCap::default(),
			join: StrokeJoin::default(),
			dash: Vec::new(),
			dash_offset: 0.,
			opacity: 1.,
		}
	}
}

impl Stroke {
	/// An outline of `paint`, `width` wide.
	pub fn new(paint: impl Into<Paint>, width: f32) -> Self {
		Self {
			paint: paint.into(),
			width,
			..default()
		}
	}

	/// Declares this outline in `element`'s style.
	pub(crate) fn write(&self, element: &mut ShapeElement) {
		element.declare("stroke", &self.paint);
		if self.width != 1. {
			element.declare("stroke-width", self.width);
		}
		if self.cap != StrokeCap::Butt {
			element.declare("stroke-linecap", self.cap.as_str());
		}
		if self.join != StrokeJoin::Miter {
			element.declare("stroke-linejoin", self.join.as_str());
		}
		if !self.dash.is_empty() {
			let dash = self
				.dash
				.iter()
				.map(|length| length.to_string())
				.collect::<Vec<_>>()
				.join(" ");
			element.declare("stroke-dasharray", dash);
		}
		if self.dash_offset != 0. {
			element.declare("stroke-dashoffset", self.dash_offset);
		}
		if self.opacity != 1. {
			element.declare("stroke-opacity", self.opacity);
		}
	}
}

/// How an open end of an outline is drawn, svg's `stroke-linecap`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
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

impl StrokeCap {
	/// The cap as svg writes it.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Butt => "butt",
			Self::Round => "round",
			Self::Square => "square",
		}
	}
}

/// How a corner of an outline is drawn, svg's `stroke-linejoin`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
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

impl StrokeJoin {
	/// The join as svg writes it.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Miter => "miter",
			Self::Round => "round",
			Self::Bevel => "bevel",
		}
	}
}

/// How much of a shape shows, zero to one, its fill and outline together,
/// spread beside it. A group's applies to all of it at once.
#[derive(
	Debug, Clone, Copy, PartialEq, Deref, DerefMut, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(on_insert = ShapeWriter::on_change, on_remove = ShapeWriter::on_change)]
pub struct Opacity(pub f32);

impl Default for Opacity {
	fn default() -> Self { Self(1.) }
}

impl Opacity {
	/// Declares this opacity in `element`'s style.
	pub(crate) fn write(&self, element: &mut ShapeElement) {
		if self.0 != 1. {
			element.declare("opacity", self.0);
		}
	}
}

/// The point a shape's [`Transform`] turns and scales it about, in the
/// shape's own coordinates, the origin where none is spread.
///
/// The transform is written as
/// `translate(translation + pivot) rotate(angle) scale(scale) translate(-pivot)`,
/// so a shape scaled from nothing grows out of its pivot.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Deref, DerefMut, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(on_insert = ShapeWriter::on_change, on_remove = ShapeWriter::on_change)]
pub struct Pivot(pub Vec2);
