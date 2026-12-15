//! [`SampleTypes`], what a timeline's values are read as, and
//! [`AttributeInterpolation`], what lies between two attribute values.
use beet_core::prelude::*;
use bevy::platform::sync::RwLockReadGuard;
use bevy::reflect::TypeRegistry;

/// What a timeline's values are read as: the type registry and the
/// [`DefIds`] a component's def id names a type by, and the
/// [`AttributeInterpolation`] an attribute eases by, without which an
/// attribute steps. Held by a
/// [`TimelineSampler`](crate::prelude::TimelineSampler), which reads values as it
/// samples.
#[derive(Clone)]
pub struct SampleTypes {
	registry: AppTypeRegistry,
	def_ids: DefIds,
	attributes: Option<AttributeInterpolation>,
}

impl SampleTypes {
	/// Values read through `registry` and `def_ids`, every attribute
	/// stepping.
	pub fn new(registry: AppTypeRegistry, def_ids: DefIds) -> Self {
		Self {
			registry,
			def_ids,
			attributes: None,
		}
	}

	/// The types of `world`: its registry, its [`DefIds`] and its
	/// [`AttributeInterpolation`], where one is inserted.
	pub fn of(world: &World) -> Self {
		Self {
			registry: world.resource::<AppTypeRegistry>().clone(),
			def_ids: world.resource::<DefIds>().clone(),
			attributes: world.get_resource::<AttributeInterpolation>().copied(),
		}
	}

	/// These types with attributes eased by `attributes`.
	pub fn with_attributes(
		mut self,
		attributes: AttributeInterpolation,
	) -> Self {
		self.attributes = Some(attributes);
		self
	}

	/// The type registry, read.
	pub fn registry(&self) -> RwLockReadGuard<'_, TypeRegistry> {
		self.registry.read()
	}

	/// The def ids a component is named by.
	pub fn def_ids(&self) -> &DefIds { &self.def_ids }

	/// How an attribute eases, `None` where every attribute steps.
	pub fn attributes(&self) -> Option<AttributeInterpolation> {
		self.attributes
	}
}

/// What lies between two attribute values, markup's scalars, which a
/// timeline knows nothing of: a function a crate drawing pictures inserts as
/// a resource, ie `beet_vector`'s table of svg values, without which an
/// attribute steps.
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// // numbers between numbers, anything else nothing
/// let numbers = AttributeInterpolation::new(|from, to, share| {
/// 	let (from, to) = (from.as_f64().ok()?, to.as_f64().ok()?);
/// 	Some(Value::from(from + (to - from) * share as f64))
/// });
/// numbers
/// 	.interpolate(&Value::from(0.), &Value::from(10.), 0.5)
/// 	.xpect_eq(Some(Value::from(5.)));
/// ```
#[derive(Debug, Clone, Copy, Resource)]
pub struct AttributeInterpolation(fn(&Value, &Value, f32) -> Option<Value>);

impl AttributeInterpolation {
	/// Attributes eased by `interpolate`, answering the value at a share of
	/// the way between two, `None` where nothing lies between them, ie a
	/// length in pixels and one in percent.
	pub const fn new(
		interpolate: fn(&Value, &Value, f32) -> Option<Value>,
	) -> Self {
		Self(interpolate)
	}

	/// The value at `share` of the way from `from` to `to`, `None` where
	/// nothing lies between them.
	pub fn interpolate(
		&self,
		from: &Value,
		to: &Value,
		share: f32,
	) -> Option<Value> {
		(self.0)(from, to, share)
	}
}
