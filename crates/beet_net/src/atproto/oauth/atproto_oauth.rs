//! [`AtprotoOAuth`]: a session in a secret store, presented on every call.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// The [`RequestAuth`] an atproto account writes through: the
/// [`AtprotoSession`] its secret holds, read on first use, its access token
/// attached to every call as `Authorization: DPoP <token>` beside a DPoP
/// proof for that exact method and url.
///
/// - **Refresh.** An access token inside its refresh window is refreshed
///   before the call, and one the PDS refuses as expired or invalid is
///   refreshed and the call retried. Refresh tokens are single use, so a
///   refresh holds the store's [`lock`](SecretStore::lock), reads the stored
///   session again and takes one another process already rotated, and each
///   rotated session is written back through the [`SecretStore`] it was
///   read from ([`SecretStore::overwrite`]): this machine's per-user store,
///   the record of the document the launch's environment loaded it from,
///   a stack's parameter. A store that refuses (a session set by
///   hand in the process environment) keeps the rotation in this process
///   alone, warning once: its login is spent when the process ends.
/// - **Nonces.** The PDS's DPoP nonce is kept apart from the authorization
///   server's ([`DpopNonce`]); a `use_dpop_nonce` refusal carries a fresh
///   one and the call is retried with it. A PDS may refuse a call unread,
///   closing the connection while its body is still being sent, so a call
///   carrying a body is never the one that learns the nonce: a bodiless
///   call learns it first.
///
/// [`Debug`] names the account and the secret, never a token.
#[derive(Clone)]
pub struct AtprotoOAuth {
	did: Did,
	secret: StoredSecret,
	session: Arc<async_lock::Mutex<Option<AtprotoSession>>>,
	server_nonce: DpopNonce,
	resource_nonce: DpopNonce,
	/// Whether the store refused a rotated session already, so it warns
	/// once.
	unpersisted: Arc<core::sync::atomic::AtomicBool>,
	clock: fn() -> Timestamp,
}

impl core::fmt::Debug for AtprotoOAuth {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("AtprotoOAuth")
			.field("did", &self.did)
			.field("secret", &self.secret.describe())
			.finish_non_exhaustive()
	}
}

impl AtprotoOAuth {
	/// The scope every session must be granted.
	pub const ATPROTO: &'static str = "atproto";
	/// The scope a beet login asks for: the public repo's collections and
	/// blobs, for what is published; every package space with its
	/// lifecycle, its collections listed so the grant resolves no space type
	/// declaration; and each of the records' methods ([`RecordsClient`]) at
	/// any package's records service, so a visitor signed in calls any
	/// package it opens through its PDS.
	pub const SCOPE: &'static str = "atproto repo:* blob:*/* \
		space:org.beet.space.package?skey=*&collection=*&manage=create&manage=update&manage=delete \
		rpc:org.beet.records.getRecord?aud=* \
		rpc:org.beet.records.listRecords?aud=* \
		rpc:org.beet.records.changeRecord?aud=*";
	/// The error a resource server refuses a lapsed token with.
	const EXPIRED: [&'static str; 3] =
		["ExpiredToken", "InvalidToken", "invalid_token"];

	/// The credential of `did`, its session the value of `secret`.
	pub fn new(did: Did, secret: StoredSecret) -> Self {
		Self {
			did,
			secret,
			session: default(),
			server_nonce: default(),
			resource_nonce: default(),
			unpersisted: default(),
			clock: Timestamp::now,
		}
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The account this credential writes as.
	pub fn did(&self) -> &Did { &self.did }

	/// The session with a fresh access token: read from the secret on first
	/// use, refreshed when inside its refresh window or when `force`d.
	async fn fresh_session(&self, force: bool) -> Result<AtprotoSession> {
		let mut slot = self.session.lock().await;
		let session = match slot.take() {
			Some(session) => session,
			None => self.read_session().await?,
		};
		let now = (self.clock)();
		let session = match force || !session.tokens().is_fresh(now) {
			true => self.refresh(session, now).await?,
			false => session,
		};
		*slot = Some(session.clone());
		session.xok()
	}

	/// Refresh `held` under the store's lock, so across processes one holder
	/// redeems a refresh token: the stored session is read again first, and
	/// one another holder already rotated is taken rather than redeeming
	/// the spent token, refreshed only where it is itself stale.
	async fn refresh(
		&self,
		held: AtprotoSession,
		now: Timestamp,
	) -> Result<AtprotoSession> {
		let _lock = self.secret.store().lock(self.secret.secret()).await?;
		let session = match self.read_session().await {
			Ok(stored)
				if stored.tokens().refresh_token()
					!= held.tokens().refresh_token() =>
			{
				if stored.tokens().is_fresh(now) {
					return stored.xok();
				}
				stored
			}
			_ => held,
		};
		let refreshed = session.refresh(&self.server_nonce, now).await?;
		self.persist(&refreshed).await;
		refreshed.xok()
	}

	/// The session the secret holds, refused when it is for another account.
	async fn read_session(&self) -> Result<AtprotoSession> {
		let text = self.secret.get().await?.ok_or_else(|| {
			bevyhow!(
				"{} writes with the atproto OAuth session in {}, which is not \
				 set: sign in with `beet atproto/login` and seal what it prints",
				self.did,
				self.secret.describe()
			)
		})?;
		let session =
			AtprotoSession::parse(&self.secret.describe(), text.expose())?;
		if session.did != self.did {
			bevybail!(
				"{} holds a session for {}, not {}",
				self.secret.describe(),
				session.did,
				self.did
			);
		}
		session.xok()
	}

	/// Learn the PDS's nonce from a bodiless call to the origin of `url`, the
	/// `use_dpop_nonce` refusal of its `getSession` carrying it. A probe that
	/// fails learns nothing, and the call it precedes is refused as before.
	async fn learn_resource_nonce(
		&self,
		url: &Url,
		session: &AtprotoSession,
	) -> Result {
		let Some(authority) = url.authority() else {
			return Ok(());
		};
		let probe =
			format!("{}://{authority}/xrpc/com.atproto.server.getSession", url.scheme());
		let token = session.tokens().access_token().to_string();
		let proof = DpopProof {
			method: "GET",
			url: &probe,
			nonce: None,
			access_token: Some(&token),
		}
		.sign(&session.dpop_key()?, (self.clock)())?;
		if let Ok(response) = Request::get(probe.as_str())
			.with_header_raw("Authorization", &format!("DPoP {token}"))
			.with_header_raw("DPoP", &proof)
			.send()
			.await
		{
			self.resource_nonce.update(response.headers());
		}
		Ok(())
	}

	/// Write a rotated session back, warning once where the store refuses.
	async fn persist(&self, session: &AtprotoSession) {
		let written = match session.to_secret() {
			Ok(value) => {
				self.secret
					.store()
					.overwrite(
						self.secret.secret(),
						&value,
						Some("atproto OAuth session, rotated on refresh"),
						Some(SecretRoll::manual("beet atproto/login")),
					)
					.await
			}
			Err(err) => Err(err),
		};
		if let Err(err) = written
			&& !self
				.unpersisted
				.swap(true, core::sync::atomic::Ordering::Relaxed)
		{
			warn!(
				"the refreshed atproto session of {} lives in this process \
				 alone, since {} would not keep it ({err}): the next launch \
				 signs in again",
				self.did,
				self.secret.describe()
			);
		}
	}
}

impl RequestAuth for AtprotoOAuth {
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>> {
		let this = self.clone();
		Box::pin(async move {
			let session = this.fresh_session(false).await?;
			if this.resource_nonce.get().is_none()
				&& !matches!(&request.body, Body::Bytes(bytes) if bytes.is_empty())
			{
				this.learn_resource_nonce(request.url(), &session).await?;
			}
			let url = request.url().to_string();
			let method = request.method().into_http().as_str().to_string();
			let token = session.tokens().access_token().to_string();
			let proof = DpopProof {
				method: &method,
				url: &url,
				nonce: this.resource_nonce.get().as_deref(),
				access_token: Some(&token),
			}
			.sign(&session.dpop_key()?, (this.clock)())?;
			request
				.with_header_raw("Authorization", &format!("DPoP {token}"))
				.with_header_raw("DPoP", &proof)
				.xok()
		})
	}

	fn recover(&self, failure: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		let failure = failure.clone();
		Box::pin(async move {
			let challenge =
				failure.header("www-authenticate").unwrap_or_default();
			if (failure.code == DpopNonce::USE_NONCE
				|| challenge.contains(DpopNonce::USE_NONCE))
				&& this.resource_nonce.update(&failure.headers)
			{
				return Ok(true);
			}
			if Self::EXPIRED.contains(&failure.code.as_str())
				|| challenge.contains("invalid_token")
			{
				this.fresh_session(true).await?;
				return Ok(true);
			}
			Ok(false)
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A login grants a call of each of the records' methods.
	#[beet_core::test]
	fn grants_the_records_methods() {
		for method in [
			RecordsClient::GET_RECORD,
			RecordsClient::LIST_RECORDS,
			RecordsClient::CHANGE_RECORD,
		] {
			AtprotoOAuth::SCOPE
				.split(' ')
				.any(|scope| scope == format!("rpc:{method}?aud=*"))
				.xpect_true();
		}
	}
}
