//! The two tokens a read of another member's repo rests on.
use crate::prelude::*;
use beet_core::prelude::*;

/// Which of the spaces protocol's tokens a JWT is (proposal 0016,
/// "Delegation token", "Space credential").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceTokenKind {
	/// The user's PDS says an app acts for the user, single use, 60
	/// seconds, audience the space host (`<authority>#atproto_pds`).
	Delegation,
	/// The authority grants a key read of its space, multi use across every
	/// repo host in it, bound to the key in `cnf.kid`, 10 minutes by
	/// default and at most an hour.
	Credential,
}

impl SpaceTokenKind {
	/// The `typ` this kind carries.
	pub fn typ(&self) -> &'static str {
		match self {
			Self::Delegation => "atproto-space-delegation+jwt",
			Self::Credential => "atproto-space-credential+jwt",
		}
	}

	/// The lifetime a host mints this kind with, in seconds.
	pub fn lifetime(&self) -> u64 {
		match self {
			Self::Delegation => 60,
			Self::Credential => 600,
		}
	}
}

/// A space token read: its kind and its claims, checked for shape alone.
/// A syncer never verifies a token's signature (the host it presents it to
/// does), so reading one is structure and the clock: `typ`, `kid`, `iss`,
/// `sub`, `exp`, `jti`, an audience for a delegation, a bound key and a
/// lifetime within [`MAX_AGE`](Self::MAX_AGE) for a credential.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceToken {
	/// The token as sent.
	pub jwt: SmolStr,
	/// Which token it is.
	pub kind: SpaceTokenKind,
	/// Its claims.
	pub claims: Value,
}

impl SpaceToken {
	/// The `kid` both kinds name: the issuer's `#atproto` signing key.
	pub const KID: &'static str = "#atproto";
	/// The longest a credential may live, in seconds.
	pub const MAX_AGE: u64 = 3600;
	/// The clock skew a verifier allows, in seconds.
	pub const CLOCK_SKEW: u64 = 5;

	/// Mint a delegation from the user `iss` for its app to sync the space
	/// `sub` at the host `aud`, signed by the user's `key` at `now`: what a
	/// PDS answers `getDelegationToken`.
	pub fn delegation(
		iss: &Did,
		sub: &SpaceRef,
		aud: &str,
		key: &Es256Key,
		now: Timestamp,
	) -> Result<Self> {
		let mut claims =
			Self::claims(iss, sub, now, SpaceTokenKind::Delegation.lifetime())?;
		claims.insert("aud", aud)?;
		Self::mint(SpaceTokenKind::Delegation, claims, key)
	}

	/// Mint a credential from the authority `iss` to read the space `sub`,
	/// bound to `bound`, living `lifetime` seconds from `now`, signed by the
	/// authority's `key`: what a space host answers `authorizeSpaceSync`.
	pub fn credential(
		iss: &Did,
		sub: &SpaceRef,
		bound: &DidKey,
		key: &Es256Key,
		now: Timestamp,
		lifetime: u64,
	) -> Result<Self> {
		let mut claims = Self::claims(iss, sub, now, lifetime)?;
		claims.insert("cnf", value!({ "kid": (bound.to_string()) }))?;
		Self::mint(SpaceTokenKind::Credential, claims, key)
	}

	/// The claims both kinds share.
	fn claims(
		iss: &Did,
		sub: &SpaceRef,
		now: Timestamp,
		lifetime: u64,
	) -> Result<Value> {
		value!({
			"iss": (iss.as_str()),
			"sub": (sub.to_string()),
			"iat": (Self::secs(now)),
			"exp": (Self::secs(now) + lifetime),
			"jti": (super::lthash::hex(&SecureRandom::new()?.bytes::<16>())),
		})
		.xok()
	}

	fn mint(
		kind: SpaceTokenKind,
		claims: Value,
		key: &Es256Key,
	) -> Result<Self> {
		let jwt = key.sign_jwt(
			&value!({ "typ": (kind.typ()), "kid": (Self::KID) }),
			&claims,
		)?;
		Self::parse(kind, &jwt)
	}

	/// Read `jwt` as a token of `kind`, refusing a malformed one.
	pub fn parse(kind: SpaceTokenKind, jwt: &str) -> Result<Self> {
		let mut parts = jwt.split('.');
		let (Some(header), Some(claims), Some(_), None) =
			(parts.next(), parts.next(), parts.next(), parts.next())
		else {
			bevybail!("a space token is a JWT of three parts");
		};
		let read = |part: &str| -> Result<Value> {
			use base64::Engine;
			let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
				.decode(part)?;
			Value::parse_json(core::str::from_utf8(&bytes)?)
		};
		let (header, claims) = (read(header)?, read(claims)?);
		if header["typ"].as_str().ok() != Some(kind.typ()) {
			bevybail!("a space token's `typ` is not `{}`", kind.typ());
		}
		if header["alg"].as_str().is_err()
			|| header["kid"].as_str().ok() != Some(Self::KID)
		{
			bevybail!("a space token names its `alg` and `kid: {}`", Self::KID);
		}
		for name in ["iss", "sub", "jti"] {
			if claims[name].as_str().is_err() {
				bevybail!("a space token's `{name}` is required");
			}
		}
		let token = Self {
			jwt: jwt.into(),
			kind,
			claims,
		};
		let (iat, exp) = (token.claims["iat"].as_u64(), token.exp()?);
		match kind {
			SpaceTokenKind::Delegation
				if token.claims["aud"].as_str().is_err() =>
			{
				bevybail!("a delegation token names its audience")
			}
			SpaceTokenKind::Credential => {
				token.bound()?;
				let iat = iat?;
				if exp <= iat || exp - iat > Self::MAX_AGE {
					bevybail!(
						"a space credential lives at most {} seconds",
						Self::MAX_AGE
					);
				}
			}
			_ => {}
		}
		token.xok()
	}

	/// When the token lapses, seconds since the epoch.
	pub fn exp(&self) -> Result<u64> { self.claims["exp"].as_u64() }

	/// The token's issuer.
	pub fn iss(&self) -> Result<Did> {
		Did::parse(self.claims["iss"].as_str()?)
	}

	/// The space the token is about.
	pub fn sub(&self) -> Result<SpaceRef> {
		SpaceRef::parse(self.claims["sub"].as_str()?)
	}

	/// The token's id, how a host revokes a credential early.
	pub fn jti(&self) -> &str {
		self.claims["jti"].as_str().unwrap_or_default()
	}

	/// The key a credential binds, `cnf.kid`.
	pub fn bound(&self) -> Result<DidKey> {
		DidKey::parse(self.claims["cnf"]["kid"].as_str().map_err(|_| {
			bevyhow!("a space credential binds its key in `cnf.kid`")
		})?)
	}

	/// Whether the token has lapsed at `now`, the skew allowed.
	pub fn expired(&self, now: Timestamp) -> bool {
		self.exp()
			.is_ok_and(|exp| Self::secs(now) >= exp + Self::CLOCK_SKEW)
	}

	/// `now` in whole seconds since the epoch, as a JWT counts them.
	pub fn secs(now: Timestamp) -> u64 { now.secs().max(0) as u64 }

	/// The host's check: the token is unexpired at `now`, about `space`,
	/// signed by the issuer's `key`, and (for a delegation) addressed to
	/// `aud`.
	pub fn verify(
		&self,
		key: &AccountKey,
		space: &SpaceRef,
		aud: Option<&str>,
		now: Timestamp,
	) -> Result {
		let Some((message, signature)) = self.jwt.rsplit_once('.') else {
			bevybail!("a space token is a JWT of three parts");
		};
		key.verify(message.as_bytes(), &Es256Key::decode(signature)?)?;
		if self.expired(now) {
			bevybail!("the space token has expired");
		}
		if &self.sub()? != space {
			bevybail!("the space token is about another space");
		}
		if let Some(aud) = aud
			&& self.claims["aud"].as_str().ok() != Some(aud)
		{
			bevybail!("the space token is addressed to another host");
		}
		OK
	}
}

#[cfg(test)]
mod test {
	use super::super::fixtures;
	use super::*;

	fn did_of_test() -> Did {
		Did::parse("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa").unwrap()
	}

	/// The reference tokens read as their kinds, and the credential's
	/// signature verifies against the authority's key.
	#[beet_core::test]
	fn reads_the_reference_tokens() {
		let vectors = fixtures::vectors();
		let tokens = &vectors["tokens"];
		let delegation = SpaceToken::parse(
			SpaceTokenKind::Delegation,
			tokens["delegation"]["jwt"].as_str().unwrap(),
		)
		.unwrap();
		delegation.claims["aud"]
			.as_str()
			.unwrap()
			.xpect_eq("did:plc:authorityaaaaaaaaaaaaaaa#atproto_pds");
		let credential = SpaceToken::parse(
			SpaceTokenKind::Credential,
			tokens["credential"]["jwt"].as_str().unwrap(),
		)
		.unwrap();
		credential
			.bound()
			.unwrap()
			.to_string()
			.xpect_eq(vectors["keys"]["syncer"]["didKey"].as_str().unwrap());
		let authority =
			Es256Key::from_secret(&Es256Key::encode(&fixtures::unhex(
				vectors["keys"]["authority"]["sk"].as_str().unwrap(),
			)))
			.unwrap();
		Es256Key::verify_jwt(&authority.public_jwk(), &credential.jwt).unwrap();
		let author =
			Es256Key::from_secret(&Es256Key::encode(&fixtures::unhex(
				vectors["keys"]["authorKem"]["sk"].as_str().unwrap(),
			)))
			.unwrap();
		DidKey::of(&author)
			.to_string()
			.xpect_eq(tokens["delegation"]["signerDidKey"].as_str().unwrap());
		Es256Key::verify_jwt(&author.public_jwk(), &delegation.jwt).unwrap();
		// a delegation is not a credential
		SpaceToken::parse(SpaceTokenKind::Credential, &delegation.jwt)
			.unwrap_err();
	}

	/// A minted credential reads back, lapses on its clock, and a host
	/// refuses it about another space.
	#[beet_core::test]
	fn mints_a_credential() {
		let authority = Es256Key::generate().unwrap();
		let bound = DidKey::of(&Es256Key::generate().unwrap());
		let did = did_of_test();
		let space = SpaceRef::package(did.clone(), "todos").unwrap();
		let now = Timestamp::from_secs(1_800_000_000);
		let credential =
			SpaceToken::credential(&did, &space, &bound, &authority, now, 600)
				.unwrap();
		credential.bound().unwrap().xpect_eq(bound);
		credential.expired(now).xpect_false();
		credential
			.expired(Timestamp::from_secs(now.secs() + 700))
			.xpect_true();
		credential
			.verify(
				&AccountKey::P256(authority.public_key()),
				&space,
				None,
				now,
			)
			.unwrap();
		credential
			.verify(
				&AccountKey::P256(authority.public_key()),
				&SpaceRef::package(did, "other").unwrap(),
				None,
				now,
			)
			.unwrap_err();
		SpaceToken::credential(
			&did_of_test(),
			&space,
			&DidKey::of(&authority),
			&authority,
			now,
			SpaceToken::MAX_AGE + 1,
		)
		.unwrap_err();
	}
}
