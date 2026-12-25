use crate::prelude::*;
use bevy::reflect::TypeRegistry;
use core::any::TypeId;
use core::marker::PhantomData;

/// The cargo feature an attribute's behavior needs by the attribute's name, on
/// the registration of [`Attribute`]: what [`ReflectCargoFeature`] is to a type,
/// for a document asking by a plain attribute, ie `data-formula`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReflectAttributeFeatures(HashMap<&'static str, &'static str>);

impl ReflectAttributeFeatures {
	/// The feature the attribute `name` needs, `None` where it needs none.
	pub fn feature_of(
		registry: &TypeRegistry,
		name: &str,
	) -> Option<&'static str> {
		registry
			.get_type_data::<Self>(TypeId::of::<Attribute>())?
			.0
			.get(name)
			.copied()
	}

	/// Have the attribute `name` need `feature`.
	fn mark(
		registry: &mut TypeRegistry,
		name: &'static str,
		feature: &'static str,
	) {
		registry.register::<Attribute>();
		let registration = registry
			.get_mut(TypeId::of::<Attribute>())
			.expect("registered above");
		let mut features =
			registration.data::<Self>().cloned().unwrap_or_default();
		features.0.insert(name, feature);
		registration.insert(features);
	}
}

/// The cargo feature a build needs for a type to work, on the registration of
/// each type a [`CargoFeature`] registers: how a runtime's features are read off
/// the documents it runs, with no list of names to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflectCargoFeature {
	/// The feature, one of the binary crate's.
	pub feature: &'static str,
}

impl ReflectCargoFeature {
	/// The feature `type_id` needs, `None` where every build holds it.
	pub fn feature_of(
		registry: &TypeRegistry,
		type_id: TypeId,
	) -> Option<&'static str> {
		registry
			.get_type_data::<Self>(type_id)
			.map(|needed| needed.feature)
	}

	/// Mark `type_id` as needing `feature`, unless it already names one.
	fn mark(
		registry: &mut TypeRegistry,
		type_id: TypeId,
		feature: &'static str,
	) {
		if let Some(registration) = registry.get_mut(type_id)
			&& !registration.contains::<Self>()
		{
			registration.insert(Self { feature });
		}
	}
}

/// Installs the plugin a cargo feature turns on, marking every type it
/// registers with the feature ([`ReflectCargoFeature`]).
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Reflect)]
/// struct Lamp;
///
/// #[derive(Default)]
/// struct LampPlugin;
///
/// impl Plugin for LampPlugin {
/// 	fn build(&self, app: &mut App) { app.register_type::<Lamp>(); }
/// }
///
/// let mut app = App::new();
/// app.install(CargoFeature::<LampPlugin>::new("lamps"));
/// let registry = app.world().resource::<AppTypeRegistry>().read();
/// ReflectCargoFeature::feature_of(&registry, core::any::TypeId::of::<Lamp>())
/// 	.xpect_eq(Some("lamps"));
/// ```
pub struct CargoFeature<P> {
	feature: &'static str,
	/// Types every build registers that do nothing without the feature.
	gives_behavior: Vec<TypeId>,
	/// Attributes that do nothing without the feature.
	attributes: Vec<&'static str>,
	plugin: PhantomData<fn() -> P>,
}

impl<P: Plugin + Default> CargoFeature<P> {
	/// `P`, turned on by `feature`.
	pub fn new(feature: &'static str) -> Self {
		Self {
			feature,
			gives_behavior: Vec::new(),
			attributes: Vec::new(),
			plugin: PhantomData,
		}
	}

	/// Mark `T` too, a type every build registers that does nothing without
	/// this feature, ie an event handler with no script runner.
	pub fn with_behavior_of<T: 'static>(mut self) -> Self {
		self.gives_behavior.push(TypeId::of::<T>());
		self
	}

	/// Mark the attribute `name` too, one that does nothing on an element
	/// without this feature.
	pub fn with_attribute(mut self, name: &'static str) -> Self {
		self.attributes.push(name);
		self
	}
}

impl<P: Plugin + Default> Installer for CargoFeature<P> {
	fn install(self, app: &mut App) {
		let types = app
			.world_mut()
			.get_resource_or_init::<AppTypeRegistry>()
			.clone();
		let before = types
			.read()
			.iter()
			.map(|registration| registration.type_id())
			.collect::<HashSet<_>>();
		app.install_types::<P>();
		let mut registry = types.write();
		let added = registry
			.iter()
			.map(|registration| registration.type_id())
			.filter(|type_id| !before.contains(type_id))
			.chain(self.gives_behavior)
			.collect::<Vec<_>>();
		for type_id in added {
			ReflectCargoFeature::mark(&mut registry, type_id, self.feature);
		}
		for name in self.attributes {
			ReflectAttributeFeatures::mark(&mut registry, name, self.feature);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::any::TypeId;

	#[derive(Reflect)]
	struct Shared;
	#[derive(Reflect)]
	struct Inner;
	#[derive(Reflect)]
	struct Outer;

	#[derive(Default)]
	struct InnerPlugin;
	impl Plugin for InnerPlugin {
		fn build(&self, app: &mut App) {
			app.register_type::<Shared>().register_type::<Inner>();
		}
	}

	#[derive(Default)]
	struct OuterPlugin;
	impl Plugin for OuterPlugin {
		fn build(&self, app: &mut App) {
			app.install(CargoFeature::<InnerPlugin>::new("inner"))
				.register_type::<Outer>();
		}
	}

	/// Each type names the feature nearest it, one every build registers none
	/// unless a feature gives it its behavior.
	#[crate::test]
	fn marks_what_each_feature_registers() {
		#[derive(Reflect)]
		struct Handler;
		let mut app = App::new();
		app.register_type::<Shared>()
			.register_type::<Handler>()
			.install(
				CargoFeature::<OuterPlugin>::new("outer")
					.with_behavior_of::<Handler>()
					.with_attribute("data-outer"),
			);
		let registry = app.world().resource::<AppTypeRegistry>().read();
		let feature =
			|type_id| ReflectCargoFeature::feature_of(&registry, type_id);
		feature(TypeId::of::<Shared>()).xpect_none();
		feature(TypeId::of::<Inner>()).xpect_eq(Some("inner"));
		feature(TypeId::of::<Outer>()).xpect_eq(Some("outer"));
		feature(TypeId::of::<Handler>()).xpect_eq(Some("outer"));
		ReflectAttributeFeatures::feature_of(&registry, "data-outer")
			.xpect_eq(Some("outer"));
		ReflectAttributeFeatures::feature_of(&registry, "class").xpect_none();
	}
}
