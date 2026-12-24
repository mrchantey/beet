use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::Rect;
use bevy::math::Vec2;
use zeno::Angle;
use zeno::Command;
use zeno::Fill;
use zeno::PathBuilder;
use zeno::PathData;
use zeno::Transform;

/// An `<svg>` a pixel surface draws itself: its view and each shape its
/// tree holds in document order, in view units with the paint the cascade
/// gives it, written as a rasterizer reads it ([`SvgRasterMarkup`]).
#[derive(Debug, Clone, PartialEq, Component)]
pub struct SvgDrawing {
	/// The part of the plane shown, the `viewBox`.
	pub view: Rect,
	/// Each shape, the last on top.
	pub shapes: Vec<SvgItem>,
}

/// One item of an [`SvgDrawing`], an outline or a run of text.
#[derive(Debug, Clone, PartialEq)]
pub enum SvgItem {
	/// A filled or stroked outline.
	Path(SvgPath),
	/// A `<text>` element's words.
	Text(SvgText),
}

/// One shape of an [`SvgDrawing`].
#[derive(Debug, Clone, PartialEq)]
pub struct SvgPath {
	/// The outline in the shape's own units.
	pub commands: Vec<Command>,
	/// The shape's units to the view's, svg's `matrix(a b c d e f)`.
	pub transform: [f32; 6],
	/// The inside's color and rule, `None` unfilled.
	pub fill: Option<(Rgba8, Fill)>,
	/// The outline's color and width, `None` unstroked.
	pub stroke: Option<(Rgba8, f32)>,
}

/// A `<text>` of an [`SvgDrawing`], set in the surface's bitmap face at the
/// nearest whole multiple of its transformed size. A rotation or skew moves
/// its anchor but never turns the glyphs.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgText {
	/// The words, their whitespace collapsed.
	pub text: String,
	/// The anchor on the baseline in the element's units, its `x` and `y`.
	pub at: Vec2,
	/// The `font-size` in the element's units.
	pub size: f32,
	/// Where the anchor sits along the run, `text-anchor`.
	pub anchor: SvgTextAnchor,
	/// The element's units to the view's, svg's `matrix(a b c d e f)`.
	pub transform: [f32; 6],
	/// The glyphs' color, `None` unfilled.
	pub fill: Option<Rgba8>,
}

/// Where a run of svg text sits against its anchor, `text-anchor`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SvgTextAnchor {
	/// The run starts at the anchor, `start`.
	#[default]
	Start,
	/// The run is centered on the anchor, `middle`.
	Middle,
	/// The run ends at the anchor, `end`.
	End,
}

impl SvgDrawing {
	/// The view's units to `content`, the box the drawing is laid out in,
	/// the view centered within it at the largest scale it fits, as svg's
	/// default `xMidYMid meet`.
	pub fn placement(&self, content: bevy::math::IRect) -> Transform {
		let (size, view) = (content.size().as_vec2(), self.view.size());
		if view.x <= 0. || view.y <= 0. {
			return Transform::IDENTITY;
		}
		let scale = (size.x / view.x).min(size.y / view.y);
		let offset = content.min.as_vec2() + (size - view * scale) / 2.
			- self.view.min * scale;
		Transform::new(scale, 0., 0., scale, offset.x, offset.y)
	}
}

/// Run condition: whether anything an svg's drawing reads may have changed.
pub(crate) fn svg_drawings_may_have_changed(
	changed: Query<
		(),
		Or<(
			Changed<Element>,
			Changed<Value>,
			Changed<Children>,
			Changed<InlineTokens>,
			Changed<Classes>,
			Changed<ElementStateMap>,
			Changed<RuleSet>,
			Changed<ThemeTones>,
			Changed<UserDefaults>,
			Added<PixelBuffer>,
		)>,
	>,
) -> bool {
	!changed.is_empty()
}

/// ECS system: give each outermost `<svg>` on a pixel surface its
/// [`SvgDrawing`] and the [`IntrinsicAspect`] of its view, which the layout
/// sizes it by, rewriting them only where the drawing changed.
pub(crate) fn attach_svg_drawings(
	surfaces: Query<(), With<PixelBuffer>>,
	svgs: Query<(Entity, &Element, Option<&SvgDrawing>)>,
	tree: RenderTreeQuery,
	elements: ElementQuery,
	children: Query<&Children>,
	markup: SvgRasterMarkup,
	mut commands: Commands,
) {
	for (entity, _, drawn) in
		svgs.iter().filter(|(_, element, _)| element.tag() == "svg")
	{
		// drawn on a pixel surface, whether rooting it or within it, unless
		// nested in another `<svg>`, which draws it as its own
		let mut nested = false;
		let mut on_pixels = false;
		for (depth, ancestor) in
			tree.iter_ancestors_inclusive(entity).enumerate()
		{
			if surfaces.contains(ancestor) {
				on_pixels = true;
				break;
			}
			nested |= depth > 0
				&& elements.get(ancestor).is_ok_and(|view| view.tag() == "svg");
		}
		if nested || !on_pixels {
			continue;
		}
		let attributes = markup.attributes(entity, true, SvgPaints::Hex);
		let view = attribute(&attributes, "viewBox")
			.map(numbers)
			.and_then(|numbers| match numbers.as_slice() {
				[x, y, width, height] => Some(Rect::from_corners(
					Vec2::new(*x, *y),
					Vec2::new(x + width, y + height),
				)),
				_ => None,
			})
			.unwrap_or_else(|| {
				let size = Vec2::new(
					attribute(&attributes, "width").map_or(0., number),
					attribute(&attributes, "height").map_or(0., number),
				);
				Rect::from_corners(Vec2::ZERO, size)
			});
		let mut drawing = SvgDrawing {
			view,
			shapes: Vec::new(),
		};
		let state = SvgPaintState::default().with(&attributes);
		for child in children.get(entity).into_iter().flatten() {
			collect_shapes(
				*child,
				state,
				&children,
				&elements,
				&markup,
				&mut drawing,
			);
		}
		if drawn != Some(&drawing) {
			commands
				.entity(entity)
				.insert((IntrinsicAspect(view.size()), drawing));
		}
	}
}

/// Add `entity`'s shape and its children's to `drawing`, each painted as it
/// inherits from `parent`.
fn collect_shapes(
	entity: Entity,
	parent: SvgPaintState,
	children: &Query<&Children>,
	elements: &ElementQuery,
	markup: &SvgRasterMarkup,
	drawing: &mut SvgDrawing,
) {
	let Ok(element) = elements.get(entity) else {
		return;
	};
	let attributes = markup.attributes(entity, false, SvgPaints::Hex);
	let state = parent.with(&attributes);
	let mut path = Vec::<Command>::new();
	let get = |key: &str| attribute(&attributes, key).map_or(0., number);
	match element.tag() {
		"g" => {
			for child in children.get(entity).into_iter().flatten() {
				collect_shapes(
					*child, state, children, elements, markup, drawing,
				);
			}
			return;
		}
		"rect" => {
			let (rx, ry) = match (
				attribute(&attributes, "rx").map(number),
				attribute(&attributes, "ry").map(number),
			) {
				(Some(rx), Some(ry)) => (rx, ry),
				(Some(radius), None) | (None, Some(radius)) => (radius, radius),
				(None, None) => (0., 0.),
			};
			let min = Vec2::new(get("x"), get("y"));
			let size = Vec2::new(get("width"), get("height"));
			add_elliptic_rect(
				&mut path,
				Rect {
					min,
					max: min + size,
				},
				[Vec2::new(rx, ry); 4],
			);
		}
		"circle" => {
			path.add_circle([get("cx"), get("cy")], get("r"));
		}
		"ellipse" => {
			path.add_ellipse([get("cx"), get("cy")], get("rx"), get("ry"));
		}
		"line" => {
			path.move_to([get("x1"), get("y1")]);
			path.line_to([get("x2"), get("y2")]);
		}
		tag @ ("polyline" | "polygon") => {
			let points = attribute(&attributes, "points")
				.map(numbers)
				.unwrap_or_default();
			for (index, point) in points.chunks_exact(2).enumerate() {
				match index {
					0 => path.move_to([point[0], point[1]]),
					_ => path.line_to([point[0], point[1]]),
				};
			}
			if tag == "polygon" && !points.is_empty() {
				path.close();
			}
		}
		"path" => {
			if let Some(data) = attribute(&attributes, "d") {
				path.extend(data.commands());
			}
		}
		"text" => {
			let text = element
				.inner_text
				.map(|(_, value)| value.to_string())
				.unwrap_or_default()
				.split_whitespace()
				.collect::<Vec<_>>()
				.join(" ");
			if !text.is_empty() {
				drawing.shapes.push(SvgItem::Text(SvgText {
					text,
					at: Vec2::new(get("x"), get("y")),
					size: state.font_size,
					anchor: state.text_anchor,
					transform: from_transform(&state.transform),
					fill: state.fill.map(|color| {
						color.fade(state.fill_opacity * state.opacity)
					}),
				}));
			}
			return;
		}
		// anything else draws nothing
		_ => return,
	}
	if path.is_empty() {
		return;
	}
	// a line has no inside to fill
	let fill = match element.tag() {
		"line" | "polyline" => None,
		_ => state.fill.map(|color| {
			(
				color.fade(state.fill_opacity * state.opacity),
				state.fill_rule,
			)
		}),
	};
	drawing.shapes.push(SvgItem::Path(SvgPath {
		commands: path,
		transform: from_transform(&state.transform),
		fill,
		stroke: state
			.stroke
			.filter(|_| state.stroke_width > 0.)
			.map(|color| {
				(
					color.fade(state.stroke_opacity * state.opacity),
					state.stroke_width,
				)
			}),
	}));
}

/// The paint an svg element draws with, inherited from its parent where it
/// sets none, as svg's presentation attributes inherit.
#[derive(Debug, Clone, Copy)]
struct SvgPaintState {
	fill: Option<Rgba8>,
	fill_rule: Fill,
	fill_opacity: f32,
	stroke: Option<Rgba8>,
	stroke_width: f32,
	stroke_opacity: f32,
	/// Every ancestor's `opacity` multiplied together, an approximation of
	/// a group's opacity drawn as one layer.
	opacity: f32,
	/// The element's units to the view's.
	transform: Transform,
	/// The size text is set at, `font-size`, in the element's units.
	font_size: f32,
	/// Where text sits against its anchor, `text-anchor`.
	text_anchor: SvgTextAnchor,
}

impl Default for SvgPaintState {
	fn default() -> Self {
		Self {
			fill: Some(Rgba8::BLACK),
			fill_rule: Fill::NonZero,
			fill_opacity: 1.,
			stroke: None,
			stroke_width: 1.,
			stroke_opacity: 1.,
			opacity: 1.,
			transform: Transform::IDENTITY,
			font_size: 16.,
			text_anchor: SvgTextAnchor::Start,
		}
	}
}

impl SvgPaintState {
	/// This state as an element setting `attributes` changes it.
	fn with(mut self, attributes: &[(SmolStr, String)]) -> Self {
		for (key, value) in attributes {
			let value = value.trim();
			match key.as_str() {
				"fill" => self.fill = paint(value, self.fill),
				"stroke" => self.stroke = paint(value, self.stroke),
				"fill-rule" => {
					self.fill_rule = match value {
						"evenodd" => Fill::EvenOdd,
						_ => Fill::NonZero,
					}
				}
				"stroke-width" => self.stroke_width = number(value),
				"fill-opacity" => self.fill_opacity = number(value),
				"stroke-opacity" => self.stroke_opacity = number(value),
				"opacity" => self.opacity *= number(value),
				"font-size" => self.font_size = number(value),
				"text-anchor" => {
					self.text_anchor = match value {
						"middle" => SvgTextAnchor::Middle,
						"end" => SvgTextAnchor::End,
						_ => SvgTextAnchor::Start,
					}
				}
				"transform" => {
					self.transform = transform(value).then(&self.transform)
				}
				_ => {}
			}
		}
		self
	}
}

/// The value of `key` among `attributes`.
fn attribute<'a>(
	attributes: &'a [(SmolStr, String)],
	key: &str,
) -> Option<&'a str> {
	attributes
		.iter()
		.find(|(other, _)| other == key)
		.map(|(_, value)| value.as_str())
}

/// A paint, `none` painting nothing and `currentColor` or an unread paint
/// keeping what it inherits.
fn paint(value: &str, inherited: Option<Rgba8>) -> Option<Rgba8> {
	match value {
		"none" | "transparent" => None,
		value => Srgba::hex(value)
			.ok()
			.map(|srgba| Rgba8::from(Color::from(srgba)))
			.or(inherited),
	}
}

/// A length in user units, its `px` dropped, `0` where it reads as none.
fn number(value: &str) -> f32 {
	value
		.trim()
		.trim_end_matches("px")
		.parse::<f32>()
		.unwrap_or_default()
}

/// The numbers in a list separated by spaces or commas.
fn numbers(value: &str) -> Vec<f32> {
	value
		.split(|ch: char| ch.is_whitespace() || ch == ',')
		.filter(|number| !number.is_empty())
		.filter_map(|number| number.parse::<f32>().ok())
		.collect()
}

/// An svg `transform` list, each function applied after the one to its
/// right, as svg composes them.
fn transform(value: &str) -> Transform {
	let mut total = Transform::IDENTITY;
	for function in value.split_inclusive(')') {
		let Some((name, args)) = function.split_once('(') else {
			continue;
		};
		let args = numbers(args.trim_end_matches(')'));
		let arg = |index: usize, default: f32| {
			args.get(index).copied().unwrap_or(default)
		};
		let step = match name.trim().trim_start_matches(',').trim() {
			"translate" => Transform::translation(arg(0, 0.), arg(1, 0.)),
			"scale" => Transform::scale(arg(0, 1.), arg(1, arg(0, 1.))),
			// about its center, `translate(c) rotate(a) translate(-c)`
			"rotate" => Transform::translation(-arg(1, 0.), -arg(2, 0.))
				.then_rotate(Angle::from_degrees(arg(0, 0.)))
				.then_translate(arg(1, 0.), arg(2, 0.)),
			"skewX" => Transform::skew(
				Angle::from_degrees(arg(0, 0.)),
				Angle::from_degrees(0.),
			),
			"skewY" => Transform::skew(
				Angle::from_degrees(0.),
				Angle::from_degrees(arg(0, 0.)),
			),
			"matrix" if args.len() == 6 => Transform::new(
				args[0], args[1], args[2], args[3], args[4], args[5],
			),
			_ => Transform::IDENTITY,
		};
		// the rightmost function applies first
		total = step.then(&total);
	}
	total
}

#[cfg(test)]
mod test {
	use super::*;

	fn apply(transform: Transform, point: [f32; 2]) -> [f32; 2] {
		let point = transform.transform_point(point.into());
		[point.x, point.y]
	}

	#[beet_core::test]
	fn transforms_compose_right_to_left() {
		// scale first, then translate
		apply(transform("translate(10, 0) scale(2)"), [1., 1.])
			.xpect_eq([12., 2.]);
		apply(transform("rotate(90)"), [1., 0.])
			.map(|value| ops::round(value))
			.xpect_eq([0., 1.]);
	}
}
