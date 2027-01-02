//! [`UserSignIn`]: the sign in of a runtime's own user, across the pages it
//! leaves for.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::atomic::AtomicU64;
#[cfg(not(target_arch = "wasm32"))]
use bevy::platform::sync::atomic::Ordering;

/// How a runtime signs its user in and keeps them so, talking to their PDS
/// itself with no server of a site's between. A browser's page leaves for the
/// user's server and comes back:
///
/// - **Begin.** [`begin`](Self::begin) keeps a [`PendingSignIn`] and answers
///   the address of the user's own server, which the page leaves for.
/// - **Finish.** The server redirects to
///   [`OAuthPublic::CALLBACK_PATH`], where [`finish`](Self::finish) trades
///   the answer for a session and answers the page the sign in began on.
/// - **Restore.** Every later page reads the session kept here
///   ([`restore`](Self::restore)) and lands it on the entity standing for the
///   user: the [`UserAccount`], its [`Pds`] and its public repo's tables.
/// - **One session per origin.** Every tab shares one store, so a refresh
///   token, good once, is redeemed by one of them ([`AtprotoOAuth`]), and a
///   sign in or out in one is told to the rest.
/// - **By a window.** A runtime of no page, ie an extension's background,
///   begins and finishes in one call ([`by_window`](Self::by_window)).
///
/// The session is a public client's, so it lasts two weeks at most and a
/// lapsed one signs the user out with a [`failure`](UserAccount::failure)
/// saying to sign in again.
///
/// A terminal stays where it is ([`login`](Self::login)): the consent is in
/// the browser beside it, its answer comes to a loopback address, and the
/// session is kept in the user's own directory, so every terminal of theirs is
/// signed in.
///
/// Someone connected to a server, ie over ssh, has no browser beside it and
/// no page to return to ([`connected`](Self::connected)): they are shown the
/// address to consent at ([`begin_pasted`](Self::begin_pasted)), and paste
/// the one line it ends on back ([`finish_pasted`](Self::finish_pasted)), so
/// whoever finishes a sign in holds both the connection that began it and the
/// browser that approved it. It asks for no home, and keeps what they save in
/// their own space for the package ([`AccountSpaceTables`]).
///
/// Beside the user's own session one may be kept for each group they manage
/// from a page ([`for_group`](Self::for_group)), which acts as the group and
/// ends with theirs.
///
/// On the entity standing for the user: the global one of a runtime that is
/// one person's, a browser's ([`open`](Self::open)) or a terminal's while it
/// serves nobody else ([`terminal`](Self::terminal)), else the surface of the
/// [`ConnectedUser`]. A runtime with none signs nobody in.
#[derive(Debug, Clone, Component, SetWith)]
pub struct UserSignIn {
	/// Where the session and each sign in under way are kept.
	#[set_with(skip)]
	store: SecretStore,
	/// The origin the runtime's pages are served from, `None` for a
	/// terminal, which has none.
	#[set_with(skip)]
	origin: Option<SmolStr>,
	/// Opens the page a terminal's user consents on.
	browser: SignInBrowser,
	/// Resolves the handle a user types.
	handles: HandleResolver,
	/// Resolves the account it names.
	resolver: DidResolver,
	/// Reads the time.
	clock: fn() -> Timestamp,
	/// Where its user is shown their server, `None` where a page leaves for
	/// it.
	window: Option<SignInWindow>,
	/// How a connected person signs in, `None` for the user of a runtime of
	/// their own.
	#[set_with(skip)]
	pasted: Option<PastedSignIn>,
	/// The group the session kept acts as, `None` for the user's own.
	#[set_with(skip)]
	group: Option<Did>,
	/// Moved each time what is kept changes, so every connection it is kept
	/// for lands it again.
	#[set_with(skip)]
	#[cfg_attr(
		target_arch = "wasm32",
		allow(dead_code, reason = "a tab hears of a change by its channel")
	)]
	changes: Arc<AtomicU64>,
}

/// How a [`ConnectedUser`] signs in, an answer pasted back.
#[derive(Debug, Clone)]
struct PastedSignIn {
	/// The https site whose client they sign in as, `None` for the localhost
	/// client of a package with no homepage.
	site: Option<SmolStr>,
	/// This connection's own memory: a sign in under way, and a session not
	/// kept past it.
	connection: SecretStore,
	/// Where a session kept for their key is, `None` where they showed none.
	kept: Option<SecretStore>,
}

/// Opens a url in the browser of a terminal's user, answering where it landed
/// if that is not here.
pub type SignInBrowser = fn(String) -> SendBoxedFuture<Result<Option<String>>>;

/// A [`PendingSignIn`] as it is kept while its page is away.
#[derive(Serialize, Deserialize)]
struct KeptSignIn {
	pending: PendingSignIn,
	/// The package it is asked for.
	package: PackageAddress,
	/// The page it began on, within the origin.
	return_to: SmolStr,
	/// The group it signs in as beside the user's own session, `None` for
	/// that session itself.
	#[serde(default)]
	group: Option<Did>,
}

impl KeptSignIn {
	/// The sign in `kept` holds, `None` for one another release kept in a
	/// form this one does not read, which nothing can finish.
	fn parse(kept: &SecretValue) -> Option<Self> {
		json_ext::from_str(kept.expose())
			.inspect_err(|_| warn!("a sign in under way does not read"))
			.ok()
	}
}

impl UserSignIn {
	/// The channel a change of the kept session is told on.
	pub const CHANNEL: &'static str = "beet:user-account";
	/// What the user's session is kept under, apart from a package's own.
	#[cfg(any(
		all(feature = "vault", feature = "fs", not(target_arch = "wasm32")),
		all(feature = "std", target_arch = "wasm32")
	))]
	const FOLDER: &'static str = "user-account";
	/// The user's session.
	const SESSION: SecretRef = SecretRef::new_static("session");
	/// What a session acting as a group is kept by, before its did's digest.
	const GROUP: &'static str = "group-";
	/// Why the last sign in failed or the session ended.
	const FAILURE: SecretRef = SecretRef::new_static("failure");
	/// A sign in has just finished, for the page it returns to to say.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	const RETURNED: SecretRef = SecretRef::new_static("returned");
	/// What a sign in under way is kept by, before its state's digest.
	const PENDING: &'static str = "pending-";
	/// How long a sign in may be under way, a server forgetting a pushed
	/// request sooner.
	const PENDING_LIFETIME: Duration = Duration::from_secs(60 * 60);
	/// The longest a public client's session lasts, however it is used.
	const SESSION_LIFETIME: Duration = Duration::from_secs(14 * 24 * 60 * 60);
	/// What a user is told of a session that lapsed.
	const LAPSED: &'static str = "your sign in has ended, sign in again";
	/// What a user is told of a group's session that ended.
	const GROUP_LAPSED: &'static str =
		"this page no longer acts as the group: ask to change who is in again";

	/// Where what it keeps is kept.
	pub(super) fn store(&self) -> &SecretStore { &self.store }

	/// The directory an account's did is read from.
	pub(super) fn directory(&self) -> &str { &self.resolver.plc_directory }

	/// The time.
	pub(super) fn now(&self) -> Timestamp { (self.clock)() }

	/// Sign in from the pages of `origin`, keeping what is kept in `store`.
	pub fn new(store: SecretStore, origin: impl Into<SmolStr>) -> Self {
		Self {
			origin: Some(origin.into()),
			..Self::terminal(store)
		}
	}

	/// Sign in at this process's own terminal, keeping what is kept in `store`, ie
	/// [`terminal_store`](Self::terminal_store).
	pub fn terminal(store: SecretStore) -> Self {
		Self {
			store,
			origin: None,
			window: None,
			browser: |url| {
				Box::pin(async move {
					OAuthBrowser::launch(&url);
					Ok(None)
				})
			},
			handles: default(),
			resolver: default(),
			clock: Timestamp::now,
			pasted: None,
			group: None,
			changes: default(),
		}
	}

	/// The sign in of `group` beside its user's own, who stays who they are:
	/// a session acting as the group, no further than the roles of whoever
	/// approved it, for the scope it is begun with, ie
	/// [`AtprotoOAuth::MANAGE_MEMBERS`]. It begins and finishes as the user's
	/// own does, is read by [`group_account`](Self::group_account), and ends
	/// as they sign out or another signs in.
	pub fn for_group(&self, group: Did) -> Self {
		Self {
			group: Some(group),
			..self.clone()
		}
	}

	/// The group this acts as, over the session kept for it, `None` where
	/// none is kept or this is a user's own.
	///
	/// ## Errors
	/// Errors where the store cannot be read.
	pub async fn group_account(&self) -> Result<Option<Pds>> {
		if self.group.is_none() {
			return Ok(None);
		}
		self.session()
			.await?
			.map(|session| {
				OutboundHosts::allow_account(&session.did);
				session.server.allow_endpoints();
				self.pds(
					session.did.clone(),
					session.scope.clone(),
					session.tokens().signed_in_at(),
				)
			})
			.xok()
	}

	/// What the session is kept as.
	fn session_ref(&self) -> SecretRef {
		match &self.group {
			Some(group) => Self::digested(Self::GROUP, group.as_str()),
			None => Self::SESSION,
		}
	}

	/// The sign in of someone connected to a server, as the client of the
	/// https `site`, `None` for a package with none. The session is kept in
	/// `kept`, the store of the key they showed, where they ask it to be, and
	/// otherwise lasts the connection.
	pub fn connected(site: Option<SmolStr>, kept: Option<SecretStore>) -> Self {
		let connection = SecretStore::new(MemorySecretStore::default());
		Self {
			pasted: Some(PastedSignIn {
				site,
				connection: connection.clone(),
				kept: kept.clone(),
			}),
			..Self::terminal(kept.unwrap_or(connection))
		}
	}

	/// Let go of a session kept past the two weeks it can last, however it is
	/// used, telling whoever is still connected, and answer whether one is
	/// left.
	///
	/// ## Errors
	/// Errors where the store cannot be read or written.
	pub async fn sweep_lapsed(&self) -> Result<bool> {
		{
			// a refresh under way would write the session back
			let _lock = self.store.lock(&Self::SESSION).await?;
			let Some(session) = self.session().await? else {
				return Ok(false);
			};
			let end = session.tokens().signed_in_at() + Self::SESSION_LIFETIME;
			if end >= self.now() {
				return Ok(true);
			}
			self.store.delete(&[Self::SESSION]).await?;
		}
		self.fail(Self::LAPSED).await?;
		Ok(false)
	}

	/// What `provider` says of the accounts it gives, asked only where a
	/// server may be sent for whoever is connected to it.
	///
	/// ## Errors
	/// Errors as [`AtprotoSignIn::offer`] does.
	pub async fn offer(&self, provider: &str) -> Result<AccountOffer> {
		AtprotoSignIn::offer_by(
			provider,
			self.pasted.as_ref().map(|_| self.outbound()),
		)
		.await
	}

	/// Hear what `other` changes of what is kept and tell it alike, both being
	/// connections of one key.
	pub fn sharing(self, other: &Self) -> Self {
		Self {
			changes: other.changes.clone(),
			..self
		}
	}

	/// Where the session of this machine's user is kept, one for every
	/// terminal they open.
	#[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))]
	pub fn terminal_store() -> SecretStore {
		SecretStore::new(UserSecretStore::default().with_folder(Self::FOLDER))
	}

	/// Whether the user is at this process's own terminal, so signs in by
	/// [`login`](Self::login) rather than leaving a page.
	pub fn is_local_terminal(&self) -> bool {
		self.origin.is_none() && self.pasted.is_none()
	}

	/// Whether the user is connected to a server ([`ConnectedUser`]), so signs
	/// in by [`begin_pasted`](Self::begin_pasted).
	pub fn signs_in_by_paste(&self) -> bool { self.pasted.is_some() }

	/// Where its user is shown their server, `None` where a page leaves for
	/// it.
	pub fn window(&self) -> Option<&SignInWindow> { self.window.as_ref() }

	/// The sign in of this device's user: a browser's, kept in its IndexedDB
	/// ([`BrowserSecretStore`](crate::prelude::BrowserSecretStore)), `None`
	/// in any other runtime.
	///
	/// ## Errors
	/// Errors where the browser runs a page of no origin.
	pub fn device() -> Result<Option<Self>> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				if !js_runtime::environment().is_browser() {
					return Ok(None);
				}
				let origin = js_runtime::origin()
					.ok_or_else(|| bevyhow!("this page has no origin"))?;
				let store = SecretStore::new(BrowserSecretStore::default())
					.for_scope(&SecretScope::new([Self::FOLDER]))?;
				Self::new(store, origin).xsome().xok()
			} else {
				Ok(None)
			}
		}
	}

	/// Open the account of this device's user as a runtime starts, before it
	/// loads its package: the last session restored and followed from then on,
	/// answering whether to go on loading. The page a sign in returns to
	/// answers `false`, having finished it and left for the page it began on.
	///
	/// What fails is told to the user ([`UserAccount::failure`]), a visitor
	/// from then on, rather than keeping their page from them.
	pub async fn open(world: &AsyncWorld) -> bool {
		match Self::open_device(world).await {
			Ok(stay) => stay,
			Err(err) => {
				let user = UserAccount::of_runtime(world).await;
				UserAccount::land_failure(&user, &err).await;
				true
			}
		}
	}

	async fn open_device(world: &AsyncWorld) -> Result<bool> {
		let Some(sign_in) = Self::device()? else {
			return Ok(true);
		};
		let window = world
			.with(|world: &mut World| {
				world.get_resource::<SignInWindow>().cloned()
			})
			.await;
		let sign_in = sign_in.with_window(window);
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if js_runtime::environment() == js_runtime::JsEnvironment::Browser
			&& Url::from(document_ext::location_path()).path_string()
				== OAuthPublic::CALLBACK_PATH
		{
			let next = sign_in.finish(&document_ext::location_href()?).await?;
			if sign_in.session().await?.is_some() {
				sign_in
					.store
					.overwrite(&Self::RETURNED, "true", None, None)
					.await?;
			}
			document_ext::replace_location(&next)?;
			return Ok(false);
		}
		sign_in
			.restore(&UserAccount::of_runtime(world).await)
			.await?;
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if sign_in.store.get(&Self::RETURNED).await?.is_some() {
			sign_in.store.delete(&[Self::RETURNED]).await?;
			UserAccount::of_runtime(world)
				.await
				.insert(SignInReturned)
				.await?;
		}
		world
			.with(move |world: &mut World| {
				let watch = sign_in.clone();
				// no page waits on the directory
				world.commands().queue_async_local(
					async move |world: AsyncWorld| -> Result {
						if let Err(err) = watch
							.watch_identity(
								&UserAccount::of_runtime(&world).await,
							)
							.await
						{
							debug!("the user's did was not looked at: {err}");
						}
						OK
					},
				);
				sign_in.clone().follow(world);
				world.global_mut().insert(sign_in);
			})
			.await;
		Ok(true)
	}

	/// Who this device's user is and nothing of their session, a visitor
	/// where nobody is signed in, for a runtime that reads only what the
	/// device keeps, ie a service worker, which opens each account's records
	/// ([`UserAccount::land`]) and asks no server for more.
	///
	/// ## Errors
	/// Errors where the device's store cannot be read.
	pub async fn recognize() -> Result<UserAccount> {
		let session = match Self::device()? {
			Some(sign_in) => sign_in.session().await?,
			None => None,
		};
		UserAccount {
			did: session.as_ref().map(|session| session.did.clone()),
			handle: session.and_then(|session| session.handle),
			..default()
		}
		.xok()
	}

	/// Restore the session each time a tab, this one among them, changes it.
	fn follow(self, world: &mut World) {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		world.commands().queue_async_local(
			async move |world: AsyncWorld| -> Result {
				let Some(mut changes) = WebChannel::listen(Self::CHANNEL)?
				else {
					return OK;
				};
				// parked on the next change, so a settle reads it idle
				while AsyncSpawner::idle(changes.next()).await.is_some() {
					let user = UserAccount::of_runtime(&world).await;
					if let Err(err) = self.restore(&user).await {
						warn!("the user's account was not followed: {err}");
					}
				}
				OK
			},
		);
		#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
		let _ = world;
	}

	/// Begin signing `account`, a handle or a did, in for `scope`, or for as
	/// much of it as needs no private space where its server grants none, asked by
	/// `package`, from the page `return_to`, a path within the origin,
	/// answering where the user consents.
	///
	/// ## Errors
	/// Errors where the account does not resolve, its server refuses, or no
	/// server redirects to the origin ([`OAuthPublic::of_origin`]), a
	/// terminal having none.
	pub async fn begin(
		&self,
		account: &str,
		scope: &str,
		package: PackageAddress,
		return_to: impl Into<SmolStr>,
	) -> Result<String> {
		let sign_in = AtprotoSignIn::public(account);
		self.leave(sign_in, scope, package, return_to.into()).await
	}

	/// Begin an account at `provider`, ie `pds.example`, signed in to as its
	/// person returns, all else as [`begin`](Self::begin) has it.
	///
	/// ## Errors
	/// Errors as [`begin`](Self::begin) does, and where the provider begins no
	/// account for an app ([`ProviderLack`]).
	pub async fn begin_account(
		&self,
		provider: &str,
		scope: &str,
		package: PackageAddress,
		return_to: impl Into<SmolStr>,
	) -> Result<String> {
		let sign_in = AtprotoSignIn::create(ProviderLack::address(provider)?);
		self.leave(sign_in, scope, package, return_to.into()).await
	}

	async fn leave(
		&self,
		sign_in: AtprotoSignIn,
		scope: &str,
		package: PackageAddress,
		return_to: SmolStr,
	) -> Result<String> {
		let origin = self.origin.as_ref().ok_or_else(|| {
			bevyhow!("a terminal has no page for a sign in to return to")
		})?;
		let client = |scope: &str| OAuthPublic::of_origin(origin, scope);
		self.begin_as(sign_in, client, scope, package, return_to)
			.await?
			.0
			.xok()
	}

	/// Begin `sign_in`, to an account or to one begun, for someone connected
	/// to a server, asked for `scope` by `package`, answering where they
	/// consent. The page it ends on shows the line they paste back
	/// ([`finish_pasted`](Self::finish_pasted)).
	///
	/// ## Errors
	/// Errors as [`begin`](Self::begin) does, and where the account's server
	/// is at an address only this machine reaches.
	pub async fn begin_pasted(
		&self,
		sign_in: AtprotoSignIn,
		scope: &str,
		package: PackageAddress,
	) -> Result<String> {
		let pasted = self.pasted()?;
		let client = |scope: &str| match &pasted.site {
			Some(site) => {
				let pages = (
					OAuthPublic::METADATA_PATH,
					OAuthPublic::TERMINAL_CALLBACK_PATH,
				);
				OAuthPublic::of_pages(site, pages, scope)
			}
			None => (
				OAuthPublic::new(scope),
				SmolStr::new_static(OAuthPublic::REDIRECT),
			)
				.xok(),
		};
		let begun = self
			.connection()?
			.begin_as(sign_in, client, scope, package, "/".into())
			.await?
			.0;
		self.store.delete(&[Self::FAILURE]).await?;
		begun.xok()
	}

	/// Whether a sign in is under way here, its answer still to be pasted.
	pub async fn is_under_way(&self) -> Result<bool> {
		self.connection()?
			.store
			.list()
			.await?
			.iter()
			.any(|entry| entry.secret.label().starts_with(Self::PENDING))
			.xok()
	}

	/// Finish the sign in this connection began by `answer`, what they pasted,
	/// their space for the package made where they have none, answering the
	/// sign in to go on with: kept for their key where `keep`, else for the
	/// connection. Whoever was signed in here before is signed out.
	///
	/// ## Errors
	/// Errors where `answer` is of no sign in begun on this connection, where
	/// their server refuses, and where it keeps no spaces.
	pub async fn finish_pasted(
		&self,
		answer: &str,
		keep: bool,
	) -> Result<Self> {
		let connection = self.connection()?;
		let Some(KeptSignIn {
			pending, package, ..
		}) = connection.taken(answer).await?
		else {
			bevybail!(
				"that is not the answer to the sign in begun here: paste what the page you approved it on shows"
			);
		};
		let session = match pending.clone().finish(answer, self.now()).await {
			Ok(session) => session,
			Err(err) => {
				pending.abandon().await?;
				return Err(err);
			}
		};
		// apart from whoever is signed in here until it is known to serve
		let fresh = Self {
			store: SecretStore::new(MemorySecretStore::default()),
			changes: default(),
			..self.clone()
		};
		fresh.keep(session, package.clone()).await?;
		if let Err(err) = fresh.create_space().await {
			fresh.sign_out().await?;
			bevybail!(
				"what you save here is kept in a space of your account, and the server hosting it makes none: {err}"
			);
		}
		self.sign_out().await?;
		connection.sign_out().await?;
		let signed_in = match self.pasted()?.kept.clone().filter(|_| keep) {
			Some(store) => Self {
				store,
				..self.clone()
			},
			None => connection,
		};
		// read back, its tokens renewed perhaps as the space was made
		if let Some(session) = fresh.session().await? {
			signed_in.keep(session, package).await?;
		}
		// another begun here and given up on is asked for no more
		signed_in.connection()?.let_go(|_| true).await?;
		signed_in.xok()
	}

	/// Make the signed-in user's space for the package they signed in to,
	/// where their account has none.
	async fn create_space(&self) -> Result {
		let Some(session) = self.session().await? else {
			return OK;
		};
		let (did, package) = (session.did.clone(), session.package.clone());
		let Some(package) = package else {
			return OK;
		};
		self.pds(
			did.clone(),
			session.scope.clone(),
			session.tokens().signed_in_at(),
		)
		.space(UpstreamRecord::new(package).space_of(did)?)?
		.create_space()
		.await?;
		OK
	}

	/// How the connected person signs in.
	fn pasted(&self) -> Result<&PastedSignIn> {
		self.pasted.as_ref().ok_or_else(|| {
			bevyhow!("this runtime is its user's own, who pastes no answer")
		})
	}

	/// This sign in over the connection's own memory.
	fn connection(&self) -> Result<Self> {
		Self {
			store: self.pasted()?.connection.clone(),
			..self.clone()
		}
		.xok()
	}

	/// Finish `sign_in`, to an account or to one begun, by the runtime's
	/// [`window`](Self::window), as the client of the https site at `site`. What
	/// stops it is told to the user as the [`UserAccount::failure`], `Ok` either
	/// way, since no page is left showing it.
	///
	/// ## Errors
	/// Errors where the runtime has no window, or the store cannot be read or
	/// written.
	pub async fn by_window(
		&self,
		sign_in: AtprotoSignIn,
		site: &str,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		let Some(window) = &self.window else {
			bevybail!("this runtime has no window to sign in by");
		};
		let client = |scope: &str| {
			(
				OAuthPublic::of_site(site, scope)?,
				window.redirect().clone(),
			)
				.xok()
		};
		let begun = self
			.begin_as(sign_in, client, scope, package, "/".into())
			.await;
		let (url, pending) = match begun {
			Ok(begun) => begun,
			Err(err) => return self.refuse(&err).await,
		};
		match window.open(url).await {
			Ok(landed) => {
				self.finish(&landed).await?;
				OK
			}
			Err(err) => {
				// closed, so nothing can finish it
				let kept = self.store.get(&pending).await?;
				self.store.delete(&[pending]).await?;
				if let Some(kept) =
					kept.and_then(|kept| KeptSignIn::parse(&kept))
				{
					kept.pending.abandon().await?;
				}
				self.fail(&format!("the sign in did not finish: {err}"))
					.await
			}
		}
	}

	/// Begin `sign_in` as the client `client_of` answers for a scope, and sent
	/// back where it says, answering where the user consents and what it is kept
	/// by.
	async fn begin_as(
		&self,
		sign_in: AtprotoSignIn,
		client_of: impl Fn(&str) -> Result<(OAuthPublic, SmolStr)>,
		scope: &str,
		package: PackageAddress,
		return_to: SmolStr,
	) -> Result<(String, SecretRef)> {
		self.sweep().await?;
		let sign_in = match self.pasted {
			// a server is sent nowhere only its own network reaches
			Some(_) => sign_in.with_outbound(self.outbound()),
			None => sign_in,
		};
		let sign_in = sign_in
			.with_handles(self.handles.clone())
			.with_resolver(self.resolver.clone())
			.with_clock(self.clock)
			.with_fragment();
		let begin = async |scope: &str| {
			let (client, redirect) = client_of(scope)?;
			sign_in
				.clone()
				.with_scope(scope)
				.begin(AtprotoClient::OauthPublic(client), redirect)
				.await
		};
		// a server granting no private space signs in for the rest, and what
		// is kept in one stays on the device, but for somebody connected, who
		// has none here
		let pending = match begin(scope).await {
			Err(err)
				if TokenRefusal::is_of_scope(&err) && self.pasted.is_none() =>
			{
				match AtprotoOAuth::without_spaces(scope) {
					Some(lesser) => {
						warn!(
							"the account's server refused a private space, so \
							 what is kept in one stays on this device: {err}"
						);
						begin(&lesser).await.map_err(|_| err)?
					}
					None => return Err(err),
				}
			}
			begun => begun?,
		};
		let url = pending.url();
		let secret = Self::pending(pending.state().as_str());
		let kept = KeptSignIn {
			pending,
			package,
			return_to,
			group: self.group.clone(),
		};
		self.store
			.overwrite(&secret, &json_ext::to_string(&kept)?, None, None)
			.await?;
		self.store.delete(&[Self::FAILURE]).await?;
		(url, secret).xok()
	}

	/// The did `account` is, a handle or a did as a user types it.
	///
	/// ## Errors
	/// Errors where the handle does not resolve.
	pub async fn account_of(&self, account: &str) -> Result<Did> {
		self.handles.account(account).await?.0.xok()
	}

	/// Finish the sign in `landed`, the callback's whole address, answers,
	/// answering the address of the page it began on. One that fails is told there too, as
	/// the [`UserAccount::failure`], since that is the page the user knows.
	///
	/// ## Errors
	/// Errors where the store cannot be read or written.
	pub async fn finish(&self, landed: &str) -> Result<SmolStr> {
		let Some(KeptSignIn {
			pending,
			package,
			return_to,
			group,
		}) = self.taken(landed).await?
		else {
			self.fail("that sign in is no longer under way, start again")
				.await?;
			return self.page("/").xok();
		};
		let key = pending.clone();
		match pending.finish(landed, (self.clock)()).await {
			Ok(session) => {
				let sign_in = Self {
					group,
					..self.clone()
				};
				sign_in.keep(session, package).await?
			}
			Err(err) => {
				key.abandon().await?;
				self.refuse(&err).await?;
			}
		}
		self.page(&return_to).xok()
	}

	/// The sign in under way that `landed` answers, let go of since an answer
	/// is good once.
	async fn taken(&self, landed: &str) -> Result<Option<KeptSignIn>> {
		let Some(state) = AuthorizationAnswer::of_redirect(landed).state else {
			return Ok(None);
		};
		let secret = Self::pending(&state);
		let kept = self.store.get(&secret).await?;
		self.store.delete(&[secret]).await?;
		kept.and_then(|kept| KeptSignIn::parse(&kept)).xok()
	}

	/// `session` with the handle of its account, one just begun being known by
	/// its did alone, where both agree on it.
	async fn named(&self, session: AtprotoSession) -> AtprotoSession {
		if session.handle.is_some() {
			return session;
		}
		let handle = async {
			let document = self.resolver.resolve(&session.did).await?;
			let Some(handle) = document.handle() else {
				return Ok(None);
			};
			let named = self.handles.resolve(handle).await?;
			(named == session.did).then(|| handle.into()).xok()
		}
		.await
		.unwrap_or_else(|err: BevyError| {
			debug!("{} is shown by its did: {err}", session.did);
			None
		});
		session.with_handle(handle)
	}

	/// Sign `account`, a handle or a did, in for `scope` at a terminal, asked
	/// by `package`: `user` is told where they consent
	/// ([`UserAccount::consent`]) until they have, then lands who they are.
	///
	/// ## Errors
	/// Errors where the account does not resolve, its server refuses or the
	/// user does.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	pub async fn login(
		&self,
		user: &AsyncEntity,
		account: &str,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		let sign_in = AtprotoSignIn::public(account);
		self.consent(user, sign_in, scope, package).await
	}

	/// Begin an account at `provider` from a terminal, signed in to as
	/// [`login`](Self::login) has it.
	///
	/// ## Errors
	/// Errors as [`login`](Self::login) does, and where the provider begins no
	/// account for an app ([`ProviderLack`]).
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	pub async fn login_new(
		&self,
		user: &AsyncEntity,
		provider: &str,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		let sign_in = AtprotoSignIn::create(ProviderLack::address(provider)?);
		self.consent(user, sign_in, scope, package).await
	}

	/// Run `sign_in`, one a terminal's user consents to in their browser.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	async fn consent(
		&self,
		user: &AsyncEntity,
		sign_in: AtprotoSignIn,
		scope: &str,
		package: PackageAddress,
	) -> Result {
		let (browser, shown) = (self.browser, user.clone());
		let session = sign_in
			.with_scope(scope)
			.with_handles(self.handles.clone())
			.with_resolver(self.resolver.clone())
			.with_clock(self.clock)
			.with_presenter(move |url| {
				let user = shown.clone();
				Box::pin(async move {
					Self::show_consent(&user, Some(url.as_str().into())).await;
					browser(url).await
				})
			})
			.login(user.world())
			.await;
		Self::show_consent(user, None).await;
		self.keep(session?, package).await?;
		self.restore(user).await
	}

	/// Tell `user` where they consent, `None` once they have, or no more.
	pub async fn show_consent(user: &AsyncEntity, consent: Option<SmolStr>) {
		user.with(move |mut user: EntityWorldMut| {
			let account =
				user.get::<UserAccount>().cloned().unwrap_or_default();
			user.insert(UserAccount { consent, ..account });
		})
		.await
		// they left
		.ok();
	}

	/// Keep `session`, asked by `package`, in place of the last, which is
	/// ended, and with it each group's where another account signs in.
	async fn keep(
		&self,
		session: AtprotoSession,
		package: PackageAddress,
	) -> Result {
		let session = self.named(session).await;
		let did = session.did.clone();
		let secret = self.session_ref();
		let last = {
			// a refresh under way would write the last over it
			let _lock = self.store.lock(&secret).await?;
			let last = self.session().await?;
			self.store
				.overwrite(
					&secret,
					&session.with_package(package).to_secret()?,
					Some("the user's atproto session"),
					None,
				)
				.await?;
			last
		};
		self.store.delete(&[Self::FAILURE]).await?;
		self.announce();
		if self.group.is_none()
			&& last.as_ref().is_none_or(|last| last.did != did)
		{
			self.end_groups().await?;
		}
		if let Some(last) = last {
			self.end(last).await;
		}
		OK
	}

	/// End every session acting as a group, whoever approved it.
	async fn end_groups(&self) -> Result {
		for entry in self.store.list().await? {
			if !entry.secret.label().starts_with(Self::GROUP) {
				continue;
			}
			let session = {
				// a refresh under way would write the session back
				let _lock = self.store.lock(&entry.secret).await?;
				let session = self.session_in(&entry.secret).await?;
				self.store.delete(&[entry.secret.clone()]).await?;
				session
			};
			if let Some(session) = session {
				self.end(session).await;
			}
		}
		OK
	}

	/// The address of the page at `path` of the origin, whatever `path`
	/// spells: a location of `//elsewhere.example` alone is another host's.
	fn page(&self, path: &str) -> SmolStr {
		format!(
			"{}/{}",
			self.origin
				.as_deref()
				.unwrap_or_default()
				.trim_end_matches('/'),
			path.strip_prefix('/').unwrap_or(path)
		)
		.into()
	}

	/// Sign the user out: the session gone from this device at once, whatever
	/// its server answers, every tab told, then ended at the server, and each
	/// group's with it. A group's own ends alone.
	pub async fn sign_out(&self) -> Result {
		let secret = self.session_ref();
		let session = {
			// a refresh under way would write the session back
			let _lock = self.store.lock(&secret).await?;
			let session = self.session().await?;
			self.store.delete(&[secret.clone()]).await?;
			session
		};
		if self.group.is_none() {
			self.store.delete(&[Self::FAILURE]).await?;
			self.end_groups().await?;
		}
		self.announce();
		if let Some(session) = session {
			self.end(session).await;
		}
		OK
	}

	/// The PDS of the user who signed in as `did` at `signed_in`, granted
	/// `scope`, their session on every call.
	fn pds(
		&self,
		did: Did,
		scope: impl Into<SmolStr>,
		signed_in: Timestamp,
	) -> Pds {
		let secret = StoredSecret::new(self.store.clone(), self.session_ref());
		let auth = UserAuth {
			oauth: AtprotoOAuth::new(did.clone(), secret)
				.with_clock(self.clock),
			sign_in: self.clone(),
			end: self
				.pasted
				.as_ref()
				.map(|_| signed_in + Self::SESSION_LIFETIME),
		};
		let pds = XrpcPds::new(did)
			.with_resolver(self.resolver.clone())
			.with_granted(scope)
			.with_auth(Some(auth));
		Pds::new(match self.pasted {
			Some(_) => pds.with_outbound(self.outbound()),
			None => pds,
		})
	}

	/// Where a server may be sent for whoever is connected to it: a public
	/// address, unless its directory is this machine's own, a test's.
	fn outbound(&self) -> Outbound { Outbound::of(self.directory()) }

	/// Land the user's kept session on `user`, the entity standing for them,
	/// or what is left of the last where there is none, ie why a connected
	/// person's lapsed. A group's sign in lands its user's own.
	pub async fn restore(&self, user: &AsyncEntity) -> Result {
		Self {
			group: None,
			..self.clone()
		}
		.restore_own(user)
		.await
	}

	async fn restore_own(&self, user: &AsyncEntity) -> Result {
		if self.signs_in_by_paste() {
			self.sweep_lapsed().await?;
		}
		// one changed as it is read here is heard of after, and read again
		#[cfg(not(target_arch = "wasm32"))]
		let heard = HeardChanges(self.changes.load(Ordering::Relaxed));
		// what they have yet to approve stands, whatever another connection did
		let is_under_way =
			self.signs_in_by_paste() && self.is_under_way().await?;
		let failure = self
			.store
			.get(&Self::FAILURE)
			.await?
			.map(|failure| SmolStr::new(failure.expose()));
		let session = self.session().await?;
		if let Some(session) = &session {
			OutboundHosts::allow_account(&session.did);
			session.server.allow_endpoints();
		}
		let signed_in = session
			.as_ref()
			.map(|session| session.tokens().signed_in_at());
		let scope = session
			.as_ref()
			.map(|session| session.scope.clone())
			.unwrap_or_default();
		let package =
			session.as_ref().and_then(|session| session.package.clone());
		let mut account = UserAccount {
			did: session.as_ref().map(|session| session.did.clone()),
			handle: session.and_then(|session| session.handle),
			failure,
			..default()
		};
		let landed = LandedSession(signed_in);
		// what a connected person saves is kept in their own space for the
		// package they signed in to
		let space = package
			.clone()
			.filter(|_| self.signs_in_by_paste())
			.map(UpstreamRecord::new);
		// the rest of the scope is no record's
		let granted = package.map(|package| PublicGrant {
			package,
			permissions: scope
				.split_whitespace()
				.filter_map(|permission| Permission::parse(permission).ok())
				.collect(),
		});
		let pds = account
			.did
			.clone()
			.zip(signed_in)
			.map(|(did, signed_in)| {
				let grants_home = AtprotoOAuth::grants_home(&scope);
				let home = SpaceRef::home(did.clone());
				let pds = self.pds(did.clone(), scope, signed_in);
				let space = space
					.map(|upstream| {
						AccountSpaceTables {
							package: upstream.space_key()?,
							tables: TableStore::new(PdsTableStore::new(
								pds.space(upstream.space_of(did)?)?,
							)),
						}
						.xok::<BevyError>()
					})
					.transpose()?;
				let public = TableStore::new(PdsTableStore::new(pds.public()?));
				let home = grants_home
					.then(|| pds.space(home))
					.transpose()?
					.map(|home| {
						AccountHomeTables(TableStore::new(PdsTableStore::new(
							home,
						)))
					});
				Ok::<_, BevyError>((
					pds,
					AccountPublicTables {
						tables: public,
						granted,
					},
					home,
					space,
				))
			})
			.transpose()?;
		user.with(move |mut user: EntityWorldMut| {
			#[cfg(not(target_arch = "wasm32"))]
			user.insert(heard);
			if is_under_way {
				account.consent = user
					.get::<UserAccount>()
					.and_then(|held| held.consent.clone());
			}
			let same = user.get::<LandedSession>() == Some(&landed)
				&& user
					.get::<UserAccount>()
					.is_some_and(|held| held.did == account.did);
			if same {
				// found out as its tables landed, which they do once
				account.lacks = user
					.get::<UserAccount>()
					.and_then(|held| held.lacks.clone());
			}
			user.insert(account);
			if same {
				return;
			}
			user.remove::<(LandedAccount, IdentityChange)>();
			user.insert(landed);
			if let Some((pds, public, home, space)) = pds {
				user.insert((pds, public));
				if let Some(home) = home {
					user.insert(home);
				}
				if let Some(space) = space {
					user.insert(space);
				}
			}
			user.trigger(|entity| UserAccountChanged { entity });
		})
		.await
	}

	/// Take the account from `user`, signed out here from then on, the session
	/// kept as it was.
	pub fn forget(user: &mut EntityWorldMut) {
		#[cfg(not(target_arch = "wasm32"))]
		user.remove::<HeardChanges>();
		user.remove::<(LandedAccount, LandedSession)>();
		UserAccount::default().land(user);
	}

	/// [`fail`](Self::fail) as `err` says, without where it was raised.
	async fn refuse(&self, err: &BevyError) -> Result {
		self.fail(&BevyhowError::unlocated(&err.to_string())).await
	}

	/// Tell the user why, here and in every tab until the next sign in.
	async fn fail(&self, why: &str) -> Result {
		self.store
			.overwrite(&Self::FAILURE, why, None, None)
			.await?;
		self.announce();
		OK
	}

	/// The session kept, one that no longer reads being none.
	async fn session(&self) -> Result<Option<AtprotoSession>> {
		self.session_in(&self.session_ref()).await
	}

	/// The session kept as `secret`, as [`session`](Self::session).
	async fn session_in(
		&self,
		secret: &SecretRef,
	) -> Result<Option<AtprotoSession>> {
		let Some(value) = self.store.get(secret).await? else {
			return Ok(None);
		};
		AtprotoSession::parse(&self.store.describe(), value.expose())
			.inspect_err(|err| warn!("{err}"))
			.ok()
			.xok()
	}

	/// End `session` at its server, which lapses on its own where the server
	/// cannot be told.
	async fn end(&self, session: AtprotoSession) {
		if let Err(err) = session.end((self.clock)()).await {
			warn!(
				"the session of {} is gone from here, though its server was \
				 not told: {err}",
				session.did
			);
		}
	}

	/// Let go of each sign in begun too long ago to be finished.
	async fn sweep(&self) -> Result {
		let now = (self.clock)();
		self.let_go(|begun| begun + Self::PENDING_LIFETIME < now)
			.await
	}

	/// Let go of each sign in under way that `is_over` says is, given when it
	/// began.
	async fn let_go(&self, is_over: impl Fn(Timestamp) -> bool) -> Result {
		for entry in self.store.list().await? {
			if !entry.secret.label().starts_with(Self::PENDING) {
				continue;
			}
			let Some(kept) = self.store.get(&entry.secret).await? else {
				continue;
			};
			match KeptSignIn::parse(&kept) {
				Some(kept) if !is_over(kept.pending.begun()) => continue,
				Some(kept) => kept.pending.abandon().await?,
				None => {}
			}
			self.store.delete(&[entry.secret]).await?;
		}
		OK
	}

	/// Tell every tab, or every connection of one key, that the kept session
	/// changed.
	fn announce(&self) {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				WebChannel::announce(Self::CHANNEL, WebChannel::WRITTEN);
			} else {
				self.changes.fetch_add(1, Ordering::Relaxed);
			}
		}
	}

	/// System: land what is kept again on whoever it is kept for, each time it
	/// changes, ie the session their server ended or another connection of
	/// theirs signed out of.
	#[cfg(not(target_arch = "wasm32"))]
	pub(crate) fn follow_changes(
		mut users: Query<(Entity, &Self, &mut HeardChanges)>,
		mut commands: Commands,
	) {
		for (entity, sign_in, mut heard) in &mut users {
			let changes = sign_in.changes.load(Ordering::Relaxed);
			if heard.0 == changes {
				continue;
			}
			heard.0 = changes;
			let sign_in = sign_in.clone();
			commands.entity(entity).queue_async(
				async move |user: AsyncEntity| -> Result {
					if let Err(err) = sign_in.restore(&user).await {
						warn!("the user's account was not followed: {err}");
					}
					OK
				},
			);
		}
	}

	/// What the sign in of `state` is kept as.
	fn pending(state: &str) -> SecretRef {
		Self::digested(Self::PENDING, state)
	}

	/// The secret named `prefix` and the digest of `text`.
	fn digested(prefix: &str, text: &str) -> SecretRef {
		SecretRef::new(format!(
			"{prefix}{:x}",
			digest_ext::stable_u64(text.as_bytes())
		))
	}
}

/// Everything the session of a [`UserAccount`] is landed as, beside it.
type LandedAccount = (
	Pds,
	AccountPublicTables,
	AccountHomeTables,
	AccountSpaceTables,
);

/// Beside its [`UserAccount`]: when the session its [`Pds`] was landed for was
/// signed in, so one told of twice lands once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
struct LandedSession(Option<Timestamp>);

/// Beside its [`UserSignIn`]: the changes of what is kept that were made as it
/// was last landed, so one made since is landed again.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub(crate) struct HeardChanges(u64);

/// The user's session on every call, a session their server ended signing
/// them out rather than refusing each call to come, and a group's let go of.
#[derive(Debug, Clone)]
struct UserAuth {
	oauth: AtprotoOAuth,
	sign_in: UserSignIn,
	/// When a connected person's sign in ends however it is used, `None` for
	/// one their server alone ends.
	end: Option<Timestamp>,
}

impl UserAuth {
	/// `outcome`, the user signed out where it says their server ended their
	/// session. One another tab [replaced](OAuthSessionError::Replaced) was
	/// told by that tab.
	async fn told<T>(&self, outcome: Result<T>) -> Result<T> {
		if let Err(err) = &outcome
			&& OAuthSessionError::is_signed_out(err)
		{
			if self.sign_in.group.is_some() {
				self.sign_in
					.store
					.delete(&[self.sign_in.session_ref()])
					.await?;
				bevybail!("{}", UserSignIn::GROUP_LAPSED);
			}
			self.sign_in.fail(UserSignIn::LAPSED).await?;
		}
		outcome
	}
}

impl RequestAuth for UserAuth {
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>> {
		let this = self.clone();
		Box::pin(async move {
			if this.end.is_some_and(|end| end < this.sign_in.now()) {
				this.sign_in.sweep_lapsed().await?;
				bevybail!("{}", UserSignIn::LAPSED);
			}
			this.told(this.oauth.authorize(request).await).await
		})
	}

	fn recover(&self, failure: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		let recovered = self.oauth.recover(failure);
		Box::pin(async move { this.told(recovered.await).await })
	}
}

#[cfg(all(
	test,
	feature = "pds_host",
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const SITE: &str = "https://beetmania.beet.org";
	const SCOPE: &str = "atproto repo:org.beet.beetmania.like";
	const HANDLE: &str = "beetlover.pds.example";

	const TODOS: &str = "https://beetmania.beet.org/todos";
	/// Where a browser ends the window of an extension's sign in.
	const WINDOW: &str = "https://garden.extensions.example/";

	fn package() -> PackageAddress {
		PackageAddress::parse("@did:plc:beet/todos").unwrap()
	}

	fn did() -> Did { Did::parse(EmulatorPds::TEST_DID).unwrap() }

	/// A page of a hosted site, and its user's PDS.
	async fn page() -> (TestPds, UserSignIn, AsyncWorld) {
		page_of(TestPds::spawn(did()).await).await
	}

	async fn page_of(host: TestPds) -> (TestPds, UserSignIn, AsyncWorld) {
		host.set_handle(&host.did, HANDLE).await;
		host.publish_client(OAuthPublic::metadata(
			SITE,
			"Beetmania",
			SCOPE,
			&[WINDOW.into()],
		));
		let store = SecretStore::new(MemorySecretStore::default());
		let sign_in = open(&host, store);
		(host, sign_in, crate::oauth::threaded_world())
	}

	/// The sign in of a page opened over what `store` keeps.
	fn open(host: &TestPds, store: SecretStore) -> UserSignIn {
		UserSignIn::new(store, SITE)
			.with_handles(host.handles())
			.with_resolver(host.resolver())
	}

	/// Sign in from `/todos`, answering where the callback goes on to.
	async fn sign_in(sign_in: &UserSignIn) -> SmolStr {
		let url = sign_in
			.begin(" @Beetlover.pds.example ", SCOPE, package(), "/todos")
			.await
			.unwrap();
		let landed = TestPds::approve(url).await.unwrap().unwrap();
		landed.as_str().xpect_starts_with(&format!(
			"{SITE}{}#",
			OAuthPublic::CALLBACK_PATH
		));
		sign_in.finish(&landed).await.unwrap()
	}

	async fn account(world: &AsyncWorld) -> (UserAccount, Option<Pds>) {
		world
			.with(|world: &mut World| {
				let global = world.global_mut();
				(
					global.get::<UserAccount>().cloned().unwrap_or_default(),
					global.get::<Pds>().cloned(),
				)
			})
			.await
	}

	fn like() -> (Nsid, Rkeyed<AtprotoValue>) {
		let collection = nsid!("org.beet.beetmania.like");
		let record = AtprotoValue::from_wire(
			value!({ "$type": "org.beet.beetmania.like" }),
		)
		.unwrap();
		(
			collection,
			Rkeyed::new(Rkey::parse("beetroot").unwrap(), record),
		)
	}

	/// A user signs in across two page loads, writes to their own repo in a
	/// third, their token renewed as it lapses, and signs out of both ends,
	/// their PDS and its authorization server at different addresses.
	#[beet_core::test]
	async fn signs_in_across_pages() {
		let (host, first, world) =
			page_of(TestPds::spawn_apart(did()).await).await;
		host.issuer().xpect_not_eq(host.url.clone());
		first
			.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let (visitor, pds) = account(&world).await;
		visitor.did.xpect_none();
		pds.xpect_none();

		sign_in(&first).await.as_str().xpect_eq(TODOS);
		host.seen().scopes.xpect_eq(vec![SmolStr::from(SCOPE)]);

		// another page, over what the last kept
		let later = open(&host, first.store.clone());
		later
			.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let (user, pds) = account(&world).await;
		user.did.xpect_eq(Some(host.did.clone()));
		user.handle.as_deref().xpect_eq(Some(HANDLE));
		let pds = pds.unwrap();
		host.expire_tokens();
		let (collection, record) = like();
		pds.put_record(&collection, record).await.unwrap();
		host.seen().refreshes.xpect_eq(1);
		host.repo(&host.did)
			.await
			.get_record(&collection, &Rkey::parse("beetroot").unwrap())
			.await
			.unwrap()
			.xpect_some();

		later.sign_out().await.unwrap();
		later
			.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let (visitor, pds) = account(&world).await;
		visitor.did.xpect_none();
		visitor.failure.xpect_none();
		pds.xpect_none();
		host.seen().revocations.xpect_eq(1);
	}

	/// A visitor with no account begins one at a provider, told first what it
	/// asks, and returns signed in to it.
	#[beet_core::test]
	async fn begins_an_account() {
		let host =
			TestPds::spawn_with(did(), TestPlc::spawn().await, |options| {
				options.invite_only = true;
			})
			.await;
		let (host, page, world) = page_of(host).await;
		let offer = AtprotoSignIn::offer(&host.url).await.unwrap();
		offer.invited.xpect_true();
		offer.domains.xpect_eq(vec![SmolStr::from(".pds.example")]);
		let url = page
			.begin_account(&host.url, SCOPE, package(), "/todos")
			.await
			.unwrap();
		let request = Url::parse(&url)
			.unwrap()
			.get_param("request_uri")
			.unwrap()
			.to_string();
		host.host
			.app_request(&request)
			.await
			.unwrap()
			.prompt
			.xpect_eq(Some(AppPrompt::Create));
		let ada = host
			.host
			.sign_up(&SignUp {
				handle: "ada.pds.example".into(),
				password: None,
				invite: Some(host.host.create_invite(1).await.unwrap().into()),
				email: None,
			})
			.await
			.unwrap();
		let landed = host
			.host
			.approve_app(&request, &ProvenSignIn::operator(ada.clone()))
			.await
			.unwrap();
		page.finish(&landed).await.unwrap().as_str().xpect_eq(TODOS);
		page.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let (user, _) = account(&world).await;
		user.failure.xpect_none();
		user.did.xpect_eq(Some(ada));
		user.handle.as_deref().xpect_eq(Some("ada.pds.example"));
	}

	/// A runtime of no page signs its user in by a window, as the client of its
	/// package's site, and one closed first is told of and leaves nothing
	/// under way.
	#[beet_core::test]
	async fn signs_in_by_a_window() {
		let (host, page, world) = page().await;
		let by = |window: SignInWindow| page.clone().with_window(Some(window));
		let signs_in = async |sign_in: &UserSignIn, site: &str| {
			sign_in
				.by_window(
					AtprotoSignIn::public(HANDLE),
					site,
					SCOPE,
					package(),
				)
				.await
				.unwrap();
			sign_in
				.restore(&UserAccount::of_runtime(&world).await)
				.await
				.unwrap();
			account(&world).await.0
		};
		let closed = by(SignInWindow::new(WINDOW, |_| {
			Box::pin(async { bevybail!("its user closed it") })
		}));
		signs_in(&closed, SITE)
			.await
			.failure
			.unwrap()
			.as_str()
			.xpect_contains("its user closed it");
		page.store
			.list()
			.await
			.unwrap()
			.iter()
			.any(|kept| kept.secret.label().starts_with(UserSignIn::PENDING))
			.xpect_false();

		let approves = by(SignInWindow::new(WINDOW, |url| {
			Box::pin(async move {
				let landed = TestPds::approve(url).await?.unwrap();
				landed.as_str().xpect_starts_with(&format!("{WINDOW}#"));
				landed.to_string().xok()
			})
		}));
		signs_in(&approves, "http://garden.example")
			.await
			.failure
			.unwrap()
			.as_str()
			.xpect_contains("`https` address");
		let user = signs_in(&approves, SITE).await;
		user.did.xpect_eq(Some(host.did.clone()));
		user.failure.xpect_none();
	}

	/// What a user is not let do, or chose not to, is told on the page they
	/// began on.
	#[beet_core::test]
	async fn tells_a_failed_sign_in() {
		let (_mock, page, world) = page().await;
		let url = page
			.begin(HANDLE, SCOPE, package(), "/todos")
			.await
			.unwrap();
		let landed = TestPds::approve(url).await.unwrap().unwrap();
		let (callback, _) = landed.split_once('#').unwrap();
		let state = AuthorizationAnswer::of_redirect(&landed).state.unwrap();
		let denied = format!("{callback}#error=access_denied&state={state}");
		page.finish(&denied).await.unwrap().as_str().xpect_eq(TODOS);
		page.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let (visitor, _) = account(&world).await;
		visitor.did.xpect_none();
		visitor
			.failure
			.unwrap()
			.as_str()
			.xpect_contains("access_denied")
			.xnot()
			.xpect_contains(".rs:");
		// the state was spent by its answer
		page.finish(&landed)
			.await
			.unwrap()
			.as_str()
			.xpect_eq("https://beetmania.beet.org/");

		// a scope the site's metadata does not list
		page.begin(HANDLE, "atproto repo:*", package(), "/")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("invalid_scope");
	}

	/// A handle is an account's only where the account claims it too.
	#[beet_core::test]
	async fn refuses_a_handle_its_account_does_not_claim() {
		let (host, page, _world) = page().await;
		let elsewhere = TestPds::spawn(host.did.clone()).await;
		elsewhere
			.set_handle(&host.did, "impostor.pds.example")
			.await;
		page.with_handles(elsewhere.handles())
			.begin("impostor.pds.example", SCOPE, package(), "/")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("goes by @beetlover.pds.example");
	}

	/// A session its server ended signs the user out, said once and never
	/// tried again.
	#[beet_core::test]
	async fn a_lapsed_session_signs_out() {
		let (host, page, world) = page().await;
		sign_in(&page).await;
		page.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let pds = account(&world).await.1.unwrap();
		host.expire_sessions().await;
		let (collection, record) = like();
		pds.put_record(&collection, record).await.unwrap_err();
		page.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let (visitor, pds) = account(&world).await;
		visitor.did.xpect_none();
		visitor
			.failure
			.as_deref()
			.xpect_eq(Some(UserSignIn::LAPSED));
		pds.xpect_none();
	}

	/// Another tab's sign out, or its sign in as another account, stands: a
	/// page still holding the last session refreshes nothing over it, and
	/// tells nobody their sign in lapsed.
	#[beet_core::test]
	async fn another_tabs_change_stands() {
		let (host, page, world) = page().await;
		sign_in(&page).await;
		page.restore(&UserAccount::of_runtime(&world).await)
			.await
			.unwrap();
		let pds = account(&world).await.1.unwrap();
		let session = page.session().await.unwrap().unwrap();
		session.package.clone().xpect_eq(Some(package()));
		let (collection, record) = like();
		pds.put_record(&collection, record.clone()).await.unwrap();

		let mut other = session;
		other.did = Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap();
		let kept = other.to_secret().unwrap();
		page.store
			.overwrite(&UserSignIn::SESSION, &kept, None, None)
			.await
			.unwrap();
		host.expire_tokens();
		pds.put_record(&collection, record.clone())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no longer holds this session");
		page.session()
			.await
			.unwrap()
			.unwrap()
			.did
			.xpect_eq(other.did);

		page.sign_out().await.unwrap();
		pds.put_record(&collection, record).await.unwrap_err();
		page.session().await.unwrap().xpect_none();
		page.store
			.get(&UserSignIn::FAILURE)
			.await
			.unwrap()
			.xpect_none();
		host.seen().refreshes.xpect_eq(0);
	}

	/// A sign in returns to its own origin whatever its page's path spells,
	/// and one kept in a form no longer read holds up none after it.
	#[beet_core::test]
	async fn returns_to_its_own_origin() {
		let (_mock, page, _world) = page().await;
		let unread = UserSignIn::pending("unread");
		page.store
			.overwrite(&unread, "{}", None, None)
			.await
			.unwrap();
		let url = page
			.begin(HANDLE, SCOPE, package(), "//elsewhere.example/")
			.await
			.unwrap();
		page.store.get(&unread).await.unwrap().xpect_none();
		let landed = TestPds::approve(url).await.unwrap().unwrap();
		page.finish(&landed)
			.await
			.unwrap()
			.as_str()
			.xpect_eq("https://beetmania.beet.org//elsewhere.example/");
	}

	/// A terminal's user consents in the browser beside it, told where until
	/// they have, and every terminal of theirs is signed in from then on.
	#[beet_core::test]
	async fn signs_in_at_a_terminal() {
		let host = TestPds::spawn(did()).await;
		host.set_handle(&host.did, HANDLE).await;
		let world = crate::oauth::threaded_world();
		let store = SecretStore::new(MemorySecretStore::default());
		let terminal = || {
			UserSignIn::terminal(store.clone())
				.with_handles(host.handles())
				.with_resolver(host.resolver())
				.with_browser(|url| Box::pin(TestPds::approve(url)))
		};
		terminal()
			.begin(HANDLE, SCOPE, package(), "/")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no page");

		let (send, shown) = async_channel::unbounded();
		world
			.with(move |world: &mut World| {
				world.add_observer(
					move |ev: On<Insert<UserAccount>>,
					      accounts: Query<&UserAccount>| {
						let account = accounts.get(ev.entity).unwrap();
						send.try_send(account.consent.is_some()).ok();
					},
				);
			})
			.await;
		terminal()
			.login(
				&UserAccount::of_runtime(&world).await,
				HANDLE,
				SCOPE,
				package(),
			)
			.await
			.unwrap();
		shown.recv().await.unwrap().xpect_true();
		let (user, pds) = account(&world).await;
		user.did.xpect_eq(Some(host.did.clone()));
		user.consent.xpect_none();
		pds.xpect_some();

		// another terminal, over what the first kept
		let other = crate::oauth::threaded_world();
		terminal()
			.restore(&UserAccount::of_runtime(&other).await)
			.await
			.unwrap();
		account(&other).await.0.did.xpect_eq(Some(host.did.clone()));
	}

	/// Someone connected signs in by the answer their browser shows, pasted
	/// where they began it and nowhere else, and is known by it on their next
	/// connection where they asked to be, for two weeks.
	#[beet_core::test]
	async fn signs_in_by_a_pasted_answer() {
		let host = TestPds::spawn(did()).await;
		host.set_handle(&host.did, HANDLE).await;
		let scope = format!(
			"{} {}",
			AtprotoOAuth::ATPROTO,
			AtprotoOAuth::package_scope(
				&UpstreamRecord::new(package()).space_key().unwrap()
			)
		);
		host.publish_client(OAuthPublic::metadata(
			SITE,
			"Beetmania",
			&scope,
			&[],
		));
		let kept = SecretStore::new(MemorySecretStore::default());
		let connect = || {
			UserSignIn::connected(Some(SITE.into()), Some(kept.clone()))
				.with_handles(host.handles())
				.with_resolver(host.resolver())
		};
		let begin = async |sign_in: &UserSignIn| {
			let url = sign_in
				.begin_pasted(AtprotoSignIn::public(HANDLE), &scope, package())
				.await
				.unwrap();
			let landed = TestPds::approve(url).await.unwrap().unwrap();
			landed.as_str().xpect_starts_with(&format!(
				"{SITE}{}#",
				OAuthPublic::TERMINAL_CALLBACK_PATH
			));
			// the line the page shows
			landed[landed.find('#').unwrap()..].to_string()
		};

		let (visitor, other) = (connect(), connect());
		// one they turned down and began again
		begin(&visitor).await;
		let answer = begin(&visitor).await;
		visitor.is_under_way().await.unwrap().xpect_true();
		other
			.finish_pasted(&answer, true)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("not the answer");
		let world = crate::oauth::threaded_world();
		let user = UserAccount::of_runtime(&world).await;
		// signed in for the connection alone
		let signed_in = visitor.finish_pasted(&answer, false).await.unwrap();
		signed_in.restore(&user).await.unwrap();
		account(&world).await.0.did.xpect_eq(Some(host.did.clone()));
		kept.list().await.unwrap().xpect_empty();
		// REGRESSION: what they turned down was still asked of them
		visitor.is_under_way().await.unwrap().xpect_false();
		// an answer is good once
		visitor.finish_pasted(&answer, true).await.xpect_err();

		// kept for the next, their space for the package and never their home
		let answer = begin(&other).await;
		other.finish_pasted(&answer, true).await.unwrap();
		let world = crate::oauth::threaded_world();
		let user = UserAccount::of_runtime(&world).await;
		connect().restore(&user).await.unwrap();
		account(&world).await.0.did.xpect_eq(Some(host.did.clone()));
		let (space, has_home) = world
			.with(|world: &mut World| {
				let global = world.global_mut();
				(
					global.get::<AccountSpaceTables>().cloned().unwrap(),
					global.contains::<AccountHomeTables>(),
				)
			})
			.await;
		has_home.xpect_false();
		space
			.package
			.xpect_eq(UpstreamRecord::new(package()).space_key().unwrap());
		space.tables.store_exists().await.unwrap().xpect_true();

		// let go of past its two weeks, and no sooner
		connect().sweep_lapsed().await.unwrap().xpect_true();
		connect()
			.with_clock(|| {
				Timestamp::now() + Duration::from_secs(15 * 24 * 60 * 60)
			})
			.restore(&user)
			.await
			.unwrap();
		let (lapsed, pds) = account(&world).await;
		lapsed.did.xpect_none();
		lapsed.failure.as_deref().xpect_eq(Some(UserSignIn::LAPSED));
		pds.xpect_none();
		connect().sweep_lapsed().await.unwrap().xpect_false();
		// one connected as it ends is refused from then on
		space.tables.tables().await.xpect_err();
	}

	/// An answer that comes to nothing leaves whoever was signed in signed in,
	/// and what another connection of the key changes leaves a sign in under
	/// way to be finished.
	#[beet_core::test]
	async fn a_failed_answer_leaves_them_signed_in() {
		let host = TestPds::spawn(did()).await;
		host.set_handle(&host.did, HANDLE).await;
		let scope = format!(
			"{} {}",
			AtprotoOAuth::ATPROTO,
			AtprotoOAuth::package_scope(
				&UpstreamRecord::new(package()).space_key().unwrap()
			)
		);
		host.publish_client(OAuthPublic::metadata(
			SITE,
			"Beetmania",
			&scope,
			&[],
		));
		let kept = SecretStore::new(MemorySecretStore::default());
		let ada = UserSignIn::connected(Some(SITE.into()), Some(kept))
			.with_handles(host.handles())
			.with_resolver(host.resolver());
		let begin = async |scope: &str| {
			let url = ada
				.begin_pasted(AtprotoSignIn::public(HANDLE), scope, package())
				.await
				.unwrap();
			let landed = TestPds::approve(url.clone()).await.unwrap().unwrap();
			(url, landed[landed.find('#').unwrap()..].to_string())
		};
		let (_, answer) = begin(&scope).await;
		ada.finish_pasted(&answer, true).await.unwrap();
		// one granting no space has none to make
		let (url, answer) = begin(AtprotoOAuth::ATPROTO).await;
		let world = crate::oauth::threaded_world();
		let user = UserAccount::of_runtime(&world).await;
		UserSignIn::show_consent(&user, Some(url.clone().into())).await;
		ada.restore(&user).await.unwrap();
		let (held, _) = account(&world).await;
		held.did.xpect_eq(Some(host.did.clone()));
		held.consent.as_deref().xpect_eq(Some(url.as_str()));

		ada.finish_pasted(&answer, true)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a space of your account");
		ada.restore(&user).await.unwrap();
		let (held, _) = account(&world).await;
		held.did.xpect_eq(Some(host.did.clone()));
		held.consent.xpect_none();
	}

	/// A terminal's user with no account begins one at a provider the same
	/// way.
	#[beet_core::test]
	async fn begins_an_account_at_a_terminal() {
		let host = TestPds::spawn(did()).await;
		let begun = Did::parse("did:plc:begunbegunbegunbegunbegu").unwrap();
		host.make_next(&begun, &host.did).await.unwrap();
		let world = crate::oauth::threaded_world();
		UserSignIn::terminal(SecretStore::new(MemorySecretStore::default()))
			.with_handles(host.handles())
			.with_resolver(host.resolver())
			.with_browser(|url| Box::pin(TestPds::approve(url)))
			.login_new(
				&UserAccount::of_runtime(&world).await,
				&host.url,
				SCOPE,
				package(),
			)
			.await
			.unwrap();
		account(&world).await.0.did.xpect_eq(Some(begun));
	}

	/// A session granted the home lands it, a repo in a space of the
	/// account's own server that two devices sync their copies with, a float
	/// and a permission among them, and a session granted less lands none.
	#[beet_core::test]
	async fn lands_the_home_its_scope_grants() {
		let scope = format!("{SCOPE} {}", AtprotoOAuth::HOME);
		let (host, page, world) = page().await;
		host.publish_client(OAuthPublic::metadata(
			SITE,
			"Beetmania",
			&scope,
			&[],
		));
		let home = async |sign_in: &UserSignIn, scope: &str| {
			let url = sign_in
				.begin(HANDLE, scope, package(), "/todos")
				.await
				.unwrap();
			let landed = TestPds::approve(url).await.unwrap().unwrap();
			sign_in.finish(&landed).await.unwrap();
			sign_in
				.restore(&UserAccount::of_runtime(&world).await)
				.await
				.unwrap();
			world
				.with(|world: &mut World| {
					world.global_mut().get::<AccountHomeTables>().cloned()
				})
				.await
		};
		home(&page, SCOPE).await.is_none().xpect_true();
		let upstream = home(&page, &scope).await.unwrap().0;
		upstream.store_create().await.unwrap();

		let theme = nsid!("org.beet.ui.theme");
		let shop = PackageAddress::parse("@did:plc:beet/shop").unwrap();
		let permission = Permission::new(
			&nsid!("org.beet.profile"),
			CollectionSource::Home,
			&[PermissionAction::Read],
		)
		.unwrap();
		let device = || TableStore::new(InMemoryTableStore::new());
		let records =
			|home: &TableStore| Records::user(device()).with_home(home.clone());
		let (laptop, phone) = (device(), device());
		let sync = async |home: &TableStore| {
			LayerSync::new(home.clone(), upstream.clone())
				.sync_all()
				.await
				.unwrap()
		};
		records(&laptop)
			.put_home(&theme, value!({ "scheme": "Dark", "contrast": 0.5 }))
			.await
			.unwrap();
		Authorizations::new(laptop.clone())
			.authorize(&shop, &[permission])
			.await
			.unwrap();
		sync(&laptop).await.pushed.len().xpect_eq(2);
		// what synced reads as synced, a float's record too
		sync(&laptop).await.xpect_eq(LayerSyncReport::default());
		sync(&phone).await.pulled.len().xpect_eq(2);
		sync(&phone).await.xpect_eq(LayerSyncReport::default());

		// each changes a field offline
		for (home, value) in [
			(&laptop, value!({ "scheme": "Dark", "contrast": 1.0 })),
			(&phone, value!({ "scheme": "Light", "contrast": 0.5 })),
		] {
			records(home).put_home(&theme, value).await.unwrap();
		}
		Authorizations::new(phone.clone())
			.revoke(&shop, None)
			.await
			.unwrap();
		sync(&laptop).await;
		sync(&phone).await.merged.len().xpect_eq(1);
		sync(&laptop).await;
		for home in [&laptop, &phone] {
			records(home)
				.home(&theme)
				.await
				.unwrap()
				.unwrap()
				.xpect_eq(value!({ "scheme": "Light", "contrast": 1.0 }));
			Authorizations::new(home.clone())
				.get(&shop)
				.await
				.unwrap()
				.xpect_none();
		}
	}
}
