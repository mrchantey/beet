//! RFC 9421 HTTP message signatures as the spaces protocol uses them: a
//! credential's binding to its key, and the base a MAC is keyed over.
use crate::prelude::*;
use beet_core::prelude::*;

/// The pieces of an RFC 9421 HTTP message signature both spaces profiles
/// share: the signature base (§2.5), and finding the one signature a tag
/// names in `Signature-Input` and `Signature`, labels carrying no meaning
/// (§7.2.5).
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

	/// The signature base over `components`, whose values come in order,
	/// under the serialized `signature_params`.
	pub fn base(
		components: &[(SfItem, SfParams)],
		values: &[&str],
		signature_params: &str,
	) -> Result<String> {
		let mut lines = Vec::with_capacity(components.len() + 1);
		for ((component, params), value) in components.iter().zip(values) {
			lines.push(format!(
				"{}: {}",
				component.serialize(params)?,
				value.trim()
			));
		}
		lines.push(format!("\"@signature-params\": {signature_params}"));
		lines.join("\n").xok()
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

/// A space credential's binding to its key (proposal 0016, "Credential key
/// binding"): an RFC 9421 signature, `ecdsa-p256-sha256`, over exactly
/// `("authorization" "atproto-space-audience")` with
/// `tag="atproto-space-credential"`, signed by the key the credential's
/// `cnf.kid` names. It binds neither method nor uri, so it may be replayed
/// to the same audience, which the credential's short life bounds.
pub struct CredentialSignature;

impl CredentialSignature {
	/// The label a syncer signs under.
	const LABEL: &'static str = "sig";
	/// The signature's tag.
	pub const TAG: &'static str = "atproto-space-credential";
	/// The signature's algorithm.
	const ALG: &'static str = "ecdsa-p256-sha256";
	/// The header naming whose repo or host a credential is used at.
	pub const AUDIENCE: &'static str = "atproto-space-audience";
	/// The authorization scheme a credential is presented under.
	pub const SCHEME: &'static str = "Atproto-Space-Credential";

	fn components() -> Vec<(SfItem, SfParams)> {
		vec![
			(SfItem::String("authorization".into()), vec![]),
			(SfItem::String(Self::AUDIENCE.into()), vec![]),
		]
	}

	/// The four headers presenting `credential` to `audience`, signed by
	/// `key`, each as `(name, value)`.
	pub fn headers(
		credential: &str,
		audience: &str,
		key: &Es256Key,
	) -> Result<Vec<(&'static str, String)>> {
		let authorization = format!("{} {credential}", Self::SCHEME);
		let params = SfMember::InnerList(Self::components(), vec![(
			"tag".into(),
			SfItem::String(Self::TAG.into()),
		)])
		.serialize()?;
		let base = HttpSignature::base(
			&Self::components(),
			&[&authorization, audience],
			&params,
		)?;
		let signature = key.sign(base.as_bytes());
		vec![
			("authorization", authorization),
			(Self::AUDIENCE, audience.to_string()),
			(HttpSignature::INPUT, format!("{}={params}", Self::LABEL)),
			(
				HttpSignature::SIGNATURE,
				SfDictionary(vec![(
					Self::LABEL.into(),
					SfMember::Item(SfItem::Bytes(signature.to_vec()), vec![]),
				)])
				.serialize()?,
			),
		]
		.xok()
	}

	/// The credential `headers` present, its signature verified against
	/// `key`, the key the credential binds: the host's check.
	pub fn verify<'a>(headers: &'a HeaderMap, key: &DidKey) -> Result<&'a str> {
		let (Some(authorization), Some(audience)) = (
			headers.first_raw("authorization"),
			headers.first_raw(Self::AUDIENCE),
		) else {
			bevybail!("a space credential is presented with its audience");
		};
		let found = HttpSignature::find(
			headers,
			Self::TAG,
			&Self::components(),
			Self::ALG,
			Some(&key.to_string()),
		)?;
		let base = HttpSignature::base(
			&Self::components(),
			&[authorization, audience],
			&found.signature_params,
		)?;
		Es256Key::verify(key.public_key(), base.as_bytes(), &found.signature)?;
		let Some((scheme, credential)) = authorization.split_once(' ') else {
			bevybail!("a space credential is `{} <jwt>`", Self::SCHEME);
		};
		if !scheme.eq_ignore_ascii_case(Self::SCHEME) {
			bevybail!("a space credential is presented as `{}`", Self::SCHEME);
		}
		Ok(credential.trim())
	}
}

#[cfg(test)]
mod test {
	use super::super::fixtures;
	use super::*;

	/// The reference credential's headers are signed deterministically
	/// (RFC 6979), so beet's signature is the reference's byte for byte, and
	/// it verifies.
	#[beet_core::test]
	fn signs_as_the_reference() {
		let vectors = fixtures::vectors();
		let vector = &vectors["credentialSignature"];
		let key = Es256Key::from_secret(&Es256Key::encode(&fixtures::unhex(
			vectors["keys"]["syncer"]["sk"].as_str().unwrap(),
		)))
		.unwrap();
		DidKey::of(&key)
			.to_string()
			.xpect_eq(vector["keyDidKey"].as_str().unwrap());
		let jwt = vector["authorization"]
			.as_str()
			.unwrap()
			.strip_prefix("Atproto-Space-Credential ")
			.unwrap();
		let headers = CredentialSignature::headers(
			jwt,
			vector["audience"].as_str().unwrap(),
			&key,
		)
		.unwrap();
		let map = |audience: &str| {
			let mut map = HeaderMap::default();
			for (name, value) in &headers {
				match *name == CredentialSignature::AUDIENCE {
					true => map.set_raw(*name, audience),
					false => map.set_raw(*name, value.clone()),
				}
			}
			map
		};
		for (name, value) in &headers {
			value
				.as_str()
				.xpect_eq(vector["headers"][*name].as_str().unwrap());
		}
		let audience = vector["audience"].as_str().unwrap();
		CredentialSignature::verify(&map(audience), &DidKey::of(&key))
			.unwrap()
			.xpect_eq(jwt);
		// another key, or another audience, is refused
		CredentialSignature::verify(
			&map(audience),
			&DidKey::of(&Es256Key::generate().unwrap()),
		)
		.unwrap_err();
		CredentialSignature::verify(
			&map("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"),
			&DidKey::of(&key),
		)
		.unwrap_err();
	}

	/// The reference signature base, line for line.
	#[beet_core::test]
	fn builds_the_reference_base() {
		let vector = &fixtures::vectors()["credentialSignature"];
		let params = vector["headers"]["signature-input"]
			.as_str()
			.unwrap()
			.strip_prefix("sig=")
			.unwrap();
		HttpSignature::base(
			&CredentialSignature::components(),
			&[
				vector["authorization"].as_str().unwrap(),
				vector["audience"].as_str().unwrap(),
			],
			params,
		)
		.unwrap()
		.xpect_eq(vector["signatureBase"].as_str().unwrap().to_string());
	}
}
