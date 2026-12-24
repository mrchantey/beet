//! [`SvgShape`], a component that is a shape, and how its svg element is
//! derived from it and kept in sync.
use crate::prelude::*;
use beet_ui::style::LayoutStyle;
use beet_ui::style::PositionStyle;
use beet_ui::style::TypedInlineTokensSet;
use bevy::ecs::component::Mutable;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::DeferredWorld;
use bevy::reflect::GetTypeRegistration;
use bevy::shape::Aabb2d;

/// A component that is a shape, geometry about its own origin and the truth
/// its svg element is derived from.
///
/// Its entity carries the [`Element`], its tag required with the component,
/// and every attribute it writes is an entity of its own marked [`Derived`],
/// rewritten only where its value changes, so a dump saves the shape and
/// never what was derived from it. Its [`Transform`] and its placement
/// ([`ShapePlacement`]) write its `transform`, and its looks are the style
/// system's, ie a [`Fill`](beet_ui::style::Fill) declaring them in its
/// [`InlineTokens`].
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

	/// The shape's bounds about its origin, untransformed, what its placement
	/// moves, `None` for one with no extent of its own (a view, a group,
	/// whose bounds are its children's).
	fn bounds(&self) -> Option<Aabb2d> { None }

	/// Registers the shape and keeps its element in sync as it changes:
	/// wherever a tree is finished ([`PostParseTree`]), every frame
	/// ([`PostUpdate`]) and behind the bindings writing it ([`RecordSync`]),
	/// so a one-shot render draws what its record holds.
	fn install_shape(app: &mut App) {
		app.install_types::<ShapePlugin>()
			.register_type::<Self>()
			.add_systems(
				PostParseTree,
				sync_shapes::<Self>.in_set(ShapeSyncSet),
			)
			.add_systems(PostUpdate, sync_shapes::<Self>.in_set(ShapeSyncSet))
			.add_systems(
				RecordSync,
				sync_shapes::<Self>.in_set(RecordSyncSet::Apply),
			);
	}
}

/// What every shape shares: its [`Transform`] writing its element again as
/// it is inserted or removed, and the order its sync runs in against the
/// renderers. Installed by [`SvgShape::install_shape`].
#[derive(Default)]
struct ShapePlugin;

impl Plugin for ShapePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<StylePlugin>()
			.register_type::<Transform>()
			// bevy's own, so observed rather than hooked
			.add_observer(ShapeWriter::on_transform_inserted)
			.add_observer(ShapeWriter::on_transform_removed)
			// an svg is whole, its typed inline tokens declared, before
			// the terminal rasterizes it, which is before the cascade
			.configure_sets(
				PostParseTree,
				ShapeSyncSet
					.after(TypedInlineTokensSet)
					.before(SvgRasterSet)
					.before(ResolveStylesSet),
			)
			.configure_sets(
				PostUpdate,
				ShapeSyncSet.after(TypedInlineTokensSet),
			);
		// and before the live DOM patches what changed
		#[cfg(target_arch = "wasm32")]
		app.configure_sets(PostUpdate, ShapeSyncSet.before(DomRenderSet));
	}
}

/// The set every shape's element is synced in, ordered before the renderers
/// that read it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct ShapeSyncSet;

/// Where a shape sits in its view as last written: its untransformed bounds
/// about its origin and the translation its placement adds, for a group's
/// bounds and an editor's selection. Derived, so never saved.
#[derive(Debug, Clone, Copy, PartialEq, Component)]
pub struct ShapeBounds {
	/// The bounds about the shape's origin, untransformed.
	pub bounds: Aabb2d,
	/// The translation its placement adds before its [`Transform`].
	pub placed: Vec2,
}

impl ShapeBounds {
	/// The bounds as its parent sees them, placed and transformed, a turn
	/// off Z by its projection.
	pub fn in_parent(&self, transform: Option<&Transform>) -> Aabb2d {
		let transform = transform.copied().unwrap_or_default();
		let linear = ShapeElement::projection(&transform);
		let translation = self.placed + transform.translation.truncate();
		let (min, max) = (self.bounds.min, self.bounds.max);
		let corners =
			[min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)]
				.map(|corner| linear * corner + translation);
		Aabb2d::from_point_cloud(Isometry2d::IDENTITY, &corners)
	}
}

/// How the shape an entity is writes its element, required by every
/// [`SvgShape`], so a [`Transform`], a parent group or a view asks for its
/// element again without knowing which shape it is.
#[derive(Clone, Copy, Component)]
pub struct ShapeWriter(fn(&mut World, Entity) -> Result);

impl ShapeWriter {
	/// The writer of `T`'s element.
	pub fn of<T: SvgShape>() -> Self {
		Self(|world, entity| {
			let Some(bounds) = world.get::<T>(entity).map(T::bounds) else {
				return Ok(());
			};
			let placed = world.with_state::<ShapePlacer, _>(|placer| {
				placer.place(entity, bounds)
			});
			world.with_state::<ShapeSync<T>, _>(|mut sync| {
				sync.sync(entity, placed)
			})
		})
	}

	/// A hook writing the element of the shape the hooked entity is, once
	/// the commands in flight have landed, nothing for an entity that is no
	/// shape or is gone by then: `#[component(on_insert = ShapeWriter::on_change)]`.
	pub fn on_change(mut world: DeferredWorld, cx: HookContext) {
		Self::queue(&mut world.commands(), cx.entity);
	}

	/// Queues the write of the shape `entity` is.
	fn queue(commands: &mut Commands, entity: Entity) {
		commands.queue(move |world: &mut World| Self::write(world, entity));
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
		mut commands: Commands,
	) {
		if writers.contains(ev.entity) {
			Self::queue(&mut commands, ev.entity);
		}
	}

	/// Observer: a [`Transform`] removed from a shape writes its element
	/// again.
	fn on_transform_removed(
		ev: On<Remove<Transform>>,
		writers: Query<(), With<Self>>,
		mut commands: Commands,
	) {
		if writers.contains(ev.entity) {
			Self::queue(&mut commands, ev.entity);
		}
	}
}

/// An svg element as a shape writes it: its tag, its attributes and its
/// text.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeElement {
	tag: SmolStr,
	attributes: Vec<(SmolStr, Value)>,
	text: Option<SmolStr>,
}

impl ShapeElement {
	/// An element of `tag` with nothing written.
	pub fn new(tag: impl Into<SmolStr>) -> Self {
		Self {
			tag: tag.into(),
			attributes: Vec::new(),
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
		self.set(key, (number + 0.).to_string())
	}

	/// Writes `numbers` as one list, ie `viewBox`.
	pub fn set_numbers(
		&mut self,
		key: &'static str,
		numbers: impl IntoIterator<Item = f32>,
	) -> &mut Self {
		let numbers = numbers
			.into_iter()
			.map(|number| (number + 0.).to_string())
			.collect::<Vec<_>>()
			.join(" ");
		self.set(key, numbers)
	}

	/// Writes `points` as one list of coordinates, ie a polygon's `points`.
	pub fn set_points(
		&mut self,
		key: &'static str,
		points: &[Vec2],
	) -> &mut Self {
		self.set_numbers(
			key,
			points.iter().flat_map(|point| [point.x, point.y]),
		)
	}

	/// Sets the element's text, ie a `<text>`'s.
	pub fn set_text(&mut self, text: impl Into<SmolStr>) -> &mut Self {
		self.text = Some(text.into());
		self
	}

	/// The attribute `key` as written.
	pub fn attribute(&self, key: &str) -> Option<&Value> {
		self.attributes
			.iter()
			.find(|(held, _)| held == key)
			.map(|(_, value)| value)
	}

	/// Every attribute, in the order written.
	pub fn attributes(&self) -> &[(SmolStr, Value)] { &self.attributes }

	/// The element's text, if any.
	pub fn text(&self) -> Option<&str> { self.text.as_deref() }

	/// Writes svg's `transform`, as css's applies after layout: the
	/// translation `placed` plus `transform`'s, then its turn and scale, as
	/// `rotate(angle) scale(scale)` where the turn is about Z, else as the
	/// `matrix` of its projection, the top left 2×2 of the rotation times
	/// the scale with no perspective. Z translation and Z scale are ignored,
	/// and nothing is written for no change.
	pub fn set_transform(
		&mut self,
		placed: Vec2,
		transform: Option<&Transform>,
	) -> &mut Self {
		let transform = transform.copied().unwrap_or_default();
		let translation = placed + transform.translation.truncate();
		let scale = transform.scale.truncate();
		let functions = match Self::angle_about_z(transform.rotation) {
			Some(angle) => [
				(translation != Vec2::ZERO)
					.then(|| Self::function("translate", translation)),
				(angle != 0.).then(|| format!("rotate({angle})")),
				(scale != Vec2::ONE).then(|| match scale.x == scale.y {
					true => format!("scale({})", scale.x + 0.),
					false => Self::function("scale", scale),
				}),
			]
			.into_iter()
			.flatten()
			.collect::<Vec<_>>(),
			None => {
				let linear = Self::projection(&transform);
				let numbers = [
					linear.x_axis.x,
					linear.x_axis.y,
					linear.y_axis.x,
					linear.y_axis.y,
					translation.x,
					translation.y,
				]
				.map(|number| Self::snap(number).to_string());
				vec![format!("matrix({})", numbers.join(" "))]
			}
		};
		if !functions.is_empty() {
			self.set("transform", functions.join(" "));
		}
		self
	}

	/// The top left 2×2 of `transform`'s rotation times its scale, the turn
	/// and scale it draws in the plane, a turn off Z squashing it.
	pub fn projection(transform: &Transform) -> Mat2 {
		let linear = Mat3::from_quat(transform.rotation)
			* Mat3::from_diagonal(transform.scale);
		Mat2::from_cols(linear.x_axis.truncate(), linear.y_axis.truncate())
	}

	/// The turn of `rotation` about Z in degrees, `None` where it turns about
	/// any other axis.
	pub(crate) fn angle_about_z(rotation: Quat) -> Option<f32> {
		const EPSILON: f32 = 1e-5;
		let (axis, angle) = rotation.to_axis_angle();
		if angle.abs() < EPSILON {
			return Some(0.);
		}
		if axis.x.abs() > EPSILON || axis.y.abs() > EPSILON {
			return None;
		}
		// an angle about -Z is the same turn the other way
		let degrees = angle.to_degrees() * axis.z.signum();
		// within a half turn either way, so a half turn reads as 180
		let degrees = match degrees > 180. {
			true => degrees - 360.,
			false => degrees,
		};
		Some(Self::snap(degrees))
	}

	/// `number` to a ten thousandth, the noise a quaternion's round trip
	/// leaves removed, and a negative zero made plain.
	fn snap(number: f32) -> f32 {
		bevy::math::ops::round(number * 1e4) / 1e4 + 0.
	}

	/// A transform function of two arguments, ie `translate(1 2)`.
	fn function(name: &str, value: Vec2) -> String {
		// adding zero makes a negative zero plain, so `-(4, 0)` reads `-4 0`
		format!("{name}({} {})", value.x + 0., value.y + 0.)
	}
}

/// What places a shape: its view, its placement resolved through the
/// cascade, and a group's children's bounds.
#[derive(SystemParam)]
pub(crate) struct ShapePlacer<'w, 's> {
	rules: RuleSetQuery<'w, 's>,
	views: Query<'w, 's, &'static ShapeView>,
	parents: Query<'w, 's, &'static ChildOf>,
	children: Query<'w, 's, &'static Children>,
	groups: Query<'w, 's, (), With<GroupShape>>,
	placed: Query<'w, 's, (&'static ShapeBounds, Option<&'static Transform>)>,
}

/// A shape's bounds and the translation its placement adds, `None` bounds
/// for one with nothing to place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
	bounds: Option<Aabb2d>,
	translation: Vec2,
}

impl ShapePlacer<'_, '_> {
	/// Where `entity`, whose own bounds are `bounds`, is placed in its view:
	/// a group by the union of its children's bounds.
	pub fn place(&self, entity: Entity, bounds: Option<Aabb2d>) -> Placed {
		let bounds = match self.groups.contains(entity) {
			true => self.children_bounds(entity),
			false => bounds,
		};
		let translation = bounds
			.zip(self.view_of(entity))
			.map(|(bounds, view)| {
				ShapePlacement::resolve(&self.rules, entity, &mut default())
					.translation(view, bounds)
			})
			.unwrap_or_default();
		Placed {
			bounds,
			translation,
		}
	}

	/// The part of the plane the nearest [`ShapeView`] above `entity` shows.
	fn view_of(&self, entity: Entity) -> Option<Rect> {
		self.parents
			.iter_ancestors(entity)
			.find_map(|ancestor| self.views.get(ancestor).ok())
			.map(ShapeView::view)
	}

	/// The union of `entity`'s children's bounds as it sees them.
	fn children_bounds(&self, entity: Entity) -> Option<Aabb2d> {
		self.children
			.get(entity)
			.into_iter()
			.flat_map(|children| children.iter())
			.filter_map(|child| self.placed.get(child).ok())
			.map(|(bounds, transform)| bounds.in_parent(transform))
			.reduce(|union, next| union.merge(&next))
	}
}

/// What a [`SvgShape`]'s element is derived from, and its element written
/// from it.
#[derive(SystemParam)]
pub(crate) struct ShapeSync<'w, 's, T: SvgShape> {
	shapes: Query<
		'w,
		's,
		(&'static T, &'static Element, Option<&'static Transform>),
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
	parents: Query<'w, 's, &'static ChildOf>,
	/// What is written again when a shape is: a group whose bounds it is
	/// among, and a view's children, placed against it.
	groups: Query<'w, 's, (), With<GroupShape>>,
	views: Query<'w, 's, (), With<ShapeView>>,
	commands: Commands<'w, 's>,
}

impl<T: SvgShape> ShapeSync<'_, '_, T> {
	/// Writes the element of the shape `entity` is, `placed` in its view,
	/// removing what it derived before and no longer writes. Nothing for an
	/// entity with no shape.
	pub fn sync(&mut self, entity: Entity, placed: Placed) -> Result {
		let Ok((shape, element, transform)) = self.shapes.get(entity) else {
			return Ok(());
		};
		let mut written = ShapeElement::new(element.tag());
		shape.write(&mut written);
		written.set_transform(placed.translation, transform);
		if written.tag() != element.tag() {
			self.commands
				.entity(entity)
				.insert(Element::new(written.tag()));
		}
		self.write_attributes(entity, &written)?;
		self.write_text(entity, written.text());
		if let Some(bounds) = placed.bounds {
			self.commands.entity(entity).try_insert(ShapeBounds {
				bounds,
				placed: placed.translation,
			});
		}
		self.write_dependents(entity);
		Ok(())
	}

	/// Queues the write of what places by `entity`: the group it is in, and
	/// a view's children.
	fn write_dependents(&mut self, entity: Entity) {
		if let Ok(parent) = self.parents.get(entity)
			&& self.groups.contains(parent.parent())
		{
			ShapeWriter::queue(&mut self.commands, parent.parent());
		}
		if self.views.contains(entity) {
			for child in self.children.get(entity).into_iter().flatten() {
				ShapeWriter::queue(&mut self.commands, *child);
			}
		}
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
			element.set_attribute_with(key.clone(), value.clone(), Derived);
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

/// System: write the element of each `T` that changed, or whose transform,
/// own declarations or placement may have, since the last run. An insert or a
/// removal is hooked.
fn sync_shapes<T: SvgShape>(
	changed: Query<
		(Entity, &T),
		Or<(
			Changed<T>,
			Changed<Transform>,
			Changed<InlineTokens>,
			Changed<Classes>,
			Changed<ElementStateMap>,
			Changed<LayoutStyle>,
			Changed<PositionStyle>,
		)>,
	>,
	mut params: ParamSet<(ShapePlacer, ShapeSync<T>)>,
) -> Result {
	let placed = changed
		.iter()
		.map(|(entity, shape)| {
			(entity, params.p0().place(entity, shape.bounds()))
		})
		.collect::<Vec<_>>();
	for (entity, placed) in placed {
		params.p1().sync(entity, placed)?;
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use super::super::shape_test_ext::*;
	use crate::prelude::*;
	use beet_ui::style;
	use beet_ui::style::Fill;
	use beet_ui::style::Paint;

	#[beet_core::test]
	fn writes_its_element_as_it_is_inserted() {
		let mut world = world();
		let rect = world
			.spawn((
				RectShape {
					half_size: Vec2::new(1.5, 2.),
					round: 0.5,
				},
				Fill::new(Paint::parse("#006C4F").unwrap()),
			))
			.id();
		world.flush();
		element(&mut world, rect).xpect_eq(
			"<rect x=\"-1.5\" y=\"-2\" width=\"3\" height=\"4\" rx=\"0.5\">",
		);
		// every attribute is derived, so never saved
		world
			.entity(rect)
			.get::<Attributes>()
			.unwrap()
			.iter()
			.all(|attribute| world.entity(attribute).contains::<Derived>())
			.xpect_true();
		// and its look is its element's own declaration
		world
			.entity(rect)
			.get::<InlineTokens>()
			.unwrap()
			.get(&style::properties::FillProp.into())
			.xpect_some();
	}

	/// A shape bound to a record is drawn as the record lands, by the settle
	/// before a one-shot render, in a world that never updates.
	///
	/// REGRESSION: the server served a bound picture's shapes empty, drawn
	/// only once the page booted.
	#[beet_core::test]
	fn draws_what_a_settle_binds() {
		let mut app = App::new();
		app.add_plugins((RecordPlugin, VectorPlugin));
		let world = app.world_mut();
		let record = world.spawn(Record::inline(value!({ "radius": 1. }))).id();
		let body =
			BsxParser::body(world, "<CircleShape radius=$record:radius/>")
				.unwrap();
		let circle = world.spawn(ChildOf(record)).id();
		world.entity_mut(circle).insert_template(body).unwrap();
		RecordSync::settle(world);
		world.get_mut::<Record>(record).unwrap().value =
			value!({ "radius": 3. });
		RecordSync::settle(world);
		let shape = world
			.query_filtered::<Entity, With<CircleShape>>()
			.single(world)
			.unwrap();
		element(world, shape).xpect_contains("r=\"3\"");
	}

	/// Every shape with every field set.
	#[beet_core::test]
	fn lowers_every_shape() {
		let mut world = world();
		let vertices = vec![Vec2::ZERO, Vec2::new(4., 0.), Vec2::new(2., 3.)];
		let shapes = [
			world
				.spawn(ShapeView {
					size: Vec2::new(10., 20.),
					min: None,
				})
				.id(),
			world
				.spawn(ShapeView {
					size: Vec2::new(10., 20.),
					min: Some(Vec2::new(-1., -2.)),
				})
				.id(),
			world.spawn(GroupShape).id(),
			world
				.spawn(RectShape {
					half_size: Vec2::new(1.5, 2.),
					round: 0.5,
				})
				.id(),
			world.spawn(CircleShape { radius: 3. }).id(),
			world
				.spawn(EllipseShape {
					half_size: Vec2::new(3., 4.),
				})
				.id(),
			world
				.spawn(LineShape {
					vertices: [Vec2::ZERO, Vec2::ONE],
				})
				.id(),
			world
				.spawn(PolylineShape {
					vertices: vertices.clone(),
				})
				.id(),
			world
				.spawn(PolygonShape {
					vertices: vertices.clone(),
					round: 0.,
				})
				.id(),
			world
				.spawn((
					PolygonShape {
						vertices,
						round: 0.5,
					},
					Transform::from_scale(Vec3::splat(0.5)),
				))
				.id(),
			world
				.spawn(PathShape {
					data: PathData::parse("m0 0 l1 1 h2z").unwrap(),
				})
				.id(),
			world
				.spawn(TextShape {
					text: "beets".into(),
				})
				.id(),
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
		let circle = world.spawn(CircleShape { radius: 1. }).id();
		world.update_local();
		world.get_mut::<CircleShape>(circle).unwrap().radius = 2.;
		world.update_local();
		element(&mut world, circle).xpect_eq("<circle r=\"2\">");
	}

	/// The view centers on its origin, as a bevy 2D camera does, unless its
	/// corner is given.
	#[beet_core::test]
	fn centers_its_view_on_its_origin() {
		let mut world = world();
		let view = |world: &mut World, min| {
			let entity = world
				.spawn(ShapeView {
					size: Vec2::new(10., 20.),
					min,
				})
				.id();
			world.flush();
			attribute(world, entity, "viewBox").unwrap()
		};
		view(&mut world, None).xpect_eq("-5 -10 10 20");
		view(&mut world, Some(Vec2::ZERO)).xpect_eq("0 0 10 20");
	}

	/// `entity`'s `transform` for `transform`, written as it is inserted.
	fn transformed(world: &mut World, transform: Transform) -> Option<String> {
		let entity = world.spawn((GroupShape, transform)).id();
		world.flush();
		attribute(world, entity, "transform")
	}

	#[beet_core::test]
	fn transforms_about_its_origin() {
		let mut world = world();
		transformed(&mut world, Transform::default()).xpect_none();
		// Z translation and Z scale are ignored
		transformed(&mut world, Transform::from_xyz(3., 4., 5.))
			.xpect_eq(Some("translate(3 4)".into()));
		transformed(
			&mut world,
			Transform::from_xyz(3., 4., 0.)
				.with_rotation(Quat::from_rotation_z(90f32.to_radians()))
				.with_scale(Vec3::new(2., 2., 7.)),
		)
		.xpect_eq(Some("translate(3 4) rotate(90) scale(2)".into()));
		// a turn about -Z is the other way, scaled apart in x and y
		transformed(
			&mut world,
			Transform::from_rotation(Quat::from_rotation_z(
				-30f32.to_radians(),
			))
			.with_scale(Vec3::new(0., 0.5, 1.)),
		)
		.xpect_eq(Some("rotate(-30) scale(0 0.5)".into()));
	}

	/// A turn about Y is drawn by its projection, squashing the shape to a
	/// line at a quarter turn and mirroring it past one.
	#[beet_core::test]
	fn squashes_a_turn_about_y() {
		let mut world = world();
		let about_y = |world: &mut World, degrees: f32| {
			transformed(
				world,
				Transform::from_xyz(1., 2., 0.)
					.with_rotation(Quat::from_rotation_y(degrees.to_radians())),
			)
		};
		about_y(&mut world, 90.).xpect_eq(Some("matrix(0 0 0 1 1 2)".into()));
		about_y(&mut world, 180.).xpect_eq(Some("matrix(-1 0 0 1 1 2)".into()));
		about_y(&mut world, 120.)
			.xpect_eq(Some("matrix(-0.5 0 0 1 1 2)".into()));
	}

	/// A turn about two axes is drawn by the projection of both, and two
	/// half turns about X and Y are one about Z.
	#[beet_core::test]
	fn turns_about_two_axes() {
		let mut world = world();
		transformed(
			&mut world,
			Transform::from_rotation(
				Quat::from_rotation_x(60f32.to_radians())
					* Quat::from_rotation_y(90f32.to_radians()),
			),
		)
		.xpect_eq(Some("matrix(0 0.866 0 0.5 0 0)".into()));
		transformed(
			&mut world,
			Transform::from_rotation(
				Quat::from_rotation_x(core::f32::consts::PI)
					* Quat::from_rotation_y(core::f32::consts::PI),
			),
		)
		.xpect_eq(Some("rotate(180)".into()));
	}

	#[beet_core::test]
	fn rounds_a_polygon_as_a_path() {
		let mut world = world();
		let polygon = world
			.spawn(PolygonShape {
				vertices: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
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

	/// Text is set by the cascade, never chosen by the engine, and its
	/// derived text follows the field.
	#[beet_core::test]
	fn writes_its_text() {
		let mut world = world();
		let text = world
			.spawn(TextShape {
				text: "beets".into(),
			})
			.id();
		world.flush();
		element(&mut world, text).xpect_eq("<text>beets");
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

	/// A group is bounded by its children as it sees them, placed and
	/// transformed.
	#[beet_core::test]
	fn bounds_a_group_by_its_children() {
		let mut world = world();
		let group = world
			.spawn((GroupShape, children![
				CircleShape { radius: 1. },
				(
					RectShape {
						half_size: Vec2::ONE,
						round: 0.,
					},
					Transform::from_xyz(4., 0., 0.),
				),
			]))
			.id();
		world.flush();
		let bounds = world.entity(group).get::<ShapeBounds>().unwrap().bounds;
		bounds.min.xpect_eq(Vec2::new(-1., -1.));
		bounds.max.xpect_eq(Vec2::new(5., 1.));
	}
}
