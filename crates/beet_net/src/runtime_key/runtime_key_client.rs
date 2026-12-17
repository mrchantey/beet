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
/// re-reads this ring once and resends, as one refusing a signature that
/// aged past the window on its way, or a request held past the hold behind a
/// stalled mount, resends once signed afresh: a refusal is definite, the
/// mount never having run the request, so a resend never repeats a write
/// whose outcome is unknown.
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
	/// the ring on an unknown key or one fresh signature on an aged or held
	/// one.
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
			// created before the mount's window: it aged on its way, where
			// a clock running ahead (a positive skew) would fail again
			Err(RuntimeKeyRefusal::Stale { skew, .. }) if skew < 0 => {
				attempt().await?.map_err(BevyError::from)
			}
			// held past the hold behind a stalled mount
			Err(RuntimeKeyRefusal::Held { .. }) => {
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
		let url = spawn_mount(keyring(), None).await;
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

	/// A request that aged past the window on its way, or was held past the
	/// hold behind a stalled mount, is refused once, resent signed afresh
	/// and answered, while one refused for a clock running ahead is not
	/// resent.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn resends_a_request_that_aged_on_its_way() {
		let client = RuntimeKeyClient::new(
			RuntimeKeyring::memory("runtime-key").unwrap(),
		);
		let mount = |refusal| spawn_mount(client.keyring().clone(), refusal);
		let stale = |skew| RuntimeKeyRefusal::Stale {
			key: "runtime-key".into(),
			skew,
		};
		let held = RuntimeKeyRefusal::Held {
			key: "runtime-key".into(),
			waited: 900,
		};
		for refusal in [stale(-90), held] {
			client
				.send(Request::get(mount(Some(refusal)).await))
				.await
				.unwrap()
				.status()
				.xpect_eq(StatusCode::OK);
		}
		client
			.send(Request::get(mount(Some(stale(90))).await))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("90s");
	}

	/// A mount verifying with `keyring`, answering `200` to what verifies,
	/// its first request refused with `refusal` where given.
	async fn spawn_mount(
		keyring: RuntimeKeyring,
		refusal: Option<RuntimeKeyRefusal>,
	) -> String {
		let first = std::sync::Arc::new(std::sync::Mutex::new(refusal));
		HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let keyring = keyring.clone();
				let first = first.lock().unwrap().take();
				async move {
					if let Some(refusal) = first {
						return refusal.into_response();
					}
					match keyring.verify(request).await {
						Ok(_) => Response::ok(),
						Err(refusal) => refusal.into_response(),
					}
				}
			},
		))
		.await
	}
}
