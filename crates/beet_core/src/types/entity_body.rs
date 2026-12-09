//! [`EntityBody`]: one entity's components as data.
use crate::prelude::*;
use bevy::platform::sync::LazyLock;
#[cfg(feature = "serde")]
use serde::Serialize;
#[cfg(feature = "serde")]
use serde::de::DeserializeOwned;

/// One entity's components as data, each keyed by its type's [`DefId`]: the shape
/// every entity of a scene takes ([`SceneBody`]'s `{ resources, entities }`
/// holds one per entity), and the whole of a document that is one entity, ie a
/// derived file carrying [`Provenance`].
///
/// A component crosses through its serde form, which for a type reflecting
/// `Serialize` and `Deserialize` is also the form a scene writes. Keys
/// serialize sorted, so a body written twice is byte identical however it was
/// built.
///
/// ```
/// # use beet_core::prelude::*;
/// let body = EntityBody::default()
/// 	.with_typed(&Provenance::new([ProvenanceSource::file(fwd_path!("logo.png"), b"logo")]))
/// 	.unwrap();
/// body.get_typed::<Provenance>().unwrap().sources.len().xpect_eq(1);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Deref, DerefMut, Reflect)]
#[reflect(opaque, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct EntityBody(Map);

impl From<Map> for EntityBody {
	fn from(components: Map) -> Self { Self(components) }
}

impl From<EntityBody> for Map {
	fn from(body: EntityBody) -> Self { body.0 }
}

/// The typed accessors: each component crosses through its serde form under
/// its [`DefId::of`]. The untyped ones are the [`Map`]'s own (`insert`, `get`,
/// `contains`, `remove`), keyed by a def id or, for a type the writing binary
/// lacked, the name as a source wrote it.
#[cfg(feature = "serde")]
impl EntityBody {
	/// This body with `component` added, replacing any of its type.
	pub fn with_typed<T: TypePath + Serialize>(
		mut self,
		component: &T,
	) -> Result<Self> {
		self.insert_typed(component)?;
		self.xok()
	}

	/// Add `component`, replacing any of its type.
	pub fn insert_typed<T: TypePath + Serialize>(
		&mut self,
		component: &T,
	) -> Result {
		self.0
			.insert(DefId::of::<T>().as_str(), Value::from_serde(component)?);
		Ok(())
	}

	/// The component of type `T`, an error naming it when absent, so a
	/// required component reads with `?`.
	pub fn get_typed<T: TypePath + DeserializeOwned>(&self) -> Result<T> {
		let def = DefId::of::<T>();
		match self.0.contains(def.as_str()) {
			true => self.0.get(def.as_str())?.clone().into_serde(),
			false => bevybail!("the body carries no `{def}`"),
		}
	}
}

impl EntityBody {
	/// Whether the body carries a component of type `T`.
	pub fn contains_typed<T: TypePath>(&self) -> bool {
		self.0.contains(DefId::of::<T>().as_str())
	}

	/// What a component `key` reads as to a person: a def id its name in
	/// upper camel case, ie `Toggle` of `com.example.widgets#toggle`, a name a
	/// binary lacking the type held as written.
	pub fn type_label(key: &str) -> SmolStr {
		match DefId::parse(key) {
			Ok(def) => {
				let mut chars = def.name().chars();
				chars
					.next()
					.map(|first| first.to_uppercase().chain(chars).collect())
					.unwrap_or_default()
			}
			Err(_) => TypeName::new(key).short(),
		}
	}

	/// The key `T` is held under: its def id, else the short name a binary
	/// lacking it held it by.
	pub fn key_of<T: TypePath>(&self) -> Option<&SmolStr> {
		let def = DefId::of::<T>();
		let short = T::short_type_path();
		self.keys()
			.find(|key| key.as_str() == def.as_str())
			.or_else(|| self.keys().find(|key| key.as_str() == short))
	}
}

/// What a document declares at its root, read without spawning it.
impl EntityBody {
	/// What markup writes of an entity rather than of the document: its node,
	/// its place and its bindings, by def id.
	fn content() -> &'static [DefId] {
		static CONTENT: LazyLock<Vec<DefId>> = LazyLock::new(|| {
			#[cfg_attr(not(feature = "serde"), allow(unused_mut))]
			let mut content = vec![
				DefId::of::<Attribute>(),
				DefId::of::<AttributeOf>(),
				DefId::of::<CData>(),
				DefId::of::<Cfg>(),
				DefId::of::<ChildOf>(),
				DefId::of::<Comment>(),
				DefId::of::<Doctype>(),
				DefId::of::<Element>(),
				DefId::of::<Instance>(),
				DefId::of::<OnEvent>(),
				DefId::of::<Prefab>(),
				DefId::of::<ProcessingInstruction>(),
				DefId::of::<RunScript>(),
				DefId::of::<SlotChild>(),
				DefId::of::<SlotTarget>(),
				DefId::of::<Value>(),
			];
			#[cfg(feature = "serde")]
			content.extend([
				DefId::of::<DocumentScope>(),
				DefId::of::<FieldRef>(),
				DefId::of::<ReactiveChildren>(),
				DefId::of::<ReflectFieldRef>(),
				DefId::of::<ResourceFieldRef>(),
			]);
			content
		});
		&CONTENT
	}

	/// The components this body declares rather than is, a document root's
	/// metadata: everything but its content. A document's metadata is so
	/// *whatever components its root declares*, never one blessed type.
	pub fn declarations(&self) -> Self {
		self.iter()
			.filter(|(name, _)| {
				!Self::content()
					.iter()
					.any(|def| def.as_str() == name.as_str())
			})
			.map(|(name, value)| (name.clone(), value.clone()))
			.collect::<Map>()
			.into()
	}

	/// Declare `field` of the component `T` when this body holds it without
	/// that field: a default something other than the document implies, ie a
	/// content file's numbered filename. Never adds the component, since a
	/// document naming none declared none.
	pub fn declare_default<T: TypePath>(
		&mut self,
		field: &str,
		default: Value,
	) {
		let name = self.key_of::<T>().cloned();
		if let Some(Value::Map(fields)) =
			name.and_then(|name| self.0.get_mut(&name))
			&& !fields.contains(field)
		{
			fields.insert(field, default);
		}
	}
}

#[cfg(all(test, feature = "serde"))]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn keys_components_by_def_id() {
		let body = EntityBody::default()
			.with_typed(&Provenance::default())
			.unwrap();
		body.contains_typed::<Provenance>().xpect_true();
		body.keys()
			.next()
			.unwrap()
			.as_str()
			.xpect_eq("org.beet.core#provenance");
		EntityBody::default()
			.get_typed::<Provenance>()
			.unwrap_err()
			.to_string()
			.xpect_contains("carries no `org.beet.core#provenance`");
	}

	#[crate::test]
	fn declarations_leave_content_out() {
		let body = EntityBody::default()
			.with_typed(&Provenance::default())
			.unwrap()
			.with_typed(&Element::new("div"))
			.unwrap();
		body.declarations()
			.keys()
			.map(|key| key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["org.beet.core#provenance"]);
	}
}
