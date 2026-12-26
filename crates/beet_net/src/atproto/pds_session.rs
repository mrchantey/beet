//! [`PdsSession`]: a sign in by a name and a password or a code.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// What a PDS answers a sign in with a name and a password
/// (`com.atproto.server.createSession`): the person themself, for what no app
/// is ever let do, ie moving their account. Held in memory alone, and never
/// what an app signs in by, which is [`AtprotoSignIn`].
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdsSession {
	/// The account.
	pub did: Did,
	/// Its handle at the host.
	pub handle: SmolStr,
	access_jwt: SmolStr,
	refresh_jwt: SmolStr,
}

impl core::fmt::Debug for PdsSession {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("PdsSession")
			.field("did", &self.did)
			.field("handle", &self.handle)
			.finish_non_exhaustive()
	}
}

impl PdsSession {
	/// Sign in at the PDS at `url` as `name`, a handle or did, answering the
	/// account there.
	pub async fn sign_in(
		url: &str,
		name: &str,
		password: &str,
	) -> Result<XrpcPds> {
		Self::sign_in_with(url, name, password, None).await
	}

	/// The name a host refuses a password by which wants the code it just
	/// emailed beside it.
	pub const ASKS_CODE: &'static str = "AuthFactorTokenRequired";

	/// [`sign_in`](Self::sign_in), `code` being the one the host emailed as it
	/// refused the password alone ([`ASKS_CODE`](Self::ASKS_CODE)).
	pub async fn sign_in_with(
		url: &str,
		name: &str,
		password: &str,
		code: Option<&str>,
	) -> Result<XrpcPds> {
		let method = "com.atproto.server.createSession";
		let url = url.trim_end_matches('/');
		let mut asked = value!({
			"identifier": name,
			"password": password,
		});
		if let Some(code) = code {
			asked.insert("authFactorToken", code)?;
		}
		let response =
			Request::post(format!("{url}{}", Nsid::xrpc_path(method)))
				.with_json_body(&asked)?
				.send()
				.await?;
		if !response.status().is_ok() {
			return Err(XrpcError::read(method, response).await.into());
		}
		response.json::<Self>().await?.open(url).xok()
	}

	/// The account at the PDS at `url`, this its sign in, renewed as it
	/// lapses.
	pub fn open(self, url: &str) -> XrpcPds {
		XrpcPds::new(self.did.clone())
			.with_endpoint(url)
			.with_auth(Some(PdsSessionAuth {
				url: url.trim_end_matches('/').into(),
				session: Arc::new(async_lock::Mutex::new(self)),
			}))
	}
}

/// A [`PdsSession`] as the credential of each call.
struct PdsSessionAuth {
	url: SmolStr,
	session: Arc<async_lock::Mutex<PdsSession>>,
}

impl RequestAuth for PdsSessionAuth {
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>> {
		let session = self.session.clone();
		Box::pin(async move {
			request
				.with_auth_bearer(&session.lock().await.access_jwt)
				.xok()
		})
	}

	fn recover(&self, failure: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
		let lapsed = failure.code == "ExpiredToken";
		let (url, session) = (self.url.clone(), self.session.clone());
		Box::pin(async move {
			if !lapsed {
				return Ok(false);
			}
			let method = "com.atproto.server.refreshSession";
			let mut session = session.lock().await;
			let response =
				Request::post(format!("{url}{}", Nsid::xrpc_path(method)))
					.with_auth_bearer(&session.refresh_jwt)
					.send()
					.await?;
			if !response.status().is_ok() {
				return Err(XrpcError::read(method, response).await.into());
			}
			*session = response.json::<PdsSession>().await?;
			Ok(true)
		})
	}
}
