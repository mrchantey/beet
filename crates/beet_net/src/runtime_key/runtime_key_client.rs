//! [`RuntimeKeyClient`]: an http client signing every request with a runtime
//! key.
use crate::prelude::*;
use beet_core::prelude::*;

/// Sends requests over http signed with a [`RuntimeKeyring`]: how one of a
/// package's runtimes reaches a mount the package keeps to itself, ie
/// `<ServeTables/>` through [`TableWireTransport::http`], which takes one so
/// a table client over http is signed by construction.
///
/// Each attempt is signed afresh (its own `created` and `nonce`), so a
/// resend is never a replay. A refusal answers the typed
/// [`RuntimeKeyRefusal`], and one naming a key the mount does not hold
/// re-reads this ring once and resends: a refusal is definite, the mount
/// never having run the request, so a resend never repeats a write whose
/// outcome is unknown.
///
/// [`Debug`] prints the keyring's, the label and where its ring is read.
#[derive(Debug, Clone)]
pub struct RuntimeKeyClient {
	keyring: RuntimeKeyring,
}

impl RuntimeKeyClient {
	/// A client signing with `keyring`.
	pub fn new(keyring: RuntimeKeyring) -> Self { Self { keyring } }

	/// The keyring this client signs with.
	pub fn keyring(&self) -> &RuntimeKeyring { &self.keyring }

	/// `request` signed and sent, its response answered as the mount gave
	/// it unless it is a refusal.
	///
	/// ## Errors
	/// Errors when the request cannot be signed or sent, and with the
	/// [`RuntimeKeyRefusal`] a mount refused it with, after one re-read of
	/// the ring on an unknown key.
	pub async fn send(&self, request: Request) -> Result<Response> {
		let (parts, body) = request.into_parts();
		let body = body.into_bytes().await?;
		let attempt = || {
			self.attempt(Request::from_parts(
				parts.clone(),
				body.clone().into(),
			))
		};
		match attempt().await? {
			Ok(response) => response.xok(),
			Err(RuntimeKeyRefusal::UnknownKey { .. }) => {
				self.keyring.reload().await?;
				attempt().await?.map_err(BevyError::from)
			}
			Err(refusal) => Err(refusal.into()),
		}
	}

	/// One signed attempt: the response, or the refusal it carried.
	async fn attempt(
		&self,
		request: Request,
	) -> Result<Result<Response, RuntimeKeyRefusal>> {
		let response = self.keyring.sign(request).await?.send().await?;
		if response.status() != StatusCode::UNAUTHORIZED {
			return Ok(Ok(response));
		}
		// a 401 that is not a refusal is answered whole
		let parts = response.parts.clone();
		let bytes = response.body.into_bytes().await?;
		match json_ext::from_slice::<RuntimeKeyRefusal>(&bytes) {
			Ok(refusal) => Ok(Err(refusal)),
			Err(_) => Ok(Ok(Response::from_parts(parts, bytes))),
		}
	}
}

#[cfg(all(
	test,
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A client still holding a ring its mount has settled past is refused
	/// by key id once, re-reads its ring and is answered.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn rereads_its_ring_on_an_unknown_key() {
		let store = SecretStore::new(MemorySecretStore::default());
		let secret = SecretRef::new("runtime-key");
		let old = RuntimeKeyValue::mint("runtime-key").unwrap();
		store
			.create(&secret, old.to_value().expose(), None, SecretRoll::Remint)
			.await
			.unwrap();
		let keyring = || {
			RuntimeKeyring::stored(
				"runtime-key",
				StoredSecret::new(store.clone(), secret.clone()),
			)
		};
		let client = RuntimeKeyClient::new(keyring());
		client.keyring().key_ids().await.unwrap();
		// rolled, delivered and settled while the client held the old ring
		let settled =
			old.push_pending("runtime-key").unwrap().deliver().settle();
		store
			.overwrite(&secret, settled.to_value().expose(), None, None)
			.await
			.unwrap();
		let mount = keyring();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let mount = mount.clone();
				async move {
					match mount.verify(request).await {
						Ok(_) => Response::ok(),
						Err(refusal) => refusal.into_response(),
					}
				}
			},
		))
		.await;
		client
			.send(Request::get(url))
			.await
			.unwrap()
			.status()
			.xpect_eq(StatusCode::OK);
		client
			.keyring()
			.key_ids()
			.await
			.unwrap()
			.xpect_eq(settled.key_ids());
	}
}
