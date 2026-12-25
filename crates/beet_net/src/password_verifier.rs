//! [`PasswordVerifier`]: what a person's password is kept as and checked by.
use crate::prelude::*;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use beet_core::prelude::*;

/// Keeps and checks the passwords of whoever a package signs in, never a
/// password itself: what is kept is Argon2id over it, then keyed with a
/// secret the package's rows never hold. A stolen database alone gives
/// nothing to guess against.
///
/// ```rust
/// # use beet_net::prelude::*;
/// # use beet_core::prelude::*;
/// let verifier = PasswordVerifier::new(PasswordKeys::generate().unwrap());
/// let kept = verifier.keep("correct horse battery").unwrap();
/// verifier
/// 	.check(&kept, "correct horse battery")
/// 	.unwrap()
/// 	.is_right()
/// 	.xpect_true();
/// verifier.check(&kept, "a guess").unwrap().is_right().xpect_false();
/// ```
///
/// Its key is replaced by putting another ahead of it
/// ([`PasswordKeys::rolled`]). A password kept under an older key still
/// checks, and [`PasswordCheck::Moved`] answers what to keep in its place,
/// the newest key only ever reaching a password as its person types it.
#[derive(Debug, Clone)]
pub struct PasswordVerifier {
	keys: PasswordKeys,
	cost: PasswordCost,
}

/// What a password is kept as, safe in a row: a salt of its own, the cost it
/// was made at and which key it is under, so each may change for the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptPassword {
	/// The id of the key it is under.
	key: SmolStr,
	cost: PasswordCost,
	salt: SmolStr,
	mac: SmolStr,
}

/// What Argon2id is run with, the least OWASP advises by default: 19 MiB and
/// two passes, about 20 ms natively and 30 ms as wasm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordCost {
	/// Memory, in KiB.
	pub memory: u32,
	/// Passes over it.
	pub passes: u32,
}

/// What checking a password found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordCheck {
	/// It is another.
	Wrong,
	/// It is the one kept.
	Right,
	/// It is the one kept, under a key or a cost since replaced: keep this in
	/// its place.
	Moved(KeptPassword),
}

impl PasswordCheck {
	/// Whether the password is the one kept.
	pub fn is_right(&self) -> bool { !matches!(self, Self::Wrong) }
}

impl Default for PasswordCost {
	fn default() -> Self {
		Self {
			memory: 19 * 1024,
			passes: 2,
		}
	}
}

impl PasswordVerifier {
	/// The longest password taken, so none is a way to make a server work.
	pub const MAX_LEN: usize = 256;
	/// The shortest, NIST's least for one a person chooses.
	pub const MIN_LEN: usize = 8;

	/// Keep passwords under the newest of `keys`.
	pub fn new(keys: PasswordKeys) -> Self {
		Self {
			keys,
			cost: default(),
		}
	}

	/// Keep each password from now on at `cost`.
	pub fn with_cost(mut self, cost: PasswordCost) -> Self {
		self.cost = cost;
		self
	}

	/// The verifier whose keys `stored` holds, made there where it holds
	/// none.
	pub async fn ensure(stored: &StoredSecret) -> Result<Self> {
		let value = stored
			.ensure(
				Some("what people's passwords are keyed with"),
				SecretRoll::manual(
					"put another key ahead of it: whoever's password is under \
					 the last moves as they next sign in",
				),
				async || Ok(PasswordKeys::generate()?.to_string().into()),
			)
			.await?;
		Self::new(value.expose().parse()?).xok()
	}

	/// What to keep of `password`, newly chosen.
	///
	/// ## Errors
	/// Errors, in words for whoever chose it, where it is too short or too
	/// long to keep.
	pub fn keep(&self, password: &str) -> Result<KeptPassword> {
		if password.chars().count() < Self::MIN_LEN {
			bevybail!("a password is at least {} characters", Self::MIN_LEN);
		}
		if password.len() > Self::MAX_LEN {
			bevybail!("a password is at most {} characters", Self::MAX_LEN);
		}
		self.keep_as(password, self.keys.newest())
	}

	fn keep_as(
		&self,
		password: &str,
		key: &PasswordKey,
	) -> Result<KeptPassword> {
		let salt = SecureRandom::new()?.bytes::<16>();
		KeptPassword {
			key: key.id(),
			cost: self.cost,
			salt: URL_SAFE_NO_PAD.encode(&salt).into(),
			mac: URL_SAFE_NO_PAD
				.encode(key.sign(&self.cost.hash(password, &salt)?))
				.into(),
		}
		.xok()
	}

	/// Whether `password` is the one `kept`.
	///
	/// ## Errors
	/// Errors where the key it is under is no longer held, which only a new
	/// password mends.
	pub fn check(
		&self,
		kept: &KeptPassword,
		password: &str,
	) -> Result<PasswordCheck> {
		if password.len() > Self::MAX_LEN {
			return Ok(PasswordCheck::Wrong);
		}
		let key = self.keys.get(&kept.key).ok_or_else(|| {
			bevyhow!(
				"a password is under the key `{}`, which is no longer held",
				kept.key
			)
		})?;
		let hash = kept
			.cost
			.hash(password, &URL_SAFE_NO_PAD.decode(kept.salt.as_str())?)?;
		let newest = self.keys.newest();
		match key.verify(&hash, &URL_SAFE_NO_PAD.decode(kept.mac.as_str())?) {
			false => PasswordCheck::Wrong,
			true if kept.key == newest.id() && kept.cost == self.cost => {
				PasswordCheck::Right
			}
			true => PasswordCheck::Moved(self.keep_as(password, newest)?),
		}
		.xok()
	}

	/// Take as long as a check does and refuse, for a name nobody has: how
	/// long an answer takes never says who has an account.
	pub fn refuse(&self, password: &str) -> Result<PasswordCheck> {
		let password = &password[..password.floor_char_boundary(Self::MAX_LEN)];
		self.cost.hash(password, &[0; 16])?;
		PasswordCheck::Wrong.xok()
	}
}

impl PasswordCost {
	fn hash(&self, password: &str, salt: &[u8]) -> Result<[u8; 32]> {
		let params =
			argon2::Params::new(self.memory, self.passes, 1, Some(32))
				.map_err(|err| bevyhow!("no such password cost: {err}"))?;
		let mut hash = [0; 32];
		argon2::Argon2::new(
			argon2::Algorithm::Argon2id,
			argon2::Version::V0x13,
			params,
		)
		.hash_password_into(password.as_bytes(), salt, &mut hash)
		.map_err(|err| bevyhow!("the password was not hashed: {err}"))?;
		hash.xok()
	}
}

/// The keys of a [`PasswordVerifier`], newest first, kept in a
/// [`SecretStore`] as each one's 32 bytes in hex, apart by spaces: one is made
/// as any secret is, `openssl rand -hex 32`, and replaced by writing another
/// ahead of it. [`Debug`] shows no key.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordKeys(Vec<PasswordKey>);

#[derive(Clone, PartialEq, Eq)]
struct PasswordKey([u8; 32]);

impl PasswordKey {
	/// What a row names it by, which says nothing of the key.
	fn id(&self) -> SmolStr {
		digest_ext::to_hex(&HmacSha256::sign(&self.0, b"password key id")[..6])
			.into()
	}
	fn sign(&self, hash: &[u8]) -> [u8; 32] { HmacSha256::sign(&self.0, hash) }
	fn verify(&self, hash: &[u8], mac: &[u8]) -> bool {
		HmacSha256::verify(&self.0, hash, mac)
	}
}

impl PasswordKeys {
	/// One new key.
	pub fn generate() -> Result<Self> { Self(Vec::new()).rolled() }

	/// These with a new one ahead of them.
	pub fn rolled(mut self) -> Result<Self> {
		self.0
			.insert(0, PasswordKey(SecureRandom::new()?.bytes()));
		self.xok()
	}

	fn newest(&self) -> &PasswordKey { &self.0[0] }

	fn get(&self, id: &str) -> Option<&PasswordKey> {
		self.0.iter().find(|key| key.id() == id)
	}
}

impl core::fmt::Debug for PasswordKeys {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_list()
			.entries(self.0.iter().map(PasswordKey::id))
			.finish()
	}
}

impl core::fmt::Display for PasswordKeys {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for (index, key) in self.0.iter().enumerate() {
			let gap = if index == 0 { "" } else { " " };
			write!(f, "{gap}{}", digest_ext::to_hex(&key.0))?;
		}
		Ok(())
	}
}

impl core::str::FromStr for PasswordKeys {
	type Err = BevyError;
	fn from_str(text: &str) -> Result<Self> {
		let keys = text
			.split_whitespace()
			.map(|key| {
				digest_ext::from_hex(key)
					.ok()?
					.try_into()
					.ok()
					.map(PasswordKey)
			})
			.collect::<Option<Vec<_>>>()
			.filter(|keys| !keys.is_empty())
			.ok_or_else(|| {
				bevyhow!(
					"the keys of a `PasswordVerifier` are each 32 random \
					 bytes in hex, ie `openssl rand -hex 32`, apart by \
					 spaces, the newest first"
				)
			})?;
		Self(keys).xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const PASSWORD: &str = "correct horse battery";

	fn keys() -> PasswordKeys { PasswordKeys::generate().unwrap() }

	/// Each is made by `openssl rand -hex 32`, and never shown.
	#[beet_core::test]
	fn reads_plain_keys() {
		let one = "0f".repeat(32);
		let held = format!("{}\n{one} ", "a1".repeat(32))
			.parse::<PasswordKeys>()
			.unwrap();
		held.to_string()
			.xpect_eq(format!("{} {one}", "a1".repeat(32)));
		format!("{held:?}").xnot().xpect_contains(&one);
		for none in ["", "0f0f", "one:short"] {
			none.parse::<PasswordKeys>().unwrap_err();
		}
	}

	/// One password twice is kept as two rows alike in nothing, and never
	/// checks under another's key.
	#[beet_core::test]
	fn keeps_nothing_to_guess_against() {
		let verifier = PasswordVerifier::new(keys());
		let kept = verifier.keep(PASSWORD).unwrap();
		verifier
			.keep(PASSWORD)
			.unwrap()
			.xpect_not_eq(kept.clone());
		verifier
			.check(&kept, PASSWORD)
			.unwrap()
			.xpect_eq(PasswordCheck::Right);
		verifier
			.check(&kept, "correct horse batterz")
			.unwrap()
			.xpect_eq(PasswordCheck::Wrong);
		PasswordVerifier::new(keys())
			.check(&kept, PASSWORD)
			.unwrap_err()
			.to_string()
			.xpect_contains("no longer held");
	}

	/// A key replaced is moved off as each person signs in.
	#[beet_core::test]
	fn moves_to_a_new_key() {
		let old = keys();
		let kept = PasswordVerifier::new(old.clone())
			.keep(PASSWORD)
			.unwrap();
		let rolled = old
			.rolled()
			.unwrap()
			.to_string()
			.parse::<PasswordKeys>()
			.unwrap();
		let verifier = PasswordVerifier::new(rolled);
		verifier
			.check(&kept, "a guess")
			.unwrap()
			.xpect_eq(PasswordCheck::Wrong);
		let PasswordCheck::Moved(moved) =
			verifier.check(&kept, PASSWORD).unwrap()
		else {
			panic!("the password stayed under the old key")
		};
		verifier
			.check(&moved, PASSWORD)
			.unwrap()
			.xpect_eq(PasswordCheck::Right);
	}

	/// One too short or too long is refused as it is chosen.
	#[beet_core::test]
	fn refuses_what_it_would_not_keep() {
		let verifier = PasswordVerifier::new(keys());
		verifier.keep("short").unwrap_err();
		verifier.keep(&"long".repeat(100)).unwrap_err();
		verifier
			.refuse(&"é".repeat(400))
			.unwrap()
			.xpect_eq(PasswordCheck::Wrong);
	}
}
