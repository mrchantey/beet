//! A secret's value, which says when it is read.

use crate::prelude::*;
use core::fmt;

/// A secret's value as the seam answers it: an opened record's, and every
/// read of a [`SecretStore`] or a [`StoredSecret`]. Its [`Debug`] redacts,
/// and it has no `Display`, `Serialize`, `Deserialize`, `Reflect` or
/// `Deref`, so a value is never printed, stored or sent by accident. The one
/// door is [`expose`](Self::expose), so every read of a value is greppable.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// let value = SecretValue::new("hunter2");
/// format!("{value:?}").xpect_eq("SecretValue(<redacted>)");
/// value.expose().xpect_eq("hunter2");
/// ```
///
/// No path prints it:
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// let value = SecretValue::new("hunter2");
/// let _ = format!("{value}");
/// ```
///
/// Nor serializes it:
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// fn serializes(_: impl serde::Serialize) {}
/// serializes(SecretValue::new("hunter2"));
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(SmolStr);

impl SecretValue {
	/// Unambiguous alphanumerics: no `0`/`O` or `1`/`l`, since a generated
	/// value is read aloud and typed by hand during an incident, and
	/// nothing else, since these values land in shell environment files,
	/// connection strings and a JSON config spliced together on a booting
	/// box: restraint in the alphabet is far cheaper than correct escaping
	/// in every one of those places, and it costs only length to make up
	/// the entropy.
	pub const ALPHABET: &'static [u8] =
		b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

	/// 32 characters of [`ALPHABET`](Self::ALPHABET) is ~185 bits, which is
	/// more than the 128 anything here needs and still fits on one line.
	pub const GENERATED_LENGTH: usize = 32;

	/// Below this a generated value is not worth generating.
	pub const MIN_GENERATED_LENGTH: usize = 16;

	/// Wrap `value`, ie a provider's answer.
	pub fn new(value: impl Into<SmolStr>) -> Self { Self(value.into()) }

	/// A generated value of `length` characters of
	/// [`ALPHABET`](Self::ALPHABET), drawn from the platform entropy source:
	/// how every minted credential and every `set --generate` value is
	/// born. Errors, naming `label`, on a length not worth generating.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let value = SecretValue::generate("db-password", SecretValue::GENERATED_LENGTH).unwrap();
	/// value.expose().len().xpect_eq(32);
	/// value
	/// 	.expose()
	/// 	.bytes()
	/// 	.all(|byte| SecretValue::ALPHABET.contains(&byte))
	/// 	.xpect_true();
	/// SecretValue::generate("db-password", 8).unwrap_err();
	/// ```
	#[cfg(feature = "rand")]
	pub fn generate(label: &str, length: usize) -> Result<Self> {
		if length < Self::MIN_GENERATED_LENGTH {
			bevybail!(
				"secret `{label}` is {length} characters: too short to be worth \
				generating (at least {})",
				Self::MIN_GENERATED_LENGTH
			);
		}
		let mut random = SecureRandom::new()?;
		(0..length)
			.map(|_| {
				Self::ALPHABET[random.random_range(0..Self::ALPHABET.len())]
					as char
			})
			.collect::<alloc::string::String>()
			.xmap(Self::new)
			.xok()
	}

	/// The value itself, for the caller that must use it: setting the
	/// environment, typing it into a field, sealing or exporting it.
	pub fn expose(&self) -> &str { &self.0 }
}

impl fmt::Debug for SecretValue {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("SecretValue(<redacted>)")
	}
}

impl From<&str> for SecretValue {
	fn from(value: &str) -> Self { Self::new(value) }
}

impl From<String> for SecretValue {
	fn from(value: String) -> Self { Self::new(value) }
}

impl From<SmolStr> for SecretValue {
	fn from(value: SmolStr) -> Self { Self::new(value) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The alphabet is the whole reason a value is generated here rather than
	/// taken from `openssl rand -base64`: a `/` or a `+` in a password that
	/// gets spliced into a DSN or a shell env file is a bug in a different
	/// file. Two calls must not agree, or the entropy source is not one, and
	/// a length that would not survive being guessed is an error rather than
	/// a weak value nobody notices.
	#[cfg(feature = "rand")]
	#[crate::test]
	fn generates_alphanumerics() {
		let value =
			SecretValue::generate("db-password", SecretValue::GENERATED_LENGTH)
				.unwrap();
		value.expose().len().xpect_eq(SecretValue::GENERATED_LENGTH);
		value
			.expose()
			.chars()
			.all(|char| char.is_ascii_alphanumeric())
			.xpect_true();
		(value
			!= SecretValue::generate(
				"db-password",
				SecretValue::GENERATED_LENGTH,
			)
			.unwrap())
		.xpect_true();
		SecretValue::generate("db-password", 8)
			.unwrap_err()
			.to_string()
			.xpect_contains("too short");
	}
}
