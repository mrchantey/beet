use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// The [`RequestAuth`] over a person's [`OAuthSession`]: read from its secret
/// on first use, its access token placed where the client says.
///
/// - **Refreshed by one holder at a time.** Inside its refresh window, or
///   refused, the session is refreshed under the store's
///   [`lock`](SecretStore::lock): the secret is read again, what another
///   process already refreshed is taken, and only else is the refresh token
///   redeemed, the answer written whole before it is used.
///   [`SecretLock::is_held`] says whether a store can promise that.
/// - **Refused is signed out.** A refresh token the server refuses is let go
///   of and never tried again, here or by the next launch, every later request
///   an [`OAuthSessionError::SignedOut`] until a sign in is
///   [kept](Self::keep), by this process or another.
/// - **Bound to one machine**, since at most vendors a copy ends the original.
///
/// Every clone shares one session. [`Debug`] names the secret, never a token.
#[derive(Clone)]
pub struct RolledSession {
	flow: OAuthFlow,
	slot: SessionSlot<OAuthSession>,
	/// The refresh token the server refused, for a store that would not let
	/// go of it.
	refused: Arc<Mutex<Option<SmolStr>>>,
}

impl StoredSession for OAuthSession {
	fn tokens(&self) -> &OAuthTokens { &self.tokens }
	fn to_secret(&self) -> Result<String> { json_ext::to_string(self) }
}

impl core::fmt::Debug for RolledSession {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("RolledSession")
			.field("client_id", &self.flow.client().client_id)
			.field("secret", &self.slot.secret().describe())
			.finish_non_exhaustive()
	}
}

impl RolledSession {
	/// What a store that keeps a note says of the session.
	const NOTE: &'static str = "OAuth session, rolled on refresh";

	/// The session of `flow`'s client that `secret` holds.
	pub fn new(flow: OAuthFlow, secret: StoredSecret) -> Self {
		Self {
			flow,
			slot: SessionSlot::new(secret),
			refused: default(),
		}
	}

	/// The session kept, `None` where nobody is signed in, without asking the
	/// server.
	///
	/// ## Errors
	/// Errors where the secret holds something else, or another client's
	/// session.
	pub async fn session(&self) -> Result<Option<OAuthSession>> {
		match self.read(self.slot.secret().get().await?) {
			Ok(session) => session.xsome().xok(),
			Err(err) if OAuthSessionError::is_signed_out(&err) => None.xok(),
			Err(err) => Err(err),
		}
	}

	/// Keep `session`, a new sign in's.
	///
	/// ## Errors
	/// Errors where the store would not keep it.
	pub async fn keep(&self, session: OAuthSession) -> Result {
		self.slot.keep(session, self.meta().await).await
	}

	/// Forget the session, ending the grant where the server can, answering
	/// whether it did.
	pub async fn sign_out(&self) -> Result<bool> {
		let client = self.flow.client();
		// a lapsed access token ends nothing
		let is_by_access = client.revoke.is_some()
			&& client.dialect.revokes == RevokedToken::Access;
		let ended = async {
			let Some(held) = self.session().await? else {
				return false.xok();
			};
			let session = match is_by_access {
				true => self.fresh(false).await?,
				false => held,
			};
			self.flow.revoke(&session).await
		};
		let revoked = match ended.await {
			Ok(revoked) => revoked,
			Err(err) => {
				warn!("the grant was not ended: {err}");
				false
			}
		};
		self.slot.forget().await?;
		revoked.xok()
	}

	async fn fresh(&self, refused: bool) -> Result<OAuthSession> {
		let this = self.clone();
		self.slot
			.fresh(
				refused,
				self.flow.now(),
				|value| self.read(value),
				move |session| {
					Box::pin(async move {
						let session = this.redeem(session).await?;
						(session, this.meta().await).xok()
					})
				},
			)
			.await
	}

	/// Refresh `session`, letting go of it for good where the server refuses.
	async fn redeem(&self, session: OAuthSession) -> Result<OAuthSession> {
		let Some(token) = session.tokens.refresh_token().map(SmolStr::new)
		else {
			return Err(self.signed_out().into());
		};
		match self.flow.refresh(&session).await {
			Err(err) if OAuthFlow::is_refused(&err) => {
				warn!(
					"{} was refused a refresh: {err}",
					self.slot.secret().describe()
				);
				*self.refused.lock().unwrap_or_else(|err| err.into_inner()) =
					Some(token);
				let secret = self.slot.secret();
				if let Err(err) = secret
					.store()
					.delete(core::slice::from_ref(secret.secret()))
					.await
				{
					debug!("the refused session stays in its store: {err}");
				}
				Err(self.signed_out().into())
			}
			result => result,
		}
	}

	/// The session `value` holds.
	fn read(&self, value: Option<SecretValue>) -> Result<OAuthSession> {
		let secret = || self.slot.secret().describe();
		let Some(value) = value else {
			return Err(self.signed_out().into());
		};
		// the reader's own error would quote the secret
		let Ok(session) = json_ext::from_str::<OAuthSession>(value.expose())
		else {
			bevybail!(
				"{} does not hold an OAuth session: sign in again",
				secret()
			);
		};
		let client_id = &self.flow.client().client_id;
		if &session.client_id != client_id {
			return Err(OAuthSessionError::AnotherClient {
				secret: secret(),
				held: session.client_id,
				client_id: client_id.clone(),
			}
			.into());
		}
		let refused =
			self.refused.lock().unwrap_or_else(|err| err.into_inner());
		match refused.is_some()
			&& refused.as_deref() == session.tokens.refresh_token()
		{
			true => Err(self.signed_out().into()),
			false => session.xok(),
		}
	}

	/// What the store says of the secret, kept through each write.
	async fn meta(&self) -> SecretMeta {
		let secret = self.slot.secret();
		secret
			.store()
			.meta(secret.secret())
			.await
			.ok()
			.flatten()
			.filter(|meta| meta != &SecretMeta::default())
			.unwrap_or_else(|| SecretMeta::new(Some(Self::NOTE), None))
	}

	fn signed_out(&self) -> OAuthSessionError {
		OAuthSessionError::SignedOut {
			secret: self.slot.secret().describe(),
		}
	}
}

impl RequestAuth for RolledSession {
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>> {
		let this = self.clone();
		Box::pin(async move {
			let session = this.fresh(false).await?;
			this.flow
				.client()
				.placement
				.place(request, session.tokens.access_token())
		})
	}

	/// Refresh, where there is a refresh to be had: a token refused with none
	/// leaves the refusal to say why.
	fn recover(&self, _failure: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			if this.flow.client().refresh == RefreshRule::Absent {
				return false.xok();
			}
			this.fresh(true).await?;
			true.xok()
		})
	}
}
