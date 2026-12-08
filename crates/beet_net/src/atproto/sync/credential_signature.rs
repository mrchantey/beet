//! A space credential's binding to its key, a profile over
//! `crate::http_signature`.
use crate::prelude::*;
use beet_core::prelude::*;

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
