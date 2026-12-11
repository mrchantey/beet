//! The typed shapes, each a component authored under its own tag and lowered
//! to the svg element it is most like.
//!
//! ```html
//! <ShapeView min={[0, 0]} size={[10, 10]}>
//! 	<CircleShape center={[5, 5]} radius=4 {Fill{paint: "#006C4F"}}/>
//! </ShapeView>
//! ```
use crate::prelude::*;

/// Installs each shape by type, `app.install_types::<RectShape>()`.
macro_rules! install_shapes {
	($($shape:ty),* $(,)?) => {$(
		impl TypeInstaller for $shape {
			fn install(app: &mut App) { Self::install_shape(app); }
		}
	)*};
}

install_shapes!(
	ShapeView,
	GroupShape,
	RectShape,
	CircleShape,
	EllipseShape,
	LineShape,
	PolylineShape,
	PolygonShape,
	PathShape,
	TextShape,
);

/// A picture of shapes, an svg `<svg>` showing the part of its plane from
/// `min`, `size` across, as its `viewBox`.
///
/// Coordinates are svg's, y down, and a positive rotation is clockwise.
/// Shapes are painted in document order, the last on top.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("svg"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct ShapeView {
	/// The top left corner of what is shown.
	pub min: Vec2,
	/// How much of the plane is shown, one by one by default.
	pub size: Vec2,
}

impl Default for ShapeView {
	fn default() -> Self {
		Self {
			min: Vec2::ZERO,
			size: Vec2::ONE,
		}
	}
}

impl SvgShape for ShapeView {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set("xmlns", "http://www.w3.org/2000/svg")
			.set_numbers("viewBox", [
				self.min.x,
				self.min.y,
				self.size.x,
				self.size.y,
			]);
	}
}

/// Shapes moved, painted and faded together, an svg `<g>`, its
/// [`Transform`] and paint applying to all of them.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("g"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct GroupShape;

impl SvgShape for GroupShape {
	fn write(&self, _element: &mut ShapeElement) {}
}

/// A rectangle from `min`, `size` across, its corners rounded by `round`,
/// an svg `<rect>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("rect"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct RectShape {
	/// The top left corner.
	pub min: Vec2,
	/// The width and height.
	pub size: Vec2,
	/// The radius each corner is rounded by, sharp at zero.
	pub round: f32,
}

impl SvgShape for RectShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("x", self.min.x)
			.set_number("y", self.min.y)
			.set_number("width", self.size.x)
			.set_number("height", self.size.y);
		if self.round > 0. {
			element.set_number("rx", self.round);
		}
	}
}

/// A circle about `center`, an svg `<circle>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("circle"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct CircleShape {
	/// The middle.
	pub center: Vec2,
	/// How far the edge is from the middle.
	pub radius: f32,
}

impl SvgShape for CircleShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("cx", self.center.x)
			.set_number("cy", self.center.y)
			.set_number("r", self.radius);
	}
}

/// An ellipse about `center`, an svg `<ellipse>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("ellipse"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct EllipseShape {
	/// The middle.
	pub center: Vec2,
	/// How far the edge is from the middle across and down.
	pub radii: Vec2,
}

impl SvgShape for EllipseShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("cx", self.center.x)
			.set_number("cy", self.center.y)
			.set_number("rx", self.radii.x)
			.set_number("ry", self.radii.y);
	}
}

/// A straight line, an svg `<line>`, seen only where it has a [`Stroke`].
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("line"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct LineShape {
	/// Where the line starts.
	pub from: Vec2,
	/// Where the line ends.
	pub to: Vec2,
}

impl SvgShape for LineShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("x1", self.from.x)
			.set_number("y1", self.from.y)
			.set_number("x2", self.to.x)
			.set_number("y2", self.to.y);
	}
}

/// Straight lines through `points` in turn, left open, an svg `<polyline>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("polyline"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct PolylineShape {
	/// Each point the line passes through.
	pub points: Vec<Vec2>,
}

impl SvgShape for PolylineShape {
	fn write(&self, element: &mut ShapeElement) {
		element.set_numbers(
			"points",
			self.points.iter().flat_map(|point| [point.x, point.y]),
		);
	}
}

/// A closed shape through `points`, an svg `<polygon>`, or a `<path>` where
/// `round` cuts each corner with a quadratic curve, never past half an edge.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("polygon"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct PolygonShape {
	/// Each corner in turn.
	pub points: Vec<Vec2>,
	/// How far along each edge a corner is cut, sharp at zero.
	pub round: f32,
}

impl SvgShape for PolygonShape {
	fn write(&self, element: &mut ShapeElement) {
		match self.round > 0. {
			true => {
				let data = PathData::rounded_polygon(&self.points, self.round);
				element.set_tag("path").set("d", data.to_string());
			}
			false => {
				element.set_tag("polygon").set_numbers(
					"points",
					self.points.iter().flat_map(|point| [point.x, point.y]),
				);
			}
		}
	}
}

/// Any outline, drawn as svg path data, an svg `<path>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("path"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct PathShape {
	/// The path, ie `M0 0L1 1Z`.
	pub data: PathData,
}

impl SvgShape for PathShape {
	fn write(&self, element: &mut ShapeElement) {
		element.set("d", self.data.to_string());
	}
}

/// A line of text set at `position`, an svg `<text>`.
///
/// Its optical size is never chosen by the engine, which each chooses by a
/// different rule, setting one line up to 8% apart.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Element = Element::new("text"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct TextShape {
	/// What is written.
	pub text: SmolStr,
	/// Where the line sits, its baseline at y and its anchor at x.
	pub position: Vec2,
	/// How tall the letters are, in view units.
	pub size: f32,
	/// Which part of the line sits at `position`.
	pub anchor: TextAnchor,
	/// The font family, the inherited one where empty.
	pub font: SmolStr,
}

impl Default for TextShape {
	fn default() -> Self {
		Self {
			text: default(),
			position: Vec2::ZERO,
			// svg's own, a `medium`
			size: 16.,
			anchor: TextAnchor::default(),
			font: default(),
		}
	}
}

impl SvgShape for TextShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("x", self.position.x)
			.set_number("y", self.position.y)
			.set_number("font-size", self.size);
		if self.anchor != TextAnchor::Start {
			element.set("text-anchor", self.anchor.as_str());
		}
		if !self.font.is_empty() {
			element.set("font-family", self.font.clone());
		}
		element
			.declare("font-optical-sizing", "none")
			.set_text(self.text.clone());
	}
}

/// Which part of a line of text sits at its point, svg's `text-anchor`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum TextAnchor {
	/// The line starts there.
	#[default]
	Start,
	/// The line is centered there.
	Middle,
	/// The line ends there.
	End,
}

impl TextAnchor {
	/// The anchor as svg writes it.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Start => "start",
			Self::Middle => "middle",
			Self::End => "end",
		}
	}
}
