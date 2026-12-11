//! [`SvgShape`], a component that is a shape, and how its svg element is
//! derived from it and kept in sync.
use crate::prelude::*;
use bevy::ecs::component::Mutable;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::DeferredWorld;
use bevy::reflect::GetTypeRegistration;

/// A component that is a shape, the truth its svg element is derived from.
///
/// Its entity carries the [`Element`], its tag required with the component,
/// and every attribute it writes is an entity of its own marked [`Derived`],
/// rewritten only where its value changes, so a dump saves the shape and
/// never what was derived from it. The components spread beside any shape
/// ([`Transform`], [`Pivot`], [`Fill`], [`Stroke`] and [`Opacity`]) write
/// theirs too.
///
/// A shape requires its [`ShapeWriter`] and hooks it as it is inserted, so
/// its element is whole before any schedule runs:
///
/// ```ignore
/// #[require(Element = Element::new("rect"), ShapeWriter = ShapeWriter::of::<Self>())]
/// #[component(on_insert = ShapeWriter::on_change)]
/// ```
///
/// Installed by type, `app.install_types::<RectShape>()`, its
/// [`TypeInstaller`] calling [`Self::install_shape`].
pub trait SvgShape:
	Sized
	+ Component<Mutability = Mutable>
	+ Reflect
	+ TypePath
	+ GetTypeRegistration
{
	/// Writes this shape's tag, attributes and text into `element`.
	fn write(&self, element: &mut ShapeElement);

	/// Registers the shape and keeps its element in sync as it changes,
	/// wherever a tree is finished ([`PostParseTree`]) and every frame
	/// ([`PostUpdate`]).
	fn install_shape(app: &mut App) {
		app.install_types::<ShapePlugin>()
			.register_type::<Self>()
			.add_systems(
				PostParseTree,
				sync_shapes::<Self>.in_set(ShapeSyncSet),
			)
			.add_systems(PostUpdate, sync_shapes::<Self>.in_set(ShapeSyncSet));
	}
}

/// What every shape shares: the components spread beside any of them, and
/// the element written again as one is inserted or removed. Installed by
/// [`SvgShape::install_shape`].
#[derive(Default)]
struct ShapePlugin;

impl Plugin for ShapePlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<Transform>()
			.register_type::<Pivot>()
			.register_type::<Fill>()
			.register_type::<Stroke>()
			.register_type::<Opacity>()
			// bevy's own, so observed rather than hooked
			.add_observer(ShapeWriter::on_transform_inserted)
			.add_observer(ShapeWriter::on_transform_removed);
	}
}

/// The set every shape's element is synced in, for a renderer to order
/// after.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct ShapeSyncSet;

/// How the shape an entity is writes its element, required by every
/// [`SvgShape`], so a component spread beside any shape asks for its element
/// again without knowing which shape it is.
#[derive(Clone, Copy, Component)]
pub struct ShapeWriter(fn(&mut World, Entity) -> Result);

impl ShapeWriter {
	/// The writer of `T`'s element.
	pub fn of<T: SvgShape>() -> Self {
		Self(|world, entity| {
			world.with_state::<ShapeSync<T>, _>(|mut sync| sync.sync(entity))
		})
	}

	/// A hook writing the element of the shape the hooked entity is, once
	/// the commands in flight have landed, nothing for an entity that is no
	/// shape or is gone by then: `#[component(on_insert = ShapeWriter::on_change)]`.
	pub fn on_change(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		world
			.commands()
			.queue(move |world: &mut World| Self::write(world, entity));
	}

	/// Writes the element of the shape `entity` is, if any.
	fn write(world: &mut World, entity: Entity) -> Result {
		match world.get::<Self>(entity).copied() {
			Some(writer) => (writer.0)(world, entity),
			None => Ok(()),
		}
	}

	/// Observer: a [`Transform`] inserted on a shape writes its element
	/// again.
	fn on_transform_inserted(
		ev: On<Insert<Transform>>,
		writers: Query<(), With<Self>>,
		commands: Commands,
	) {
		Self::on_transform(ev.entity, writers, commands);
	}

	/// Observer: a [`Transform`] removed from a shape writes its element
	/// again.
	fn on_transform_removed(
		ev: On<Remove<Transform>>,
		writers: Query<(), With<Self>>,
		commands: Commands,
	) {
		Self::on_transform(ev.entity, writers, commands);
	}

	fn on_transform(
		entity: Entity,
		writers: Query<(), With<Self>>,
		mut commands: Commands,
	) {
		if writers.contains(entity) {
			commands.queue(move |world: &mut World| Self::write(world, entity));
		}
	}
}

/// An svg element as a shape writes it: its tag, its attributes, the style
/// declarations its paint needs and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeElement {
	tag: SmolStr,
	attributes: Vec<(SmolStr, Value)>,
	style: Vec<(&'static str, String)>,
	text: Option<SmolStr>,
}

impl ShapeElement {
	/// An element of `tag` with nothing written.
	pub fn new(tag: impl Into<SmolStr>) -> Self {
		Self {
			tag: tag.into(),
			attributes: Vec::new(),
			style: Vec::new(),
			text: None,
		}
	}

	/// The element's tag.
	pub fn tag(&self) -> &str { &self.tag }

	/// Changes the element's tag, ie a polygon drawn as a path.
	pub fn set_tag(&mut self, tag: impl Into<SmolStr>) -> &mut Self {
		self.tag = tag.into();
		self
	}

	/// Writes the attribute `key`, replacing one already written.
	pub fn set(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<Value>,
	) -> &mut Self {
		let (key, value) = (key.into(), value.into());
		match self.attributes.iter_mut().find(|(held, _)| *held == key) {
			Some((_, held)) => *held = value,
			None => self.attributes.push((key, value)),
		}
		self
	}

	/// Writes the attribute `key` as `number`, as precise as a renderer.
	pub fn set_number(&mut self, key: &'static str, number: f32) -> &mut Self {
		self.set(key, number.to_string())
	}

	/// Writes `numbers` as one list, ie `points` or `viewBox`.
	pub fn set_numbers(
		&mut self,
		key: &'static str,
		numbers: impl IntoIterator<Item = f32>,
	) -> &mut Self {
		let numbers = numbers
			.into_iter()
			.map(|number| number.to_string())
			.collect::<Vec<_>>()
			.join(" ");
		self.set(key, numbers)
	}

	/// Declares `property` in the element's `style`, replacing one already
	/// declared.
	pub fn declare(
		&mut self,
		property: &'static str,
		value: impl core::fmt::Display,
	) -> &mut Self {
		let value = value.to_string();
		match self.style.iter_mut().find(|(held, _)| *held == property) {
			Some((_, held)) => *held = value,
			None => self.style.push((property, value)),
		}
		self
	}

	/// Sets the element's text, ie a `<text>`'s.
	pub fn set_text(&mut self, text: impl Into<SmolStr>) -> &mut Self {
		self.text = Some(text.into());
		self
	}

	/// The attribute `key` as written, `style` included.
	pub fn attribute(&self, key: &str) -> Option<Value> {
		match key {
			"style" => self.style_text().map(Value::str),
			key => self
				.attributes
				.iter()
				.find(|(held, _)| held == key)
				.map(|(_, value)| value.clone()),
		}
	}

	/// The element's text, if any.
	pub fn text(&self) -> Option<&str> { self.text.as_deref() }

	/// Every attribute, `style` last where anything is declared.
	pub fn attributes(&self) -> Vec<(SmolStr, Value)> {
		let mut attributes = self.attributes.clone();
		if let Some(style) = self.style_text() {
			attributes.push(("style".into(), Value::str(style)));
		}
		attributes
	}

	/// The declarations as a `style` attribute writes them.
	fn style_text(&self) -> Option<String> {
		(!self.style.is_empty()).then(|| {
			self.style
				.iter()
				.map(|(property, value)| format!("{property}:{value}"))
				.collect::<Vec<_>>()
				.join(";")
		})
	}

	/// Writes `transform` about `pivot` as svg's `transform`, nothing for
	/// none, translate outside rotate outside scale.
	///
	/// # Errors
	/// Errors where the rotation is not about Z, which svg cannot draw. The
	/// rest of the transform is written.
	pub fn set_transform(
		&mut self,
		transform: &Transform,
		pivot: Vec2,
	) -> Result {
		let (angle, refused) = Self::angle_about_z(transform.rotation);
		let scale = transform.scale.truncate();
		let translation = transform.translation.truncate();
		let mut functions = Vec::new();
		match angle == 0. && scale == Vec2::ONE {
			// with nothing about the pivot, the pivot cancels out
			true if translation != Vec2::ZERO => {
				functions.push(Self::function("translate", translation))
			}
			true => {}
			false => {
				let first = translation + pivot;
				if first != Vec2::ZERO {
					functions.push(Self::function("translate", first));
				}
				if angle != 0. {
					functions.push(format!("rotate({angle})"));
				}
				if scale != Vec2::ONE {
					functions.push(match scale.x == scale.y {
						true => format!("scale({})", scale.x),
						false => Self::function("scale", scale),
					});
				}
				if pivot != Vec2::ZERO {
					functions.push(Self::function("translate", -pivot));
				}
			}
		}
		if !functions.is_empty() {
			self.set("transform", functions.join(" "));
		}
		match refused {
			true => bevybail!(
				"svg turns a shape only about Z, so the rotation {:?} is drawn \
				 without its turn about any other axis",
				transform.rotation
			),
			false => Ok(()),
		}
	}

	/// The turn of `rotation` about Z in degrees, and whether it is refused
	/// for turning about any other axis, none drawn then.
	fn angle_about_z(rotation: Quat) -> (f32, bool) {
		const EPSILON: f32 = 1e-5;
		let (axis, angle) = rotation.to_axis_angle();
		if angle.abs() < EPSILON {
			return (0., false);
		}
		if axis.x.abs() > EPSILON || axis.y.abs() > EPSILON {
			return (0., true);
		}
		// an angle about -Z is the same turn the other way
		let degrees = angle.to_degrees() * axis.z.signum();
		// within a half turn either way, so a half turn reads as 180
		let degrees = match degrees > 180. {
			true => degrees - 360.,
			false => degrees,
		};
		// a quaternion's round trip leaves noise below what anyone sees
		(bevy::math::ops::round(degrees * 1e4) / 1e4, false)
	}

	/// A transform function of two arguments, ie `translate(1 2)`.
	fn function(name: &str, value: Vec2) -> String {
		// adding zero makes a negative zero plain, so `-(4, 0)` reads `-4 0`
		format!("{name}({} {})", value.x + 0., value.y + 0.)
	}
}

/// What a [`SvgShape`]'s element is derived from, and its element written
/// from it.
#[derive(SystemParam)]
pub(crate) struct ShapeSync<'w, 's, T: SvgShape> {
	shapes: Query<
		'w,
		's,
		(
			&'static T,
			&'static Element,
			Option<&'static Transform>,
			Option<&'static Pivot>,
			Option<&'static Fill>,
			Option<&'static Stroke>,
			Option<&'static Opacity>,
		),
	>,
	elements: ElementQueryMut<'w, 's>,
	/// Each element's attributes, those it derived among them.
	attributes: Query<'w, 's, &'static Attributes>,
	derived_attributes: Query<'w, 's, &'static Attribute, With<Derived>>,
	/// Each element's children, the text it derived among them.
	children: Query<'w, 's, &'static Children>,
	derived_text: Query<
		'w,
		's,
		&'static mut Value,
		(With<Derived>, Without<Attribute>, Without<Element>),
	>,
	commands: Commands<'w, 's>,
}

impl<T: SvgShape> ShapeSync<'_, '_, T> {
	/// Writes the element of the shape `entity` is, removing what it derived
	/// before and no longer writes. Nothing for an entity with no shape.
	pub fn sync(&mut self, entity: Entity) -> Result {
		let Ok((shape, element, transform, pivot, fill, stroke, opacity)) =
			self.shapes.get(entity)
		else {
			return Ok(());
		};
		let mut written = ShapeElement::new(element.tag());
		shape.write(&mut written);
		let transformed = match transform {
			Some(transform) => written.set_transform(
				transform,
				pivot.map(|pivot| **pivot).unwrap_or_default(),
			),
			None => Ok(()),
		};
		if let Some(fill) = fill {
			fill.write(&mut written);
		}
		if let Some(stroke) = stroke {
			stroke.write(&mut written);
		}
		if let Some(opacity) = opacity {
			opacity.write(&mut written);
		}
		if written.tag() != element.tag() {
			self.commands
				.entity(entity)
				.insert(Element::new(written.tag()));
		}
		self.write_attributes(entity, &written)?;
		self.write_text(entity, written.text());
		transformed.map_err(|err| bevyhow!("shape {entity}: {err}"))
	}

	/// Sets each attribute `written` holds, and removes each one derived
	/// before that it no longer holds.
	fn write_attributes(
		&mut self,
		entity: Entity,
		written: &ShapeElement,
	) -> Result {
		let attributes = written.attributes();
		let stale = self
			.attributes
			.get(entity)
			.into_iter()
			.flat_map(|held| held.iter())
			.filter(|attribute| {
				self.derived_attributes.get(*attribute).is_ok_and(|key| {
					!attributes.iter().any(|(written, _)| written == &**key)
				})
			})
			.collect::<Vec<_>>();
		for attribute in stale {
			self.commands.entity(attribute).try_despawn();
		}
		let mut element = self.elements.get_mut(entity)?;
		for (key, value) in attributes {
			element.set_attribute_with(key, value, Derived);
		}
		Ok(())
	}

	/// Sets the text the element derived, adding or removing its child.
	fn write_text(&mut self, entity: Entity, text: Option<&str>) {
		let held = self
			.children
			.get(entity)
			.into_iter()
			.flat_map(|children| children.iter())
			.find(|child| self.derived_text.contains(*child));
		match (held, text) {
			(Some(child), Some(text)) => {
				if let Ok(mut value) = self.derived_text.get_mut(child) {
					value.set_if_neq(Value::str(text));
				}
			}
			(Some(child), None) => {
				self.commands.entity(child).try_despawn();
			}
			(None, Some(text)) => {
				self.commands.spawn((
					Value::str(text),
					Derived,
					ChildOf(entity),
				));
			}
			(None, None) => {}
		}
	}
}

/// System: write the element of each `T` that changed, or whose shared
/// components did, since the last run. An insert or a removal is hooked.
fn sync_shapes<T: SvgShape>(
	changed: Query<
		Entity,
		(
			With<T>,
			Or<(
				Changed<T>,
				Changed<Transform>,
				Changed<Pivot>,
				Changed<Fill>,
				Changed<Stroke>,
				Changed<Opacity>,
			)>,
		),
	>,
	mut sync: ShapeSync<T>,
) -> Result {
	let errors = changed
		.iter()
		.filter_map(|entity| sync.sync(entity).err())
		.map(|err| err.to_string())
		.collect::<Vec<_>>();
	match errors.is_empty() {
		true => Ok(()),
		false => bevybail!("{}", errors.join("\n")),
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A world drawing shapes, errors recorded rather than raised.
	fn world() -> World {
		let mut world = (MinimalPlugins, VectorPlugin).into_world();
		RaisedErrors::record(&mut world);
		world
	}

	/// `entity`'s tag, attributes and text as markup would write them.
	fn element(world: &mut World, entity: Entity) -> String {
		world.with_state::<ElementQuery, _>(|elements| {
			let view = elements.get(entity).unwrap();
			let attributes = view
				.attributes
				.iter()
				.map(|attr| format!(" {}=\"{}\"", attr.key(), attr.value))
				.collect::<String>();
			let text = view
				.inner_text
				.map(|(_, text)| text.to_string())
				.unwrap_or_default();
			format!("<{}{attributes}>{text}", view.tag())
		})
	}

	#[beet_core::test]
	fn writes_its_element_as_it_is_inserted() {
		let mut world = world();
		let rect = world
			.spawn((
				RectShape {
					min: Vec2::new(1., 2.),
					size: Vec2::new(3., 4.),
					round: 0.5,
				},
				Fill::new(Srgba::hex("#006C4F").unwrap()),
			))
			.id();
		world.flush();
		element(&mut world, rect).xpect_eq(
			"<rect x=\"1\" y=\"2\" width=\"3\" height=\"4\" rx=\"0.5\" style=\"fill:#006C4F\">",
		);
		// every attribute is derived, so never saved
		world
			.entity(rect)
			.get::<Attributes>()
			.unwrap()
			.iter()
			.all(|attribute| world.entity(attribute).contains::<Derived>())
			.xpect_true();
	}

	/// Every shape with every field set, each shared component beside one.
	#[beet_core::test]
	fn lowers_every_shape() {
		let mut world = world();
		let points = vec![Vec2::ZERO, Vec2::new(4., 0.), Vec2::new(2., 3.)];
		let paint = |text| Paint::parse(text).unwrap();
		let shapes = [
			world
				.spawn(ShapeView {
					min: Vec2::new(-1., -2.),
					size: Vec2::new(10., 20.),
				})
				.id(),
			world
				.spawn((
					GroupShape,
					Opacity(0.5),
					Fill::new(paint("var(--leaf, #006C4F)")),
				))
				.id(),
			world
				.spawn(RectShape {
					min: Vec2::new(1., 2.),
					size: Vec2::new(3., 4.),
					round: 0.5,
				})
				.id(),
			world
				.spawn(CircleShape {
					center: Vec2::new(1., 2.),
					radius: 3.,
				})
				.id(),
			world
				.spawn(EllipseShape {
					center: Vec2::new(1., 2.),
					radii: Vec2::new(3., 4.),
				})
				.id(),
			world
				.spawn((
					LineShape {
						from: Vec2::ZERO,
						to: Vec2::ONE,
					},
					Stroke {
						paint: paint("#000000"),
						width: 0.1,
						cap: StrokeCap::Round,
						join: StrokeJoin::Bevel,
						dash: vec![0.2, 0.1],
						dash_offset: 0.05,
						opacity: 0.8,
					},
				))
				.id(),
			world
				.spawn(PolylineShape {
					points: points.clone(),
				})
				.id(),
			world
				.spawn((
					PolygonShape {
						points: points.clone(),
						round: 0.,
					},
					Fill {
						paint: paint(
							"color-mix(in srgb, var(--leaf), var(--root) 25%)",
						),
						opacity: 0.5,
						rule: FillRule::EvenOdd,
					},
				))
				.id(),
			world
				.spawn((
					PolygonShape { points, round: 0.5 },
					Pivot(Vec2::new(4., 0.)),
					Transform::from_scale(Vec3::splat(0.5)),
				))
				.id(),
			world
				.spawn(PathShape {
					data: PathData::parse("m0 0 l1 1 h2z").unwrap(),
				})
				.id(),
			world.spawn(TextShape::default()).id(),
		];
		world.flush();
		shapes
			.into_iter()
			.map(|shape| element(&mut world, shape))
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_snapshot();
	}

	#[beet_core::test]
	fn repaints_a_changed_field() {
		let mut world = world();
		let circle = world
			.spawn((CircleShape {
				center: Vec2::ZERO,
				radius: 1.,
			},))
			.id();
		world.update_local();
		world.get_mut::<CircleShape>(circle).unwrap().radius = 2.;
		world
			.entity_mut(circle)
			.insert(Stroke::new(Paint::parse("var(--leaf)").unwrap(), 0.5));
		world.update_local();
		element(&mut world, circle).xpect_eq(
			"<circle cx=\"0\" cy=\"0\" r=\"2\" style=\"stroke:var(--leaf);stroke-width:0.5\">",
		);
		// a removed paint takes its declarations with it
		world.entity_mut(circle).remove::<Stroke>();
		world.update_local();
		element(&mut world, circle)
			.xpect_eq("<circle cx=\"0\" cy=\"0\" r=\"2\">");
	}

	#[beet_core::test]
	fn transforms_about_its_pivot() {
		let mut world = world();
		let transformed = |world: &mut World, transform: Transform, pivot| {
			let entity =
				world.spawn((GroupShape, transform, Pivot(pivot))).id();
			world.flush();
			ElementWorldMut::new(world.entity_mut(entity))
				.attribute("transform")
				.map(|value| value.to_string())
		};
		let pivot = Vec2::new(1., 2.);
		transformed(&mut world, Transform::default(), pivot).xpect_none();
		// a move alone needs no pivot
		transformed(&mut world, Transform::from_xyz(3., 4., 5.), pivot)
			.xpect_eq(Some("translate(3 4)".into()));
		transformed(
			&mut world,
			Transform::from_xyz(3., 4., 0.)
				.with_rotation(Quat::from_rotation_z(90f32.to_radians()))
				.with_scale(Vec3::new(2., 2., 7.)),
			pivot,
		)
		.xpect_eq(Some(
			"translate(4 6) rotate(90) scale(2) translate(-1 -2)".into(),
		));
		// a turn about -Z is the other way, scaled apart in x and y
		transformed(
			&mut world,
			Transform::from_rotation(Quat::from_rotation_z(
				-30f32.to_radians(),
			))
			.with_scale(Vec3::new(0., 0.5, 1.)),
			Vec2::ZERO,
		)
		.xpect_eq(Some("rotate(-30) scale(0 0.5)".into()));
	}

	#[beet_core::test]
	fn refuses_a_rotation_off_z() {
		let mut world = world();
		let entity = world
			.spawn((
				PathShape::default(),
				Transform::from_rotation(Quat::from_rotation_x(1.)),
			))
			.id();
		world.flush();
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains(format!("shape {entity}"))
			.xpect_contains("only about Z");
		// the rest is still drawn
		element(&mut world, entity).xpect_eq("<path d=\"\">");
	}

	#[beet_core::test]
	fn rounds_a_polygon_as_a_path() {
		let mut world = world();
		let points = vec![Vec2::ZERO, Vec2::X, Vec2::Y];
		let polygon = world
			.spawn(PolygonShape {
				points: points.clone(),
				round: 0.,
			})
			.id();
		world.flush();
		element(&mut world, polygon)
			.xpect_eq("<polygon points=\"0 0 1 0 0 1\">");
		world.get_mut::<PolygonShape>(polygon).unwrap().round = 0.1;
		world.update_local();
		element(&mut world, polygon)
			.xpect_starts_with("<path d=\"M0 0.1Q0 0 0.1 0L0.9 0Q1 0 ");
	}

	#[beet_core::test]
	fn writes_its_text() {
		let mut world = world();
		let text = world
			.spawn(TextShape {
				text: "beets".into(),
				position: Vec2::new(1., 2.),
				size: 0.5,
				anchor: TextAnchor::Middle,
				font: "Inter".into(),
			})
			.id();
		world.flush();
		element(&mut world, text).xpect_eq(
			"<text x=\"1\" y=\"2\" font-size=\"0.5\" text-anchor=\"middle\" font-family=\"Inter\" style=\"font-optical-sizing:none\">beets",
		);
		world.get_mut::<TextShape>(text).unwrap().text = "more beets".into();
		world.update_local();
		element(&mut world, text).xpect_contains(">more beets");
		world
			.entity(text)
			.get::<Children>()
			.unwrap()
			.len()
			.xpect_eq(1);
	}
}
