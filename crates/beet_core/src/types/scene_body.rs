//! [`SceneBody`]: a scene as data, the one shape every format writes.
//!
//! # Wire shape
//!
//! The document is flat at every level: a map of [`DefId`] to value is a
//! resource set or an entity, and nothing wraps either. Entities are keyed by
//! [`EntityKey`] in file order, which is child order, and a reference to an
//! entity is its key. Nothing stored carries a Rust type path, so a type
//! moving module renames nothing; a name the writing binary had no type for
//! is kept as its source wrote it, ie a tag's short name.
//!
//! ```json
//! {
//!   "$type": "org.beet.scene#body",
//!   "resources": { "org.beet.vnd.bevytime#time": 393933892 },
//!   "entities": {
//!     "0": { "org.beet.vnd.bevyecs#name": "Bob" },
//!     "1": { "org.beet.vnd.bevyecs#childOf": "0" }
//!   }
//! }
//! ```
//!
//! A body is always written with its `$type`, which is how a structured
//! document says it is a scene body rather than a plain value: the structured
//! parser in `beet_scene` reads one whose root names it as a body and any
//! other as one entity holding the value. Read back, the `$type` may be absent,
//! as it is in an atproto union member's fields, but never names another def.
//!
//! Every value is a plain [`Value`], so a body is read and written with no
//! type registry: reflection happens on the way to and from a world, in
//! `beet_scene` (`DynamicTemplate::reflect` and `TemplateBuilder`).
use crate::prelude::*;
use indexmap::IndexMap;

/// A scene as data: its resources and its entities, each an [`EntityBody`] of
/// [`DefId`] to [`Value`]. See the [module docs](self) for the wire shape.
///
/// The serde form of every scene format (json, postcard, toml), and
/// `org.beet.scene#body` as an atproto lexicon object ([`NSID`](Self::DEF)).
/// Two bodies are equal when they write the same document, so entity order
/// counts. Reflected whole, as one value, so a record built by code holds
/// one.
#[derive(Debug, Default, Clone, Eq, Reflect)]
#[reflect(opaque, Debug, Default, Clone, PartialEq)]
pub struct SceneBody {
	/// The scene's resources, keyed by def id.
	pub resources: EntityBody,
	/// The scene's entities in file order, which is child order and is never
	/// sorted.
	pub entities: IndexMap<EntityKey, EntityBody, FixedHasher>,
}

/// One serde path for every format through the private [`Wire`] shape, a
/// map in a self describing format and positional fields in postcard, whose
/// leading `$type` doubles as the magic telling a body from a value.
impl Serialize for SceneBody {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		WireRef {
			r#type: SceneBodyType,
			resources: &self.resources,
			entities: &self.entities,
		}
		.serialize(serializer)
	}
}

impl<'de> Deserialize<'de> for SceneBody {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let Wire {
			r#type: SceneBodyType,
			resources,
			entities,
		} = Wire::deserialize(deserializer)?;
		Ok(Self {
			resources,
			entities,
		})
	}
}

/// The body as written, `$type` first, so a reader probing a structured
/// document's root finds it before anything else. Borrowed, so a write
/// clones nothing.
#[derive(Serialize)]
struct WireRef<'a> {
	#[serde(rename = "$type")]
	r#type: SceneBodyType,
	resources: &'a EntityBody,
	entities: &'a IndexMap<EntityKey, EntityBody, FixedHasher>,
}

/// The body as read: its `$type` checked, and absent in a union member's
/// fields or a hand written document, as either half may be.
#[derive(Deserialize)]
struct Wire {
	#[serde(rename = "$type", default)]
	r#type: SceneBodyType,
	#[serde(default)]
	resources: EntityBody,
	#[serde(default)]
	entities: IndexMap<EntityKey, EntityBody, FixedHasher>,
}

/// A `$type` that must name [`SceneBody::DEF`], written as a plain string.
#[derive(Default)]
struct SceneBodyType;

impl Serialize for SceneBodyType {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(SceneBody::DEF.as_str())
	}
}

impl<'de> Deserialize<'de> for SceneBodyType {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let named = SmolStr::deserialize(deserializer)?;
		if named.as_str() == SceneBody::DEF.as_str() {
			Ok(Self)
		} else {
			Err(serde::de::Error::custom(format!(
				"a scene body's `$type` is `{}`, not `{named}`",
				SceneBody::DEF
			)))
		}
	}
}

impl PartialEq for SceneBody {
	fn eq(&self, other: &Self) -> bool {
		self.resources == other.resources
			&& self.entities.iter().eq(other.entities.iter())
	}
}

/// The component a document that is a scene holds it as.
impl LexiconDef for SceneBody {
	const DEF: DefId = Self::DEF;
}

impl SceneBody {
	/// The def a scene body is as an atproto lexicon object, the `$type` a
	/// structured document carries to say it is one.
	pub const DEF: DefId = ValueSchema::SCENE;

	/// The heap this body takes, near enough to bound a cache by.
	pub fn heap_bytes(&self) -> usize {
		let entry = size_of::<(u64, EntityKey, EntityBody)>()
			+ size_of::<(usize, u8)>();
		self.resources.heap_bytes()
			+ self.entities.capacity() * entry
			+ self
				.entities
				.iter()
				.map(|(key, body)| {
					memory_ext::text_bytes(key.as_str()) + body.heap_bytes()
				})
				.sum::<usize>()
	}

	/// Whether `value` is a body: an object whose `$type` names one.
	pub fn is_body(value: &Value) -> bool {
		value
			.as_map()
			.ok()
			.and_then(|map| map.get(OpenUnion::TYPE_KEY).ok())
			.and_then(|r#type| r#type.as_str().ok())
			.is_some_and(|r#type| r#type == Self::DEF.as_str())
	}

	/// A body of one entity, the root, holding `components`.
	pub fn root(components: EntityBody) -> Self {
		let mut entities = IndexMap::default();
		entities.insert(EntityKey::ROOT, components);
		Self {
			resources: default(),
			entities,
		}
	}

	/// Write this body in a serde format.
	pub fn to_bytes(&self, media_type: MediaType) -> Result<MediaBytes> {
		self.to_bytes_with_options(media_type, default())
	}

	/// Write this body in a serde format with [`SerializeOptions`].
	pub fn to_bytes_with_options(
		&self,
		media_type: MediaType,
		options: SerializeOptions,
	) -> Result<MediaBytes> {
		MediaBytes::serialize_with_options(media_type, self, options)
	}

	/// This body with its entities in the order a record holds them: by key,
	/// shortest first then bytewise.
	///
	/// The protocol's data model sorts the keys of every map, so entity order
	/// cannot ride a record the way it rides a file. As a lexicon object the
	/// order is therefore defined by the keys themselves, which for the keys a
	/// save mints (`"0"`, `"1"`, .. `"10"`) is file order, whatever order a
	/// transport delivered them in.
	pub fn in_record_order(mut self) -> Self {
		self.entities.sort_by(|left, _, right, _| {
			(left.as_str().len(), left.as_str())
				.cmp(&(right.as_str().len(), right.as_str()))
		});
		self
	}

	/// The documents its [`Instance`]s name, as authored.
	pub fn instances(&self) -> impl Iterator<Item = DocPath> + '_ {
		self.entities.values().filter_map(|components| {
			components
				.get(components.key_of::<Instance>()?)
				.ok()?
				.as_map()
				.ok()?
				.get("document")
				.ok()?
				.as_str()
				.ok()
				.and_then(|document| DocPath::parse(document).ok())
		})
	}

	/// Add the attribute `name` to the entity keyed `owner`, `components`
	/// beside its relation, answering the key it took: `owner/@name`, or
	/// `owner/@name.1` for the second of one name, ie a `class` written by
	/// hand and another by a directive.
	pub fn insert_attribute(
		&mut self,
		owner: &EntityKey,
		name: &str,
		components: EntityBody,
	) -> Result<EntityKey> {
		let mut key = EntityKey::parse(&format!("{owner}/@{name}"))?;
		let mut index = 0;
		while self.entities.contains_key(&key) {
			index += 1;
			key = EntityKey::parse(&format!("{owner}/@{name}.{index}"))?;
		}
		let mut attribute = EntityBody::default();
		attribute
			.insert(DefId::of::<AttributeOf>().as_str(), owner.reference());
		for (name, value) in Map::from(components) {
			attribute.insert(name, value);
		}
		self.entities.insert(key.clone(), attribute);
		key.xok()
	}

	/// The key of the attribute a [`SceneAddress`] names `name` on the entity
	/// keyed `owner`: the first of that name, else the one keyed by it, so
	/// `class.1` is the second `class` unless an attribute is so named.
	pub fn attribute(
		&self,
		owner: &EntityKey,
		name: &str,
	) -> Option<EntityKey> {
		let reads = |components: &EntityBody, expected: &str| {
			components
				.key_of::<Attribute>()
				.and_then(|key| components.get(key).ok()?.as_str().ok())
				.is_some_and(|name| name == expected)
		};
		let is_owned = |components: &EntityBody| {
			components
				.key_of::<AttributeOf>()
				.and_then(|key| components.get(key).ok())
				.and_then(EntityKey::of_reference)
				.is_some_and(|key| key == *owner)
		};
		self.entities
			.iter()
			.find(|(_, components)| {
				reads(components, name) && is_owned(components)
			})
			.map(|(key, _)| key.clone())
			.or_else(|| {
				EntityKey::parse(&format!("{owner}/@{name}")).ok().filter(
					|key| {
						self.entities.get(key).is_some_and(|components| {
							components.contains_typed::<Attribute>()
						})
					},
				)
			})
	}

	/// Read a body from the [`Value`] a document holds it as.
	pub fn from_value(value: Value) -> Result<Self> { value.into_serde() }

	/// This body as a [`Value`], its entities in file order: what a document
	/// holds, and what a record carries inline.
	pub fn to_value(&self) -> Result<Value> { Value::from_serde(self) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// An attribute is named by its name, a second of one name by the number
	/// its key takes, and a name that spells such a number comes first.
	#[crate::test]
	fn names_attributes() {
		let owner = EntityKey::parse("0/p.0").unwrap();
		let mut body = SceneBody::default();
		let mut insert = |name: &str| {
			let components = EntityBody::default()
				.with_typed(&Attribute::new(name))
				.unwrap();
			body.insert_attribute(&owner, name, components).unwrap()
		};
		insert("class").as_str().xpect_eq("0/p.0/@class");
		insert("class").as_str().xpect_eq("0/p.0/@class.1");
		insert("id").as_str().xpect_eq("0/p.0/@id");
		insert("id").as_str().xpect_eq("0/p.0/@id.1");
		insert("id.1").as_str().xpect_eq("0/p.0/@id.1.1");
		for (name, expected) in [
			("class", Some("0/p.0/@class")),
			("class.1", Some("0/p.0/@class.1")),
			("class.2", None),
			("id.1", Some("0/p.0/@id.1.1")),
			("fill", None),
		] {
			body.attribute(&owner, name)
				.map(|key| key.to_string())
				.xpect_eq(expected.map(|key| key.to_string()));
		}
		body.attribute(&EntityKey::ROOT, "class").xpect_none();
	}

	/// A scene body written out and read again is the same body: generated
	/// trees, postcard round-trip, structural equality. Postcard is the
	/// lossless wire a record persists in, so this is the round-trip Beet
	/// really makes; json and toml drop a null or a NaN for reasons that are
	/// the format's, not a fault here. The generator holds what has hurt
	/// before: a component under a name the binary has no type for, kept whole
	/// (an arbitrary map key); a value at its type's default (`Value::Null`);
	/// and text with control and bidirectional characters in it.
	#[cfg(feature = "property")]
	#[crate::test]
	fn a_body_written_and_read_is_the_same_body() -> Result<(), String> {
		use crate::testing::Arbitrary;
		use crate::testing::PropGen;
		use crate::testing::check;
		use indexmap::IndexMap;

		/// A value, finite floats only: a NaN is never equal to itself, so it
		/// cannot be asserted equal across any round-trip, though postcard does
		/// keep its bits. Recursion is bounded by `depth`.
		fn value(source: &mut PropGen, depth: u8) -> Value {
			let kinds = if depth == 0 { 7 } else { 9 };
			match source.below(kinds) {
				0 => Value::Null,
				1 => Value::Bool(bool::arbitrary(source)),
				2 => Value::Int(i64::arbitrary(source)),
				3 => Value::Uint(u64::arbitrary(source)),
				4 => {
					let float = f64::arbitrary(source);
					Value::Float(if float.is_nan() { 0.0 } else { float })
				}
				// a string carries the odd characters the char generator bites with
				5 => Value::Str(SmolStr::arbitrary(source)),
				6 => Value::Bytes(Vec::<u8>::arbitrary(source)),
				7 => Value::Map(map(source, depth - 1)),
				_ => Value::List(
					(0..source.below(4))
						.map(|_| value(source, depth - 1))
						.collect(),
				),
			}
		}

		/// A map of arbitrary string keys, ie a component under a name the
		/// binary has no type for, to values.
		fn map(source: &mut PropGen, depth: u8) -> Map {
			let mut map = Map::default();
			for _ in 0..source.below(5) {
				map.insert(SmolStr::arbitrary(source), value(source, depth));
			}
			map
		}

		/// A scene body: resources, then entities under minted keys in file
		/// order, each body the same arbitrary map.
		#[derive(Clone, Debug)]
		struct Body(SceneBody);
		impl Arbitrary for Body {
			fn arbitrary(source: &mut PropGen) -> Self {
				let resources = EntityBody::from(map(source, 2));
				let mut entities =
					<IndexMap<EntityKey, EntityBody, FixedHasher>>::default();
				for index in 0..source.below(4) as u32 {
					entities.insert(
						EntityKey::minted(index),
						EntityBody::from(map(source, 2)),
					);
				}
				Self(SceneBody {
					resources,
					entities,
				})
			}
			fn shrink(&self) -> Vec<Self> {
				let mut out = Vec::new();
				// drop the last entity, then shrink resources to nothing
				if !self.0.entities.is_empty() {
					let mut body = self.0.clone();
					body.entities.pop();
					out.push(Self(body));
				} else if !self.0.resources.is_empty() {
					out.push(Self(SceneBody {
						resources: EntityBody::default(),
						entities: self.0.entities.clone(),
					}));
				}
				out
			}
		}

		check(|Body(body): &Body| {
			let bytes = body.to_bytes(MediaType::Postcard).unwrap();
			let read: SceneBody = bytes.deserialize().unwrap();
			read.clone().xpect_eq(body.clone());
		})
	}
}
