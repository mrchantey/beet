//! [`DpopKey`]: the key a DPoP-bound session signs its proofs with.
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
use send_wrapper::SendWrapper;

/// The key every token of a session is bound to, one of two kinds:
///
/// - **carried**, an [`Es256Key`] whose private scalar is written in the
///   session beside its tokens, wherever a session is a secret a store seals.
/// - **held**, a `WebSigningKey` of the browser's own, which a script of the
///   page may ask to sign and never read out, so a session copied out of a
///   browser signs nothing. Kept in IndexedDB, the session naming it by its
///   public half.
///
/// A browser holds the key where it can, else, ie with no Web Crypto, it
/// carries one.
#[derive(Debug, Clone)]
pub enum DpopKey {
	/// Its private scalar written in the session.
	Carried(Es256Key),
	/// The browser's own, never read out.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	Held(SendWrapper<WebSigningKey>),
}

impl From<Es256Key> for DpopKey {
	fn from(key: Es256Key) -> Self { Self::Carried(key) }
}

/// A [`DpopKey`] as its session writes it: a carried key's private scalar, or
/// a held key's public coordinates, by which [`open`](Self::open) finds it.
///
/// [`Debug`] names the kind, never a scalar.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeptDpopKey {
	/// The private scalar, base64url.
	Carried(SmolStr),
	/// The public coordinates, base64url, of a key this browser holds.
	Held {
		/// The first coordinate.
		x: SmolStr,
		/// The second.
		y: SmolStr,
	},
}

impl core::fmt::Debug for KeptDpopKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Carried(_) => f.write_str("Carried(..)"),
			Self::Held { .. } => f.write_str("Held(..)"),
		}
	}
}

impl DpopKey {
	/// The IndexedDB database a browser holds its keys in, each at its
	/// thumbprint.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	const DB_NAME: &'static str = "beet:dpop-keys";

	/// A fresh key, held where this is a browser that can hold one.
	///
	/// ## Errors
	/// Errors where there is no randomness to draw one from.
	pub async fn generate() -> Result<Self> {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if js_runtime::environment().is_browser() {
			match SendWrapper::new(Self::hold()).await {
				Ok(key) => return Ok(key),
				Err(err) => warn!(
					"this browser holds no signing key ({err}), so the \
					 session carries its own"
				),
			}
		}
		Es256Key::generate().map(Self::Carried)
	}

	/// A fresh key of the browser's, kept in IndexedDB at once, so one it
	/// will not keep is known before a session is bound to it.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	async fn hold() -> Result<Self> {
		let key = WebSigningKey::generate().await?;
		let private_key = key.private_key().clone();
		let held = Self::Held(SendWrapper::new(key));
		IndexedDbStore::write_js(
			Self::DB_NAME,
			&held.thumbprint(),
			Some(&private_key),
		)
		.await?;
		held.xok()
	}

	/// The public key as a JWK.
	pub fn public_jwk(&self) -> Value {
		match self {
			Self::Carried(key) => key.public_jwk(),
			#[cfg(all(target_arch = "wasm32", feature = "std"))]
			Self::Held(key) => {
				let (x, y) = key.point()[1..].split_at(32);
				Es256Key::jwk_of(&Es256Key::encode(x), &Es256Key::encode(y))
			}
		}
	}

	/// The public key's JWK thumbprint, a DPoP binding's `jkt`.
	pub fn thumbprint(&self) -> SmolStr {
		Es256Key::thumbprint_of(&self.public_jwk())
	}

	/// The compact JWS of `claims` under `header`, see
	/// [`Es256Key::sign_jwt`].
	pub async fn sign_jwt(
		&self,
		header: &Value,
		claims: &Value,
	) -> Result<String> {
		match self {
			Self::Carried(key) => key.sign_jwt(header, claims),
			#[cfg(all(target_arch = "wasm32", feature = "std"))]
			Self::Held(key) => {
				let input = Es256Key::signing_input(header, claims)?;
				let signature =
					SendWrapper::new(key.sign(input.as_bytes())).await?;
				format!(
					"{input}.{}",
					Es256Key::encode(&Es256Key::low_s(&signature)?)
				)
				.xok()
			}
		}
	}

	/// The key as its session writes it.
	pub fn kept(&self) -> KeptDpopKey {
		match self {
			Self::Carried(key) => KeptDpopKey::Carried(key.secret()),
			#[cfg(all(target_arch = "wasm32", feature = "std"))]
			Self::Held(_) => {
				let jwk = self.public_jwk();
				let coordinate =
					|name: &str| jwk[name].as_str().unwrap_or_default().into();
				KeptDpopKey::Held {
					x: coordinate("x"),
					y: coordinate("y"),
				}
			}
		}
	}
}

impl KeptDpopKey {
	/// The key itself.
	///
	/// ## Errors
	/// Errors where a carried key is none, or a held one is not in this
	/// browser, ie its storage was cleared.
	pub async fn open(&self) -> Result<DpopKey> {
		match self {
			Self::Carried(secret) => {
				Es256Key::from_secret(secret).map(DpopKey::Carried)
			}
			#[cfg(all(target_arch = "wasm32", feature = "std"))]
			Self::Held { x, y } => {
				let point = [Es256Key::decode(x)?, Es256Key::decode(y)?]
					.concat()
					.xmap(|coordinates| [&[4], coordinates.as_slice()].concat())
					.try_into()
					.map_err(|_| bevyhow!("not a P-256 public key"))?;
				let thumbprint =
					Es256Key::thumbprint_of(&Es256Key::jwk_of(x, y));
				SendWrapper::new(async move {
					let private_key =
						IndexedDbStore::read_js(DpopKey::DB_NAME, &thumbprint)
							.await?
							.ok_or_else(|| {
								bevyhow!(
									"this browser no longer holds the \
									 session's signing key, sign in again"
								)
							})?;
					WebSigningKey::from_parts(private_key, point)?
						.xmap(SendWrapper::new)
						.xmap(DpopKey::Held)
						.xok()
				})
				.await
			}
			#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
			Self::Held { .. } => bevybail!(
				"the session's signing key is held by the browser it was \
				 signed in from, and signs nowhere else"
			),
		}
	}

	/// Let go of a key this browser holds, its session over; a carried key
	/// goes with the session it is written in.
	pub async fn forget(&self) -> Result {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if let Self::Held { x, y } = self {
			let thumbprint = Es256Key::thumbprint_of(&Es256Key::jwk_of(x, y));
			SendWrapper::new(IndexedDbStore::write_js(
				DpopKey::DB_NAME,
				&thumbprint,
				None,
			))
			.await?;
		}
		OK
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A key signs the same once kept and opened, a held one in a browser and
	/// a carried one elsewhere, its scalar never printed.
	async fn survives_being_kept() -> KeptDpopKey {
		let key = DpopKey::generate().await.unwrap();
		let kept = json_ext::from_str::<KeptDpopKey>(
			&json_ext::to_string(&key.kept()).unwrap(),
		)
		.unwrap();
		let opened = kept.open().await.unwrap();
		opened.thumbprint().xpect_eq(key.thumbprint());
		let token = opened
			.sign_jwt(&value!({ "typ": "x" }), &value!({ "n": 1 }))
			.await
			.unwrap();
		Es256Key::verify_jwt(&key.public_jwk(), &token).unwrap();
		kept
	}

	#[beet_core::test]
	async fn carries_a_key() {
		let kept = survives_being_kept().await;
		let KeptDpopKey::Carried(secret) = &kept else {
			panic!("nothing holds a key here");
		};
		format!("{kept:?}").xnot().xpect_contains(secret.as_str());
	}

	/// A browser holds the key, writing none of it in the session, until it
	/// is let go of.
	#[cfg(target_arch = "wasm32")]
	#[beet_core::test(browser)]
	async fn holds_a_key() {
		let kept = survives_being_kept().await;
		matches!(kept, KeptDpopKey::Held { .. }).xpect_true();
		kept.forget().await.unwrap();
		kept.open()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("sign in again");
	}
}
