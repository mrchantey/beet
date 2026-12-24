use crate::prelude::*;
use base64::Engine;
use beet_core::prelude::*;
use p256::ecdsa::Signature;
use p256::ecdsa::SigningKey;
use p256::ecdsa::VerifyingKey;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::signature::Verifier;
use sha2::Digest;
use sha2::Sha256;

/// A P-256 signing key and the JSON Web Tokens it signs as `ES256` (RFC
/// 7518): a DPoP proof (RFC 9449), an OAuth client assertion (RFC 7523).
/// The primitive is `p256`'s; this composes the token around it.
///
/// [`Debug`] prints the public key's thumbprint alone, and the secret leaves
/// only through [`secret`](Self::secret), for the store that keeps it.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let key = Es256Key::generate().unwrap();
/// let token = key
/// 	.sign_jwt(&value!({ "typ": "dpop+jwt" }), &value!({ "jti": "1" }))
/// 	.unwrap();
/// Es256Key::verify_jwt(&key.public_jwk(), &token)
/// 	.unwrap()
/// 	.1["jti"]
/// 	.as_str()
/// 	.unwrap()
/// 	.xpect_eq("1");
/// ```
#[derive(Clone)]
pub struct Es256Key(SigningKey);

impl core::fmt::Debug for Es256Key {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("Es256Key")
			.field("thumbprint", &self.thumbprint())
			.finish_non_exhaustive()
	}
}

impl PartialEq for Es256Key {
	fn eq(&self, other: &Self) -> bool { self.secret() == other.secret() }
}

impl Es256Key {
	/// The JWS algorithm every token here is signed with.
	pub const ALG: &'static str = "ES256";

	/// A fresh key from [`SecureRandom`].
	pub fn generate() -> Result<Self> {
		let mut random = SecureRandom::new()?;
		// a scalar out of range is astronomically rare: draw again
		loop {
			if let Ok(key) = SigningKey::from_slice(&random.bytes::<32>()) {
				return Self(key).xok();
			}
		}
	}

	/// The key whose private scalar is `secret`, base64url as
	/// [`secret`](Self::secret) writes it (a JWK's `d`).
	pub fn from_secret(secret: &str) -> Result<Self> {
		let bytes = Self::decode(secret)?;
		SigningKey::from_slice(&bytes)
			.map_err(|_| bevyhow!("not a P-256 private key"))?
			.xmap(Self)
			.xok()
	}

	/// The private scalar, base64url: as secret as a password.
	pub fn secret(&self) -> SmolStr { Self::encode(&self.0.to_bytes()).into() }

	/// The public key.
	pub fn public_key(&self) -> p256::PublicKey {
		p256::PublicKey::from(*self.0.verifying_key())
	}

	/// The key's ECDSA P-256 SHA-256 signature of `message`, the 64 byte
	/// `r || s` a JWS and an HTTP message signature carry, its S the low
	/// one, as atproto requires of every signature.
	pub fn sign(&self, message: &[u8]) -> [u8; 64] {
		let signature: Signature = self.0.sign(message);
		signature.normalize_s().to_bytes().into()
	}

	/// Verify the 64 byte `r || s` `signature` of `message` against
	/// `public`, either S accepted as RFC 9421's verifiers accept it.
	pub fn verify(
		public: &p256::PublicKey,
		message: &[u8],
		signature: &[u8],
	) -> Result {
		let signature = Signature::from_slice(signature)
			.map_err(|_| bevyhow!("an ES256 signature is 64 bytes"))?;
		let signature = signature.normalize_s();
		VerifyingKey::from(public)
			.verify(message, &signature)
			.map_err(|_| bevyhow!("the ES256 signature does not verify"))
	}

	/// The public key as a JWK, `{kty, crv, x, y}`.
	pub fn public_jwk(&self) -> Value {
		let point = self.0.verifying_key().to_sec1_point(false);
		let coordinate =
			|bytes: Option<&[u8]>| Self::encode(bytes.unwrap_or_default());
		Self::jwk_of(
			&coordinate(point.x().map(|bytes| bytes.as_slice())),
			&coordinate(point.y().map(|bytes| bytes.as_slice())),
		)
	}

	/// The JWK of the P-256 public key at the base64url coordinates `x` and
	/// `y`.
	pub(crate) fn jwk_of(x: &str, y: &str) -> Value {
		value!({ "kty": "EC", "crv": "P-256", "x": x, "y": y })
	}

	/// The 64 byte signature `signature` with the low S atproto requires,
	/// ie of one a signer that does not normalize made.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub(crate) fn low_s(signature: &[u8; 64]) -> Result<[u8; 64]> {
		Signature::from_slice(signature)
			.map_err(|_| bevyhow!("an ES256 signature is 64 bytes"))?
			.normalize_s()
			.to_bytes()
			.xmap(<[u8; 64]>::from)
			.xok()
	}

	/// The public key's JWK thumbprint (RFC 7638): the base64url SHA-256 of
	/// its required members in lexical order, a DPoP binding's `jkt`.
	pub fn thumbprint(&self) -> SmolStr {
		Self::thumbprint_of(&self.public_jwk())
	}

	/// The thumbprint of the P-256 JWK `jwk`.
	pub fn thumbprint_of(jwk: &Value) -> SmolStr {
		let canonical = format!(
			r#"{{"crv":"P-256","kty":"EC","x":"{}","y":"{}"}}"#,
			jwk["x"].as_str().unwrap_or_default(),
			jwk["y"].as_str().unwrap_or_default()
		);
		Self::encode(&Sha256::digest(canonical.as_bytes())).into()
	}

	/// The compact JWS of `claims` under `header`, its `alg` set to
	/// [`ALG`](Self::ALG).
	pub fn sign_jwt(&self, header: &Value, claims: &Value) -> Result<String> {
		let input = Self::signing_input(header, claims)?;
		format!("{input}.{}", Self::encode(&self.sign(input.as_bytes()))).xok()
	}

	/// What a compact JWS of `claims` under `header` signs, its `alg` set to
	/// [`ALG`](Self::ALG).
	pub(crate) fn signing_input(
		header: &Value,
		claims: &Value,
	) -> Result<String> {
		let mut header = header.clone();
		header.insert("alg", Self::ALG)?;
		format!(
			"{}.{}",
			Self::encode(header.to_json_string().as_bytes()),
			Self::encode(claims.to_json_string().as_bytes())
		)
		.xok()
	}

	/// Verify the compact JWS `token` against the P-256 JWK `jwk`,
	/// answering its header and claims.
	pub fn verify_jwt(jwk: &Value, token: &str) -> Result<(Value, Value)> {
		let mut parts = token.split('.');
		let (Some(header), Some(claims), Some(signature), None) =
			(parts.next(), parts.next(), parts.next(), parts.next())
		else {
			bevybail!("a JWT is three base64url parts joined by `.`");
		};
		let mut point = vec![0x04];
		point.extend(Self::decode(jwk["x"].as_str()?)?);
		point.extend(Self::decode(jwk["y"].as_str()?)?);
		let key = VerifyingKey::from_sec1_bytes(&point)
			.map_err(|_| bevyhow!("the JWK is not a P-256 public key"))?;
		let signature = Signature::from_slice(&Self::decode(signature)?)
			.map_err(|_| bevyhow!("the JWT signature is not 64 bytes"))?;
		key.verify(format!("{header}.{claims}").as_bytes(), &signature)
			.map_err(|_| bevyhow!("the JWT signature does not verify"))?;
		let read = |part: &str| -> Result<Value> {
			Value::parse_json(core::str::from_utf8(&Self::decode(part)?)?)
		};
		(read(header)?, read(claims)?).xok()
	}

	/// base64url without padding, every JOSE encoding's.
	pub fn encode(bytes: &[u8]) -> String {
		base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
	}

	pub(crate) fn decode(text: &str) -> Result<Vec<u8>> {
		base64::engine::general_purpose::URL_SAFE_NO_PAD
			.decode(text)?
			.xok()
	}
}

/// A DPoP proof (RFC 9449): a fresh JWT per request, signed by the session's
/// key, binding the request's method and url, the server's latest nonce and,
/// at a resource server, the access token it presents.
#[derive(Debug, Clone)]
pub struct DpopProof<'a> {
	/// The http method, ie `POST`.
	pub method: &'a str,
	/// The request url, its query and fragment dropped (`htu`).
	pub url: &'a str,
	/// The nonce the server last answered, `None` before its first.
	pub nonce: Option<&'a str>,
	/// The access token presented beside the proof, hashed into `ath`.
	pub access_token: Option<&'a str>,
}

impl DpopProof<'_> {
	/// The proof's `typ`.
	pub const TYP: &'static str = "dpop+jwt";

	/// Sign the proof with `key` at `now`.
	pub async fn sign(&self, key: &DpopKey, now: Timestamp) -> Result<String> {
		let htu = self
			.url
			.split(['?', '#'])
			.next()
			.unwrap_or(self.url)
			.to_string();
		let mut claims = value!({
			"jti": (Es256Key::encode(&SecureRandom::new()?.bytes::<16>())),
			"htm": (self.method),
			"htu": htu,
			"iat": (now.secs()),
		});
		if let Some(nonce) = self.nonce {
			claims.insert("nonce", nonce)?;
		}
		if let Some(token) = self.access_token {
			claims.insert(
				"ath",
				Es256Key::encode(&Sha256::digest(token.as_bytes())),
			)?;
		}
		key.sign_jwt(
			&value!({ "typ": (Self::TYP), "jwk": (key.public_jwk()) }),
			&claims,
		)
		.await
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The thumbprint hashes the required members in lexical order.
	#[beet_core::test]
	fn thumbprints_the_canonical_members() {
		let key = Es256Key::generate().unwrap();
		let jwk = key.public_jwk();
		let canonical = format!(
			r#"{{"crv":"P-256","kty":"EC","x":"{}","y":"{}"}}"#,
			jwk["x"].as_str().unwrap(),
			jwk["y"].as_str().unwrap()
		);
		key.thumbprint().as_str().xpect_eq(
			Es256Key::encode(&Sha256::digest(canonical.as_bytes())).as_str(),
		);
		jwk["x"].as_str().unwrap().len().xpect_eq(43);
	}

	/// A key survives its secret, and its tokens verify only against it.
	#[beet_core::test]
	fn round_trips_and_verifies() {
		let key = Es256Key::generate().unwrap();
		Es256Key::from_secret(&key.secret())
			.unwrap()
			.xpect_eq(key.clone());
		let token = key
			.sign_jwt(&value!({ "typ": "x" }), &value!({ "n": 1 }))
			.unwrap();
		let (header, _) =
			Es256Key::verify_jwt(&key.public_jwk(), &token).unwrap();
		header["alg"].as_str().unwrap().xpect_eq("ES256");
		Es256Key::verify_jwt(
			&Es256Key::generate().unwrap().public_jwk(),
			&token,
		)
		.unwrap_err();
		format!("{key:?}")
			.xnot()
			.xpect_contains(key.secret().as_str());
	}

	/// A proof carries its method, its url without the query, the nonce and
	/// the token hash, under its own key.
	#[beet_core::test]
	async fn signs_a_proof() {
		let key = DpopKey::generate().await.unwrap();
		let proof = DpopProof {
			method: "POST",
			url: "https://pds.example/xrpc/com.atproto.repo.putRecord?x=1",
			nonce: Some("n1"),
			access_token: Some("token"),
		}
		.sign(&key, Timestamp::from_secs(1000))
		.await
		.unwrap();
		let (header, claims) =
			Es256Key::verify_jwt(&key.public_jwk(), &proof).unwrap();
		header["typ"].as_str().unwrap().xpect_eq("dpop+jwt");
		header["jwk"].clone().xpect_eq(key.public_jwk());
		claims["htu"]
			.as_str()
			.unwrap()
			.xpect_eq("https://pds.example/xrpc/com.atproto.repo.putRecord");
		claims["nonce"].as_str().unwrap().xpect_eq("n1");
		claims["ath"]
			.as_str()
			.unwrap()
			.xpect_eq(Es256Key::encode(&Sha256::digest(b"token")).as_str());
	}
}
