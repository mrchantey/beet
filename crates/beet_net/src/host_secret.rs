//! [`HostSecret`]: the one secret a host keeps apart from its rows.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use chacha20poly1305::KeyInit;
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::XNonce;
use chacha20poly1305::aead::Aead;
use chacha20poly1305::aead::Payload;

/// What a host, a PDS or a package's runtime, seals the secrets of its
/// accounts and signs its own tokens with: 32 random bytes kept in a
/// [`SecretStore`], so a copy of its tables alone signs nothing and opens
/// nothing.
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
	/// Sealing the address a person is written to at, and finding their
	/// account by it.
	Email,
	/// Naming who something was tried on.
	Tries,
	/// Sealing what a browser holds of someone another host keeps.
	Visitor,
	/// Hashing the token a group moving away is pulled with.
	ExportToken,
	/// Sealing what a runtime holds to act for an account by, ie a vendor's
	/// token ([`PartitionSecretStore`]).
	AccountSecret,
	/// The key a runtime proves itself with to its accounts' PDSes
	/// ([`HostSecret::client_key`]).
	ClientKey,
	/// Sealing what a consent hands back.
	Consent,
}

impl HostSecretUse {
	fn info(&self) -> &'static [u8] {
		match self {
			Self::AccountKey => b"beet pds account key",
			Self::SessionToken => b"beet pds session token",
			Self::Password => b"beet pds password",
			Self::DpopNonce => b"beet pds dpop nonce",
			Self::Email => b"beet pds email",
			Self::Tries => b"beet pds tries",
			Self::Visitor => b"beet pds visitor",
			Self::ExportToken => b"beet pds export token",
			Self::AccountSecret => b"beet runtime account secret",
			Self::ClientKey => b"beet runtime client key",
			Self::Consent => b"beet runtime consent",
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

	/// The secret `text` is, as [`to_text`](Self::to_text) wrote it or as
	/// `openssl rand -hex 32` does.
	pub fn parse(text: &str) -> Result<Self> {
		Self(Arc::new(Self::bytes(text)?)).xok()
	}

	/// The 32 bytes `text` spells in hex or base64url.
	pub(super) fn bytes(text: &str) -> Result<[u8; 32]> {
		let text = text.trim();
		match text.len() {
			64 => digest_ext::from_hex(text).ok(),
			_ => Es256Key::decode(text).ok(),
		}
		.and_then(|bytes| bytes.try_into().ok())
		.ok_or_else(|| {
			bevyhow!(
				"the secret of a host is 32 random bytes in hex or base64url, ie \
				 `openssl rand -hex 32`"
			)
		})
	}

	/// The secret as its store keeps it.
	pub fn to_text(&self) -> String { Es256Key::encode(self.0.as_slice()) }

	/// The secret `stored` holds, made and kept there where it holds none.
	pub async fn ensure(stored: &StoredSecret) -> Result<Self> {
		let value = stored
			.ensure(
				Some("what a host seals its accounts' secrets with"),
				SecretRoll::manual(
					"never: every account's secrets are sealed with it, and \
					 lost none of them opens again",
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

	/// The key a host signs with as a client of other servers, the same as
	/// long as this secret is.
	pub fn client_key(&self) -> Result<Es256Key> {
		// one of 2^32 is no key, the next then taken
		(0..u8::MAX)
			.find_map(|round| {
				let bytes = self.mac(HostSecretUse::ClientKey, &[round]);
				Es256Key::from_secret(&Es256Key::encode(&bytes)).ok()
			})
			.ok_or_else(|| bevyhow!("this secret makes no client key"))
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
			.encrypt(&XNonce::from(nonce), Payload {
				msg: secret,
				aad: owner.as_bytes(),
			})
			.map_err(|_| bevyhow!("could not seal a secret of {owner}"))?;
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
				"a secret of {owner} was sealed by another host's secret than \
				 this one's"
			)
		};
		let Some((nonce, sealed)) = sealed.split_first_chunk::<{ Self::NONCE }>()
		else {
			return Err(refusal());
		};
		self.cipher(purpose)
			.decrypt(&XNonce::from(*nonce), Payload {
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
		HostSecret::parse(&format!("{}\n", digest_ext::to_hex(&*secret.0)))
			.unwrap()
			.to_text()
			.xpect_eq(secret.to_text());
		HostSecret::parse("correct horse")
			.unwrap_err()
			.to_string()
			.xpect_contains("openssl rand -hex 32");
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
				.xpect_contains("sealed by another host's secret");
		}
	}

	/// The first process to start makes the secret, every other reads it.
	#[beet_core::test]
	async fn makes_one_once() {
		let stored = StoredSecret::new(
			SecretStore::new(MemorySecretStore::default()),
			SecretRef::new_static("PDS_SECRET"),
		);
		let made = HostSecret::ensure(&stored).await.unwrap();
		HostSecret::ensure(&stored)
			.await
			.unwrap()
			.to_text()
			.xpect_eq(made.to_text());
	}
}
