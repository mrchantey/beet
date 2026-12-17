//! [`EntityKey`]: the key an entity is written under in a scene body.
use crate::prelude::*;

/// The key an entity is written under in a scene body
/// (`{ resources, entities }`), and the form every
/// reference to it takes: a component naming another entity holds that
/// entity's key.
///
/// Stable across saves: a document keeps the keys it was read with, and a new
/// entity [mints](Self::minted) the next unused number as its decimal, so a
/// first save reads `"0"`, `"1"`, `"2"` in file order. Any non-empty string is
/// a key, which leaves a text format free to mint its own from structure, as
/// markup does by [counting](Self::counted) each tag among its siblings.
///
/// ```
/// # use beet_core::prelude::*;
/// EntityKey::minted(3).as_str().xpect_eq("3");
/// EntityKey::parse("main/p.3").unwrap().index().xpect_none();
/// EntityKey::parse("").unwrap_err();
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct EntityKey(SmolStr);

impl EntityKey {
	/// A document's root, `"0"`.
	pub const ROOT: Self = Self(SmolStr::new_inline("0"));

	/// Parse a key, refusing only the empty string.
	pub fn parse(text: &str) -> Result<Self> {
		match text.is_empty() {
			true => bevybail!("an entity key is never empty"),
			false => Self(SmolStr::new(text)).xok(),
		}
	}

	/// The key a document mints for the `index`th entity it numbers, its
	/// decimal.
	pub fn minted(index: u32) -> Self { Self(SmolStr::new(index.to_string())) }

	/// The number this key spells, `None` for a key that was not minted.
	pub fn index(&self) -> Option<u32> { Self::decimal(&self.0) }

	/// The key markup mints for the child of `parent` that is the `index`th
	/// tagged `tag` among its siblings, ie `0/Route.1`: a sibling of that tag
	/// written above renumbers it, so it is
	/// [positional](Self::positional_step).
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// EntityKey::counted(&EntityKey::ROOT, "Route", 1)
	/// 	.unwrap()
	/// 	.as_str()
	/// 	.xpect_eq("0/Route.1");
	/// ```
	pub fn counted(parent: &EntityKey, tag: &str, index: u32) -> Result<Self> {
		Self::parse(&format!("{parent}/{tag}.{index}"))
	}

	/// The first `/` step of this key that [`counted`](Self::counted) minted,
	/// ie `Route.1` of `router/Route.1` or `ul.0` of `0/ul.0/+3lf2a7kq3xc2a`:
	/// where it passes through one, a source edit adding a sibling of that tag
	/// above renumbers it. `None` for a key of named steps alone: a root, a
	/// `bx:ref` name, an attribute, keyed by its name, and an inserted
	/// `+<tid>`.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let key = EntityKey::parse("router/Route.1").unwrap();
	/// key.positional_step().xpect_eq(Some("Route.1"));
	/// ```
	pub fn positional_step(&self) -> Option<&str> {
		self.0.split('/').find(|step| {
			step.rsplit_once('.').is_some_and(|(tag, index)| {
				!tag.is_empty()
					&& !tag.starts_with(['@', '+'])
					&& Self::decimal(index).is_some()
			})
		})
	}

	/// The number `text` spells as [`minted`](Self::minted) writes it.
	fn decimal(text: &str) -> Option<u32> {
		text.parse::<u32>()
			.ok()
			// `007` spells no minted key, so it reserves no number
			.filter(|index| index.to_string() == text)
	}

	/// The element and the name of the attribute this key is, `None` for a key
	/// markup gives no attribute, ie `0/p.0/@class` is the `class` of `0/p.0`.
	pub fn as_attribute(&self) -> Option<(Self, SmolStr)> {
		let (owner, name) = self.0.rsplit_once('/')?;
		let name = name.strip_prefix('@')?;
		(!owner.is_empty() && !name.is_empty())
			.then(|| (Self(owner.into()), name.into()))
	}

	/// This key as a document writes a reference to its entity.
	pub fn reference(&self) -> Value { Value::Str(self.0.clone()) }

	/// The key `value` references, `None` when it is not a reference.
	pub fn of_reference(value: &Value) -> Option<Self> {
		value.as_str().ok().and_then(|key| Self::parse(key).ok())
	}
}

/// A minted key, `EntityKey::from(3)`.
impl From<u32> for EntityKey {
	fn from(index: u32) -> Self { Self::minted(index) }
}

impl From<&EntityKey> for EntityKey {
	fn from(key: &EntityKey) -> Self { key.clone() }
}

/// A key equals the number it was minted from.
impl PartialEq<u32> for EntityKey {
	fn eq(&self, index: &u32) -> bool { self.index() == Some(*index) }
}

impl PartialEq<str> for EntityKey {
	fn eq(&self, text: &str) -> bool { self.as_str() == text }
}

impl PartialEq<&str> for EntityKey {
	fn eq(&self, text: &&str) -> bool { self.as_str() == *text }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn only_a_minted_key_has_an_index() {
		EntityKey::from(7).index().unwrap().xpect_eq(7);
		EntityKey::parse("07").unwrap().index().xpect_none();
		EntityKey::parse("-1").unwrap().index().xpect_none();
		EntityKey::parse("0/main.0").unwrap().index().xpect_none();
	}

	#[crate::test]
	fn a_counted_step_is_positional() {
		let step = |key: &str| {
			EntityKey::parse(key)
				.unwrap()
				.positional_step()
				.map(SmolStr::new)
		};
		step("0/Route.1").xpect_eq(Some("Route.1".into()));
		step("router/Route.1").xpect_eq(Some("Route.1".into()));
		step("0/ul.0/+3lf2a7kq3xc2a").xpect_eq(Some("ul.0".into()));
		step("0/#text.2").xpect_eq(Some("#text.2".into()));
		for key in ["0", "router", "router/+3lf2a7kq3xc2a", "router/@class.1"] {
			step(key).xpect_none();
		}
		// a step of a decimal no count writes is no count's
		step("router/Route.01").xpect_none();
	}

	#[crate::test]
	fn a_reference_is_the_key() {
		let key = EntityKey::from(2);
		key.reference().xpect_eq(Value::str("2"));
		EntityKey::of_reference(&key.reference())
			.unwrap()
			.xpect_eq(key);
		EntityKey::of_reference(&Value::Uint(2)).xpect_none();
	}
}
