//! [`WebSigningKey`]: a P-256 signing key the browser holds and never shows.

use crate::prelude::*;
use js_sys::Array;
use js_sys::Object;
use js_sys::Promise;
use js_sys::Reflect;
use js_sys::Uint8Array;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::CryptoKey;
use web_sys::SubtleCrypto;

/// A P-256 ECDSA key pair of the browser's own
/// [Web Crypto](https://developer.mozilla.org/en-US/docs/Web/API/SubtleCrypto),
/// its private half not extractable: a script of the origin can ask it to
/// sign and can never read it, so a key stolen from a page is no use away
/// from the browser that made it.
///
/// Kept by storing [`private_key`](Self::private_key) in IndexedDB, which
/// holds a key as itself, beside the public [`point`](Self::point).
#[derive(Debug, Clone)]
pub struct WebSigningKey {
	private_key: CryptoKey,
	point: [u8; 65],
}

impl WebSigningKey {
	/// A fresh key.
	///
	/// ## Errors
	/// Errors where this scope has no Web Crypto, ie an insecure origin.
	pub async fn generate() -> Result<Self> {
		let algorithm = Self::object(&[
			("name", "ECDSA".into()),
			("namedCurve", "P-256".into()),
		])?;
		let usages = Array::of1(&"sign".into());
		let pair = Self::subtle()?
			.generate_key_with_object(&algorithm, false, &usages)
			.map_jserr()?
			.xmap(Self::settle)
			.await?;
		let half = |name: &str| {
			Reflect::get(&pair, &name.into())
				.map_jserr()
				.map(JsCast::unchecked_into::<CryptoKey>)
		};
		// a public key is always extractable
		let point = Self::subtle()?
			.export_key("raw", &half("publicKey")?)
			.map_jserr()?
			.xmap(Self::settle)
			.await?;
		let point: [u8; 65] =
			Uint8Array::new(&point).to_vec().try_into().map_err(|_| {
				bevyhow!("web crypto: a P-256 public key is 65 bytes")
			})?;
		Self {
			private_key: half("privateKey")?,
			point,
		}
		.xok()
	}

	/// The key whose private half a store kept as `private_key`, its public
	/// `point` beside it.
	///
	/// ## Errors
	/// Errors where `private_key` is no key.
	pub fn from_parts(private_key: JsValue, point: [u8; 65]) -> Result<Self> {
		Self {
			private_key: private_key
				.dyn_into()
				.map_err(|_| bevyhow!("web crypto: not a key"))?,
			point,
		}
		.xok()
	}

	/// The private half, to keep in IndexedDB: a handle to the key, never its
	/// bytes.
	pub fn private_key(&self) -> &JsValue { self.private_key.as_ref() }

	/// The public key as an uncompressed SEC1 point, `0x04 || x || y`.
	pub fn point(&self) -> &[u8; 65] { &self.point }

	/// The ECDSA P-256 SHA-256 signature of `message`, the 64 byte `r || s`.
	pub async fn sign(&self, message: &[u8]) -> Result<[u8; 64]> {
		let algorithm = Self::object(&[
			("name", "ECDSA".into()),
			("hash", "SHA-256".into()),
		])?;
		let signature = Self::subtle()?
			.sign_with_object_and_u8_array(
				&algorithm,
				&self.private_key,
				message,
			)
			.map_jserr()?
			.xmap(Self::settle)
			.await?;
		Uint8Array::new(&signature)
			.to_vec()
			.try_into()
			.map_err(|_| bevyhow!("web crypto: a P-256 signature is 64 bytes"))
	}

	/// This scope's `crypto.subtle`, a tab's or a worker's.
	fn subtle() -> Result<SubtleCrypto> {
		Reflect::get(&js_sys::global(), &"crypto".into())
			.and_then(|crypto| Reflect::get(&crypto, &"subtle".into()))
			.ok()
			.filter(|subtle| !subtle.is_undefined() && !subtle.is_null())
			.map(JsCast::unchecked_into)
			.ok_or_else(|| {
				bevyhow!("web crypto: not supported, ie an insecure origin")
			})
	}

	fn object(fields: &[(&str, JsValue)]) -> Result<Object> {
		let object = Object::new();
		for (key, value) in fields {
			Reflect::set(&object, &(*key).into(), value).map_jserr()?;
		}
		object.xok()
	}

	async fn settle(promise: Promise) -> Result<JsValue> {
		JsFuture::from(promise).await.map_jserr()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A key signs, survives its parts, and its private half is refused an
	/// export.
	#[crate::test]
	async fn signs_and_is_never_read_out() {
		let key = WebSigningKey::generate().await.unwrap();
		key.point()[0].xpect_eq(4);
		let key = WebSigningKey::from_parts(
			key.private_key().clone(),
			*key.point(),
		)
		.unwrap();
		key.sign(b"beets").await.unwrap().len().xpect_eq(64);
		js_sys::Reflect::get(key.private_key(), &"extractable".into())
			.unwrap()
			.as_bool()
			.xpect_eq(Some(false));
	}
}
