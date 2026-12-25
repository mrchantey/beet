use crate::prelude::*;
use beet_core::prelude::*;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use std::sync::Arc;

/// A session one secret holds.
pub(crate) trait StoredSession: 'static + Clone + Send + Sync {
	/// The token set.
	fn tokens(&self) -> &OAuthTokens;
	/// The session as its secret's value.
	fn to_secret(&self) -> Result<String>;
}

/// The one place a process holds a session whose refresh token may be good
/// once, shared by every clone. A refresh holds the store's
/// [`lock`](SecretStore::lock), reads the secret again and takes what another
/// holder already refreshed, else redeems, and writes the new session whole
/// before anyone uses it. A secret that no longer holds the session is
/// another holder's sign out or in, which a refresh never undoes
/// ([`OAuthSessionError::Replaced`]).
///
/// A store that refuses the write keeps the session in this process alone,
/// warning once.
pub(crate) struct SessionSlot<S> {
	secret: StoredSecret,
	held: Arc<async_lock::Mutex<Held<S>>>,
	/// Whether the store refused a session, so what it holds is spent.
	unkept: Arc<AtomicBool>,
}

struct Held<S> {
	session: Option<S>,
	refreshed_at: Option<Timestamp>,
}

impl<S> Clone for SessionSlot<S> {
	fn clone(&self) -> Self {
		Self {
			secret: self.secret.clone(),
			held: self.held.clone(),
			unkept: self.unkept.clone(),
		}
	}
}

impl<S: StoredSession> SessionSlot<S> {
	/// How long after a refresh a refused token is taken for one sent before
	/// it, so calls refused together refresh once.
	const REFRESHED_LATELY: Duration = Duration::from_secs(10);

	/// The session `secret` holds.
	pub fn new(secret: StoredSecret) -> Self {
		Self {
			secret,
			held: Arc::new(async_lock::Mutex::new(Held {
				session: None,
				refreshed_at: None,
			})),
			unkept: default(),
		}
	}

	/// Where the session is kept.
	pub fn secret(&self) -> &StoredSecret { &self.secret }

	/// The session with a fresh access token at `now`, refreshed where it is
	/// inside its refresh window or was `refused`. `read` reads what the
	/// secret holds, and `redeem` refreshes a session, answering what its
	/// store is to say of it too, an [`OAuthSessionError::SignedOut`] letting
	/// go of the one held.
	pub async fn fresh(
		&self,
		refused: bool,
		now: Timestamp,
		read: impl Fn(Option<SecretValue>) -> Result<S>,
		redeem: impl FnOnce(S) -> SendBoxedFuture<Result<(S, SecretMeta)>>,
	) -> Result<S> {
		let mut slot = self.held.lock().await;
		let held = match &slot.session {
			Some(session) => session.clone(),
			None => read(self.secret.get().await?)?,
		};
		let lately = slot
			.refreshed_at
			.is_some_and(|at| now < at + Self::REFRESHED_LATELY);
		if held.tokens().is_fresh(now) && (!refused || lately) {
			slot.session = Some(held.clone());
			return held.xok();
		}

		let _lock = self.secret.store().lock(self.secret.secret()).await?;
		// what another holder left, unless this process alone has the latest
		let latest = match self.unkept.load(Ordering::Relaxed) {
			true => held.clone(),
			false => {
				let stored = self.secret.get().await?;
				let Some(Ok(stored)) = stored.map(|text| read(Some(text)))
				else {
					// writing the held one back would undo a sign out, or
					// sign another account out
					slot.session = None;
					return Err(OAuthSessionError::Replaced {
						secret: self.secret.describe(),
					}
					.into());
				};
				stored
			}
		};
		if latest.tokens().access_token() != held.tokens().access_token()
			&& latest.tokens().is_fresh(now)
		{
			slot.session = Some(latest.clone());
			return latest.xok();
		}
		let (refreshed, meta) = match redeem(latest).await {
			Ok(refreshed) => refreshed,
			Err(err) => {
				if OAuthSessionError::is_signed_out(&err) {
					slot.session = None;
				}
				return Err(err);
			}
		};
		if let Err(err) = self.write(&refreshed, meta).await
			&& !self.unkept.swap(true, Ordering::Relaxed)
		{
			warn!(
				"the refreshed session lives in this process alone, since {} \
				 would not keep it ({err}): the next launch signs in again",
				self.secret.describe()
			);
		}
		slot.session = Some(refreshed.clone());
		slot.refreshed_at = Some(now);
		refreshed.xok()
	}

	/// Keep `session`, a new sign in's, in the store and here.
	pub async fn keep(&self, session: S, meta: SecretMeta) -> Result {
		let mut slot = self.held.lock().await;
		let _lock = self.secret.store().lock(self.secret.secret()).await?;
		self.write(&session, meta).await?;
		self.unkept.store(false, Ordering::Relaxed);
		*slot = Held {
			session: Some(session),
			refreshed_at: None,
		};
		OK
	}

	/// Let go of the session, in the store and here.
	pub async fn forget(&self) -> Result {
		let mut slot = self.held.lock().await;
		let _lock = self.secret.store().lock(self.secret.secret()).await?;
		slot.session = None;
		self.secret
			.store()
			.delete(core::slice::from_ref(self.secret.secret()))
			.await?;
		OK
	}

	async fn write(&self, session: &S, meta: SecretMeta) -> Result {
		self.secret
			.store()
			.overwrite(
				self.secret.secret(),
				&session.to_secret()?,
				meta.note.as_deref(),
				meta.roll,
			)
			.await
	}
}
