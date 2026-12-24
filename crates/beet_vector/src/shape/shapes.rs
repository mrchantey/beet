//! The typed shapes, each a component authored under its own tag, geometry
//! about its own origin lowered to the svg element it is most like.
//!
//! ```html
//! <ShapeView size=[10, 10]>
//! 	<CircleShape radius=4 {Fill{paint: "#006C4F"}}/>
//! </ShapeView>
//! ```
use crate::prelude::*;
use bevy::shape::Aabb2d;
use bevy::shape::Bounded2d;
use bevy::shape::Circle;
use bevy::shape::Ellipse;
use bevy::shape::Polygon;
use bevy::shape::Polyline2d;
use bevy::shape::Rectangle;
use bevy::shape::Segment2d;

/// Installs each shape by type, `app.install_types::<RectShape>()`, and
/// gives its tag its element's `class` and `id`, since a shape is an element.
macro_rules! install_shapes {
	($($shape:ty),* $(,)?) => {$(
		impl TypeInstaller for $shape {
			fn install(app: &mut App) { Self::install_shape(app); }
		}
		impl ElementAttributes for $shape {}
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

/// One whole picture, an svg `<svg>` showing `size` of its plane as its
/// `viewBox`, an ordinary layout box sized and placed by the style system
/// as a div is.
///
/// The view centers on its origin, as a bevy 2D camera does, so a shape at
/// translation zero sits in its middle, unless `min` puts its top left
/// corner elsewhere. Coordinates are svg's, y down, a positive rotation
/// clockwise, and shapes are painted in document order, the last on top.
///
/// A length is a unit of the plane, so the page's spacing in pixels is
/// reset rather than inherited, its text set as a standalone picture's is
/// whatever page it sits in, and a rule on a shape still sets its own. Its
/// optical size is never chosen by the engine, which each chooses by a
/// different rule, setting one line up to 8% apart.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("svg"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct ShapeView {
	/// How much of the plane is shown, one by one by default.
	pub size: Vec2,
	/// The top left corner of what is shown, `-size / 2` where unset.
	pub min: Option<Vec2>,
}

impl Default for ShapeView {
	fn default() -> Self {
		Self {
			size: Vec2::ONE,
			min: None,
		}
	}
}

impl ShapeView {
	/// The part of the plane shown, its top left corner and size.
	pub fn view(&self) -> Rect {
		let min = self.min.unwrap_or(-self.size / 2.);
		Rect::from_corners(min, min + self.size)
	}
}

impl SvgShape for ShapeView {
	fn write(&self, element: &mut ShapeElement) {
		let view = self.view();
		element
			.set("xmlns", "http://www.w3.org/2000/svg")
			.set_numbers("viewBox", [
				view.min.x,
				view.min.y,
				view.width(),
				view.height(),
			])
			// the page's text settings reset, as numbers resvg also reads
			.set(
				"style",
				"font-optical-sizing:none;letter-spacing:0;word-spacing:0",
			);
	}
}

/// Shapes moved, painted and faded together, an svg `<g>`, its
/// [`Transform`] and paint applying to all of them. Placed, it moves as one
/// by the union of its children's bounds.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("g"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct GroupShape;

impl SvgShape for GroupShape {
	fn write(&self, _element: &mut ShapeElement) {}
}

/// A rectangle about its origin, `half_size` to each side, its corners
/// rounded by `round`, an svg `<rect>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("rect"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct RectShape {
	/// Half the width and height.
	pub half_size: Vec2,
	/// The radius each corner is rounded by, sharp at zero.
	pub round: f32,
}

impl From<&RectShape> for Rectangle {
	fn from(shape: &RectShape) -> Self {
		Rectangle {
			half_size: shape.half_size,
		}
	}
}

impl SvgShape for RectShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("x", -self.half_size.x)
			.set_number("y", -self.half_size.y)
			.set_number("width", self.half_size.x * 2.)
			.set_number("height", self.half_size.y * 2.);
		if self.round > 0. {
			element.set_number("rx", self.round);
		}
	}

	fn bounds(&self) -> Option<Aabb2d> {
		Rectangle::from(self).xmap(origin_bounds)
	}
}

/// A circle about its origin, an svg `<circle>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("circle"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct CircleShape {
	/// How far the edge is from the origin.
	pub radius: f32,
}

impl From<&CircleShape> for Circle {
	fn from(shape: &CircleShape) -> Self {
		Circle {
			radius: shape.radius,
		}
	}
}

impl SvgShape for CircleShape {
	fn write(&self, element: &mut ShapeElement) {
		element.set_number("r", self.radius);
	}

	fn bounds(&self) -> Option<Aabb2d> {
		Circle::from(self).xmap(origin_bounds)
	}
}

/// An ellipse about its origin, `half_size` across and down, an svg
/// `<ellipse>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("ellipse"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct EllipseShape {
	/// How far the edge is from the origin across and down.
	pub half_size: Vec2,
}

impl From<&EllipseShape> for Ellipse {
	fn from(shape: &EllipseShape) -> Self {
		Ellipse {
			half_size: shape.half_size,
		}
	}
}

impl SvgShape for EllipseShape {
	fn write(&self, element: &mut ShapeElement) {
		element
			.set_number("rx", self.half_size.x)
			.set_number("ry", self.half_size.y);
	}

	fn bounds(&self) -> Option<Aabb2d> {
		Ellipse::from(self).xmap(origin_bounds)
	}
}

/// A straight line between its two `vertices`, an svg `<line>`, seen only
/// where it is stroked.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("line"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct LineShape {
	/// Where the line starts and ends.
	pub vertices: [Vec2; 2],
}

impl From<&LineShape> for Segment2d {
	fn from(shape: &LineShape) -> Self {
		Segment2d {
			vertices: shape.vertices,
		}
	}
}

impl SvgShape for LineShape {
	fn write(&self, element: &mut ShapeElement) {
		let [from, to] = self.vertices;
		element
			.set_number("x1", from.x)
			.set_number("y1", from.y)
			.set_number("x2", to.x)
			.set_number("y2", to.y);
	}

	fn bounds(&self) -> Option<Aabb2d> {
		Segment2d::from(self).xmap(origin_bounds)
	}
}

/// Straight lines through `vertices` in turn, left open, an svg
/// `<polyline>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("polyline"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct PolylineShape {
	/// Each point the line passes through.
	pub vertices: Vec<Vec2>,
}

impl From<&PolylineShape> for Polyline2d {
	fn from(shape: &PolylineShape) -> Self {
		Polyline2d {
			vertices: shape.vertices.clone(),
		}
	}
}

impl SvgShape for PolylineShape {
	fn write(&self, element: &mut ShapeElement) {
		element.set_points("points", &self.vertices);
	}

	fn bounds(&self) -> Option<Aabb2d> {
		(!self.vertices.is_empty())
			.then(|| Polyline2d::from(self).xmap(origin_bounds))
			.flatten()
	}
}

/// A closed shape through `vertices`, an svg `<polygon>`, or a `<path>`
/// where `round` cuts each corner with a quadratic curve, never past half an
/// edge.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("polygon"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct PolygonShape {
	/// Each corner in turn.
	pub vertices: Vec<Vec2>,
	/// How far along each edge a corner is cut, sharp at zero.
	pub round: f32,
}

impl From<&PolygonShape> for Polygon {
	fn from(shape: &PolygonShape) -> Self {
		Polygon {
			vertices: shape.vertices.clone(),
		}
	}
}

impl SvgShape for PolygonShape {
	fn write(&self, element: &mut ShapeElement) {
		match self.round > 0. {
			true => {
				let data =
					PathData::rounded_polygon(&self.vertices, self.round);
				element.set_tag("path").set("d", data.to_string());
			}
			false => {
				element
					.set_tag("polygon")
					.set_points("points", &self.vertices);
			}
		}
	}

	fn bounds(&self) -> Option<Aabb2d> {
		(!self.vertices.is_empty())
			.then(|| Polygon::from(self).xmap(origin_bounds))
			.flatten()
	}
}

/// Any outline, drawn as svg path data, an svg `<path>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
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

	fn bounds(&self) -> Option<Aabb2d> {
		let points = self.data.points();
		(!points.is_empty())
			.then(|| Aabb2d::from_point_cloud(Isometry2d::IDENTITY, &points))
	}
}

/// A line of text, its baseline through its origin, an svg `<text>`.
///
/// Its size, font and anchor are the cascade's, `font-size`, `font-family`,
/// `font-weight` and `text-anchor`, as any element's are, its spacing
/// [`ShapeView`]'s. With no font to measure it by, its bounds are its origin.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("text"), ShapeWriter = ShapeWriter::of::<Self>())]
#[component(on_insert = ShapeWriter::on_change)]
pub struct TextShape {
	/// What is written.
	pub text: SmolStr,
}

impl SvgShape for TextShape {
	fn write(&self, element: &mut ShapeElement) {
		element.set_text(self.text.clone());
	}

	fn bounds(&self) -> Option<Aabb2d> {
		Aabb2d::new(Vec2::ZERO, Vec2::ZERO).xsome()
	}
}

/// A primitive's bounds about its own origin, unturned.
fn origin_bounds(primitive: impl Bounded2d) -> Option<Aabb2d> {
	primitive.aabb_2d(Isometry2d::IDENTITY).xsome()
}

#[cfg(test)]
mod test {
	use super::super::shape_test_ext::*;
	use crate::prelude::*;
	use beet_ui::prelude::DeclaredToken;
	use beet_ui::style::Fill;
	use beet_ui::style::Paint;
	use beet_ui::style::material::ThemePalette;
	use beet_ui::style::material::ThemeTones;
	use beet_ui::style::material::colors;
	use beet_ui::style::material::typography;
	use beet_ui::style::properties::*;

	fn paint(text: &str) -> Paint { Paint::parse(text).unwrap() }

	/// Adds `rule` to the world's rules.
	fn insert_rule(world: &mut World, rule: Rule) {
		world
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(rule);
	}

	/// A view holding one circle spread with `bundle`, answering both.
	fn circle_in_view(
		world: &mut World,
		bundle: impl Bundle,
	) -> (Entity, Entity) {
		let view = world.spawn(ShapeView::default()).id();
		let circle = world
			.spawn((CircleShape { radius: 1. }, bundle, ChildOf(view)))
			.id();
		(view, circle)
	}

	/// A rule and a class reach a shape as they reach a div: the web's sheet
	/// selects it, and the terminal's raster holds what they resolve to.
	#[beet_core::test]
	fn a_rule_and_a_class_fill_a_shape() {
		let mut world = world();
		insert_rule(
			&mut world,
			Rule::tag("circle").with_value(FillProp, paint("#FF0000")),
		);
		insert_rule(
			&mut world,
			Rule::class("leaf").with_value(FillProp, paint("#00FF00")),
		);
		let (view, _) = circle_in_view(&mut world, ());
		world.spawn((
			CircleShape { radius: 2. },
			Classes::new(["leaf"]),
			ChildOf(view),
		));
		let (html, css) = web(&mut world, view);
		html.xpect_contains("<circle r=\"2\" class=\"leaf\">");
		css.xpect_contains("circle {\n  fill: #FF0000;")
			.xpect_contains(".leaf {\n  fill: #00FF00;");
		raster(&mut world, view)
			.xpect_contains("<circle r=\"1\" fill=\"#FF0000\"/>")
			.xpect_contains("<circle r=\"2\" fill=\"#00FF00\"/>");
	}

	/// A raster sets its text in the face of the page it sits in, as the
	/// web's inline svg inherits it, its size the text's own.
	#[beet_core::test]
	fn a_raster_takes_the_page_face() {
		let mut world = world();
		insert_rule(
			&mut world,
			Rule::class("page")
				.with_token(FontFamilyProp, typography::TypefaceMono)
				.unwrap(),
		);
		let page = world
			.spawn((Element::new("div"), Classes::new(["page"])))
			.id();
		let view = world.spawn((ShapeView::default(), ChildOf(page))).id();
		world.spawn((
			TextShape {
				text: "beets".into(),
			},
			ChildOf(view),
		));
		let raster = raster(&mut world, view);
		let root = raster.split('>').next().unwrap();
		root.xpect_contains(
			"font-family=\"&quot;SFMono-Regular&quot;, ui-monospace",
		)
		.xnot()
		.xpect_contains("font-size");
		raster.xpect_contains("<text>beets</text>");
	}

	/// A token fill follows the color scheme on both targets: the web reads
	/// the variable each scheme declares, the terminal the tone each scheme
	/// resolves.
	#[beet_core::test]
	fn a_token_fill_follows_the_scheme() {
		let mut world = world();
		let fill = || Fill::new(paint("$token:Primary"));
		let (light, _) = circle_in_view(&mut world, fill());
		world.entity_mut(light).insert(ColorScheme::Light);
		let (dark, _) = circle_in_view(&mut world, fill());
		world.entity_mut(dark).insert(ColorScheme::Dark);
		let (_, css) = web(&mut world, light);
		// each scheme declares the variable
		css.matches("  --primary: var(")
			.count()
			.xpect_greater_than(1);
		css.xpect_contains("fill: var(--primary) !important;");
		for (view, scheme) in
			[(light, ColorScheme::Light), (dark, ColorScheme::Dark)]
		{
			let tone = ThemeTones::of(&world, view)
				.unwrap()
				.resolve(scheme, colors::Primary)
				.unwrap()
				.to_srgba();
			raster(&mut world, view)
				.xpect_contains(format!("fill=\"{}\"", Paint::Color(tone)));
		}
		(raster(&mut world, light) != raster(&mut world, dark)).xpect_true();
	}

	/// Raw svg stands beside typed shapes, both drawn in the tones of the
	/// nearest theme above them rather than the world's.
	#[beet_core::test]
	fn raw_svg_mixes_with_shapes_in_a_themed_scope() {
		let mut world = world();
		let theme = Theme {
			color: Color::srgb(0.6, 0.1, 0.3),
			..default()
		};
		let tone = |tones: &ThemeTones| {
			Paint::Color(
				tones
					.resolve(ColorScheme::Light, colors::Primary)
					.unwrap()
					.to_srgba(),
			)
		};
		let expected = tone(&ThemeTones::new(&theme));
		(expected != tone(&ThemeTones::default())).xpect_true();
		let (view, _) =
			circle_in_view(&mut world, Fill::new(paint("$token:Primary")));
		world.spawn((
			Element::new("rect"),
			Attribute::bundle("width", "2"),
			ChildOf(view),
		));
		world
			.spawn((Element::new("div"), theme, ColorScheme::Light))
			.add_child(view);
		raster(&mut world, view)
			.xpect_contains(format!("fill=\"{expected}\""))
			.xpect_contains("<rect width=\"2\"");
		let (html, _) = web(&mut world, view);
		html.xpect_contains("<circle r=\"1\"")
			.xpect_contains("<rect width=\"2\"");
	}

	/// A `Fill` is the element's own declaration, outranking every rule on
	/// both targets.
	#[beet_core::test]
	fn a_fill_outranks_a_rule() {
		let mut world = world();
		insert_rule(
			&mut world,
			Rule::tag("circle").with_value(FillProp, paint("#FF0000")),
		);
		let (view, circle) =
			circle_in_view(&mut world, Fill::new(paint("#00FF00")));
		let class = world.entity(circle).get::<InlineTokens>().unwrap().class();
		let (html, css) = web(&mut world, view);
		html.xpect_contains(format!(
			"<circle r=\"1\" class=\"{}\">",
			class.as_selector()
		));
		css.xpect_contains(format!(
			".{} {{\n  fill: #00FF00 !important;",
			class.as_selector()
		));
		raster(&mut world, view).xpect_contains("fill=\"#00FF00\"");
	}

	/// A change of a fill between two declared tokens is a mix of them part
	/// way, which the web writes as a `color-mix` of their variables, each
	/// declared in the sheet as an alias of its tone's, and the terminal as
	/// the two tones mixed.
	#[beet_core::test]
	fn tweens_between_declared_tokens() {
		use bevy::math::StableInterpolate;
		let mut world = world();
		world.spawn(DeclaredToken::alias("LogoLeft", "Primary43"));
		world.spawn(DeclaredToken::alias("LogoBottom", "Primary24"));
		let (view, circle) =
			circle_in_view(&mut world, Fill::new(paint("$token:LogoLeft")));
		// halfway through a second's change of the fill's paint
		let registry = world.resource::<AppTypeRegistry>().clone();
		let registry = registry.read();
		let address = DefIds::default()
			.of(&registry, core::any::TypeId::of::<Fill>())
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_field(FieldPath::parse("paint"));
		let value = |text: &str| {
			reflect_value_ext::reflect_to_value(&Some(paint(text)), &registry)
				.unwrap()
		};
		let mut timeline = Timeline::default();
		timeline.push_ease(
			address.clone(),
			Segment::new(value("$token:LogoLeft"), value("$token:LogoBottom")),
		);
		let halfway = TimelineSampler::new(
			&timeline,
			&TimelineBodies::new(SceneBody::default()),
			&SampleTypes::of(&world),
		)
		.unwrap()
		.sample(Duration::from_millis(500))
		.unwrap()
		.read::<Option<Paint>>(&address, &SampleTypes::of(&world))
		.unwrap()
		.unwrap();
		drop(registry);
		world.get_mut::<Fill>(circle).unwrap().paint = halfway;
		world.update_local();

		let (_, css) = web(&mut world, view);
		css.xpect_contains(
			"--declared-logo-left: var(--org-beet-ui-themeTones-primary-43);",
		)
		.xpect_contains(
			"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-24);",
		)
		.xpect_contains("--org-beet-ui-themeTones-primary-43: ")
			.xpect_contains(
				"fill: color-mix(in srgb, var(--declared-logo-left), var(--declared-logo-bottom) 50%) !important;",
			);
		let tones = ThemeTones::of(&world, view).unwrap();
		let tone = |tone| {
			Paint::Color(tones.tone(ThemePalette::Primary, tone).to_srgba())
		};
		let mixed = tone(43).interpolate_stable(&tone(24), 0.5);
		raster(&mut world, view).xpect_contains(format!("fill=\"{mixed}\""));
		RaisedErrors::take().xpect_empty();
	}

	/// Shapes drawn by a pixel surface agree with resvg's picture of the
	/// markup they lower to, placed and transformed alike.
	#[cfg(all(feature = "pixel", feature = "raster"))]
	#[beet_core::test]
	fn a_pixel_surface_draws_as_resvg() {
		use beet_ui::prelude::*;
		use beet_ui::style::material::MaterialStylePlugin;
		use bevy::prelude::Transform;
		let mut world = (
			MinimalPlugins,
			MaterialStylePlugin::default(),
			VectorPlugin,
			PixelPlugin,
		)
			.into_world();
		let size = 400;
		let root = world
			.spawn(PixelBuffer::new(UVec2::splat(size), PixelFormat::Rgb888))
			.id();
		let view = world
			.spawn((
				ShapeView {
					size: Vec2::splat(100.),
					min: Some(Vec2::ZERO),
				},
				ChildOf(root),
			))
			.id();
		world.spawn((
			RectShape {
				half_size: Vec2::new(20., 12.),
				round: 4.,
			},
			Transform::from_xyz(30., 25., 0.),
			Fill::new(paint("#B3261E")),
			ChildOf(view),
		));
		world.spawn((
			CircleShape { radius: 16. },
			Transform::from_xyz(72., 28., 0.),
			Fill::new(paint("#006C4F")),
			ChildOf(view),
		));
		world.spawn((
			EllipseShape {
				half_size: Vec2::new(18., 9.),
			},
			Transform::from_xyz(30., 70., 0.)
				.with_rotation(Quat::from_rotation_z(30f32.to_radians())),
			Fill::new(paint("#6750A4")),
			ChildOf(view),
		));
		world.spawn((
			PolygonShape {
				vertices: vec![
					Vec2::new(0., -15.),
					Vec2::new(14., 12.),
					Vec2::new(-14., 12.),
				],
				round: 0.,
			},
			Transform::from_xyz(72., 72., 0.),
			Fill::new(paint("#FFB000")),
			ChildOf(view),
		));
		world.run_schedule(PostParseTree);
		let expected = SvgRasterizer::default()
			.parse(&raster(&mut world, view))
			.unwrap()
			.render(RasterFit::Width(size))
			.unwrap();
		let buffer = world.get::<PixelBuffer>(root).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba())
			.unwrap()
			.xpect_agrees_with(&expected);
	}

	/// A tweened field draws again.
	#[beet_core::test]
	fn a_changed_fill_draws_again() {
		let mut world = world();
		let (view, circle) =
			circle_in_view(&mut world, Fill::new(paint("#00FF00")));
		raster(&mut world, view).xpect_contains("fill=\"#00FF00\"");
		world.get_mut::<Fill>(circle).unwrap().paint = Some(paint("#0000FF"));
		world.update_local();
		raster(&mut world, view).xpect_contains("fill=\"#0000FF\"");
	}
}
