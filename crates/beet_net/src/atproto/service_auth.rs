//! [`ServiceAuth`]: the short-lived token an account's PDS signs to call a
//! service as the account.
use crate::prelude::*;
use beet_core::prelude::*;

/// An atproto service auth token, read and verified: a JWT the account's
/// PDS signs with the account's `#atproto` key ([`AccountKey`]) to call a
/// service as the account, minted for a proxied call (`atproto-proxy`) or
/// asked for (`com.atproto.server.getServiceAuth`). It names who calls
/// (`iss`, the account's did), whom (`aud`, the service's did and its
/// `#fragment`), which method (`lxm`) and until when (`exp`), so a token
/// for one service or method is refused by every other.
///
/// A service checks it with [`verify`](Self::verify), resolving the
/// account's did document for its key, as `<ServeRecords/>` admits a
/// visitor's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceAuth {
	/// The account calling.
	pub iss: Did,
	/// The service called, its did and `#fragment`, ie
	/// `did:web:beetmania.beet.org#beet_records`, whichever way the token
	/// named it ([`verify`](Self::verify)).
	pub aud: SmolStr,
	/// The method called.
	pub lxm: Nsid,
	/// When the token lapses, in seconds since the epoch.
	pub exp: u64,
}

impl ServiceAuth {
	/// How long a minted token lives, in seconds, a PDS's own default.
	pub const LIFETIME: u64 = 60;
	/// The clock skew a verifier allows, in seconds.
	pub const CLOCK_SKEW: u64 = 5;
	/// The longest a token may have left as it is presented to
	/// [`verify`](Self::verify), in seconds. Whoever asks for one says how
	/// long it lasts, up to an hour at some servers, and it is good as often
	/// as it is sent until then.
	pub const MOST_LEFT: u64 = 5 * 60;
	/// The scheme a token is presented under.
	pub const SCHEME: &'static str = "Bearer";

	/// A token for `iss` to call `lxm` at `aud`, living
	/// [`LIFETIME`](Self::LIFETIME) from `now`.
	pub fn new(
		iss: Did,
		aud: impl Into<SmolStr>,
		lxm: Nsid,
		now: Timestamp,
	) -> Self {
		Self {
			iss,
			aud: aud.into(),
			lxm,
			exp: SpaceToken::secs(now) + Self::LIFETIME,
		}
	}

	/// The token signed by the account's P-256 `key` (`ES256`), as a PDS
	/// signs one for an account holding such a key.
	///
	/// ## Errors
	/// Errors where the platform has no entropy for its `jti`.
	pub fn sign(&self, key: &Es256Key) -> Result<String> {
		key.sign_jwt(&value!({ "typ": "JWT" }), &self.claims()?)
	}

	/// The claims a signed token carries, `iat` a lifetime before `exp`,
	/// never ahead of now, and a fresh `jti`.
	pub fn claims(&self) -> Result<Value> {
		let issued = self
			.exp
			.saturating_sub(Self::LIFETIME)
			.min(SpaceToken::secs(Timestamp::now()));
		value!({
			"iss": (self.iss.as_str()),
			"aud": (self.aud.as_str()),
			"lxm": (self.lxm.as_str()),
			"iat": issued,
			"exp": (self.exp),
			"jti": (Es256Key::encode(&SecureRandom::new()?.bytes::<16>())),
		})
		.xok()
	}

	/// Read `token` presented to the service `aud` for the method `lxm` at
	/// `now`, its signature verified against its issuer's `#atproto` key,
	/// which `resolver` reads from the issuer's did document.
	///
	/// A token addressed to the bare did of `aud` is taken too: Bluesky's PDS
	/// signs a proxied call's so whatever fragment the call named, and the
	/// method, which it always names, is this service's alone.
	///
	/// ## Errors
	/// Errors where the token is malformed, lapsed, good for longer than
	/// [`MOST_LEFT`](Self::MOST_LEFT), addressed to another service or
	/// method, issued by a service rather than an account, or signed by any key
	/// but its issuer's, and with a `503` where that key cannot be read now.
	pub async fn verify(
		token: &str,
		aud: &str,
		lxm: &Nsid,
		resolver: &DidResolver,
		now: Timestamp,
	) -> Result<Self> {
		let auth = Self::verify_with(
			token,
			aud,
			lxm,
			|iss| async move {
				match resolver.resolve(&iss).await {
					Ok(document) => document.signing_key(),
					Err(err) => Err(HttpError::new(
						StatusCode::SERVICE_UNAVAILABLE,
						format!(
							"the did document of {iss} did not read: {err}"
						),
					)
					.into()),
				}
			},
			now,
		)
		.await?;
		let left = auth.exp.saturating_sub(SpaceToken::secs(now));
		if left > Self::MOST_LEFT + Self::CLOCK_SKEW {
			bevybail!(
				"the service auth token is good for {left} seconds more, and \
				 one is taken here for at most {}",
				Self::MOST_LEFT
			);
		}
		auth.xok()
	}

	/// [`verify`](Self::verify), the issuer's `#atproto` key found by `key` and
	/// the token good for however long it says.
	pub async fn verify_with<Fut: Future<Output = Result<AccountKey>>>(
		token: &str,
		aud: &str,
		lxm: &Nsid,
		key: impl FnOnce(Did) -> Fut,
		now: Timestamp,
	) -> Result<Self> {
		let mut parts = token.split('.');
		let (Some(header), Some(claims), Some(signature), None) =
			(parts.next(), parts.next(), parts.next(), parts.next())
		else {
			bevybail!(
				"a service auth token is a JWT, three parts joined by `.`"
			);
		};
		let read = |part: &str| -> Result<Value> {
			Value::parse_json(core::str::from_utf8(&Es256Key::decode(part)?)?)
		};
		let (header_value, claims_value) = (read(header)?, read(claims)?);
		let claim = |name: &str| -> Result<&str> {
			claims_value[name].as_str().map_err(|_| {
				bevyhow!(
					"the token names no `{name}`, so it is no service auth \
					 token, which an account's own host signs for one method \
					 of one service: call the method there"
				)
			})
		};
		let did = aud.split_once('#').map_or(aud, |(did, _)| did);
		if ![aud, did].contains(&claim("aud")?) {
			bevybail!(
				"the service auth token is addressed to `{}`, not this \
				 service `{aud}`",
				claim("aud")?
			);
		}
		if claim("lxm")? != lxm.as_str() {
			bevybail!(
				"the service auth token calls `{}`, not `{lxm}`",
				claim("lxm")?
			);
		}
		let exp = claims_value["exp"]
			.as_u64()
			.map_err(|_| bevyhow!("a service auth token names its `exp`"))?;
		if SpaceToken::secs(now) >= exp.saturating_add(Self::CLOCK_SKEW) {
			bevybail!("the service auth token has expired");
		}
		let iss = claim("iss")?;
		if iss.contains('#') {
			bevybail!(
				"the service auth token was issued by the service `{iss}`, \
				 and only an account calls here"
			);
		}
		let iss = Did::parse(iss)?;
		let key = key(iss.clone()).await?;
		let alg = header_value["alg"].as_str().unwrap_or_default();
		if alg != key.alg() {
			bevybail!(
				"the service auth token is signed `{alg}`, and {iss} signs \
				 `{}`",
				key.alg()
			);
		}
		key.verify(
			format!("{header}.{claims}").as_bytes(),
			&Es256Key::decode(signature)?,
		)
		.map_err(|err| {
			bevyhow!("the service auth token was not signed by {iss}: {err}")
		})?;
		Self {
			iss,
			aud: aud.into(),
			lxm: lxm.clone(),
			exp,
		}
		.xok()
	}
}

#[cfg(all(
	test,
	feature = "pds_host",
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const AUD: &str = "did:web:beetmania.beet.org#beet_records";

	fn did() -> Did { Did::parse("did:plc:hosthosthosthosthosthost").unwrap() }

	fn lxm() -> Nsid { nsid!("org.beet.records.getRecord") }

	async fn verify(
		host: &TestPds,
		token: &str,
		aud: &str,
		now: Timestamp,
	) -> Result<ServiceAuth> {
		ServiceAuth::verify(token, aud, &lxm(), &host.resolver(), now).await
	}

	/// A token the account's PDS signs admits the account, verified against
	/// its did document's key, whether it names the service or, as Bluesky's
	/// PDS does, its did alone.
	#[beet_core::test]
	async fn admits_its_account() {
		let host = TestPds::spawn(did()).await;
		for aud in [AUD, "did:web:beetmania.beet.org"] {
			let token = host.service_auth(&did(), aud, &lxm()).await;
			verify(&host, &token, AUD, Timestamp::now())
				.await
				.unwrap()
				.iss
				.xpect_eq(did());
		}
	}

	/// A token for another service or method, a lapsed one, one a service
	/// issued and one signed by any key but the account's are each refused.
	#[beet_core::test]
	async fn refuses_every_other_token() {
		let host = TestPds::spawn(did()).await;
		let refusal = async |token: &str, aud: &str, now: Timestamp| {
			verify(&host, token, aud, now)
				.await
				.unwrap_err()
				.to_string()
		};
		let token = host.service_auth(&did(), AUD, &lxm()).await;
		// one that outlives what it was asked for
		refusal(&token, AUD, Timestamp::now() - Duration::from_mins(10))
			.await
			.xpect_contains("for at most 300");
		for elsewhere in [
			"did:web:elsewhere.example#beet_records",
			"did:web:beetmania.beet.org#other",
		] {
			refusal(&token, elsewhere, Timestamp::now())
				.await
				.xpect_contains("addressed to");
		}
		ServiceAuth::verify(
			&host
				.service_auth(
					&did(),
					AUD,
					&nsid!("org.beet.records.listRecords"),
				)
				.await,
			AUD,
			&lxm(),
			&host.resolver(),
			Timestamp::now(),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("calls `org.beet.records.listRecords`");
		let later = Timestamp::from_secs(
			Timestamp::now().secs() + 2 * ServiceAuth::LIFETIME as i64,
		);
		refusal(&token, AUD, later).await.xpect_contains("expired");
		let forged = ServiceAuth::new(did(), AUD, lxm(), Timestamp::now())
			.sign(&Es256Key::generate().unwrap())
			.unwrap();
		refusal(&forged, AUD, Timestamp::now())
			.await
			.xpect_contains("not signed by");
		let service = Did::parse("did:web:elsewhere.example").unwrap();
		let mut claims =
			ServiceAuth::new(service, AUD, lxm(), Timestamp::now())
				.claims()
				.unwrap();
		claims
			.insert("iss", "did:web:elsewhere.example#beet_records")
			.unwrap();
		let issued = Es256Key::generate()
			.unwrap()
			.sign_jwt(&value!({ "typ": "JWT" }), &claims)
			.unwrap();
		refusal(&issued, AUD, Timestamp::now())
			.await
			.xpect_contains("only an account calls here");
	}
}
