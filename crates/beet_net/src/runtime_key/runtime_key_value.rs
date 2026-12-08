//! [`RuntimeKeyValue`]: a runtime key's ring as its store holds it, and the
//! keys derived from it.
use beet_core::prelude::*;
use core::fmt;

/// A runtime key's ring as its store holds it: at most two values, newest
/// first, the newest marked pending until a deploy has delivered it to every
/// runtime. Its text is the values space separated, a pending one led by a
/// `+` (neither in [`SecretValue::ALPHABET`]), ie `+new old`. The deploy and
/// the roll verb change a ring through it, and a [`RuntimeKeyring`] reads
/// one into the keys it signs and verifies with.
///
/// A roll is three steps, so no runtime is cut off between them:
/// [`push_pending`](Self::push_pending) (the roll verb), then
/// [`deliver`](Self::deliver) (a deploy hands both keys to every runtime),
/// then [`settle`](Self::settle) (the next deploy drops the older).
///
/// [`Debug`] prints the key ids, never a value.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let ring = RuntimeKeyValue::mint("runtime-key").unwrap();
/// let first = ring.key_ids();
/// // a roll pushes a pending key in front, which nothing signs with
/// let rolled = ring.push_pending("runtime-key").unwrap();
/// rolled.key_ids().len().xpect_eq(2);
/// rolled.signing().id().xpect_eq(first[0].as_str());
/// // a deploy delivers it, and the next settles to it
/// let settled = rolled.deliver().settle();
/// settled.key_ids().len().xpect_eq(1);
/// (settled.key_ids() != first).xpect_true();
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeKeyValue {
	/// Newest first, never empty, at most [`MAX`](Self::MAX).
	values: Vec<SecretValue>,
	/// Whether the newest is yet to be delivered.
	pending: bool,
}

impl fmt::Debug for RuntimeKeyValue {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("RuntimeKeyValue")
			.field("keys", &self.key_ids())
			.field("pending", &self.pending)
			.finish()
	}
}

impl RuntimeKeyValue {
	/// The most keys a ring holds: the one every runtime signs with and the
	/// one a roll is replacing.
	pub const MAX: usize = 2;
	/// The mark leading a pending value.
	const PENDING: char = '+';

	/// A ring of one fresh, delivered key: what a first deploy mints, and a
	/// local launch with no record.
	///
	/// ## Errors
	/// Errors when the platform has no entropy source.
	pub fn mint(label: &str) -> Result<Self> {
		Self {
			values: vec![Self::generate(label)?],
			pending: false,
		}
		.xok()
	}

	/// The ring `value` holds, refused naming `label` and never the value
	/// when it is not one to three space separated keys of which at most the
	/// newest is marked.
	///
	/// ## Errors
	/// Errors when `value` is empty, holds more than [`MAX`](Self::MAX) keys,
	/// marks any key but the newest, or holds a key outside
	/// [`SecretValue::ALPHABET`].
	pub fn parse(label: &str, value: &SecretValue) -> Result<Self> {
		let refuse = |why: &str| {
			bevyhow!(
				"the runtime key `{label}` is malformed ({why}): it holds one \
				 or two keys, newest first, space separated, the newest \
				 optionally led by `+`; `secrets/revoke` deletes it and the \
				 next deploy mints a fresh one"
			)
		};
		let words = value.expose().split(' ').collect::<Vec<_>>();
		if words.iter().any(|word| word.is_empty()) {
			return Err(refuse("an empty key"));
		}
		if words.len() > Self::MAX {
			return Err(refuse(&format!("{} keys", words.len())));
		}
		let pending = words[0].starts_with(Self::PENDING);
		let values = words
			.iter()
			.enumerate()
			.map(|(index, word)| {
				let word = match index == 0 {
					true => word.trim_start_matches(Self::PENDING),
					false => word,
				};
				match !word.is_empty()
					&& word
						.bytes()
						.all(|byte| SecretValue::ALPHABET.contains(&byte))
				{
					true => SecretValue::new(word).xok(),
					false => {
						Err(refuse(&format!("key {} is not one", index + 1)))
					}
				}
			})
			.collect::<Result<Vec<_>>>()?;
		Self { values, pending }.xok()
	}

	/// The text the store holds, see [`RuntimeKeyValue`].
	pub fn to_value(&self) -> SecretValue {
		self.values
			.iter()
			.enumerate()
			.map(|(index, value)| match index == 0 && self.pending {
				true => format!("{}{}", Self::PENDING, value.expose()),
				false => value.expose().to_string(),
			})
			.collect::<Vec<_>>()
			.join(" ")
			.xmap(SecretValue::from)
	}

	/// Whether the newest key is yet to be delivered.
	pub fn is_pending(&self) -> bool { self.pending }

	/// Every key's id, newest first: what a log names a ring by.
	pub fn key_ids(&self) -> Vec<SmolStr> {
		self.derive().into_iter().map(|key| key.id).collect()
	}

	/// A fresh pending key in front of the newest delivered one, which
	/// nothing signs with until a deploy has [`deliver`](Self::deliver)ed
	/// it. An older delivered key is dropped, since every runtime has
	/// signed with the newest since the deploy that delivered it.
	///
	/// ## Errors
	/// Errors while a pending key is already there, so a second roll waits
	/// for the deploy delivering the first.
	pub fn push_pending(&self, label: &str) -> Result<Self> {
		if self.pending {
			bevybail!(
				"the runtime key `{label}` already holds a pending key: deploy \
				 the stack to deliver it before rolling again"
			);
		}
		Self {
			values: vec![Self::generate(label)?, self.values[0].clone()],
			pending: true,
		}
		.xok()
	}

	/// The pending key delivered, both kept: the ring a deploy hands every
	/// runtime, so each signs with the new key and accepts either.
	pub fn deliver(&self) -> Self {
		Self {
			values: self.values.clone(),
			pending: false,
		}
	}

	/// The newest delivered key alone, the older dropped: the ring once
	/// every runtime holds the newest. A pending ring is unchanged, since its
	/// older key is the only one every runtime holds.
	pub fn settle(&self) -> Self {
		match self.pending {
			true => self.clone(),
			false => Self {
				values: vec![self.values[0].clone()],
				pending: false,
			},
		}
	}

	/// The key a signer signs with: the newest delivered one.
	pub fn signing(&self) -> DerivedKey {
		let index = match self.pending {
			true => 1,
			false => 0,
		};
		DerivedKey::derive(&self.values[index])
	}

	/// Every key's derivation, newest first: what a verifier accepts.
	pub(super) fn derive(&self) -> Vec<DerivedKey> {
		self.values.iter().map(DerivedKey::derive).collect()
	}

	fn generate(label: &str) -> Result<SecretValue> {
		SecretValue::generate(label, SecretValue::GENERATED_LENGTH)
	}
}

/// One key of a ring as a runtime uses it: the MAC key and its id, both
/// HKDF-SHA256 expansions of the stored value, so the stored text is never
/// the key and the id reveals nothing of either. [`Debug`] prints the id
/// alone, and the MAC key never leaves this crate.
#[derive(Clone, PartialEq, Eq)]
pub struct DerivedKey {
	id: SmolStr,
	mac: [u8; 32],
}

impl fmt::Debug for DerivedKey {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("DerivedKey").field(&self.id).finish()
	}
}

impl DerivedKey {
	/// The HKDF info the MAC key expands under.
	const MAC_INFO: &'static [u8] = b"beet-runtime-key/v1";
	/// The HKDF info the id expands under.
	const ID_INFO: &'static [u8] = b"beet-runtime-key/v1/id";

	fn derive(value: &SecretValue) -> Self {
		let hkdf =
			hkdf::Hkdf::<sha2::Sha256>::new(None, value.expose().as_bytes());
		let mut mac = [0u8; 32];
		hkdf.expand(Self::MAC_INFO, &mut mac)
			.unwrap_or_else(|_| unreachable!("HKDF expands to 32 bytes"));
		let mut id = [0u8; 8];
		hkdf.expand(Self::ID_INFO, &mut id)
			.unwrap_or_else(|_| unreachable!("HKDF expands to 8 bytes"));
		Self {
			id: digest_ext::to_hex(&id).into(),
			mac,
		}
	}

	/// The key's id, the `keyid` a signature names it by: sixteen hex
	/// digits.
	pub fn id(&self) -> &str { &self.id }

	/// The MAC key, for the signature code alone.
	#[allow(dead_code, reason = "signing and verifying land beside it")]
	pub(crate) fn mac(&self) -> &[u8; 32] { &self.mac }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn parse(text: &str) -> Result<RuntimeKeyValue> {
		RuntimeKeyValue::parse("runtime-key", &SecretValue::new(text))
	}

	const ONE: &str = "abcdefghijkmnopqrstuvwxyzABCDEFG";
	const TWO: &str = "HJKLMNPQRSTUVWXYZ23456789abcdefg";

	#[beet_core::test]
	fn round_trips_its_text() {
		for text in [
			ONE.to_string(),
			format!("{ONE} {TWO}"),
			format!("+{ONE} {TWO}"),
		] {
			parse(&text)
				.unwrap()
				.to_value()
				.expose()
				.xpect_eq(text.as_str());
		}
		parse(&format!("+{ONE} {TWO}"))
			.unwrap()
			.is_pending()
			.xpect_true();
	}

	/// A malformed ring is refused naming the label and the shape, and
	/// never the value.
	#[beet_core::test]
	fn refuses_a_malformed_ring() {
		for text in [
			format!("{ONE} {TWO} {ONE}"),
			String::new(),
			format!("{ONE}  {TWO}"),
			format!("{ONE} +{TWO}"),
			"not/alphabet".to_string(),
		] {
			parse(&text)
				.unwrap_err()
				.to_string()
				.xpect_contains("`runtime-key` is malformed")
				.xnot()
				.xpect_contains(ONE)
				.xnot()
				.xpect_contains(TWO);
		}
	}

	/// The id and the MAC key are stable expansions of the value, neither
	/// the value itself.
	#[beet_core::test]
	fn derives_stable_ids() {
		let ring = parse(&format!("{ONE} {TWO}")).unwrap();
		let keys = ring.derive();
		keys.len().xpect_eq(2);
		keys[0].id().len().xpect_eq(16);
		(keys[0].id() != keys[1].id()).xpect_true();
		ring.key_ids()
			.xpect_eq(parse(&format!("{ONE} {TWO}")).unwrap().key_ids());
		(keys[0].mac().as_slice() != ONE.as_bytes()).xpect_true();
		format!("{ring:?}")
			.xpect_contains(keys[0].id())
			.xnot()
			.xpect_contains(ONE);
	}

	/// A signer never signs with a pending key, a second roll waits for a
	/// deploy, and settling drops the older.
	#[beet_core::test]
	fn rolls_without_cutting_anyone_off() {
		let ring = parse(ONE).unwrap();
		let rolled = ring.push_pending("runtime-key").unwrap();
		rolled.signing().xpect_eq(ring.signing());
		rolled
			.push_pending("runtime-key")
			.unwrap_err()
			.to_string()
			.xpect_contains("deploy the stack");
		rolled.settle().xpect_eq(rolled.clone());
		let delivered = rolled.deliver();
		(delivered.signing() != ring.signing()).xpect_true();
		delivered.key_ids().len().xpect_eq(2);
		let settled = delivered.settle();
		settled
			.key_ids()
			.xpect_eq(vec![delivered.key_ids()[0].clone()]);
		// a roll after delivery drops the oldest
		let again = delivered.push_pending("runtime-key").unwrap();
		again.key_ids()[1].xpect_eq(delivered.key_ids()[0].clone());
	}
}
