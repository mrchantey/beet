//! [`BodyElements`]: the elements a scene body writes, each with its attributes.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy_reflect::TypeRegistry;

/// The elements `body` writes and the attributes of each, in the order written,
/// for a compile reading what markup says.
#[derive(Default)]
pub(crate) struct BodyElements {
	/// Each entity of the body, in the order written.
	#[cfg(feature = "compile")]
	entities: Vec<EntityKey>,
	elements: HashMap<EntityKey, Element>,
	attributes: Vec<(EntityKey, Attribute)>,
	values: HashMap<EntityKey, Value>,
	parents: HashMap<EntityKey, EntityKey>,
}

impl BodyElements {
	/// ## Errors
	/// Errors where one does not read as its type.
	pub fn new(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<Self> {
		let elements = SceneMetaHoist::components(registry, def_ids, body)?
			.into_iter()
			.collect::<HashMap<_, _>>();
		// a body of no markup has nothing more to read
		if elements.is_empty() {
			return default::<Self>().xok();
		}
		Self {
			#[cfg(feature = "compile")]
			entities: body.entities.keys().cloned().collect(),
			elements,
			attributes: SceneMetaHoist::components(registry, def_ids, body)?,
			values: SceneMetaHoist::components(registry, def_ids, body)?
				.into_iter()
				.collect(),
			parents: SceneMetaHoist::parents(body),
		}
		.xok()
	}

	/// Each attribute by its key, with its element and that one's key.
	pub fn attributes(
		&self,
	) -> impl Iterator<Item = (&EntityKey, &Attribute, &EntityKey, &Element)> {
		self.attributes.iter().filter_map(|(key, attribute)| {
			self.parents
				.get(key)
				.and_then(|owner| self.elements.get_key_value(owner))
				.map(|(owner, element)| (key, attribute, owner, element))
		})
	}

	/// The [`Value`] at `key`.
	pub fn value(&self, key: &EntityKey) -> Option<&Value> {
		self.values.get(key)
	}

	/// The literal text at `key`, `None` where it is none, ie one bound.
	pub fn text(&self, key: &EntityKey) -> Option<&str> {
		self.value(key).and_then(|value| value.as_str().ok())
	}
}

#[cfg(feature = "compile")]
impl BodyElements {
	/// Each element.
	pub fn elements(&self) -> impl Iterator<Item = (&EntityKey, &Element)> {
		self.entities
			.iter()
			.filter_map(|key| self.elements.get_key_value(key))
	}

	/// The key of the attribute `name` of the element at `owner`, in any case.
	pub fn attribute(
		&self,
		owner: &EntityKey,
		name: &str,
	) -> Option<&EntityKey> {
		self.attributes
			.iter()
			.find(|(key, attribute)| {
				attribute.eq_ignore_ascii_case(name)
					&& self.parents.get(key) == Some(owner)
			})
			.map(|(key, _)| key)
	}

	/// The keys of the element at `key` and all its content, no attribute's.
	pub fn content(&self, key: &EntityKey) -> impl Iterator<Item = &EntityKey> {
		self.entities.iter().filter(move |part| {
			!self
				.attributes
				.iter()
				.any(|(attribute, _)| attribute == *part)
				&& self.lineage(part).any(|part| part == key)
		})
	}

	/// Whether the element at `key` is within one of `tag`.
	pub fn is_within(&self, key: &EntityKey, tag: &str) -> bool {
		self.lineage(key).skip(1).any(|key| {
			self.elements
				.get(key)
				.is_some_and(|element| element.tag().eq_ignore_ascii_case(tag))
		})
	}

	/// `key`, then each entity it stands in.
	fn lineage<'b>(
		&'b self,
		key: &'b EntityKey,
	) -> impl Iterator<Item = &'b EntityKey> {
		core::iter::successors(Some(key), |key| self.parents.get(*key))
	}
}
