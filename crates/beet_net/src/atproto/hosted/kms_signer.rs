//! [`KmsSigner`]: a rotation key AWS keeps and never gives up.
use crate::prelude::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use beet_core::prelude::*;

/// A [`PlcSigner`]'s key in AWS KMS, an asymmetric `ECC_NIST_P256` key for
/// `SIGN_VERIFY`: whoever takes over the machine may sign while they hold
/// it, and holds no key once they are out.
#[derive(Debug, Clone)]
pub struct KmsSigner {
	client: AwsClient,
	/// The key's ARN.
	key: SmolStr,
	did_key: DidKey,
}

impl KmsSigner {
	/// What comes before the point of a P-256 key in the DER every service
	/// writes one as, RFC 5480.
	const SPKI: [u8; 26] = [
		0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
		0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03,
		0x42, 0x00,
	];

	/// The signer of the key `arn`, in the region it names, signed for as
	/// the launch's own identity.
	///
	/// ## Errors
	/// Errors where `arn` is no key's, or the key is of another kind.
	pub async fn open(arn: &str) -> Result<Self> {
		// arn:aws:kms:<region>:<account>:key/<id>
		let region = arn
			.strip_prefix("arn:")
			.and_then(|rest| rest.split(':').nth(2))
			.filter(|region| !region.is_empty())
			.ok_or_else(|| {
				bevyhow!("`{arn}` is no KMS key: name it by its ARN")
			})?;
		let client = AwsClient::new(AwsService::KMS, region);
		Self::over(client, arn).await
	}

	/// The signer of the key `arn` reached through `client`.
	pub async fn over(client: AwsClient, arn: &str) -> Result<Self> {
		let answer = client
			.call_json("GetPublicKey", &value!({ "KeyId": arn }))
			.await?;
		let spki = STANDARD.decode(answer["PublicKey"].as_str()?)?;
		let Some(point) = spki.strip_prefix(&Self::SPKI) else {
			bevybail!(
				"the KMS key `{arn}` is no P-256 key: make one of key spec \
				 `ECC_NIST_P256` and usage `SIGN_VERIFY`"
			);
		};
		Self {
			client,
			key: arn.into(),
			did_key: DidKey::new(p256::PublicKey::from_sec1_bytes(point)?),
		}
		.xok()
	}
}

impl PlcSignerProvider for KmsSigner {
	fn did_key(&self) -> DidKey { self.did_key.clone() }

	fn sign(&self, message: Vec<u8>) -> SendBoxedFuture<Result<[u8; 64]>> {
		let this = self.clone();
		Box::pin(async move {
			let answer = this
				.client
				.call_json(
					"Sign",
					&value!({
						"KeyId": (this.key.as_str()),
						"Message": (STANDARD.encode(&message)),
						"MessageType": "RAW",
						"SigningAlgorithm": "ECDSA_SHA_256",
					}),
				)
				.await?;
			let signature = p256::ecdsa::Signature::from_der(
				&STANDARD.decode(answer["Signature"].as_str()?)?,
			)?;
			// KMS answers either half, and the directory takes the low one
			let signature: [u8; 64] =
				signature.normalize_s().to_bytes().into();
			signature.xok()
		})
	}
}
