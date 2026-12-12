//! [`AddressTarget`]: what a [`SceneAddress`] names in a world.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a [`SceneAddress`] names in the scenes running: an entity, an
/// attribute of an element, or a component or a field within one. Its place
/// is found from the scene activated at a site, an [`Activation`] or a
/// [`TransientScene`], each step after the first in the scene of the
/// instance the step before names, as [`SceneTarget::place`] writes one, so
/// a place resolves whatever document it enters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressTarget {
	/// An entity, named by a place alone.
	Entity(Entity),
	/// An attribute of an element.
	Attribute(AttributeTarget),
	/// A component of an entity, or a field within it.
	Component {
		/// The entity holding it, or that would.
		entity: Entity,
		/// The component, as the address names it.
		component: AddressComponent,
		/// The field within it, empty for the whole component.
		field: FieldPath,
	},
}

/// An attribute an address names, there or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeTarget {
	/// The element it is an attribute of.
	pub element: Entity,
	/// Its name on the element, `class` for a numbered duplicate addressed
	/// `@class.1`.
	pub name: SmolStr,
	/// Its own entity, `None` for one not there yet, which writing adds.
	pub entity: Option<Entity>,
}

impl AddressTarget {
	/// What `address` names in the scene activated at `site`. An attribute
	/// is found by name on its element, else by its own key, as markup keys
	/// a numbered duplicate (`0/p.0/@class.1`), and one in neither is
	/// absent, named by its element and its name.
	///
	/// ## Errors
	/// Errors naming `address` where `site` activated no scene, the address
	/// is scoped to another document, names no place, a step keys no entity
	/// or enters an instance that has loaded no document, or it names a field
	/// of no component.
	pub fn resolve(
		world: &mut World,
		site: Entity,
		address: &SceneAddress,
	) -> Result<Self> {
		let (path, keys) = SceneKeys::of(world, site).ok_or_else(|| {
			bevyhow!(
				"`{address}` is resolved at {site}, which activated no scene"
			)
		})?;
		if let Some(scene) = address.scene()
			&& *scene != DocPath::from(path.clone())
		{
			bevybail!("`{address}` names another document than `{path}`");
		}
		let [.., last] = address.place().as_slice() else {
			bevybail!("`{address}` names no place, so no entity of a scene");
		};
		let (entity, keyed) = SceneKeys::reach(world, keys, address.place())
			.map_err(|state| match state {
				PlaceState::Unknown => bevyhow!(
					"`{address}` enters an instance that has loaded no \
						 document"
				),
				_ => bevyhow!("`{address}` names a key no scene here holds"),
			})?;
		match (address.attribute(), address.component()) {
			(Some(name), _) => {
				// a numbered duplicate is keyed, never named, `class.1`
				let by_key = EntityKey::parse(&format!("{last}/@{name}"))
					.ok()
					.and_then(|key| keyed.world(key))
					.filter(|attribute| {
						world
							.get::<AttributeOf>(*attribute)
							.is_some_and(|of| **of == entity)
					});
				Self::attribute(world, entity, name, by_key)
					.xmap(Self::Attribute)
					.xok()
			}
			(None, Some(component)) => Self::Component {
				entity,
				component: component.clone(),
				field: address.field().clone(),
			}
			.xok(),
			(None, None) if address.field().is_empty() => {
				Self::Entity(entity).xok()
			}
			(None, None) => {
				bevybail!("`{address}` names a field of no component")
			}
		}
	}

	/// The attribute `name` of `element`, found by name else as `by_key`.
	fn attribute(
		world: &mut World,
		element: Entity,
		name: &SmolStr,
		by_key: Option<Entity>,
	) -> AttributeTarget {
		let entity = ElementWorldMut::new(world.entity_mut(element))
			.attribute_entity(name)
			.or(by_key);
		AttributeTarget {
			element,
			name: entity
				.and_then(|attribute| world.get::<Attribute>(attribute))
				.map(|attribute| (**attribute).clone())
				.unwrap_or_else(|| name.clone()),
			entity,
		}
	}
}

/// The key maps of the scenes running, walked step by step.
pub(crate) struct SceneKeys;

impl SceneKeys {
	/// The document and key map of the scene activated at `site`.
	pub fn of(
		world: &World,
		site: Entity,
	) -> Option<(&FwdPath, &TemplateEntityMap)> {
		let site = world.get_entity(site).ok()?;
		match site.get::<Activation>() {
			Some(activation) => (&activation.path, &activation.keys).xsome(),
			None => site
				.get::<TransientScene>()
				.map(|scene| (&scene.path, &scene.keys)),
		}
	}

	/// The live entity `steps` reach from the scene keyed by `keys`, and the
	/// key map of the scene holding it, each step after the first in the
	/// scene of the instance the step before names: [`PlaceState::Missing`]
	/// where a step keys no live entity, [`PlaceState::Unknown`] where an
	/// instance on the way has loaded no document.
	pub fn reach<'w>(
		world: &'w World,
		keys: &'w TemplateEntityMap,
		steps: &[EntityKey],
	) -> Result<(Entity, &'w TemplateEntityMap), PlaceState> {
		let [step, rest @ ..] = steps else {
			return Err(PlaceState::Missing);
		};
		let entity = keys
			.world(step)
			.filter(|entity| world.get_entity(*entity).is_ok())
			.ok_or(PlaceState::Missing)?;
		if rest.is_empty() {
			return Ok((entity, keys));
		}
		match world.get::<Activation>(entity) {
			Some(activation) => Self::reach(world, &activation.keys, rest),
			None => Err(PlaceState::Unknown),
		}
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// `main.bsx` built at the returned root, with every other document.
	async fn load(documents: &[(&str, &str)]) -> (World, Entity) {
		let mut world =
			(AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
		let store = BlobStore::temp();
		for (path, text) in documents {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let root = world.spawn_empty().id();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		for _ in 0..3 {
			AsyncRunner::settle_async_tasks(&mut world).await;
			world.update_local();
		}
		(world, root)
	}

	/// The first element tagged `tag`.
	fn element(world: &mut World, tag: &str) -> Entity {
		world
			.query::<(Entity, &Element)>()
			.iter(world)
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// A logo shown by an instance, and a paragraph with two classes.
	async fn page() -> (World, Entity) {
		load(&[
			("Logo.bsx", r#"<svg><rect width="1"/></svg>"#),
			(
				"main.bsx",
				r#"<main><p class="a" class="b"/><Instance document="./Logo"/></main>"#,
			),
		])
		.await
	}

	/// `entity`'s place with `suffix` after it, ie `/@fill`, as a timeline
	/// names it, relative to the document.
	fn address(world: &World, entity: Entity, suffix: &str) -> SceneAddress {
		let place = SceneTarget::place(world, entity).unwrap();
		let text = place.to_string();
		let (_, relative) = text.split_once('#').unwrap();
		SceneAddress::parse(
			&format!("{relative}{suffix}"),
			AddressRoot::Compiled,
		)
		.unwrap()
	}

	#[beet_core::test]
	async fn resolves_a_place_entering_an_instance() {
		let (mut world, root) = page().await;
		let rect = element(&mut world, "rect");
		let place = address(&world, rect, "");
		place.place().len().xpect_eq(2);
		AddressTarget::resolve(&mut world, root, &place)
			.unwrap()
			.xpect_eq(AddressTarget::Entity(rect));
		let width = address(&world, rect, "/@width");
		let AddressTarget::Attribute(target) =
			AddressTarget::resolve(&mut world, root, &width).unwrap()
		else {
			panic!("an attribute");
		};
		target.element.xpect_eq(rect);
		target.entity.is_some().xpect_true();
		// one not there yet names its element
		let fill = address(&world, rect, "/@fill");
		let AddressTarget::Attribute(target) =
			AddressTarget::resolve(&mut world, root, &fill).unwrap()
		else {
			panic!("an attribute");
		};
		(target.element, target.entity).xpect_eq((rect, None));
	}

	#[beet_core::test]
	async fn finds_an_attribute_by_name_then_by_key() {
		let (mut world, root) = page().await;
		let paragraph = element(&mut world, "p");
		let classes = world
			.query::<(Entity, &AttributeOf)>()
			.iter(&world)
			.filter(|(_, of)| ***of == paragraph)
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		classes.len().xpect_eq(2);
		let resolved = |world: &mut World, suffix: &str| {
			let address = address(world, paragraph, suffix);
			match AddressTarget::resolve(world, root, &address).unwrap() {
				AddressTarget::Attribute(target) => target.entity.unwrap(),
				other => panic!("{other:?}"),
			}
		};
		let first = resolved(&mut world, "/@class");
		let second = resolved(&mut world, "/@class.1");
		(first != second).xpect_true();
		classes.contains(&first).xpect_true();
		classes.contains(&second).xpect_true();
	}

	#[beet_core::test]
	async fn names_a_field() {
		let (mut world, root) = page().await;
		let paragraph = element(&mut world, "p");
		let field = address(&world, paragraph, "/org.beet.core#value.count");
		AddressTarget::resolve(&mut world, root, &field)
			.unwrap()
			.xpect_eq(AddressTarget::Component {
				entity: paragraph,
				component: field.component().clone().unwrap(),
				field: FieldPath::new(["count"]),
			});
	}

	#[beet_core::test]
	async fn refuses_what_names_no_entity() {
		let (mut world, root) = page().await;
		let rect = element(&mut world, "rect");
		let refusal = |world: &mut World, address: &SceneAddress| {
			AddressTarget::resolve(world, root, address)
				.unwrap_err()
				.to_string()
		};
		let parse = |text: &str| {
			SceneAddress::parse(text, AddressRoot::Compiled).unwrap()
		};
		refusal(&mut world, &parse("bottom/@fill"))
			.xpect_contains("names a key no scene here holds");
		refusal(&mut world, &SceneAddress::of_attribute("fill"))
			.xpect_contains("names no place");
		let stray = world.spawn_empty().id();
		let place = address(&world, rect, "");
		AddressTarget::resolve(&mut world, stray, &place)
			.unwrap_err()
			.to_string()
			.xpect_contains("activated no scene");
		// an instance whose document has gone
		let instance = SceneKeys::of(&world, root)
			.unwrap()
			.1
			.world(&place.place()[0])
			.unwrap();
		world.entity_mut(instance).remove::<Activation>();
		refusal(&mut world, &place)
			.xpect_contains("enters an instance that has loaded no document");
	}
}
