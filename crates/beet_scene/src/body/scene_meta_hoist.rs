//! [`SceneMetaHoist`]: the scene meta of a body, a function of the body and a
//! type registry, run by the compiler and by an edit alike.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;
use bevy::ecs::reflect::ReflectComponent;
use bevy_reflect::TypeRegistry;
use bevy_reflect::serde::TypedReflectSerializer;
use core::any::TypeId;

/// The scene meta of one document's body: its skeleton spawned in a
/// throwaway world holding only the components with [`SceneMeta`] type data,
/// every apply run in body order, and the meta entity read back as a record,
/// with the [`Imports`] its references make.
///
/// A scene's meta is a function of its own body, so the same hoist serves the
/// compiler and a runtime writing an edit, which holds no parser: an edited
/// scene's [`DocumentSchema`], [`Imports`], [`RequireCfg`] and frontmatter are its own,
/// never the meta of the scene it was edited from.
pub struct SceneMetaHoist<'a> {
	types: &'a AppTypeRegistry,
}

impl<'a> SceneMetaHoist<'a> {
	/// A hoist over the types of `types`.
	pub fn new(types: &'a AppTypeRegistry) -> Self { Self { types } }

	/// The scene record of `body`, the document at `path`, every reference in
	/// it package absolute already: the scene meta and its [`Imports`], with
	/// no [`BlobRef`] or provenance, which its writer sets.
	///
	/// ## Errors
	/// Errors when an apply refuses, as a [`SceneMetaError`] naming the
	/// entity, or when a component does not reflect.
	pub fn record(
		&self,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result<EntityBodyRecord> {
		let mut record = self.meta(body, path)?;
		let imports = self.imports(body, path)?;
		if !imports.0.is_empty() {
			record.insert(&imports)?;
		}
		record.xok()
	}

	/// The [`DocumentSchema`] `body` hoists, `None` for a document declaring
	/// no field.
	///
	/// ## Errors
	/// Errors as [`record`](Self::record) does.
	pub fn schema(
		&self,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result<Option<DocumentSchema>> {
		self.meta(body, path)?.try_get::<DocumentSchema>()
	}

	/// The scene meta alone, no reference resolved: what an entry declares,
	/// read before any reference can resolve, and the [`RuntimeNeed`] of
	/// the types it holds.
	///
	/// ## Errors
	/// Errors as [`record`](Self::record) does.
	pub fn meta(
		&self,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result<EntityBodyRecord> {
		let registry = self.types.read();
		let mut world = World::new();
		world.insert_resource(self.types.clone());
		let keys = EntityKeys::new(body.entities.keys().cloned());
		let entities = body
			.entities
			.keys()
			.map(|key| (key.clone(), world.spawn_empty().id()))
			.collect::<HashMap<_, _>>();
		let skeleton_keys = entities
			.iter()
			.map(|(key, entity)| (*entity, key.clone()))
			.collect::<HashMap<_, _>>();

		// the hierarchy first, so a meta component's hooks find its parents
		for (key, entity_body) in &body.entities {
			let parent = entity_body.iter().find_map(|(name, value)| {
				DynamicTemplate::registration(&registry, name)
					.filter(|registration| {
						registration.type_info().is::<ChildOf>()
					})
					.and_then(|_| EntityKey::of_reference(value))
					.and_then(|parent| entities.get(&parent))
			});
			if let Some(parent) = parent {
				world.entity_mut(entities[key]).insert(ChildOf(*parent));
			}
		}

		// only the components taking part in compilation, so no other hook
		// runs, the eagerest runtime any type needs, and the directories its
		// derivations write into, read off the values alone
		let mut applies = Vec::new();
		let mut need = BootPolicy::Never;
		let mut derived = DerivedDirs::default();
		for (key, entity_body) in &body.entities {
			for (name, value) in entity_body.iter() {
				let Some(registration) =
					DynamicTemplate::registration(&registry, name)
				else {
					continue;
				};
				if let Some(needs) = registration.data::<ReflectNeedsRuntime>()
				{
					let reflected = keys
						.deserialize(registration, &registry, value)
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
					need = need.max(needs.boot(reflected.as_ref()));
				}
				if let Some(declares) =
					registration.data::<ReflectDerivedOutput>()
				{
					keys.deserialize(registration, &registry, value)
						.and_then(|reflected| {
							derived.insert(
								declares.derived_dir(reflected.as_ref())?,
							)
						})
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				}
				let Some(apply) = registration.data::<ReflectSceneMeta>()
				else {
					continue;
				};
				if let Some(component) = registration.data::<ReflectComponent>()
				{
					let reflected = keys
						.deserialize(registration, &registry, value)
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
					component.insert(
						&mut world.entity_mut(entities[key]),
						reflected.as_ref(),
						&registry,
					);
				}
				applies.push((key.clone(), entities[key], apply.clone()));
			}
		}

		let meta = world.spawn_empty().id();
		let held = Self::held(&registry, body);
		let read = |key: &EntityKey,
		            type_id: TypeId|
		 -> Result<Option<Box<dyn Reflect>>> {
			let Some(entity) = body.entities.get(key) else {
				return None.xok();
			};
			for (name, value) in entity.iter() {
				let Some(registration) = DynamicTemplate::registration(
					&registry, name,
				)
				.filter(|registration| registration.type_id() == type_id) else {
					continue;
				};
				return keys
					.deserialize(registration, &registry, value)?
					.try_into_reflect()
					.map_err(|_| {
						bevyhow!("`{name}` reads as no concrete type")
					})?
					.xsome()
					.xok();
			}
			None.xok()
		};
		for (key, entity, apply) in applies {
			apply
				.apply(&mut SceneMetaContext {
					world: &mut world,
					body,
					document: path,
					entity,
					key: &key,
					meta,
					keys: &skeleton_keys,
					held: &held,
					read: &read,
				})
				.map_err(|err| match err.downcast_ref::<SceneMetaError>() {
					Some(_) => err,
					None => SceneMetaError::new(key.clone(), err),
				})?;
		}
		if !need.is_never() {
			world.entity_mut(meta).insert(RuntimeNeed(need));
		}
		if !derived.0.is_empty() {
			world.entity_mut(meta).insert(derived);
		}
		Self::record_of(&world, &registry, meta, SceneRecord::COLLECTION)
	}

	/// Every reference `body` makes and the eagerest edge reaching each, read
	/// off its [`DocPath`]s by type, each resolved against `path`.
	fn imports(&self, body: &SceneBody, path: &FwdPath) -> Result<Imports> {
		let registry = self.types.read();
		let keys = EntityKeys::new(body.entities.keys().cloned());
		let held = Self::held(&registry, body);
		let mut imports = Imports::default();
		for (key, entity) in body.entities.iter() {
			let kind = match (
				Self::holds::<LoadRoot>(&registry, entity),
				Self::holds::<Preload>(&registry, entity),
			) {
				(true, true) => ImportKind::Preload,
				(true, false) => ImportKind::Lazy,
				_ => ImportKind::Eager,
			};
			for (name, value) in entity.iter() {
				let Some(registration) =
					DynamicTemplate::registration(&registry, name)
				else {
					continue;
				};
				let instance =
					registration.type_id() == TypeId::of::<Instance>();
				let reflected = keys
					.deserialize(registration, &registry, value)
					.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				let edge = Self::edge_kind(registration, kind);
				let mut found = |reference: &DocPath, _: Option<&mut Value>| {
					imports.insert(reference.resolve(path)?, ImportEdge {
						kind: edge,
						instance,
						rendered: instance && !held.contains(key),
					});
					Ok(())
				};
				ReferenceWalk::new(&mut found)
					.walk(reflected.as_ref(), None)?;
			}
		}
		imports.xok()
	}

	/// The kind of edge a reference held by a component of `registration`
	/// makes, `kind` its entity's: an [`Instance`]'s is its entity's, a
	/// derivation's ([`DerivedOutput`]) lazy, since it reads its sources as
	/// it derives and never as its document loads, and any other eager.
	pub(crate) fn edge_kind(
		registration: &bevy_reflect::TypeRegistration,
		kind: ImportKind,
	) -> ImportKind {
		if registration.type_id() == TypeId::of::<Instance>() {
			kind
		} else if registration.data::<ReflectDerivedOutput>().is_some() {
			ImportKind::Lazy
		} else {
			ImportKind::Eager
		}
	}

	/// The key of every entity under a [`Prefab`], a `<template>`, whose
	/// content renders apart from the document, as a clone per instance, and whose
	/// rows scope their own reads.
	pub(crate) fn held(
		registry: &TypeRegistry,
		body: &SceneBody,
	) -> HashSet<EntityKey> {
		let parents = body
			.entities
			.iter()
			.filter_map(|(key, entity)| {
				entity
					.iter()
					.find_map(|(name, value)| {
						DynamicTemplate::registration(registry, name)
							.filter(|registration| {
								registration.type_info().is::<ChildOf>()
									|| registration
										.type_info()
										.is::<AttributeOf>()
							})
							.and_then(|_| EntityKey::of_reference(value))
					})
					.map(|parent| (key.clone(), parent))
			})
			.collect::<HashMap<_, _>>();
		let prefabs = body
			.entities
			.iter()
			.filter(|(_, entity)| {
				SceneMetaHoist::holds::<Prefab>(registry, entity)
			})
			.map(|(key, _)| key.clone())
			.collect::<HashSet<_>>();
		body.entities
			.keys()
			.filter(|key| {
				let mut next = parents.get(*key);
				while let Some(parent) = next {
					if prefabs.contains(parent) {
						return true;
					}
					next = parents.get(parent);
				}
				false
			})
			.cloned()
			.collect()
	}

	/// Every `T` `body` holds, read as the registered type, with the key of
	/// the entity holding it.
	///
	/// ## Errors
	/// Errors when a `T` does not read as one.
	pub fn components<T: 'static + Clone>(
		registry: &TypeRegistry,
		body: &SceneBody,
	) -> Result<Vec<(EntityKey, T)>> {
		let keys = EntityKeys::new(body.entities.keys().cloned());
		let mut found = Vec::new();
		for (key, entity) in body.entities.iter() {
			for (name, value) in entity.iter() {
				let Some(registration) = DynamicTemplate::registration(
					registry, name,
				)
				.filter(|registration| {
					registration.type_id() == TypeId::of::<T>()
				}) else {
					continue;
				};
				let reflected =
					keys.deserialize(registration, registry, value)?;
				if let Some(component) = reflected
					.try_as_reflect()
					.and_then(|reflected| reflected.downcast_ref::<T>())
				{
					found.push((key.clone(), component.clone()));
				}
			}
		}
		found.xok()
	}

	/// Every [`Instance`] `body`, the document at `path`, makes: its instance
	/// site, its target resolved against `path`, what it passes and each
	/// path of that a binding fills.
	///
	/// ## Errors
	/// Errors when a reference climbs above the package.
	pub fn instances(
		registry: &TypeRegistry,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result<Vec<BodyInstance>> {
		let bindings = Self::components::<FieldRef>(registry, body)?;
		Self::components::<Instance>(registry, body)?
			.into_iter()
			.map(|(key, instance)| {
				let prefix = format!("{key}/@");
				BodyInstance {
					document: instance.document.resolve(path)?,
					props: instance.props,
					bound: bindings
						.iter()
						.filter(|(binding, _)| {
							binding.as_str().starts_with(&prefix)
						})
						.map(|(_, field)| field.field_path.clone())
						.collect(),
					key,
				}
				.xok()
			})
			.collect()
	}

	/// The frontmatter of `record`, each component with [`Frontmatter`] type
	/// data keyed by NSID, which a [`SceneRef`] copies so a lister of a
	/// package's documents fetches no scene.
	pub fn frontmatter(
		registry: &TypeRegistry,
		record: &EntityBodyRecord,
	) -> Map {
		let mut meta = Map::default();
		for (nsid, value) in record.components().filter(|(nsid, _)| {
			ReflectLexiconDef::registration(registry, nsid).is_some_and(
				|registration| {
					registration.data::<ReflectFrontmatter>().is_some()
				},
			)
		}) {
			meta.insert(nsid.as_str(), Value::from(value.clone()));
		}
		meta
	}

	/// Whether `entity` holds a `T`, by any name a body writes it under.
	pub fn holds<T: 'static>(
		registry: &TypeRegistry,
		entity: &EntityBody,
	) -> bool {
		entity.iter().any(|(name, _)| {
			DynamicTemplate::registration(registry, name).is_some_and(
				|registration| registration.type_id() == TypeId::of::<T>(),
			)
		})
	}

	/// The components of `entity` as a record of `collection`, each keyed by
	/// its [`LexiconDef`], in its serde form where it registers one and its
	/// reflected form otherwise, which is the same for plain data; one that is
	/// no def is left off.
	///
	/// ## Errors
	/// Errors when a component does not serialize into the data model.
	pub fn record_of(
		world: &World,
		registry: &TypeRegistry,
		entity: Entity,
		collection: Nsid,
	) -> Result<EntityBodyRecord> {
		let entity = world.entity(entity);
		let mut record = EntityBodyRecord::new(collection);
		for &component_id in entity.archetype().components().iter() {
			let Some(type_id) = world
				.components()
				.get_info(component_id)
				.and_then(|info| info.type_id())
			else {
				continue;
			};
			let Some(registration) = registry.get(type_id) else {
				continue;
			};
			let path = registration.type_info().type_path();
			let (Some(def), Some(component)) = (
				registration.data::<ReflectLexiconDef>(),
				registration.data::<ReflectComponent>(),
			) else {
				warn!(
					"`{path}` on a record's meta entity is no def, so it is \
					 left off: derive and reflect `LexiconDef`"
				);
				continue;
			};
			let Some(reflected) = component.reflect(entity) else {
				continue;
			};
			let value = Value::from_serde(&TypedReflectSerializer::new(
				reflected.as_partial_reflect(),
				registry,
			))?;
			record.insert_value(def.nsid().clone(), value.try_into()?);
		}
		record.xok()
	}
}

/// One use of another document a body makes, as its props are checked.
#[derive(Debug, Clone)]
pub struct BodyInstance {
	/// The instance.
	pub key: EntityKey,
	/// The target, package absolute.
	pub document: FwdPath,
	/// What the instance passes, `None` for nothing.
	pub props: Option<Value>,
	/// Each path of the props a binding fills, present whatever it holds
	/// until it resolves, the empty path for a whole binding.
	pub bound: Vec<FieldPath>,
}
