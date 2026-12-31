//! [`SceneMetaHoist`]: the scene meta of a body, a function of the body and a
//! type registry, run by the compiler and by an edit alike.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::component::Components;
use bevy::ecs::reflect::AppTypeRegistry;
use bevy::ecs::reflect::ReflectComponent;
use bevy::ecs::relationship::RelationshipHookMode;
use bevy_reflect::TypeRegistration;
use bevy_reflect::TypeRegistry;
use bevy_reflect::serde::TypedReflectSerializer;
use core::any::TypeId;
use core::cell::LazyCell;

/// The scene meta of one document's body: its skeleton spawned in a
/// throwaway world holding only the components with [`SceneMeta`] type data,
/// each [frontmatter](ReflectFrontmatter) component of its root hoisted onto
/// the meta entity as declared, every apply run in body order, and the meta
/// entity read back as a record, with the [`Imports`] its references make. A
/// frontmatter component with an apply of its own hoists by that apply alone,
/// and a type the package declares by its schema ([`DefIds::declared`]) hoists
/// from the root as written. One on any other entity is that entity's own, ie
/// the metadata of a route an entry declares, and says nothing of the document.
///
/// A scene's meta is a function of its own body, so the same hoist serves the
/// compiler and a runtime writing an edit, which holds no parser: an edited
/// scene's [`DocumentSchema`], [`Imports`], [`RequireCfg`] and frontmatter are its own,
/// never the meta of the scene it was edited from.
pub struct SceneMetaHoist<'a> {
	types: &'a AppTypeRegistry,
	def_ids: &'a DefIds,
}

impl<'a> SceneMetaHoist<'a> {
	/// A hoist over the types of `types`, each keyed by its def id in
	/// `def_ids`.
	pub fn new(types: &'a AppTypeRegistry, def_ids: &'a DefIds) -> Self {
		Self { types, def_ids }
	}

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
		let def_ids = self.def_ids;
		let mut world = World::new();
		world.insert_resource(self.types.clone());
		world.insert_resource(def_ids.clone());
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
			let parent = entity_body
				.key_of::<ChildOf>()
				.and_then(|name| entity_body.get(name).ok())
				.and_then(EntityKey::of_reference)
				.and_then(|parent| entities.get(&parent));
			if let Some(parent) = parent {
				world.entity_mut(entities[key]).insert(ChildOf(*parent));
			}
		}

		// only the components taking part in compilation, so no other hook
		// runs, the eagerest runtime any type needs, the folders its
		// derivations write into, and the root's frontmatter, read off the
		// values alone
		let in_templates = Self::in_templates(body);
		let root = Self::root(body);
		let mut applies = Vec::new();
		let mut frontmatter =
			Vec::<(ReflectComponent, Box<dyn PartialReflect>)>::new();
		// what each entity binds, and those holding what follows a binding
		let mut bounds = Vec::<(&EntityKey, RuntimeNeed)>::new();
		let mut followers = HashSet::<EntityKey>::default();
		let mut derived = DerivedFolders::default();
		for (key, entity_body) in &body.entities {
			let mut bound = RuntimeNeed::NEVER;
			let mut follows = false;
			for (name, value) in entity_body.iter() {
				let Some(registration) =
					def_ids.resolve_key(&registry, name)?
				else {
					continue;
				};
				if let Some(needs) = registration.data::<ReflectNeedsRuntime>()
				{
					let reflected = keys
						.deserialize(registration, &registry, value)
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
					bound = bound.union(needs.need(reflected.as_ref()));
					follows |= needs.follows(reflected.as_ref());
				}
				if let Some(declares) =
					registration.data::<ReflectDerivedOutput>()
				{
					keys.deserialize(registration, &registry, value)
						.and_then(|reflected| {
							derived.insert(
								declares.derived_folder(reflected.as_ref())?,
							)
						})
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				}
				let Some(apply) = registration.data::<ReflectSceneMeta>()
				else {
					if registration.data::<ReflectFrontmatter>().is_some()
						&& root == Some(key)
					{
						frontmatter.push((
							Self::frontmatter_component(registration).map_err(
								|err| SceneMetaError::new(key.clone(), err),
							)?,
							keys.deserialize(registration, &registry, value)
								.and_then(|reflected| {
									reflect_ext::assert_constructible(
										reflected.as_ref(),
										registration,
									)?;
									reflected.xok()
								})
								.map_err(|err| {
									SceneMetaError::new(key.clone(), err)
								})?,
						));
					}
					continue;
				};
				if let Some(component) = registration.data::<ReflectComponent>()
				{
					let reflected = keys
						.deserialize(registration, &registry, value)
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
					component.apply_or_insert_mapped(
						&mut world.entity_mut(entities[key]),
						reflected.as_ref(),
						&registry,
						&mut SkeletonMapper {
							keys: &keys,
							entities: &entities,
						},
						RelationshipHookMode::Run,
					);
				}
				applies.push((key.clone(), entities[key], apply.clone()));
			}
			bounds.push((key, bound));
			if follows {
				followers.insert(key.clone());
			}
		}
		// a binding a component follows, beside it or on the element it is an
		// attribute of, shows as no text, so it is no thin runtime's
		let need = bounds.into_iter().fold(
			RuntimeNeed::NEVER,
			|need, (key, bound)| {
				let attribute_of = body.entities.get(key).and_then(|entity| {
					entity
						.key_of::<AttributeOf>()
						.and_then(|name| entity.get(name).ok())
						.and_then(EntityKey::of_reference)
				});
				let is_followed = followers.contains(key)
					|| attribute_of
						.is_some_and(|element| followers.contains(&element));
				need.union(match is_followed {
					true => bound.into_full(),
					false => bound,
				})
			},
		);

		let meta = world.spawn_empty().id();
		for (component, reflected) in frontmatter {
			component.insert(
				&mut world.entity_mut(meta),
				reflected.as_ref(),
				&registry,
			);
		}
		let read = |key: &EntityKey,
		            type_id: TypeId|
		 -> Result<Option<Box<dyn Reflect>>> {
			let Some(entity) = body.entities.get(key) else {
				return None.xok();
			};
			for (name, value) in entity.iter() {
				let Some(registration) = def_ids
					.resolve_key(&registry, name)?
					.filter(|registration| registration.type_id() == type_id)
				else {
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
					held: &in_templates,
					read: &read,
				})
				.map_err(|err| match err.downcast_ref::<SceneMetaError>() {
					Some(_) => err,
					None => SceneMetaError::new(key.clone(), err),
				})?;
		}
		if !need.is_never() {
			world.entity_mut(meta).insert(need);
		}
		if !derived.0.is_empty() {
			world.entity_mut(meta).insert(derived);
		}
		let mut hosts = SceneHosts::default();
		Self::hoist_hosts(&mut hosts, &registry, def_ids, body, path)?;
		if !hosts.is_empty() {
			world.entity_mut(meta).insert(hosts);
		}
		let mut record =
			Self::record_of(&world, &registry, meta, SceneRecord::COLLECTION)?;
		// a declared type reflects nothing, so its value is copied as it is
		for (def, value) in root
			.and_then(|root| body.entities.get(root))
			.into_iter()
			.flat_map(|root| root.iter())
			.filter_map(|(name, value)| {
				let def = DefId::parse(name).ok()?;
				def_ids
					.declared()
					.contains_key(&def)
					.then_some((def, value))
			}) {
			record.insert_value(def, AtprotoValue::from_serde(value)?);
		}
		record.xok()
	}

	/// Add to `hosts` what `body`, in the document at `path`, says of them:
	/// each type's own, what its elements load, and all of it again for a body
	/// a component of it holds unbuilt, ie a server island's content.
	fn hoist_hosts(
		hosts: &mut SceneHosts,
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result {
		let keys = EntityKeys::new(body.entities.keys().cloned());
		for (key, entity) in &body.entities {
			for (name, value) in entity.iter() {
				let Some(registration) = def_ids.resolve_key(registry, name)?
				else {
					continue;
				};
				let read = || keys.deserialize(registration, registry, value);
				Self::hoist_type_hosts(hosts, registration, read, path)
					.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				let Some(holds) = registration.data::<ReflectHoldChildren>()
				else {
					continue;
				};
				let holder = read()
					.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				for held in
					holds.held(holder.as_ref()).filter_map(HeldTemplate::body)
				{
					Self::hoist_hosts(hosts, registry, def_ids, held, path)
						.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				}
			}
		}
		Self::hoist_loads(hosts, registry, def_ids, body, path)
	}

	/// Add to `hosts` what a component of `registration`, read by `read`,
	/// says of them in the document at `path`: the hosts it declares or
	/// fetches from, and the documents it serves.
	fn hoist_type_hosts(
		hosts: &mut SceneHosts,
		registration: &TypeRegistration,
		read: impl FnOnce() -> Result<Box<dyn PartialReflect>>,
		path: &FwdPath,
	) -> Result {
		let reaches = registration.data::<ReflectReachesHosts>();
		let serves = registration.data::<ReflectServesDocuments>();
		let is_declaration =
			registration.type_id() == TypeId::of::<AllowedHosts>();
		if reaches.is_none() && serves.is_none() && !is_declaration {
			return OK;
		}
		let reflected = read()?;
		let name = registration.type_info().type_path_table().short_path();
		if is_declaration {
			let declared = AllowedHosts::from_reflect(reflected.as_ref())
				.ok_or_else(|| bevyhow!("`{name}` does not read as one"))?;
			hosts.declare(&declared, path);
		}
		if let Some(reaches) = reaches {
			let reached = reaches
				.hosts(reflected.as_ref())
				.ok_or_else(|| bevyhow!("`{name}` does not read as one"))?;
			hosts
				.needed
				.insert_reached(&reached, &format!("<{name}> in {path}"));
		}
		if let Some(serves) = serves {
			let served = serves
				.served(reflected.as_ref())
				.ok_or_else(|| bevyhow!("`{name}` does not read as one"))?;
			hosts.serve(served, path)?;
		}
		OK
	}

	/// The `rel` of a `<link>` whose address the browser fetches.
	const LOADING_RELS: &'static [&'static str] =
		&["stylesheet", "icon", "preload", "modulepreload", "manifest"];

	/// Add to `hosts` what each element of `body` loads by an attribute, one
	/// whose value is no literal text being bound. A `<link>` loads its `href`
	/// by its `rel`, ie a stylesheet and never a canonical address.
	fn hoist_loads(
		hosts: &mut SceneHosts,
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result {
		let attributes =
			Self::components::<Attribute>(registry, def_ids, body)?;
		if attributes.is_empty() {
			return OK;
		}
		let elements = Self::components::<Element>(registry, def_ids, body)?
			.into_iter()
			.collect::<HashMap<_, _>>();
		let values = Self::components::<Value>(registry, def_ids, body)?
			.into_iter()
			.collect::<HashMap<_, _>>();
		let parents = Self::parents(body);
		let text = |key| values.get(key).and_then(|value| value.as_str().ok());
		let loading_links = attributes
			.iter()
			.filter(|(key, attribute)| {
				attribute.as_str() == "rel"
					&& text(key).is_some_and(|rel| {
						rel.split_whitespace().any(|rel| {
							Self::LOADING_RELS
								.iter()
								.any(|loads| rel.eq_ignore_ascii_case(loads))
						})
					})
			})
			.filter_map(|(key, _)| parents.get(key))
			.collect::<HashSet<_>>();
		for (key, attribute) in &attributes {
			let Some((owner, element)) = parents
				.get(key)
				.and_then(|owner| elements.get(owner).map(|el| (owner, el)))
			else {
				continue;
			};
			if element.tag() == "link" && !loading_links.contains(owner) {
				continue;
			}
			hosts.needed.insert_attribute(
				element.tag(),
				attribute,
				text(key),
				path,
			);
		}
		OK
	}

	/// The [`ReflectComponent`] a frontmatter component is hoisted by,
	/// refusing one that reflects no [`LexiconDef`], which its scene record
	/// could not key it by.
	fn frontmatter_component(
		registration: &TypeRegistration,
	) -> Result<ReflectComponent> {
		let path = registration.type_info().type_path_table().short_path();
		match (
			registration.data::<ReflectComponent>(),
			registration.data::<ReflectLexiconDef>(),
		) {
			(Some(component), Some(_)) => component.clone().xok(),
			_ => bevybail!(
				"`{path}` is frontmatter, so it reflects `Component` and \
				 `LexiconDef` too: `#[reflect(Component, LexiconDef, Frontmatter)]`"
			),
		}
	}

	/// Every reference `body` makes and the eagerest edge reaching each, read
	/// off its [`DocPath`]s by type, each resolved against `path`.
	fn imports(&self, body: &SceneBody, path: &FwdPath) -> Result<Imports> {
		let registry = self.types.read();
		let keys = EntityKeys::new(body.entities.keys().cloned());
		let in_templates = Self::in_templates(body);
		let mut imports = Imports::default();
		for (key, entity) in body.entities.iter() {
			let kind = match (
				entity.key_of::<LoadRoot>().is_some(),
				entity.key_of::<Preload>().is_some(),
			) {
				(true, true) => ImportKind::Preload,
				(true, false) => ImportKind::Lazy,
				_ => ImportKind::Eager,
			};
			for (name, value) in entity.iter() {
				let Some(registration) =
					self.def_ids.resolve_key(&registry, name)?
				else {
					continue;
				};
				let instance =
					registration.type_id() == TypeId::of::<Instance>();
				let reflected = keys
					.deserialize(registration, &registry, value)
					.map_err(|err| SceneMetaError::new(key.clone(), err))?;
				let holds =
					registration.data::<ReflectHoldChildren>().is_some();
				let edge = Self::edge_kind(registration, kind);
				let mut found = |reference: &DocPath, _: Option<&mut Value>| {
					imports.insert(reference.resolve(path)?, ImportEdge {
						kind: edge,
						instance,
						rendered: instance && !in_templates.contains(key),
						held: holds,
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
	/// it derives and never as its document loads, as is that of any type
	/// marked [`ReflectLazyReferences`]. [Frontmatter](ReflectFrontmatter) only
	/// names a document, ie its author, so that is lazy too. Any other is eager.
	pub(crate) fn edge_kind(
		registration: &bevy_reflect::TypeRegistration,
		kind: ImportKind,
	) -> ImportKind {
		if registration.type_id() == TypeId::of::<Instance>() {
			kind
		} else if registration.data::<ReflectDerivedOutput>().is_some()
			|| registration.data::<ReflectLazyReferences>().is_some()
			|| registration.data::<ReflectFrontmatter>().is_some()
		{
			ImportKind::Lazy
		} else {
			ImportKind::Eager
		}
	}

	/// The key of the document's root, whose components are its metadata: its
	/// first entity that is no other's child or attribute.
	pub(crate) fn root(body: &SceneBody) -> Option<&EntityKey> {
		body.entities
			.iter()
			.find(|(_, entity)| {
				entity.key_of::<ChildOf>().is_none()
					&& entity.key_of::<AttributeOf>().is_none()
			})
			.map(|(key, _)| key)
	}

	/// Each entity's parent by key, its [`ChildOf`] or the [`AttributeOf`]
	/// owner of an attribute.
	pub(crate) fn parents(body: &SceneBody) -> HashMap<EntityKey, EntityKey> {
		body.entities
			.iter()
			.filter_map(|(key, entity)| {
				entity
					.key_of::<ChildOf>()
					.or_else(|| entity.key_of::<AttributeOf>())
					.and_then(|name| entity.get(name).ok())
					.and_then(EntityKey::of_reference)
					.map(|parent| (key.clone(), parent))
			})
			.collect()
	}

	/// The key of every entity under a [`Prefab`], a `<template>`, whose
	/// content renders apart from the document, as a clone per instance, and whose
	/// rows scope their own reads.
	pub(crate) fn in_templates(body: &SceneBody) -> HashSet<EntityKey> {
		let prefabs = body
			.entities
			.iter()
			.filter(|(_, entity)| entity.key_of::<Prefab>().is_some())
			.map(|(key, _)| key.clone())
			.collect::<HashSet<_>>();
		// most documents hold no template, so nothing to be under
		if prefabs.is_empty() {
			return default();
		}
		let parents = Self::parents(body);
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
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<Vec<(EntityKey, T)>> {
		// most bodies hold no `T`, which then have no key to read one against
		let keys =
			LazyCell::new(|| EntityKeys::new(body.entities.keys().cloned()));
		let mut found = Vec::new();
		for (key, entity) in body.entities.iter() {
			for (name, value) in entity.iter() {
				let Some(registration) = def_ids
					.resolve_key(registry, name)?
					.filter(|registration| {
						registration.type_id() == TypeId::of::<T>()
					})
				else {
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
		def_ids: &DefIds,
		body: &SceneBody,
		path: &FwdPath,
	) -> Result<Vec<BodyInstance>> {
		let bound = Self::bound_props(registry, def_ids, body)?;
		Self::components::<Instance>(registry, def_ids, body)?
			.into_iter()
			.map(|(key, instance)| {
				BodyInstance {
					document: instance.document.resolve(path)?,
					props: instance.props,
					bound: bound.get(&key).cloned().unwrap_or_default(),
					key,
				}
				.xok()
			})
			.collect()
	}

	/// The paths of the props a binding fills, by the instance it fills them
	/// at: each binding entity is keyed as an attribute of its instance, its
	/// [`FieldRef`] the path it writes.
	pub fn bound_props(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<HashMap<EntityKey, Vec<FieldPath>>> {
		let mut bound = HashMap::<EntityKey, Vec<FieldPath>>::default();
		for (key, field) in
			Self::components::<FieldRef>(registry, def_ids, body)?
		{
			if let Some((site, _)) = key.as_attribute() {
				bound.entry(site).or_default().push(field.field_path);
			}
		}
		bound.xok()
	}

	/// The frontmatter of `record`, each component with [`ReflectFrontmatter`] type
	/// data and each of a type `def_ids` holds as declared, keyed by def id,
	/// which a [`SceneRef`] copies so a lister of a package's documents
	/// fetches no scene.
	pub fn frontmatter(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		record: &EntityBodyRecord,
	) -> Map {
		let mut meta = Map::default();
		for (nsid, value) in record.components().filter(|(nsid, _)| {
			def_ids.declared().contains_key(*nsid)
				|| ReflectLexiconDef::registration(registry, nsid).is_some_and(
					|registration| {
						registration.data::<ReflectFrontmatter>().is_some()
					},
				)
		}) {
			meta.insert(nsid.as_str(), Value::from(value.clone()));
		}
		meta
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
		let mut record = EntityBodyRecord::new(collection);
		for (def, value) in Self::values_of(
			world.entity(entity),
			world.components(),
			registry,
			|left_off| {
				warn!(
					"`{}` on a record's meta entity is no def, so it is \
					 left off: derive and reflect `LexiconDef`",
					left_off.type_info().type_path()
				)
			},
		)? {
			record.insert_value(def, value.try_into()?);
		}
		record.xok()
	}

	/// Each component of `entity` that has a name in a record, by its def id
	/// and in the form [`record_of`](Self::record_of) writes, each other that
	/// is registered given to `left_off`.
	///
	/// ## Errors
	/// Errors when a component does not serialize, naming it.
	pub fn values_of(
		entity: EntityRef,
		components: &Components,
		registry: &TypeRegistry,
		left_off: impl Fn(&TypeRegistration),
	) -> Result<Vec<(DefId, Value)>> {
		let mut values = Vec::new();
		for registration in entity
			.archetype()
			.components()
			.iter()
			.filter_map(|id| components.get_info(*id)?.type_id())
			.filter_map(|type_id| registry.get(type_id))
		{
			let (Some(def), Some(component)) = (
				registration.data::<ReflectLexiconDef>(),
				registration.data::<ReflectComponent>(),
			) else {
				left_off(registration);
				continue;
			};
			let Some(reflected) = component.reflect(entity) else {
				continue;
			};
			let value = Value::from_serde(&TypedReflectSerializer::new(
				reflected.as_partial_reflect(),
				registry,
			))
			.map_err(|err| bevyhow!("`{}`: {err}", def.def()))?;
			values.push((def.def().clone(), value));
		}
		values.xok()
	}
}

/// One instance of another document a body makes, as its props are checked.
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

/// Maps the in-template entity of each reference a component holds to the
/// skeleton entity at its key, one outside the body to
/// [`Entity::PLACEHOLDER`].
struct SkeletonMapper<'a> {
	keys: &'a EntityKeys,
	entities: &'a HashMap<EntityKey, Entity>,
}

impl EntityMapper for SkeletonMapper<'_> {
	fn get_mapped(&mut self, source: Entity) -> Entity {
		self.keys
			.key(source)
			.and_then(|key| self.entities.get(&key).copied())
			.unwrap_or(Entity::PLACEHOLDER)
	}

	fn set_mapped(&mut self, _source: Entity, _target: Entity) {}
}
