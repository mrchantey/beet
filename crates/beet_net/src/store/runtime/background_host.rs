//! [`BackgroundClient`]: a runtime as the client each account lets in to work
//! while its devices are off.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A package's runtime as an OAuth client of its accounts' PDSes, and the
/// secret it seals what it acts for them by: what a `<ServeBackground/>`
/// declares.
///
/// It is another client than the one the package's pages sign in as, so the
/// person sees it on its own in the list their PDS keeps and takes it off
/// there alone. Its site proves itself with a key of the secret's
/// ([`HostSecret::client_key`]), so a session lasts as long as the person
/// lets it and one read from a copy is no use elsewhere; one under
/// `http://127.0.0.1` signs in as the client the protocol keeps for
/// development.
///
/// The consent answers here: [`begin`](Self::begin) says where the person
/// goes, and [`finish`](Self::finish) takes what they come back with. What it
/// hands back names the account, sealed, so the answer finds the partition it
/// began in and nothing is kept beside those.
#[derive(Debug, Clone)]
pub struct BackgroundClient {
	/// The site's origin.
	site: SmolStr,
	/// What the person's PDS calls it.
	name: SmolStr,
	secret: HostSecret,
	resolver: DidResolver,
	clock: fn() -> Timestamp,
}

/// A consent under way, kept sealed in the account's partition.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingBackground {
	pending: PendingSignIn,
	/// What the person was asked.
	reason: SmolStr,
	/// The page of the site they go back to.
	back: Option<SmolStr>,
}

impl BackgroundClient {
	/// Where a site serves the client's metadata, its path.
	pub const METADATA_PATH: &'static str =
		"/oauth/background-client-metadata.json";
	/// Where the consent redirects, its path.
	pub const CALLBACK_PATH: &'static str = "/oauth/background-callback";
	/// The secret of an account's partition a consent under way is.
	const PENDING: &'static str = "atproto-consent";
	/// Whose a state is, there being no telling before it is opened.
	const STATE: &'static str = "background";

	/// The runtime serving `site`, an origin, named `name`, sealing with
	/// `secret`.
	pub fn new(
		site: &str,
		name: impl Into<SmolStr>,
		secret: HostSecret,
	) -> Self {
		let site = site.trim_end_matches('/');
		Self {
			// a server sends nobody back to `localhost`
			site: match site.strip_prefix(OAuthPublic::ORIGIN) {
				Some(port) => format!("{}{port}", OAuthPublic::LOOPBACK).into(),
				None => site.into(),
			},
			name: name.into(),
			secret,
			resolver: default(),
			clock: Timestamp::now,
		}
	}

	/// Resolve accounts through `resolver`.
	pub fn with_resolver(mut self, resolver: DidResolver) -> Self {
		self.resolver = resolver;
		self
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The part of the account whose partition `id` is `tables`, what it
	/// answers of a vendor's being claimed in `claims`, the package's own
	/// where it has any.
	///
	/// ## Errors
	/// Errors where `id` is no account's.
	pub fn account(
		&self,
		tables: TableStore,
		claims: Option<TableStore>,
		id: &PartitionId,
	) -> Result<BackgroundAccount> {
		BackgroundAccount::new(
			tables,
			claims,
			id,
			self.secret.clone(),
			self.resolver.clone(),
		)?
		.with_clock(self.clock)
		.xok()
	}

	/// The client asking for `scope`, and where its consent answers.
	fn client(&self, scope: &str) -> Result<(AtprotoClient, SmolStr)> {
		let pages = (Self::METADATA_PATH, Self::CALLBACK_PATH);
		if self.site.starts_with("https://") {
			let client = self.confidential()?;
			let redirect = client.redirect_uri();
			return (AtprotoClient::OauthConfidential(client), redirect.into())
				.xok();
		}
		let (client, redirect) =
			OAuthPublic::of_pages(&self.site, pages, scope)?;
		(AtprotoClient::OauthPublic(client), redirect).xok()
	}

	fn confidential(&self) -> Result<OAuthConfidential> {
		let key = self.secret.client_key()?;
		OAuthConfidential::new(&self.site, key.thumbprint(), &key)
			.with_pages((Self::METADATA_PATH, Self::CALLBACK_PATH))
			.xok()
	}

	/// The document the site serves at [`METADATA_PATH`](Self::METADATA_PATH),
	/// for a client asking for `scope`.
	pub fn metadata(&self, scope: &str) -> Result<Value> {
		OAuthConfidential::metadata_of_pages(
			&self.site,
			(Self::METADATA_PATH, Self::CALLBACK_PATH),
			&self.name,
			scope,
			self.confidential()?.public_keys()?,
		)
		.xok()
	}

	/// Ask `account` to let this runtime work while its devices are off, for
	/// `reason`: the address the person consents at, who goes back to the page
	/// `back` of the site, or to one saying they are done.
	///
	/// ## Errors
	/// Errors where their PDS cannot be reached or refuses to ask, and where
	/// `back` is no path of the site.
	pub async fn begin(
		&self,
		account: &BackgroundAccount,
		scope: &str,
		reason: impl Into<SmolStr>,
		back: Option<SmolStr>,
	) -> Result<String> {
		if let Some(back) = &back
			&& !Self::is_path(back)
		{
			return Err(HttpError::bad_request(format!(
				"`{back}` is no page of `{}`",
				self.site
			))
			.into());
		}
		let (client, redirect) = self.client(scope)?;
		let pending = AtprotoSignIn::public(account.did().as_str())
			.with_scope(scope)
			.with_resolver(self.resolver.clone())
			.with_outbound(Outbound::of(&self.resolver.plc_directory))
			.with_clock(self.clock)
			.with_state(self.state(account.did())?)
			.begin(client, redirect)
			.await?;
		let url = pending.url();
		let pending = PendingBackground {
			pending,
			reason: reason.into(),
			back,
		};
		let secret = account.secret(Self::PENDING);
		secret
			.store()
			.overwrite(
				secret.secret(),
				&json_ext::to_string(&pending)?,
				Some("a consent the account's person is asked for"),
				None,
			)
			.await?;
		url.xok()
	}

	/// Whether `path` is a page of a site and of no other.
	fn is_path(path: &str) -> bool {
		path.starts_with('/')
			&& !path.starts_with("//")
			&& !path.contains(['\\', '\r', '\n'])
	}

	/// The state a consent of `did`'s hands back, which no other makes.
	fn state(&self, did: &Did) -> Result<OAuthState> {
		self.secret
			.seal(HostSecretUse::Consent, Self::STATE, did.as_str().as_bytes())?
			.xmap(|sealed| OAuthState::of(Es256Key::encode(&sealed)))
			.xok()
	}

	/// The account whose consent handed back `state`.
	///
	/// ## Errors
	/// Errors where no consent here made it.
	pub fn account_of(&self, state: &str) -> Result<Did> {
		let refuse = || {
			BevyError::from(HttpError::bad_request(
				"this answers nothing that was asked here: ask again from the \
				 page you began on",
			))
		};
		let did = Es256Key::decode(state)
			.and_then(|sealed| {
				self.secret
					.open(HostSecretUse::Consent, Self::STATE, &sealed)
			})
			.map_err(|_| refuse())?;
		String::from_utf8(did)
			.map_err(|_| refuse())
			.and_then(|did| Did::parse(&did))
	}

	/// Take what the person came back to `landed` with: they agreed, and this
	/// answers the page of the site they go back to, `None` where they began
	/// on none.
	///
	/// ## Errors
	/// Errors where they or their PDS refused, or nothing was asked of
	/// `account`.
	pub async fn finish(
		&self,
		account: &BackgroundAccount,
		landed: &str,
	) -> Result<Option<SmolStr>> {
		let secret = account.secret(Self::PENDING);
		let Some(pending) = secret.get().await? else {
			return Err(HttpError::bad_request(
				"this was answered already, or was taken back since: ask again \
				 from the page you began on",
			)
			.into());
		};
		let pending: PendingBackground = json_ext::from_str(pending.expose())?;
		// an answer is good once, whatever becomes of it
		secret
			.store()
			.delete(core::slice::from_ref(secret.secret()))
			.await?;
		let session = pending.pending.finish(landed, (self.clock)()).await?;
		account.agree(&session, pending.reason).await?;
		pending.back.xok()
	}
}
