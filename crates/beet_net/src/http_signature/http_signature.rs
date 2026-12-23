//! RFC 9421's signature base, its components and the one MAC every profile
//! keys over it.
use crate::prelude::*;
use beet_core::prelude::*;
use hmac::KeyInit;
use hmac::Mac;

/// The pieces of an RFC 9421 HTTP message signature every profile shares:
/// the signature base (§2.5), each covered component's value (§2.1, §2.2),
/// and finding the one signature a tag names in `Signature-Input` and
/// `Signature`, labels carrying no meaning (§7.2.5).
pub struct HttpSignature;

/// A signature found by its tag: its serialized parameters and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSignature {
	/// The signature parameters as covered, `@signature-params`.
	pub signature_params: String,
	/// The signature or MAC bytes.
	pub signature: Vec<u8>,
}

impl HttpSignature {
	/// The header naming each signature's covered components.
	pub const INPUT: &'static str = "signature-input";
	/// The header carrying each signature.
	pub const SIGNATURE: &'static str = "signature";
	/// The header asking for a signature, as a request asks a response or a
	/// refusal advertises what it accepts.
	pub const ACCEPT: &'static str = "accept-signature";

	/// The signature base over `components`, whose values come in order,
	/// under the serialized `signature_params`.
	pub fn base(
		components: &[(SfItem, SfParams)],
		values: &[impl AsRef<str>],
		signature_params: &str,
	) -> Result<String> {
		if components.len() != values.len() {
			bevybail!(
				"a signature base covers {} components but was given {} values",
				components.len(),
				values.len()
			);
		}
		let mut lines = Vec::with_capacity(components.len() + 1);
		for ((component, params), value) in components.iter().zip(values) {
			lines.push(format!(
				"{}: {}",
				component.serialize(params)?,
				value.as_ref().trim()
			));
		}
		lines.push(format!("\"@signature-params\": {signature_params}"));
		lines.join("\n").xok()
	}

	/// The signature base over `components` read off `parts`, see
	/// [`value`](Self::value).
	pub fn request_base(
		parts: &RequestParts,
		components: &[(SfItem, SfParams)],
		signature_params: &str,
	) -> Result<String> {
		let values = components
			.iter()
			.map(|component| Self::value(parts, component))
			.collect::<Result<Vec<_>>>()?;
		Self::base(components, &values, signature_params)
	}

	/// The value `component` covers in `parts`: a [`DerivedComponent`] read
	/// off the request, else the header field of that name.
	pub fn value(
		parts: &RequestParts,
		component: &(SfItem, SfParams),
	) -> Result<String> {
		let (SfItem::String(name), params) = component else {
			bevybail!("a covered component is named by a string");
		};
		match name.starts_with('@') {
			true => {
				if !params.is_empty() {
					bevybail!(
						"the derived component `{name}` takes no parameters"
					);
				}
				DerivedComponent::parse(name)?.value(parts)
			}
			false => Self::header_value(parts.headers(), component),
		}
	}

	/// The value of the header field `component` names (§2.1): each of its
	/// lines trimmed and joined by `, `, or re-serialized as a dictionary
	/// when flagged `sf`, the one parameter the profiles use.
	pub fn header_value(
		headers: &HeaderMap,
		component: &(SfItem, SfParams),
	) -> Result<String> {
		let (SfItem::String(name), params) = component else {
			bevybail!("a covered component is named by a string");
		};
		if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
			bevybail!("the covered component `{name}` is not lowercase");
		}
		let Some(lines) =
			headers.get_raw(name).filter(|lines| !lines.is_empty())
		else {
			bevybail!("the covered header `{name}` is absent");
		};
		let joined = lines
			.iter()
			.map(|line| line.trim())
			.collect::<Vec<_>>()
			.join(", ");
		match params.as_slice() {
			[] => joined.xok(),
			[(flag, SfItem::Boolean(true))] if flag == "sf" => {
				SfDictionary::parse(&joined)?.serialize()
			}
			_ => bevybail!(
				"the covered header `{name}` takes a parameter the profiles do not use"
			),
		}
	}

	/// The inner list members of `field` tagged `tag`, by label.
	pub fn tagged<'a>(
		field: &'a SfDictionary,
		tag: &str,
	) -> Vec<(&'a SmolStr, &'a SfMember)> {
		field
			.0
			.iter()
			.filter(|(_, member)| {
				matches!(member, SfMember::InnerList(..))
					&& member.param("tag").and_then(SfItem::as_str) == Some(tag)
			})
			.map(|(label, member)| (label, member))
			.collect()
	}

	/// The one signature in `headers` tagged `tag`, refused unless it covers
	/// exactly `components` in order, its `alg` (when given) is `alg` and its
	/// `keyid` (when given) is `key_id`.
	pub fn find(
		headers: &HeaderMap,
		tag: &str,
		components: &[(SfItem, SfParams)],
		alg: &str,
		key_id: Option<&str>,
	) -> Result<FoundSignature> {
		let (Some(input), Some(signature)) = (
			headers.first_raw(Self::INPUT),
			headers.first_raw(Self::SIGNATURE),
		) else {
			bevybail!("no signature headers carry one tagged `{tag}`");
		};
		let inputs = SfDictionary::parse(input)?;
		let signatures = SfDictionary::parse(signature)?;
		let tagged = Self::tagged(&inputs, tag);
		let (label, member) = match tagged.as_slice() {
			[one] => *one,
			[] => bevybail!("no signature is tagged `{tag}`"),
			_ => bevybail!("more than one signature tagged `{tag}`"),
		};
		let SfMember::InnerList(covered, _) = member else {
			unreachable!("tagged answers inner lists alone");
		};
		let strip = |items: &[(SfItem, SfParams)]| {
			items
				.iter()
				.map(|(item, _)| item.clone())
				.collect::<Vec<_>>()
		};
		// components compare with their parameters, ie the `sf` flag
		if covered != components {
			bevybail!(
				"a signature tagged `{tag}` covers {:?}, not exactly {:?}",
				strip(covered),
				strip(components)
			);
		}
		if member
			.param("alg")
			.is_some_and(|found| found.as_str() != Some(alg))
		{
			bevybail!("a signature tagged `{tag}` is not `{alg}`");
		}
		if let (Some(found), Some(key_id)) = (member.param("keyid"), key_id)
			&& found.as_str() != Some(key_id)
		{
			bevybail!("a signature tagged `{tag}` names another key");
		}
		let Some(SfMember::Item(SfItem::Bytes(bytes), params)) =
			signatures.get(label)
		else {
			bevybail!(
				"the signature labelled `{label}` is missing or malformed"
			);
		};
		if !params.is_empty() {
			bevybail!("the signature labelled `{label}` carries parameters");
		}
		FoundSignature {
			signature_params: member.serialize()?,
			signature: bytes.clone(),
		}
		.xok()
	}
}

/// A component RFC 9421 derives from the request itself rather than a
/// header (§2.2), the four that name its target: covered together they bind
/// a signature to one method on one resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedComponent {
	/// `@method`, the method as sent, ie `POST`.
	Method,
	/// `@authority`, the host and any port other than the scheme's default,
	/// lowercased: the url's authority, else the `host` header a served
	/// request carries.
	Authority,
	/// `@path`, the absolute path percent-encoded, `/` when empty.
	Path,
	/// `@query`, `?` and the query string, `?` alone when there is none.
	Query,
}

impl DerivedComponent {
	/// The component's name, ie `@method`.
	pub const fn name(&self) -> &'static str {
		match self {
			Self::Method => "@method",
			Self::Authority => "@authority",
			Self::Path => "@path",
			Self::Query => "@query",
		}
	}

	/// The derived component `name`, refusing the ones no profile covers.
	pub fn parse(name: &str) -> Result<Self> {
		match name {
			"@method" => Self::Method,
			"@authority" => Self::Authority,
			"@path" => Self::Path,
			"@query" => Self::Query,
			other => {
				bevybail!(
					"the derived component `{other}` is not one beet covers"
				)
			}
		}
		.xok()
	}

	/// The component as a signature lists it, ie `"@method"`.
	pub fn component(&self) -> (SfItem, SfParams) {
		(SfItem::String(self.name().into()), vec![])
	}

	/// The component's value in `parts`.
	pub fn value(&self, parts: &RequestParts) -> Result<String> {
		match self {
			Self::Method => parts.method().as_str().to_string(),
			Self::Authority => Self::authority(parts)?,
			Self::Path => match parts.path_string() {
				path if path.is_empty() => "/".to_string(),
				path => path,
			},
			Self::Query => format!("?{}", parts.query_string()),
		}
		.xok()
	}

	/// `@authority` (§2.2.3): lowercased, the scheme's default port dropped.
	fn authority(parts: &RequestParts) -> Result<String> {
		let Some(authority) = parts
			.url()
			.authority()
			.filter(|authority| !authority.is_empty())
			.or_else(|| parts.headers().first_raw("host"))
			.map(str::trim)
			.filter(|authority| !authority.is_empty())
		else {
			bevybail!(
				"`@authority` needs a request naming its host in its url or its `host` header"
			);
		};
		let authority = authority.to_ascii_lowercase();
		match parts.url().scheme().default_port() {
			Some(port) => authority
				.strip_suffix(&format!(":{port}"))
				.map(str::to_string)
				.unwrap_or(authority),
			None => authority,
		}
		.xok()
	}
}

/// `hmac-sha256` (RFC 9421 §3.3.3), the one MAC every profile keys a
/// signature base with: computed, and checked in constant time.
pub struct HmacSha256;

impl HmacSha256 {
	/// The algorithm's name in a signature's `alg` parameter.
	pub const ALG: &'static str = "hmac-sha256";

	/// The MAC of `message` under `key`.
	pub fn sign(key: &[u8], message: &[u8]) -> [u8; 32] {
		let mut mac = Self::keyed(key);
		mac.update(message);
		mac.finalize().into_bytes().into()
	}

	/// Whether `mac` is the MAC of `message` under `key`, compared in
	/// constant time.
	pub fn verify(key: &[u8], message: &[u8], mac: &[u8]) -> bool {
		let mut keyed = Self::keyed(key);
		keyed.update(message);
		keyed.verify_slice(mac).is_ok()
	}

	fn keyed(key: &[u8]) -> hmac::Hmac<sha2::Sha256> {
		hmac::Hmac::<sha2::Sha256>::new_from_slice(key)
			.unwrap_or_else(|_| unreachable!("hmac takes a key of any length"))
	}
}

/// HMAC-SHA1 (RFC 2104), which older webhooks are still signed with, ie
/// Trello's and Twilio's: computed, and checked in constant time. A MAC's
/// strength never rested on collisions, yet nothing new is keyed with it,
/// [`HmacSha256`] being that.
pub struct HmacSha1;

impl HmacSha1 {
	/// The MAC of `message` under `key`.
	pub fn sign(key: &[u8], message: &[u8]) -> [u8; 20] {
		let mut mac = Self::keyed(key);
		mac.update(message);
		mac.finalize().into_bytes().into()
	}

	/// Whether `mac` is the MAC of `message` under `key`, compared in
	/// constant time.
	pub fn verify(key: &[u8], message: &[u8], mac: &[u8]) -> bool {
		let mut keyed = Self::keyed(key);
		keyed.update(message);
		keyed.verify_slice(mac).is_ok()
	}

	fn keyed(key: &[u8]) -> hmac::Hmac<sha1::Sha1> {
		hmac::Hmac::<sha1::Sha1>::new_from_slice(key)
			.unwrap_or_else(|_| unreachable!("hmac takes a key of any length"))
	}
}

/// `ed25519` (RFC 8032, RFC 9421 §3.3.6), checked and never signed: how a
/// service proves a message with a public key it publishes, ie Discord's
/// interactions.
pub struct Ed25519;

impl Ed25519 {
	/// The algorithm's name in a signature's `alg` parameter.
	pub const ALG: &'static str = "ed25519";

	/// Whether `signature` is `public_key`'s over `message`, a key or a
	/// signature that is not one being none. Strict, so a weak key signs
	/// nothing.
	pub fn verify(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
		let Ok(public_key) = <[u8; 32]>::try_from(public_key) else {
			return false;
		};
		let Ok(signature) = <[u8; 64]>::try_from(signature) else {
			return false;
		};
		ed25519_dalek::VerifyingKey::from_bytes(&public_key).is_ok_and(|key| {
			key.verify_strict(
				message,
				&ed25519_dalek::Signature::from_bytes(&signature),
			)
			.is_ok()
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use base64::Engine;

	/// RFC 2202's second case, and a MAC of another message, key or length
	/// refused.
	#[beet_core::test]
	fn signs_rfc_2202() {
		let message = b"what do ya want for nothing?";
		let mac = HmacSha1::sign(b"Jefe", message);
		digest_ext::to_hex(&mac)
			.xpect_eq("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
		HmacSha1::verify(b"Jefe", message, &mac).xpect_true();
		HmacSha1::verify(b"Jefe", b"another", &mac).xpect_false();
		HmacSha1::verify(b"another", message, &mac).xpect_false();
		HmacSha1::verify(b"Jefe", message, &mac[..19]).xpect_false();
	}

	/// RFC 8032 §7.1's second case, and another message, a cut signature and
	/// the identity point's key refused.
	#[beet_core::test]
	fn verifies_rfc_8032() {
		let hex = |text: &str| digest_ext::from_hex(text).unwrap();
		let key = hex(
			"3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
		);
		let signature = hex(
			"92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
			085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
		);
		Ed25519::verify(&key, &[0x72], &signature).xpect_true();
		Ed25519::verify(&key, &[0x73], &signature).xpect_false();
		Ed25519::verify(&key, &[0x72], &signature[..63]).xpect_false();
		Ed25519::verify(&key[..31], &[0x72], &signature).xpect_false();
		let mut identity = [0u8; 32];
		identity[0] = 1;
		Ed25519::verify(&identity, &[0x72], &signature).xpect_false();
	}

	/// RFC 9421 appendix B.1.5's shared secret.
	const SHARED_SECRET: &str = "uzvJfB4u3N0Jy4T7NZ75MDVcr8zSTInedJtkgcu46YW4XByzNJjxBdtjUkdJPBtbmHhIDi6pcl8jsasjlTMtDQ==";

	/// RFC 9421 appendix B.2's request, as a server receives it.
	fn rfc_request() -> RequestParts {
		let mut parts = RequestParts::post("/foo?param=Value&Pet=dog");
		let headers = parts.headers_mut();
		headers.set_raw("host", "example.com");
		headers.set_raw("date", "Tue, 20 Apr 2021 02:07:55 GMT");
		headers.set_raw("content-type", "application/json");
		headers.set_raw("content-length", "18");
		parts
	}

	fn covers(names: &[&str]) -> Vec<(SfItem, SfParams)> {
		names
			.iter()
			.map(|name| (SfItem::String((*name).into()), vec![]))
			.collect()
	}

	fn value(parts: &RequestParts, component: DerivedComponent) -> String {
		HttpSignature::value(parts, &component.component()).unwrap()
	}

	/// Appendix B.2.5, `hmac-sha256` under `test-shared-secret`, byte for
	/// byte: the base, the MAC, and the MAC verifying.
	#[beet_core::test]
	fn signs_rfc_9421_b_2_5() {
		let components = covers(&["date", "@authority", "content-type"]);
		let params = SfMember::InnerList(components.clone(), vec![
			("created".into(), SfItem::Integer(1618884473)),
			("keyid".into(), SfItem::String("test-shared-secret".into())),
		])
		.serialize()
		.unwrap();
		params.clone().xpect_eq(
			r#"("date" "@authority" "content-type");created=1618884473;keyid="test-shared-secret""#
				.to_string(),
		);
		let base =
			HttpSignature::request_base(&rfc_request(), &components, &params)
				.unwrap();
		base.clone().xpect_eq(
			[
				r#""date": Tue, 20 Apr 2021 02:07:55 GMT"#,
				r#""@authority": example.com"#,
				r#""content-type": application/json"#,
				r#""@signature-params": ("date" "@authority" "content-type");created=1618884473;keyid="test-shared-secret""#,
			]
			.join("\n"),
		);
		let key = base64::engine::general_purpose::STANDARD
			.decode(SHARED_SECRET)
			.unwrap();
		let mac = HmacSha256::sign(&key, base.as_bytes());
		SfDictionary(vec![(
			"sig-b25".into(),
			SfMember::Item(SfItem::Bytes(mac.to_vec()), vec![]),
		)])
		.to_string()
		.xpect_eq("sig-b25=:pxcQw6G3AjtMBQjwo8XzkZf/bws5LelbaMk5rGIGtE8=:");
		HmacSha256::verify(&key, base.as_bytes(), &mac).xpect_true();
		HmacSha256::verify(&key, b"another base", &mac).xpect_false();
		HmacSha256::verify(b"another key", base.as_bytes(), &mac).xpect_false();
		HmacSha256::verify(&key, base.as_bytes(), &mac[..31]).xpect_false();
	}

	#[beet_core::test]
	fn derives_method() {
		value(&rfc_request(), DerivedComponent::Method).xpect_eq("POST");
		value(&RequestParts::get("/"), DerivedComponent::Method)
			.xpect_eq("GET");
	}

	/// The url's authority first, lowercased and its default port dropped,
	/// else the `host` header.
	#[beet_core::test]
	fn derives_authority() {
		value(&rfc_request(), DerivedComponent::Authority)
			.xpect_eq("example.com");
		value(
			&RequestParts::get("https://WWW.Example.com:443/path"),
			DerivedComponent::Authority,
		)
		.xpect_eq("www.example.com");
		value(
			&RequestParts::get("http://127.0.0.1:8337/path"),
			DerivedComponent::Authority,
		)
		.xpect_eq("127.0.0.1:8337");
		// neither a url nor a header naming the host
		HttpSignature::value(
			&RequestParts::get("/path"),
			&DerivedComponent::Authority.component(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("host");
	}

	#[beet_core::test]
	fn derives_path() {
		value(&rfc_request(), DerivedComponent::Path).xpect_eq("/foo");
		value(
			&RequestParts::get("https://example.com"),
			DerivedComponent::Path,
		)
		.xpect_eq("/");
		value(&RequestParts::get("/a%20b/c/?x=1"), DerivedComponent::Path)
			.xpect_eq("/a%20b/c/");
	}

	/// The query in order with its leading `?`, and `?` alone when empty
	/// (§2.2.7).
	#[beet_core::test]
	fn derives_query() {
		value(&rfc_request(), DerivedComponent::Query)
			.xpect_eq("?param=Value&Pet=dog");
		value(&RequestParts::get("/path"), DerivedComponent::Query)
			.xpect_eq("?");
	}

	#[beet_core::test]
	fn refuses_what_no_profile_covers() {
		let parts = rfc_request();
		HttpSignature::value(
			&parts,
			&(SfItem::String("@target-uri".into()), vec![]),
		)
		.unwrap_err();
		HttpSignature::value(
			&parts,
			&(SfItem::String("@method".into()), vec![(
				"req".into(),
				SfItem::Boolean(true),
			)]),
		)
		.unwrap_err();
		HttpSignature::value(
			&parts,
			&(SfItem::String("x-absent".into()), vec![]),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("absent");
		HttpSignature::value(&parts, &(SfItem::String("Date".into()), vec![]))
			.unwrap_err();
	}

	/// Header lines are trimmed and joined, and an `sf` field re-serialized.
	#[beet_core::test]
	fn reads_header_values() {
		let mut headers = HeaderMap::default();
		headers.set_raw("x-list", " a ");
		headers.set_raw("x-list", "b");
		headers.set_raw("x-dict", "a=1 ,b=( \"x\"  \"y\" )");
		HttpSignature::header_value(
			&headers,
			&(SfItem::String("x-list".into()), vec![]),
		)
		.unwrap()
		.xpect_eq("a, b");
		HttpSignature::header_value(
			&headers,
			&(SfItem::String("x-dict".into()), vec![(
				"sf".into(),
				SfItem::Boolean(true),
			)]),
		)
		.unwrap()
		.xpect_eq(r#"a=1, b=("x" "y")"#);
	}
}
