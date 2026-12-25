use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;
use bevy::platform::sync::PoisonError;
use bevy::reflect::TypePathTable;
use core::any::TypeId;

/// Identifies a token instance.
///
/// Serializes as a single string, a token type's [`DefId`] bare and a url
/// prefixed for disambiguation:
/// - `org.beet.ui#primary`
/// - `url:http://example.com/color`
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
pub enum TokenKey {
	/// A token type's def id, ie `org.beet.ui#primary`.
	Def(DefId),
	/// A URL identifier, ie `http://example.com/color`.
	Url(SmolStr),
}

impl TokenKey {
	/// The key of the token type `def` names.
	pub fn new(def: DefId) -> Self { Self::Def(def) }

	pub fn assert_eq(&self, expected: &TokenKey) -> Result<&Self> {
		if self == expected {
			self.xok()
		} else {
			bevybail!(
				"Token Key Mismatch\nExpected: `{expected}`\nReceived: `{self}`"
			)
		}
	}

	pub fn of<T: TypedTokenKey>() -> Self { T::token_key() }

	/// Returns the inner string value without any prefix.
	pub fn as_str(&self) -> &str {
		match self {
			Self::Def(def) => def.as_str(),
			Self::Url(url) => url.as_str(),
		}
	}

	/// The token's own name, a def's name or a url's last segment, ie
	/// `primary`.
	pub fn name(&self) -> &str {
		match self {
			Self::Def(def) => def.name(),
			Self::Url(url) => url.rsplit('/').next().unwrap_or_default(),
		}
	}

	/// Serializes a def id bare and a url prefixed, ie `url:http://..`.
	#[cfg(feature = "serde")]
	fn to_prefixed_string(&self) -> alloc::string::String {
		match self {
			Self::Def(def) => def.as_str().into(),
			Self::Url(url) => format!("url:{}", url),
		}
	}

	/// Parses from a string produced by [`Self::to_prefixed_string`].
	#[cfg(feature = "serde")]
	fn from_prefixed_str(text: &str) -> Result<Self> {
		match text.strip_prefix("url:") {
			Some(rest) => Self::Url(SmolStr::from(rest)).xok(),
			None => DefId::parse(text)
				.map_err(|err| {
					bevyhow!(
						"a token key is a def id or `url:` prefixed: {err}"
					)
				})?
				.xmap(Self::Def)
				.xok(),
		}
	}
}

/// A type naming its own [`TokenKey`], its def id.
pub trait TypedTokenKey {
	fn token_key() -> TokenKey;
}
impl<T: TypePath> TypedTokenKey for T {
	/// Built from the def id once per type, since a cascade asks for the
	/// same keys on every lookup.
	fn token_key() -> TokenKey {
		TokenKey::cached(TypeId::of::<T>(), TypePathTable::of::<T>)
	}
}

impl TokenKey {
	/// The key of the type `type_id`, whose path is `table`. Every token is a
	/// type of its own, so this one body is what each shares.
	fn cached(type_id: TypeId, table: fn() -> TypePathTable) -> Self {
		static KEYS: LazyLock<RwLock<HashMap<TypeId, TokenKey>>> =
			LazyLock::new(default);
		if let Some(key) = KEYS
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(&type_id)
		{
			return key.clone();
		}
		let key = Self::Def(DefId::of_table(&table()));
		KEYS.write()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(type_id, key.clone());
		key
	}
}

impl core::fmt::Display for TokenKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.as_str().fmt(f)
	}
}

#[cfg(feature = "serde")]
impl serde::Serialize for TokenKey {
	fn serialize<S: serde::Serializer>(
		&self,
		ser: S,
	) -> core::result::Result<S::Ok, S::Error> {
		ser.serialize_str(&self.to_prefixed_string())
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for TokenKey {
	fn deserialize<D: serde::Deserializer<'de>>(
		des: D,
	) -> core::result::Result<Self, D::Error> {
		struct TokenKeyVisitor;
		impl<'de> serde::de::Visitor<'de> for TokenKeyVisitor {
			type Value = TokenKey;
			fn expecting(
				&self,
				f: &mut core::fmt::Formatter,
			) -> core::fmt::Result {
				write!(f, "a token key, a def id or `url:` prefixed")
			}
			fn visit_str<E: serde::de::Error>(
				self,
				v: &str,
			) -> core::result::Result<TokenKey, E> {
				TokenKey::from_prefixed_str(v).map_err(E::custom)
			}
		}
		des.deserialize_str(TokenKeyVisitor)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[derive(TypePath)]
	struct Foo;
	#[derive(TypePath)]
	struct Bar;

	/// Each type keeps its own key however often and in whatever order it is
	/// asked, though one cache serves every type.
	#[beet_core::test]
	fn key_per_type() {
		let foo = TokenKey::of::<Foo>();
		foo.xref()
			.xpect_eq(TokenKey::new(def_id!("org.beet.ui#foo")));
		TokenKey::of::<Bar>()
			.xpect_eq(TokenKey::new(def_id!("org.beet.ui#bar")));
		TokenKey::of::<Foo>().xpect_eq(foo);
	}
}
