//! [`HostSecret`]: the one secret a host keeps apart from its rows.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use chacha20poly1305::KeyInit;
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::XNonce;
use chacha20poly1305::aead::Aead;
use chacha20poly1305::aead::Payload;

/// What a host seals its accounts' keys and signs its own tokens with: 32
/// random bytes kept in a [`SecretStore`], so a copy of its tables alone
/// signs nothing and opens nothing.
///
/// Each use derives a key of its own by [`HostSecretUse`], so what is made
/// for one never passes for another. [`Debug`] shows no bytes.
#[derive(Clone)]
pub struct HostSecret(Arc<[u8; 32]>);

/// What a key is derived from a [`HostSecret`] for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostSecretUse {
	/// Sealing an account's signing and encapsulation keys.
	AccountKey,
	/// Signing the access and refresh tokens of a sign in.
	SessionToken,
	/// Hashing an app password or a sign in code, each random and long.
	Password,
	/// The nonces a DPoP proof must carry.
	DpopNonce,
}

impl HostSecretUse {
	fn info(&self) -> &'static [u8] {
		match self {
			Self::AccountKey => b"beet pds account key",
			Self::SessionToken => b"beet pds session token",
			Self::Password => b"beet pds password",
			Self::DpopNonce => b"beet pds dpop nonce",
		}
	}
}

impl core::fmt::Debug for HostSecret {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("HostSecret").finish_non_exhaustive()
	}
}

impl HostSecret {
	/// The bytes of nonce ahead of what is sealed.
	const NONCE: usize = 24;

	/// A new secret.
	///
	/// ## Errors
	/// Errors where the platform has no entropy.
	pub fn generate() -> Result<Self> {
		Self(Arc::new(SecureRandom::new()?.bytes())).xok()
	}

	/// The secret `text` is, as [`to_text`](Self::to_text) wrote it.
	pub fn parse(text: &str) -> Result<Self> {
		let bytes = Es256Key::decode(text.trim())?;
		let Ok(bytes) = <[u8; 32]>::try_from(bytes.as_slice()) else {
			bevybail!(
				"a host's secret is 32 bytes in base64url and this is {}",
				bytes.len()
			);
		};
		Self(Arc::new(bytes)).xok()
	}

	/// The secret as its store keeps it.
	pub fn to_text(&self) -> String { Es256Key::encode(self.0.as_slice()) }

	/// The secret `stored` holds, made and kept there where it holds none.
	pub async fn ensure(
		store: &SecretStore,
		secret: &SecretRef,
	) -> Result<Self> {
		let (value, _) = store
			.ensure(
				secret,
				Some("what a PDS seals its accounts' keys with"),
				SecretRoll::manual(
					"never: every account's key is sealed with it, and lost \
					 none of them signs again",
				),
				async || Ok(Self::generate()?.to_text().into()),
			)
			.await?;
		Self::parse(value.expose())
	}

	/// The MAC of `message` for `purpose`.
	pub fn mac(&self, purpose: HostSecretUse, message: &[u8]) -> [u8; 32] {
		HmacSha256::sign(&self.derive(purpose), message)
	}

	/// Whether `mac` is [`mac`](Self::mac)'s, compared in constant time.
	pub fn verify(
		&self,
		purpose: HostSecretUse,
		message: &[u8],
		mac: &[u8],
	) -> bool {
		HmacSha256::verify(&self.derive(purpose), message, mac)
	}

	/// Seal `secret` for `purpose`, opened only naming the same `owner`.
	pub fn seal(
		&self,
		purpose: HostSecretUse,
		owner: &str,
		secret: &[u8],
	) -> Result<Vec<u8>> {
		let nonce = SecureRandom::new()?.bytes::<{ Self::NONCE }>();
		let sealed = self
			.cipher(purpose)
			.encrypt(XNonce::from_slice(&nonce), Payload {
				msg: secret,
				aad: owner.as_bytes(),
			})
			.map_err(|_| bevyhow!("could not seal a key of {owner}"))?;
		[nonce.as_slice(), &sealed].concat().xok()
	}

	/// Open what [`seal`](Self::seal) sealed for `purpose` and `owner`.
	///
	/// ## Errors
	/// Errors where another secret sealed it, or it is another owner's.
	pub fn open(
		&self,
		purpose: HostSecretUse,
		owner: &str,
		sealed: &[u8],
	) -> Result<Vec<u8>> {
		let refusal = || {
			bevyhow!(
				"a key of {owner} was sealed by another secret than this \
				 host's"
			)
		};
		let Some((nonce, sealed)) = sealed.split_at_checked(Self::NONCE) else {
			return Err(refusal());
		};
		self.cipher(purpose)
			.decrypt(XNonce::from_slice(nonce), Payload {
				msg: sealed,
				aad: owner.as_bytes(),
			})
			.map_err(|_| refusal())
	}

	fn cipher(&self, purpose: HostSecretUse) -> XChaCha20Poly1305 {
		XChaCha20Poly1305::new((&self.derive(purpose)).into())
	}

	fn derive(&self, purpose: HostSecretUse) -> [u8; 32] {
		let mut key = [0u8; 32];
		hkdf::Hkdf::<sha2::Sha256>::new(None, self.0.as_slice())
			.expand(purpose.info(), &mut key)
			.unwrap_or_else(|_| unreachable!("HKDF expands to 32 bytes"));
		key
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// What one secret, use and owner seal, no other opens.
	#[beet_core::test]
	fn opens_only_its_own() {
		let secret = HostSecret::generate().unwrap();
		let kept = HostSecret::parse(&secret.to_text()).unwrap();
		let sealed = secret
			.seal(HostSecretUse::AccountKey, "ada", b"key")
			.unwrap();
		kept.open(HostSecretUse::AccountKey, "ada", &sealed)
			.unwrap()
			.xpect_eq(b"key".to_vec());
		for (secret, purpose, owner) in [
			(&kept, HostSecretUse::AccountKey, "bob"),
			(&kept, HostSecretUse::Password, "ada"),
			(
				&HostSecret::generate().unwrap(),
				HostSecretUse::AccountKey,
				"ada",
			),
		] {
			secret
				.open(purpose, owner, &sealed)
				.unwrap_err()
				.to_string()
				.xpect_contains("sealed by another secret");
		}
	}

	/// The first process to start makes the secret, every other reads it.
	#[beet_core::test]
	async fn makes_one_once() {
		let store = SecretStore::new(MemorySecretStore::default());
		let secret = SecretRef::new_static("PDS_SECRET");
		let made = HostSecret::ensure(&store, &secret).await.unwrap();
		HostSecret::ensure(&store, &secret)
			.await
			.unwrap()
			.to_text()
			.xpect_eq(made.to_text());
	}
}
