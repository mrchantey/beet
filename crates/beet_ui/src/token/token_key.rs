use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;
use bevy::platform::sync::PoisonError;
use core::any::TypeId;

/// Identifies a token instance.
///
/// Serializes as a single string with a prefix for disambiguation:
/// - `rust:io.crates/bevy_color/color/Color`
/// - `url:http://example.com/color`
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
pub enum TokenKey {
	/// A Rust module path with `io.crates/` prefix and `/` delimiters,
	/// ie `io.crates/beet_ui/style/material/colors/Primary`.
	RustType(SmolStr),
	/// A URL identifier, ie `http://example.com/color`.
	Url(SmolStr),
}

impl Default for TokenKey {
	fn default() -> Self { Self::RustType(SmolStr::default()) }
}

impl TokenKey {
	pub fn new(path: impl Into<SmolStr>) -> Self { Self::RustType(path.into()) }

	pub fn assert_eq(&self, expected: &TokenKey) -> Result<&Self> {
		if self == expected {
			self.xok()
		} else {
			bevybail!(
				"Token Key Mismatch\nExpected: `{expected}`\nReceived: `{self}`"
			)
		}
	}

	/// Converts a Rust module path (with `::` delimiters) to a [`TokenKey::RustType`].
	pub fn from_module_path(val: &str) -> Self {
		let val = "io.crates/".xtend(val.replace("::", "/"));
		Self::RustType(val.into())
	}

	pub fn of<T: TypedTokenKey>() -> Self { T::token_key() }

	/// Returns the inner string value without any prefix.
	pub fn as_str(&self) -> &str {
		match self {
			Self::RustType(s) | Self::Url(s) => s.as_str(),
		}
	}

	/// Serializes with a prefix, ie `rust:io.crates/...`.
	#[cfg(feature = "serde")]
	fn to_prefixed_string(&self) -> alloc::string::String {
		match self {
			Self::RustType(s) => format!("rust:{}", s),
			Self::Url(s) => format!("url:{}", s),
		}
	}

	/// Parses from a prefixed string produced by [`Self::to_prefixed_string`].
	#[cfg(feature = "serde")]
	fn from_prefixed_str(s: &str) -> Result<Self> {
		if let Some(rest) = s.strip_prefix("rust:") {
			Ok(Self::RustType(SmolStr::from(rest)))
		} else if let Some(rest) = s.strip_prefix("url:") {
			Ok(Self::Url(SmolStr::from(rest)))
		} else {
			bevybail!(
				"Invalid TokenKey format, expected prefix (rust:, url:): {:?}",
				s
			)
		}
	}
}

/// A type naming its own [`TokenKey`], its module path.
pub trait TypedTokenKey {
	fn token_key() -> TokenKey;
}
impl<T: TypePath> TypedTokenKey for T {
	/// Built from the type path once per type, since a cascade asks for the
	/// same keys on every lookup.
	fn token_key() -> TokenKey {
		static KEYS: LazyLock<RwLock<HashMap<TypeId, TokenKey>>> =
			LazyLock::new(default);
		let type_id = TypeId::of::<T>();
		if let Some(key) = KEYS
			.read()
			.unwrap_or_else(PoisonError::into_inner)
			.get(&type_id)
		{
			return key.clone();
		}
		let key = TokenKey::from_module_path(T::type_path());
		KEYS.write()
			.unwrap_or_else(PoisonError::into_inner)
			.insert(type_id, key.clone());
		key
	}
}

impl From<TokenKey> for FieldPath {
	fn from(token_path: TokenKey) -> Self {
		FieldPath::new(token_path.to_string().split('/'))
	}
}

impl core::fmt::Display for TokenKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::RustType(s) | Self::Url(s) => s.fmt(f),
		}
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
				write!(f, "a token key string with prefix (rust:, url:)")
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
		foo.xref().xpect_eq(TokenKey::new(
			"io.crates/beet_ui/token/token_key/tests/Foo",
		));
		TokenKey::of::<Bar>().xpect_eq(TokenKey::new(
			"io.crates/beet_ui/token/token_key/tests/Bar",
		));
		TokenKey::of::<Foo>().xpect_eq(foo);
	}
}
