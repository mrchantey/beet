//! [`SceneMeta`] and [`PackageMeta`]: what a component contributes to the
//! record beside a compiled scene, and to its package record.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use bevy::ecs::component::Mutable;
use bevy::reflect::CreateTypeData;
use core::any::TypeId;

/// A component taking part in compilation, registered as type data with
/// `#[reflect(SceneMeta)]` so `app.register_type` is the whole registration.
///
/// The compiler spawns a document's skeleton in a compile world to which no
/// plugin was added: one entity per body entity with its hierarchy, carrying
/// only the components with this data and their requirements, so no hook of
/// any other component runs at compile. It then spawns the meta entity, which
/// becomes the scene's record, and calls `apply` for every component with this
/// data, in body order.
///
/// An entity a component names is the skeleton's own at that key
/// ([`SceneMetaContext::key_of`]). An `apply` reads the skeleton and the body, writes only its own entity and
/// the meta entity, never spawns, despawns or reparents, and never depends on
/// another `apply` having run, so the result is independent of plugin order:
/// several writing one meta component accumulate into it, a union whatever
/// the order ([`SceneMetaContext::meta_mut`]). A meta component's own hooks and
/// requirements do run, so its author keeps them compile safe.
///
/// Scene meta sees one document: an [`Instance`] is a reference here, never
/// expanded, so the meta is a function of the document alone. What needs other
/// documents is [`PackageMeta`].
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Default, Component, Reflect)]
/// #[reflect(Component, SceneMeta)]
/// struct Title(String);
///
/// impl SceneMeta for Title {
/// 	fn apply(cx: &mut SceneMetaContext) -> Result {
/// 		let title = cx.get::<Self>()?.0.clone();
/// 		cx.insert_meta(Title(title));
/// 		Ok(())
/// 	}
/// }
/// ```
pub trait SceneMeta {
	/// Contribute to the scene's meta entity.
	fn apply(cx: &mut SceneMetaContext) -> Result;
}

/// [`SceneMeta`] as type data.
#[derive(Debug, Clone)]
pub struct ReflectSceneMeta {
	apply: fn(&mut SceneMetaContext) -> Result,
}

impl ReflectSceneMeta {
	/// Run the type's [`SceneMeta::apply`].
	pub fn apply(&self, cx: &mut SceneMetaContext) -> Result {
		(self.apply)(cx)
	}
}

impl<T: SceneMeta> CreateTypeData<T> for ReflectSceneMeta {
	fn create_type_data(_input: ()) -> Self { Self { apply: T::apply } }
}

/// The compile world's view for one [`SceneMeta::apply`]: the entity carrying
/// the component, its key, the whole lowered body as data and the meta entity
/// being built. Symmetrical, since most applies read one and write the other.
#[derive(Deref, DerefMut)]
pub struct SceneMetaContext<'a> {
	/// The compile world, holding the skeleton.
	#[deref]
	pub world: &'a mut World,
	/// Every component of every entity as data; the skeleton holds only the
	/// meta components.
	pub body: &'a SceneBody,
	/// The document's path in its package.
	pub document: &'a FwdPath,
	/// The skeleton entity carrying the component.
	pub entity: Entity,
	/// Its key in the body.
	pub key: &'a EntityKey,
	/// The meta entity, which becomes the record.
	pub meta: Entity,
	/// The key of every skeleton entity, so an apply reading beyond its own
	/// entity places an error where it was written ([`error_at`](Self::error_at)).
	pub keys: &'a HashMap<Entity, EntityKey>,
	/// The key of every entity under a [`Prefab`], a `<template>`, whose
	/// content renders apart from the document.
	pub held: &'a HashSet<EntityKey>,
	/// Reads the component of a type the body holds at a key, as the
	/// registered type, `None` where it holds none.
	pub read:
		&'a dyn Fn(&EntityKey, TypeId) -> Result<Option<Box<dyn Reflect>>>,
}

impl SceneMetaContext<'_> {
	/// Whether the entity being applied is under a `<template>`, so its
	/// content renders apart from the document, as a clone per instance.
	pub fn is_held(&self) -> bool { self.held.contains(self.key) }

	/// The `T` the body holds at `key`, read as its registered type: a
	/// component beside the one being applied that takes no part in
	/// compilation, ie the [`Instance`] a spread sits on.
	///
	/// ## Errors
	/// Errors when the body's `T` does not read as one.
	pub fn body_get<T: Reflect + TypePath>(
		&self,
		key: &EntityKey,
	) -> Result<Option<T>> {
		match (self.read)(key, TypeId::of::<T>())? {
			Some(reflected) => reflected
				.downcast::<T>()
				.map(|component| *component)
				.map_err(|_| {
					bevyhow!("`{}` does not read as itself", T::type_path())
				})?
				.xsome(),
			None => None,
		}
		.xok()
	}

	/// The `T` on the entity being applied, ie the component itself.
	pub fn get<T: Component>(&self) -> Result<&T> {
		self.world.entity(self.entity).get::<T>().ok_or_else(|| {
			bevyhow!(
				"`{}` holds no `{}` at `{}`",
				self.document,
				ShortName::of::<T>(),
				self.key
			)
		})
	}

	/// The skeleton parent of the entity being applied.
	pub fn parent(&self) -> Option<Entity> {
		self.world
			.entity(self.entity)
			.get::<ChildOf>()
			.map(ChildOf::parent)
	}

	/// Whether the entity being applied is the document's root.
	pub fn is_root(&self) -> bool { self.parent().is_none() }

	/// The `T` on the meta entity, inserted by default where absent: what an
	/// accumulating apply writes into.
	pub fn meta_mut<T: Component<Mutability = Mutable> + Default>(
		&mut self,
	) -> Mut<'_, T> {
		let meta = self.meta;
		let mut entity = self.world.entity_mut(meta);
		if !entity.contains::<T>() {
			entity.insert(T::default());
		}
		self.world.get_mut::<T>(meta).expect("inserted just above")
	}

	/// Insert `bundle` on the meta entity.
	pub fn insert_meta(&mut self, bundle: impl Bundle) {
		let meta = self.meta;
		self.world.entity_mut(meta).insert(bundle);
	}

	/// An error naming where the component being applied was written.
	pub fn error(&self, message: impl core::fmt::Display) -> BevyError {
		SceneMetaError::new(self.key.clone(), message)
	}

	/// An error naming where the skeleton entity `entity` was written, for an
	/// apply checking a subtree it reads.
	pub fn error_at(
		&self,
		entity: Entity,
		message: impl core::fmt::Display,
	) -> BevyError {
		let key = self.keys.get(&entity).unwrap_or(self.key).clone();
		SceneMetaError::new(key, message)
	}

	/// The key of the skeleton entity `entity`.
	pub fn key_of(&self, entity: Entity) -> Option<&EntityKey> {
		self.keys.get(&entity)
	}
}

/// A [`SceneMeta`] refusal and the key of the entity it names, so the compiler
/// places it at the source position the author wrote it.
#[derive(Debug)]
pub struct SceneMetaError {
	/// The entity the refusal names.
	pub key: EntityKey,
	message: String,
}

impl SceneMetaError {
	/// A refusal of the entity at `key`.
	pub fn new(key: EntityKey, message: impl core::fmt::Display) -> BevyError {
		Self {
			key,
			message: message.to_string(),
		}
		.into()
	}
}

impl core::fmt::Display for SceneMetaError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}", self.message)
	}
}

impl core::error::Error for SceneMetaError {}

/// A component the package record holds, registered with
/// `#[reflect(PackageMeta)]`: derived once the whole branch is compiled, so it
/// may see beyond one document (every file, every scene in reach and its meta,
/// each dependency's package record), where [`SceneMeta`] may not.
///
/// Its apply runs once per compile, in a world to which no plugin was added,
/// and writes only the package's meta entity, under the same rules as scene
/// meta. What it reads is usually scene meta its type hoisted onto the scenes
/// carrying it ([`PackageMetaContext::carrying`]), and a dependency's document
/// is read through that dependency's own package record
/// ([`PackageMetaContext::dependency`]), since the compile reads its scene
/// alone.
pub trait PackageMeta {
	/// Contribute to the package record's meta entity.
	fn apply(cx: &mut PackageMetaContext) -> Result;

	/// Take what it says of `documents` out of the package record `record`,
	/// which releases without them: a component keyed by document implements
	/// it.
	fn leave_out(
		_record: &mut EntityBodyRecord,
		_documents: &BTreeSet<FwdPath>,
	) -> Result {
		OK
	}
}

/// [`PackageMeta`] as type data.
#[derive(Debug, Clone)]
pub struct ReflectPackageMeta {
	apply: fn(&mut PackageMetaContext) -> Result,
	leave_out: fn(&mut EntityBodyRecord, &BTreeSet<FwdPath>) -> Result,
}

impl ReflectPackageMeta {
	/// Run the type's [`PackageMeta::apply`].
	pub fn apply(&self, cx: &mut PackageMetaContext) -> Result {
		(self.apply)(cx)
	}

	/// Run the type's [`PackageMeta::leave_out`].
	pub fn leave_out(
		&self,
		record: &mut EntityBodyRecord,
		documents: &BTreeSet<FwdPath>,
	) -> Result {
		(self.leave_out)(record, documents)
	}
}

impl<T: PackageMeta> CreateTypeData<T> for ReflectPackageMeta {
	fn create_type_data(_input: ()) -> Self {
		Self {
			apply: T::apply,
			leave_out: T::leave_out,
		}
	}
}

/// The compile world's view for one [`PackageMeta::apply`]: the branch's files
/// and documents, the record of every scene in reach by its path, each
/// dependency's document among them with its package record, and the
/// package's meta entity.
#[derive(Deref, DerefMut)]
pub struct PackageMetaContext<'a> {
	/// The compile world, holding the package's meta entity.
	#[deref]
	pub world: &'a mut World,
	/// Every file of the branch.
	pub files: &'a FileIndex,
	/// This package's documents, in path order.
	pub documents: &'a [FwdPath],
	/// Every scene record in reach, by its document's path: this package's,
	/// and each of a dependency its documents name, its imports left off.
	pub scenes: &'a BTreeMap<FwdPath, EntityBodyRecord>,
	/// Each dependency's document in reach, by the path this package names
	/// it by.
	pub dependencies: &'a BTreeMap<FwdPath, DependencyDocument>,
	/// Every shape a schema of the package names by def id.
	pub schema_defs: &'a SchemaDefs,
	/// The package's meta entity, which becomes the package record.
	pub meta: Entity,
}

impl PackageMetaContext<'_> {
	/// Each of this package's documents whose scene carries `T`, with it, in
	/// path order.
	///
	/// ## Errors
	/// Errors when a scene's `T` does not read.
	pub fn carrying<T: LexiconDef + DeserializeOwned>(
		&self,
	) -> Result<Vec<(&FwdPath, T)>> {
		let mut carrying = Vec::new();
		for document in self.documents {
			if let Some(scene) = self.scenes.get(document)
				&& let Some(component) = scene.try_get::<T>()?
			{
				carrying.push((document, component));
			}
		}
		carrying.xok()
	}

	/// The dependency's document this package names `path`, where it is one.
	pub fn dependency(&self, path: &FwdPath) -> Option<&DependencyDocument> {
		self.dependencies.get(path)
	}

	/// The `T` on the package's meta entity, inserted by default where absent.
	pub fn meta_mut<T: Component<Mutability = Mutable> + Default>(
		&mut self,
	) -> Mut<'_, T> {
		let meta = self.meta;
		let mut entity = self.world.entity_mut(meta);
		if !entity.contains::<T>() {
			entity.insert(T::default());
		}
		self.world.get_mut::<T>(meta).expect("inserted just above")
	}
}

/// A dependency's document in reach of a compile: its path in the
/// dependency, and the dependency's package record, which holds what that
/// package's own compile derived of it.
#[derive(Debug, Clone)]
pub struct DependencyDocument {
	/// The document's path in the dependency.
	pub file: FwdPath,
	/// The dependency's package record.
	pub package: alloc::sync::Arc<EntityBodyRecord>,
}

impl DependencyDocument {
	/// The dependency's package meta `T`.
	///
	/// ## Errors
	/// Errors when its `T` does not read.
	pub fn meta<T: LexiconDef + DeserializeOwned>(&self) -> Result<Option<T>> {
		self.package.try_get::<T>()
	}
}
