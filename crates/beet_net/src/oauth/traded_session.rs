use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;

/// The [`RequestAuth`] over tokens a client trades its own id and secret for,
/// no person asked: traded on first use, again as they lapse or are refused,
/// and held by this process alone.
///
/// Every clone shares one trade.
#[derive(Clone)]
pub struct TradedSession {
	flow: OAuthFlow,
	scopes: ScopeSet,
	held: Arc<async_lock::Mutex<Option<OAuthSession>>>,
}

impl core::fmt::Debug for TradedSession {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("TradedSession")
			.field("client_id", &self.flow.client().client_id)
			.field("scopes", &self.scopes)
			.finish_non_exhaustive()
	}
}

impl TradedSession {
	/// How long after a trade a refused token is taken for one sent before it.
	const TRADED_LATELY: Duration = Duration::from_secs(10);

	/// `flow`'s client, trading for `scopes`.
	pub fn new(flow: OAuthFlow, scopes: ScopeSet) -> Self {
		Self {
			flow,
			scopes,
			held: default(),
		}
	}

	/// The tokens held, traded for where there are none good, ie to learn what
	/// was granted.
	pub async fn session(&self) -> Result<OAuthSession> {
		self.fresh(false).await
	}

	async fn fresh(&self, refused: bool) -> Result<OAuthSession> {
		let mut held = self.held.lock().await;
		let now = self.flow.now();
		if let Some(session) = held.as_ref()
			&& session.tokens.is_fresh(now)
			&& (!refused
				|| now < session.tokens.signed_in_at() + Self::TRADED_LATELY)
		{
			return session.clone().xok();
		}
		let session = self.flow.trade(&self.scopes).await?;
		*held = Some(session.clone());
		session.xok()
	}
}

impl RequestAuth for TradedSession {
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

	fn recover(&self, _failure: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			this.fresh(true).await?;
			true.xok()
		})
	}
}
