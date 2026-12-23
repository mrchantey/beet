/// [`FromStr`](core::str::FromStr) through the type's `parse`, and serde as
/// its [`Display`](core::fmt::Display) string read back the same way.
macro_rules! string_serde {
	($($ty:ty),*) => {$(
		impl core::str::FromStr for $ty {
			type Err = BevyError;
			fn from_str(text: &str) -> Result<Self> { Self::parse(text) }
		}

		#[cfg(feature = "serde")]
		impl serde::Serialize for $ty {
			fn serialize<S: serde::Serializer>(
				&self,
				serializer: S,
			) -> core::result::Result<S::Ok, S::Error> {
				serializer.collect_str(self)
			}
		}

		#[cfg(feature = "serde")]
		impl<'de> serde::Deserialize<'de> for $ty {
			fn deserialize<D: serde::Deserializer<'de>>(
				deserializer: D,
			) -> core::result::Result<Self, D::Error> {
				let text = <alloc::borrow::Cow<str>>::deserialize(deserializer)?;
				Self::parse(&text).map_err(serde::de::Error::custom)
			}
		}
	)*};
}
pub(crate) use string_serde;
