//! [`RuntimeKeySignature`]: the request signature a runtime key proves with,
//! signed and verified by a [`RuntimeKeyring`].
use crate::prelude::*;
use base64::Engine;
use beet_core::prelude::*;

/// The profile of the request signature a runtime key proves with: RFC 9421
/// `hmac-sha256` under `tag="beet-runtime-key"`, over exactly
/// `("@method" "@authority" "@path" "@query" "content-digest")`, the body
/// covered by its RFC 9530 digest, with `created`, `keyid` and a 128 bit
/// `nonce`. A [`RuntimeKeyring`] signs ([`sign`](RuntimeKeyring::sign)) and
/// verifies ([`verify`](RuntimeKeyring::verify)) by it.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// async_ext::block_on(async {
/// 	let store = SecretStore::new(MemorySecretStore::default());
/// 	let secret = SecretRef::new("runtime-key");
/// 	let ring = RuntimeKeyValue::mint("runtime-key")?;
/// 	store
/// 		.create(&secret, ring.to_value().expose(), None, SecretRoll::Remint)
/// 		.await?;
/// 	let keyring =
/// 		RuntimeKeyring::stored("runtime-key", StoredSecret::new(store, secret));
/// 	let request = Request::put("http://tables.example/tables/rows/k")
/// 		.with_body("{}");
/// 	let signed = keyring.sign(request).await?;
/// 	keyring.verify(signed).await?;
/// 	// an unsigned request is refused
/// 	keyring
/// 		.verify(Request::get("http://tables.example/tables/rows/k"))
/// 		.await
/// 		.unwrap_err()
/// 		.xpect_eq(RuntimeKeyRefusal::Unsigned {
/// 			key: keyring.describe().into(),
/// 		});
/// 	Ok::<_, BevyError>(())
/// })
/// .unwrap();
/// ```
pub struct RuntimeKeySignature;

impl RuntimeKeySignature {
	/// The tag a runtime key's signature carries.
	pub const TAG: &'static str = "beet-runtime-key";
	/// The label a signer writes its signature under; a verifier finds it
	/// by [`TAG`](Self::TAG), labels carrying no meaning.
	pub const LABEL: &'static str = "beet";
	/// How far either side of the verifier's clock a signature's `created`
	/// may be, in seconds, and how long a nonce is remembered.
	pub const WINDOW_SECS: i64 = 60;
	/// The covered components as a message names them.
	pub const COMPONENTS_LIST: &'static str =
		"(\"@method\" \"@authority\" \"@path\" \"@query\" \"content-digest\")";
	/// The parameters a signature carries, exactly.
	const PARAMS: [&'static str; 5] =
		["created", "keyid", "nonce", "alg", "tag"];

	/// The covered components, in order.
	pub fn components() -> Vec<(SfItem, SfParams)> {
		[
			DerivedComponent::Method,
			DerivedComponent::Authority,
			DerivedComponent::Path,
			DerivedComponent::Query,
		]
		.iter()
		.map(DerivedComponent::component)
		.chain([(SfItem::String(ContentDigest::HEADER.into()), vec![])])
		.collect()
	}

	/// The `Accept-Signature` value a refusal advertises the profile by.
	///
	/// ## Errors
	/// Never, the profile being fixed strings.
	pub fn accept() -> Result<String> {
		let mut field = SfDictionary::default();
		field.insert(
			Self::LABEL,
			SfMember::InnerList(Self::components(), vec![
				("alg".into(), SfItem::String(HmacSha256::ALG.into())),
				("tag".into(), SfItem::String(Self::TAG.into())),
			]),
		);
		field.serialize()
	}

	/// The signature parameters of a signature by `key_id` at `created`.
	fn member(key_id: &str, created: i64, nonce: &str) -> SfMember {
		SfMember::InnerList(Self::components(), vec![
			("created".into(), SfItem::Integer(created)),
			("keyid".into(), SfItem::String(key_id.into())),
			("nonce".into(), SfItem::String(nonce.into())),
			("alg".into(), SfItem::String(HmacSha256::ALG.into())),
			("tag".into(), SfItem::String(Self::TAG.into())),
		])
	}
}

/// A signature read off a request, before it is checked.
struct ReadSignature {
	/// The serialized parameters, `@signature-params`.
	signature_params: String,
	created: i64,
	key_id: SmolStr,
	nonce: SmolStr,
	mac: Vec<u8>,
}

impl RuntimeKeyring {
	/// `request` signed with this runtime's newest delivered key, now.
	///
	/// ## Errors
	/// Errors when this runtime holds no key, or the request's body cannot
	/// be read or its target derived (no authority).
	pub async fn sign(&self, request: Request) -> Result<Request> {
		self.sign_at(request, Timestamp::now()).await
	}

	/// [`sign`](Self::sign) with `created` at `signed`, for a caller keeping its
	/// own clock.
	///
	/// ## Errors
	/// As [`sign`](Self::sign).
	pub async fn sign_at(
		&self,
		request: Request,
		signed: Timestamp,
	) -> Result<Request> {
		let held = self.held().await?;
		let key = held.signing();
		let (mut parts, body) = request.into_parts();
		let body = body.into_bytes().await?;
		let headers = parts.headers_mut();
		for name in [
			ContentDigest::HEADER,
			HttpSignature::INPUT,
			HttpSignature::SIGNATURE,
		] {
			headers.remove_raw(name);
		}
		headers.set_raw(ContentDigest::HEADER, ContentDigest::of(&body));
		let nonce = base64::engine::general_purpose::URL_SAFE_NO_PAD
			.encode(SecureRandom::new()?.bytes::<16>());
		let signature_params =
			RuntimeKeySignature::member(key.id(), signed.secs(), &nonce)
				.serialize()?;
		let base = HttpSignature::request_base(
			&parts,
			&RuntimeKeySignature::components(),
			&signature_params,
		)?;
		let mac = HmacSha256::sign(key.mac(), base.as_bytes());
		let headers = parts.headers_mut();
		headers.set_raw(
			HttpSignature::INPUT,
			format!("{}={signature_params}", RuntimeKeySignature::LABEL),
		);
		headers.set_raw(
			HttpSignature::SIGNATURE,
			SfDictionary(vec![(
				RuntimeKeySignature::LABEL.into(),
				SfMember::Item(SfItem::Bytes(mac.to_vec()), vec![]),
			)])
			.serialize()?,
		);
		Request::from_parts(parts, body.into()).xok()
	}

	/// `request` with its body buffered, when it carries one signature by a
	/// key of this ring: exactly the profile's components and parameters,
	/// `created` within the window of this runtime's clock, a key this ring
	/// holds (re-reading the ring once, at most once a window, on an id it
	/// does not), the MAC verified in constant time, a nonce unseen in the
	/// window, and the body the one its digest covers. The body is read only
	/// once the MAC has verified, so a stranger's request is never buffered.
	///
	/// ## Errors
	/// A [`RuntimeKeyRefusal`] saying which check failed.
	pub async fn verify(
		&self,
		request: Request,
	) -> Result<Request, RuntimeKeyRefusal> {
		let key = SmolStr::from(self.describe());
		let held =
			self.held().await.map_err(|err| RuntimeKeyRefusal::NoKey {
				why: err.to_string().into(),
			})?;
		let read = self.read_signature(&request, &key)?;
		let now = Timestamp::now().secs();
		let skew = read.created - now;
		if skew.abs() > RuntimeKeySignature::WINDOW_SECS {
			return Err(RuntimeKeyRefusal::Stale { key, skew });
		}
		// an unknown id re-reads the ring once, at most once a window
		let held = match held.keys().iter().any(|held| held.id() == read.key_id)
		{
			true => held,
			false
				if held.read_at().elapsed().as_secs()
					>= RuntimeKeySignature::WINDOW_SECS as u64 =>
			{
				self.reload()
					.await
					.map_err(|err| RuntimeKeyRefusal::NoKey {
						why: err.to_string().into(),
					})?
			}
			false => held,
		};
		let Some(derived) =
			held.keys().iter().find(|held| held.id() == read.key_id)
		else {
			return Err(RuntimeKeyRefusal::UnknownKey {
				key,
				key_id: read.key_id,
				held: held
					.keys()
					.iter()
					.map(|held| held.id())
					.collect::<Vec<_>>()
					.join(", ")
					.into(),
			});
		};
		let base = HttpSignature::request_base(
			request.request_parts(),
			&RuntimeKeySignature::components(),
			&read.signature_params,
		)
		.map_err(|err| RuntimeKeyRefusal::Malformed {
			key: key.clone(),
			why: err.to_string().into(),
		})?;
		if !HmacSha256::verify(derived.mac(), base.as_bytes(), &read.mac) {
			return Err(RuntimeKeyRefusal::Mismatch {
				key,
				key_id: read.key_id,
			});
		}
		if !self.first_use(&read.nonce, read.created, now) {
			return Err(RuntimeKeyRefusal::Replayed { key });
		}
		let (parts, body) = request.into_parts();
		let body = body.into_bytes().await.map_err(|err| {
			RuntimeKeyRefusal::Malformed {
				key: key.clone(),
				why: format!("its body could not be read: {err}").into(),
			}
		})?;
		let digest = parts
			.headers()
			.first_raw(ContentDigest::HEADER)
			.unwrap_or_default();
		if ContentDigest::verify(digest, &body).is_err() {
			return Err(RuntimeKeyRefusal::DigestMismatch { key });
		}
		Request::from_parts(parts, body.into()).xok()
	}

	/// The one signature `request` carries under the runtime key's tag,
	/// refused when there is none, it covers other components, or its
	/// parameters are not exactly the profile's.
	fn read_signature(
		&self,
		request: &Request,
		key: &SmolStr,
	) -> Result<ReadSignature, RuntimeKeyRefusal> {
		let malformed = |why: &str| RuntimeKeyRefusal::Malformed {
			key: key.clone(),
			why: why.into(),
		};
		let headers = request.request_parts().headers();
		let unsigned = || RuntimeKeyRefusal::Unsigned { key: key.clone() };
		let input = headers
			.first_raw(HttpSignature::INPUT)
			.ok_or_else(unsigned)?;
		let inputs = SfDictionary::parse(input)
			.map_err(|_| malformed("its `signature-input` does not parse"))?;
		let (label, member) =
			match HttpSignature::tagged(&inputs, RuntimeKeySignature::TAG)
				.as_slice()
			{
				[] => return Err(unsigned()),
				[one] => *one,
				_ => return Err(malformed("more than one carries the tag")),
			};
		let SfMember::InnerList(covered, params) = member else {
			unreachable!("tagged answers inner lists alone");
		};
		if *covered != RuntimeKeySignature::components() {
			return Err(RuntimeKeyRefusal::OtherComponents {
				key: key.clone(),
			});
		}
		let names = params.iter().map(|(name, _)| name.as_str());
		if names.clone().count() != RuntimeKeySignature::PARAMS.len()
			|| names
				.clone()
				.any(|name| !RuntimeKeySignature::PARAMS.contains(&name))
		{
			return Err(malformed(
				"its parameters are not exactly `created`, `keyid`, `nonce`, \
				 `alg` and `tag`",
			));
		}
		if member.param("alg").and_then(SfItem::as_str) != Some(HmacSha256::ALG)
		{
			return Err(malformed("its `alg` is not `hmac-sha256`"));
		}
		let Some(SfItem::Integer(created)) = member.param("created") else {
			return Err(malformed("its `created` is not an integer"));
		};
		let (Some(key_id), Some(nonce)) = (
			member.param("keyid").and_then(SfItem::as_str),
			member.param("nonce").and_then(SfItem::as_str),
		) else {
			return Err(malformed("its `keyid` or `nonce` is not a string"));
		};
		let signatures = headers
			.first_raw(HttpSignature::SIGNATURE)
			.and_then(|field| SfDictionary::parse(field).ok())
			.ok_or_else(|| {
				malformed("its `signature` is missing or does not parse")
			})?;
		let Some(SfMember::Item(SfItem::Bytes(mac), mac_params)) =
			signatures.get(label)
		else {
			return Err(malformed("no `signature` member carries its label"));
		};
		if !mac_params.is_empty() {
			return Err(malformed("its `signature` member carries parameters"));
		}
		ReadSignature {
			signature_params: member
				.serialize()
				.map_err(|_| malformed("its parameters do not serialize"))?,
			created: *created,
			key_id: key_id.into(),
			nonce: nonce.into(),
			mac: mac.clone(),
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A keyring over a store holding a fresh ring, and the store.
	async fn keyring() -> (SecretStore, RuntimeKeyring) {
		let store = SecretStore::new(MemorySecretStore::default());
		let secret = SecretRef::new("runtime-key");
		store
			.create(
				&secret,
				RuntimeKeyValue::mint("runtime-key")
					.unwrap()
					.to_value()
					.expose(),
				None,
				SecretRoll::Remint,
			)
			.await
			.unwrap();
		let keyring = RuntimeKeyring::stored(
			"runtime-key",
			StoredSecret::new(store.clone(), secret),
		);
		(store, keyring)
	}

	fn request() -> Request {
		Request::put("/tables/rows/k")
			.with_header_raw("host", "tables.example")
			.with_body("{\"value\":1}")
	}

	/// A signature verifies with its body intact, an empty body included,
	/// and the digest of the body is what the signer set.
	#[beet_core::test]
	async fn round_trips() {
		let (_, keyring) = keyring().await;
		let verified = keyring
			.verify(keyring.sign(request()).await.unwrap())
			.await
			.unwrap();
		verified
			.request_parts()
			.headers()
			.first_raw(ContentDigest::HEADER)
			.unwrap()
			.xpect_eq(ContentDigest::of(b"{\"value\":1}").as_str());
		verified
			.body
			.into_bytes()
			.await
			.unwrap()
			.xpect_eq(bytes::Bytes::from_static(b"{\"value\":1}"));
		let get = Request::get("/tables/rows/k?limit=1")
			.with_header_raw("host", "tables.example");
		keyring
			.verify(keyring.sign(get).await.unwrap())
			.await
			.unwrap();
	}

	/// A verifier holding the old key alone re-reads its ring on the new
	/// key's id, once the window since its last read has passed: a roll
	/// delivered by a deploy, met by a runtime started before it.
	#[beet_core::test]
	async fn an_unknown_id_within_the_window_is_refused() {
		let (store, verifier) = keyring().await;
		verifier.key_ids().await.unwrap();
		let held = RuntimeKeyValue::parse(
			"runtime-key",
			&store
				.get(&SecretRef::new("runtime-key"))
				.await
				.unwrap()
				.unwrap(),
		)
		.unwrap();
		let rolled = held.push_pending("runtime-key").unwrap().deliver();
		store
			.overwrite(
				&SecretRef::new("runtime-key"),
				rolled.to_value().expose(),
				None,
				None,
			)
			.await
			.unwrap();
		let signer = RuntimeKeyring::stored(
			"runtime-key",
			StoredSecret::new(store.clone(), SecretRef::new("runtime-key")),
		);
		// read moments ago, so the verifier does not re-read yet
		verifier
			.verify(signer.sign(request()).await.unwrap())
			.await
			.unwrap_err()
			.xpect_eq(RuntimeKeyRefusal::UnknownKey {
				key: verifier.describe().into(),
				key_id: rolled.key_ids()[0].clone(),
				held: held.key_ids()[0].clone(),
			});
		// a re-read picks the delivered key up
		verifier.reload().await.unwrap();
		verifier
			.verify(signer.sign(request()).await.unwrap())
			.await
			.unwrap();
	}

	/// A refusal is answered `401` with the profile advertised, and read
	/// back as the same refusal.
	#[beet_core::test]
	async fn refusals_round_trip_a_response() {
		let refusal = RuntimeKeyRefusal::Stale {
			key: "runtime key `runtime-key`".into(),
			skew: -61,
		};
		let response = refusal.clone().into_response();
		response.status().xpect_eq(StatusCode::UNAUTHORIZED);
		response
			.headers()
			.first_raw(HttpSignature::ACCEPT)
			.unwrap()
			.xpect_contains("tag=\"beet-runtime-key\"")
			.xpect_contains("\"content-digest\"");
		RuntimeKeyRefusal::from_response(response)
			.await
			.unwrap()
			.xpect_eq(refusal);
		RuntimeKeyRefusal::from_response(Response::ok())
			.await
			.xpect_none();
	}
}
