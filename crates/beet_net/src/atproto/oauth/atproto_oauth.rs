//! [`AtprotoOAuth`]: a session in a secret store, presented on every call.
use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;

/// The [`RequestAuth`] an atproto account writes through: the
/// [`AtprotoSession`] its secret holds, read on first use, its access token
/// attached to every call as `Authorization: DPoP <token>` beside a DPoP
/// proof for that exact method and url.
///
/// - **Refresh.** An access token inside its refresh window is refreshed
///   before the call, and one the PDS refuses as expired or invalid is
///   refreshed and the call retried. Refresh tokens are single use, so a
///   refresh holds the store's [`lock`](SecretStore::lock), reads the stored
///   session again and takes one another process already refreshed, and each
///   refreshed session is written back through the [`SecretStore`] it was
///   read from ([`SecretStore::overwrite`]): this machine's per-user store,
///   the record of the document the launch's environment loaded it from,
///   a stack's parameter. A store that refuses (a session set by
///   hand in the process environment) keeps the session in this process
///   alone, warning once: its login is spent when the process ends.
/// - **Over is signed out.** A refresh the server refuses as over is an
///   [`OAuthSessionError::SignedOut`], the session removed from its store.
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
	slot: SessionSlot<AtprotoSession>,
	server_nonce: DpopNonce,
	resource_nonce: DpopNonce,
	/// Called with each session before it is refreshed.
	before_refresh: Option<BeforeRefresh>,
	/// How it asks the PDS itself, where who chose its address is not whoever
	/// this process is.
	outbound: Option<Outbound>,
	clock: fn() -> Timestamp,
}

type BeforeRefresh =
	Arc<dyn Fn(AtprotoSession) -> SendBoxedFuture<Result> + Send + Sync>;

impl StoredSession for AtprotoSession {
	fn tokens(&self) -> &OAuthTokens { self.tokens() }
	fn to_secret(&self) -> Result<String> { self.to_secret() }
}

impl core::fmt::Debug for AtprotoOAuth {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("AtprotoOAuth")
			.field("did", &self.did)
			.field("secret", &self.slot.secret().describe())
			.finish_non_exhaustive()
	}
}

impl AtprotoOAuth {
	/// The scope every session must be granted.
	pub const ATPROTO: &'static str = "atproto";
	/// The scope a beet login asks for: the public repo's collections and
	/// blobs, for what is published; every package space of the account's
	/// with its lifecycle, and of another account that let it in, to
	/// read and to write its own repo there; the person's home
	/// ([`HOME`](Self::HOME)); what the atmosphere groups
	/// specification asks for a group ([`PermissionSet::ManageAdmin`]) and
	/// for a person in groups ([`PermissionSet::Participate`]), with the
	/// members and roles of any group they are in to read, their own to
	/// found, and a sender's invitations to drop from their inbox; and
	/// each of the records' methods ([`RecordsClient`]) at any package's
	/// records service, so a visitor signed in calls any package it opens
	/// through its PDS.
	///
	/// One scope for a person and a group alike, since a login learns which
	/// it signs in to only from the account's own repo: a server grants what
	/// applies, and a group's host narrows it to the roles of the member who
	/// approves it.
	///
	/// A server draws its consent from the lexicon of every space type and
	/// permission set a scope names, and refuses the sign in
	/// (`invalid_scope`) where one is not published, so a type is published
	/// (`<AtprotoLexiconPublish/>`) before a runtime asks for it, by a sign in
	/// for [`PUBLIC_REPO`](Self::PUBLIC_REPO) where the publisher has none.
	pub const SCOPE: &'static str = "atproto repo:* blob:*/* \
		space:org.beet.space.package?skey=*&collection=*&manage=create&manage=update&manage=delete \
		space:org.beet.space.package?authority=*&collection=* \
		space:org.beet.space.home?skey=self&collection=*&manage=create \
		include:org.atgrp.authManageAdmin include:org.atgrp.authParticipate \
		space:org.atgrp.meta?skey=self&collection=*&manage=create \
		space:org.atgrp.members?skey=self&collection=*&manage=create \
		space:org.atgrp.members?authority=*&action=read \
		space:org.atgrp.inbox?skey=self&manage=update \
		rpc:org.beet.records.getRecord?aud=* \
		rpc:org.beet.records.listRecords?aud=* \
		rpc:org.beet.records.changeRecord?aud=* \
		rpc:org.beet.records.syncRecords?aud=* \
		rpc:org.beet.records.manageRuntime?aud=*";
	/// The part of [`SCOPE`](Self::SCOPE) that is the public repo's, all that
	/// publishing takes. It names no lexicon, so it is granted before any of
	/// the account's own is published.
	pub const PUBLIC_REPO: &'static str = "atproto repo:* blob:*/*";
	/// What syncing the person's home with their account takes beside
	/// [`ATPROTO`](Self::ATPROTO): every collection of it, since a record
	/// there is of whatever they set, and its making.
	pub const HOME: &'static str =
		"space:org.beet.space.home?skey=self&collection=*&manage=create";
	/// What a person's own part in groups takes beside
	/// [`ATPROTO`](Self::ATPROTO), all a page's user is asked for to join,
	/// leave and see who is in one ([`UserGroup`]): the part of
	/// [`SCOPE`](Self::SCOPE) that is a person's.
	pub const PARTICIPATE: &'static str = "include:org.atgrp.authParticipate \
		space:org.atgrp.members?authority=*&action=read \
		space:org.atgrp.inbox?skey=self&manage=update";
	/// What moderating a group as it takes beside
	/// [`PARTICIPATE`](Self::PARTICIPATE), which a page signing its user in
	/// as their group asks for ([`GroupModeration`]): its queue, its members
	/// and its labels ([`PermissionSet::Moderate`]), and what its package
	/// spaces hold, to read and to label.
	pub const MODERATE: &'static str = "include:org.atgrp.authModerate \
		space:org.beet.space.package?skey=*&collection=*&action=read \
		space:org.beet.space.package?skey=*&collection=com.atproto.label.record&action=create&action=delete";
	/// The error a resource server refuses a lapsed token with.
	const EXPIRED: [&'static str; 3] =
		["ExpiredToken", "InvalidToken", "invalid_token"];

	/// The scope to keep records in the account's package space `key`, ie
	/// what a user saved for a package ([`UpstreamRecord::space_key`]),
	/// created where the account has none.
	pub fn package_scope(key: &Rkey) -> String {
		format!(
			"space:{}?skey={key}&collection=*&manage=create",
			SpaceRef::PACKAGE
		)
	}

	/// Whether `scope` grants the whole of the person's home, what syncing
	/// it takes ([`HOME`](Self::HOME)): a permission for one collection of
	/// it is no part of that.
	pub fn grants_home(scope: &str) -> bool {
		scope
			.split_whitespace()
			.filter_map(|scope| scope.strip_prefix("space:"))
			.filter_map(|scope| scope.split_once('?'))
			.any(|(r#type, params)| {
				let mut params = params.split('&');
				r#type == SpaceRef::HOME.as_str()
					&& params.any(|param| param == "collection=*")
			})
	}

	/// Whether `scope` grants what copying a package's records to the account's
	/// space for it takes ([`RuntimeCopy`]): that space, and the files of it.
	#[cfg(feature = "background")]
	pub(crate) fn grants_copy(scope: &str) -> bool {
		let scope = PermissionSet::expand(scope);
		let mut asked = scope.split(' ');
		let space = format!("space:{}", SpaceRef::PACKAGE);
		asked.clone().any(|asked| asked.starts_with(&space))
			&& asked.any(|asked| {
				asked == "blob"
					|| asked.starts_with("blob:")
					|| asked.starts_with("blob?")
			})
	}

	/// The scope to call `method` at the service `aud`, a did and
	/// `#fragment`, through the account's PDS.
	pub fn rpc_scope(method: &Nsid, aud: &str) -> SmolStr {
		format!("rpc:{method}?aud={}", Self::scope_param(aud)).into()
	}

	/// `scope` without a private space, what is asked of a server that grants
	/// none: `None` where it asks for none, or for nothing else worth signing
	/// in for.
	pub(crate) fn without_spaces(scope: &str) -> Option<String> {
		let is_space = |scope: &&str| {
			scope.starts_with("space:") || scope.starts_with("include:")
		};
		let kept = scope
			.split_whitespace()
			.filter(|scope| !is_space(scope))
			.collect::<Vec<_>>();
		(kept.len() < scope.split_whitespace().count()
			&& kept.iter().any(|scope| *scope != Self::ATPROTO))
		.then(|| kept.join(" "))
	}

	/// Whether `scope` grants a call of the service `aud`, of `method` where it
	/// names one.
	pub(crate) fn grants_rpc(
		scope: &str,
		aud: &str,
		method: Option<&str>,
	) -> bool {
		let aud = Self::scope_param(aud);
		PermissionSet::expand(scope)
			.split(' ')
			.filter_map(|scope| scope.strip_prefix("rpc"))
			.any(|rpc| {
				let (named, params) = rpc.split_once('?').unwrap_or((rpc, ""));
				let param = |name: &str, wanted: &str| {
					params
						.split('&')
						.filter_map(|param| param.split_once('='))
						.any(|(held, value)| {
							held == name && (value == "*" || value == wanted)
						})
				};
				let is_named = |method: &str| {
					named
						.strip_prefix(':')
						.is_some_and(|named| named == "*" || named == method)
						|| param("lxm", method)
				};
				param("aud", &aud) && method.is_none_or(is_named)
			})
	}

	/// Each service `scope` asks to call, its did and `#fragment`.
	pub(crate) fn services(scope: &str) -> Vec<SmolStr> {
		let mut services = scope
			.split_whitespace()
			.filter_map(|scope| scope.strip_prefix("rpc:"))
			.flat_map(|rpc| rpc.split(['?', '&']))
			.filter_map(|param| param.strip_prefix("aud="))
			.filter(|aud| *aud != "*")
			.map(|aud| aud.replace("%23", "#").replace("%25", "%").into())
			.collect::<Vec<_>>();
		services.sort();
		services.dedup();
		services
	}

	/// `value` as a scope's parameter spells it, a url's query.
	fn scope_param(value: &str) -> String {
		value.replace('%', "%25").replace('#', "%23")
	}

	/// The credential of `did`, its session the value of `secret`.
	pub fn new(did: Did, secret: StoredSecret) -> Self {
		Self {
			did,
			slot: SessionSlot::new(secret),
			server_nonce: default(),
			resource_nonce: default(),
			before_refresh: None,
			outbound: None,
			clock: Timestamp::now,
		}
	}

	/// Call `before` with each session about to be refreshed, no refresh asked
	/// for where it fails: a refresh takes the session for good whether or not
	/// its answer is heard, which whoever keeps it may want to know later.
	#[cfg(feature = "background")]
	pub(crate) fn with_before_refresh<Fut>(
		mut self,
		before: impl 'static + Send + Sync + Fn(AtprotoSession) -> Fut,
	) -> Self
	where
		Fut: 'static + Send + Future<Output = Result>,
	{
		self.before_refresh =
			Some(Arc::new(move |session| Box::pin(before(session))));
		self
	}

	/// Send whatever this credential asks of the account's PDS itself by
	/// `outbound`.
	#[cfg(feature = "background")]
	pub(crate) fn with_outbound(mut self, outbound: Outbound) -> Self {
		self.outbound = Some(outbound);
		self
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The account this credential writes as.
	pub fn did(&self) -> &Did { &self.did }

	/// Refresh the session now, however long its token has left, so its server
	/// says whether it still lets this client in.
	///
	/// ## Errors
	/// Errors with an [`OAuthSessionError::SignedOut`] where it does not.
	pub async fn refresh(&self) -> Result<AtprotoSession> {
		self.fresh_session(true).await
	}

	/// The session with a fresh access token: read from the secret on first
	/// use, refreshed when inside its refresh window or when `refused`.
	async fn fresh_session(&self, refused: bool) -> Result<AtprotoSession> {
		let now = (self.clock)();
		let this = self.clone();
		self.slot
			.fresh(
				refused,
				now,
				|value| self.read_session(value),
				move |session| {
					Box::pin(async move {
						let meta = SecretMeta::new(
							Some("atproto OAuth session, rolled on refresh"),
							Some(SecretRoll::manual("beet atproto/login")),
						);
						(this.redeem(session, now).await?, meta).xok()
					})
				},
			)
			.await
	}

	/// Refresh `session`, letting go of it for good where its server says it
	/// is over, so no later launch tries it again.
	async fn redeem(
		&self,
		session: AtprotoSession,
		now: Timestamp,
	) -> Result<AtprotoSession> {
		if let Some(before) = &self.before_refresh {
			before(session.clone()).await?;
		}
		let over = match session.refresh(&self.server_nonce, now).await {
			Err(err) if TokenRefusal::is_over(&err) => err,
			result => return result,
		};
		let secret = self.slot.secret();
		warn!("{} was refused a refresh: {over}", secret.describe());
		// a store that refused this session's writes may hold a later one's
		let is_kept = secret.get().await.ok().flatten().is_some_and(|kept| {
			self.read_session(Some(kept)).is_ok_and(|kept| {
				kept.tokens().signed_in_at() == session.tokens().signed_in_at()
			})
		});
		if is_kept
			&& let Err(err) = secret
				.store()
				.delete(core::slice::from_ref(secret.secret()))
				.await
		{
			debug!("the ended session stays in its store: {err}");
		}
		session.forget_key().await?;
		Err(OAuthSessionError::SignedOut {
			secret: secret.describe(),
		}
		.into())
	}

	/// The session `value` holds, refused when it is for another account.
	fn read_session(
		&self,
		value: Option<SecretValue>,
	) -> Result<AtprotoSession> {
		let secret = self.slot.secret().describe();
		let text = value.ok_or_else(|| {
			bevyhow!(
				"{} writes with the atproto OAuth session in {secret}, which is \
				 not set: sign in with `beet atproto/login` and seal what it \
				 prints",
				self.did,
			)
		})?;
		let session = AtprotoSession::parse(&secret, text.expose())?;
		if session.did != self.did {
			bevybail!(
				"{secret} holds a session for {}, not {}",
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
		let probe = format!(
			"{}://{authority}/xrpc/com.atproto.server.getSession",
			url.scheme()
		);
		let token = session.tokens().access_token().to_string();
		let proof = DpopProof {
			method: "GET",
			url: &probe,
			nonce: None,
			access_token: Some(&token),
		}
		.sign(&session.dpop_key().await?, (self.clock)())
		.await?;
		let probe = Request::get(probe.as_str())
			.with_header_raw("Authorization", &format!("DPoP {token}"))
			.with_header_raw("DPoP", &proof);
		let answer = match &self.outbound {
			Some(outbound) => outbound.send(probe).await,
			None => probe.send().await,
		};
		if let Ok(response) = answer {
			self.resource_nonce.update(response.headers());
		}
		Ok(())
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
			.sign(&session.dpop_key().await?, (this.clock)())
			.await?;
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
			RecordsClient::SYNC_RECORDS,
			RecordsClient::MANAGE_RUNTIME,
		] {
			AtprotoOAuth::SCOPE
				.split(' ')
				.any(|scope| scope == format!("rpc:{method}?aud=*"))
				.xpect_true();
		}
	}

	/// A login grants the whole home, and one collection of it is not that.
	#[beet_core::test]
	fn grants_the_home() {
		AtprotoOAuth::SCOPE
			.split(' ')
			.any(|scope| scope == AtprotoOAuth::HOME)
			.xpect_true();
		AtprotoOAuth::grants_home(AtprotoOAuth::SCOPE).xpect_true();
		AtprotoOAuth::grants_home(
			"atproto space:org.beet.space.home?collection=org.beet.profile&action=read",
		)
		.xpect_false();
	}

	/// A copy of a package's records takes its space and the files of it.
	#[cfg(feature = "background")]
	#[beet_core::test]
	fn grants_a_copy() {
		let space = AtprotoOAuth::package_scope(&"key".parse().unwrap());
		let whole = format!("atproto {space} {}", RuntimeCopy::SCOPE);
		AtprotoOAuth::grants_copy(&whole).xpect_true();
		AtprotoOAuth::grants_copy(AtprotoOAuth::SCOPE).xpect_true();
		for part in ["atproto", space.as_str(), RuntimeCopy::SCOPE] {
			AtprotoOAuth::grants_copy(part).xpect_false();
		}
	}

	/// Publishing a lexicon asks for none, and for nothing a client declaring
	/// the whole scope has not declared.
	#[beet_core::test]
	fn publishes_by_no_lexicon() {
		let whole = AtprotoOAuth::SCOPE.split_whitespace().collect::<Vec<_>>();
		for scope in AtprotoOAuth::PUBLIC_REPO.split(' ') {
			whole.contains(&scope).xpect_true();
			scope.starts_with("space:").xpect_false();
			scope.starts_with("include:").xpect_false();
		}
	}

	/// A grant is for the one service it names.
	#[beet_core::test]
	fn grants_one_service() {
		let service = RecordsClient::service("beetmania.beet.org");
		let other = RecordsClient::service("other.example");
		let scope = format!(
			"atproto {}",
			AtprotoOAuth::rpc_scope(&RecordsClient::GET_RECORD, &service)
		);
		scope.as_str().xpect_eq(
			"atproto rpc:org.beet.records.getRecord?aud=did:web:beetmania.beet.org%23beet_records",
		);
		AtprotoOAuth::grants_rpc(&scope, &service, None).xpect_true();
		AtprotoOAuth::grants_rpc(&scope, &other, None).xpect_false();
		AtprotoOAuth::grants_rpc(AtprotoOAuth::SCOPE, &other, None)
			.xpect_true();
		// a sign in from before the package asked for a method
		for (scope, granted) in [
			(
				AtprotoOAuth::rpc_scope(&nsid!("com.example.one"), &service),
				true,
			),
			(
				AtprotoOAuth::rpc_scope(&nsid!("com.example.two"), &service),
				false,
			),
			(
				format!(
					"rpc?lxm=com.example.two&lxm=com.example.one&aud={}",
					AtprotoOAuth::scope_param(&service)
				)
				.into(),
				true,
			),
		] {
			AtprotoOAuth::grants_rpc(&scope, &service, Some("com.example.one"))
				.xpect_eq(granted);
			AtprotoOAuth::grants_rpc(&scope, &service, None).xpect_true();
		}
	}
}
