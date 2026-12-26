//! [`PdsService`]: a PDS declared in a document, and the routes it answers.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// A PDS as a document declares it, its [`PdsHost`] made when it is first
/// asked anything. `<ServePds/>` answers the network for it and
/// `<PdsVerbs/>` its operator.
///
/// ```bsx
/// <SqliteStore bx:ref="accounts" path="accounts.db"/>
/// <FsStore bx:ref="files" path="files"/>
/// <PdsService url="https://pds.example" tables=$entity:accounts files=$entity:files/>
/// ```
///
/// Its tables and files are named and never the nearest: a package's own
/// store is served to anyone, and these hold what people keep private.
///
/// Its three secrets are made the first time it runs, where its nearest
/// [`SecretStore`] may write, and each is kept as long as any account is:
/// without [`secret`](Self::secret) no account's key opens again, without its
/// rotation key it can change no account's did, and without its
/// [`password_keys`](Self::password_keys) nobody's password is known.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PdsHostCell)]
#[component(on_insert = hook_ext::entity_hook(PdsHostCell::renew))]
pub struct PdsService {
	/// Its public address, ie `https://pds.example`, the package's homepage
	/// where it names none.
	#[reflect(default)]
	pub url: Option<Url>,
	/// The declaration its accounts' rows are kept in, a partition each.
	#[entities]
	#[reflect(default)]
	pub tables: Option<Entity>,
	/// The declaration its accounts' files are kept in, served by it alone.
	#[entities]
	#[reflect(default)]
	pub files: Option<Entity>,
	/// The record of what its accounts' keys are sealed with.
	#[reflect(default = "PdsService::default_secret")]
	pub secret: SmolStr,
	/// The record of the key it changes its accounts' dids with.
	#[reflect(default = "PdsService::default_rotation_key")]
	pub rotation_key: SmolStr,
	/// The ARN of a KMS key to change them with instead, which never leaves
	/// AWS ([`KmsSigner`]).
	#[reflect(default)]
	pub rotation_kms: Option<SmolStr>,
	/// The record of what its accounts' passwords are keyed with.
	#[reflect(default = "PdsService::default_password_keys")]
	pub password_keys: SmolStr,
	/// The declaration carrying the codes it sends, ie a `<SesMail/>` or a
	/// `<SmtpMail/>`: without one an account is begun with no address, and
	/// whoever forgets their password asks its operator.
	#[entities]
	#[reflect(default)]
	pub mail: Option<Entity>,
	/// The domains it gives handles beneath, its own name where empty.
	#[reflect(default)]
	pub handle_domains: Vec<SmolStr>,
	/// Whether an account needs an invitation to begin here.
	#[reflect(default)]
	pub invite_only: bool,
	/// The relays told there is something here to read, ie
	/// `https://bsky.network`.
	#[reflect(default)]
	pub relays: Vec<SmolStr>,
	/// The service, a did and `#fragment`, answering the calls it does not
	/// have, ie `did:web:api.bsky.app#bsky_appview`.
	#[reflect(default)]
	pub proxy: Option<SmolStr>,
	/// The collections it refuses in any public repo, each an nsid or
	/// everything beneath one, ie `com.example.home.*`
	/// ([`PrivateCollections`]).
	#[reflect(default)]
	pub private: Vec<SmolStr>,
	/// The directory a `did:plc` is read from and changed in, the public one
	/// where none is named.
	#[reflect(default)]
	pub plc_directory: Option<Url>,
	/// What an account given none of its own may use.
	#[reflect(default)]
	pub limits: PdsLimits,
}

impl Default for PdsService {
	fn default() -> Self {
		Self {
			url: None,
			tables: None,
			files: None,
			secret: Self::default_secret(),
			rotation_key: Self::default_rotation_key(),
			rotation_kms: None,
			password_keys: Self::default_password_keys(),
			mail: None,
			handle_domains: Vec::new(),
			invite_only: false,
			relays: Vec::new(),
			proxy: None,
			private: Vec::new(),
			plc_directory: None,
			limits: default(),
		}
	}
}

/// A declaration's [`PdsHost`] once it is made, one to a process however many
/// ask at once.
#[derive(Default, Clone, Component)]
pub struct PdsHostCell {
	host: Arc<async_lock::Mutex<Option<PdsHost>>>,
	/// Whether the clock that tends it runs.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	tended: Arc<core::sync::atomic::AtomicBool>,
}

impl PdsHostCell {
	/// A declaration changed is a host made anew.
	fn renew(entity: &mut EntityCommands) {
		entity.try_insert(Self::default());
	}
}

impl PdsService {
	/// How often a host is tended.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	const TEND: Duration = Duration::from_mins(1);

	fn default_secret() -> SmolStr { "PDS_SECRET".into() }
	fn default_rotation_key() -> SmolStr { "PDS_ROTATION_KEY".into() }
	fn default_password_keys() -> SmolStr { "PDS_PASSWORD_KEYS".into() }

	/// The entity of the PDS `entity` speaks for: the one declared at or
	/// above it, else the only one there is.
	async fn declared(entity: &AsyncEntity) -> Result<AsyncEntity> {
		let found = entity
			.with_state::<(
				AncestorQuery<Entity, With<PdsService>>,
				Query<Entity, With<PdsService>>,
			), _>(|entity, (above, all)| {
				above
					.get(entity)
					.ok()
					.or_else(|| all.single().ok())
					.ok_or_else(|| {
						bevyhow!(
							"{} `<PdsService/>` declared: a PDS is served and \
							 run beneath the one it is, or beside the only one",
							match all.is_empty() {
								true => "no",
								false => "more than one",
							}
						)
					})
			})
			.await??;
		entity.world().entity(found).xok()
	}

	/// The host of the PDS `entity` speaks for, made where it is not yet.
	///
	/// ## Errors
	/// Errors naming what its declaration lacks.
	pub async fn host(entity: &AsyncEntity) -> Result<PdsHost> {
		Self::host_of(&Self::declared(entity).await?).await
	}

	async fn host_of(declared: &AsyncEntity) -> Result<PdsHost> {
		let cell = declared.get::<PdsHostCell, _>(Clone::clone).await?;
		let mut held = cell.host.lock().await;
		if let Some(host) = &*held {
			return host.clone().xok();
		}
		let service = declared.get::<Self, _>(Clone::clone).await?;
		let host = service.make(declared).await?;
		*held = Some(host.clone());
		host.xok()
	}

	async fn make(self, declared: &AsyncEntity) -> Result<PdsHost> {
		let world = declared.world();
		let missing = |field: &str, example: &str| {
			bevyhow!(
				"a `<PdsService/>` names its `{field}`, ie \
				 `{field}=$entity:{field}` beside a \
				 `<{example} bx:ref=\"{field}\"/>`"
			)
		};
		let tables = self
			.tables
			.ok_or_else(|| missing("tables", "SqliteStore"))?;
		let files = self.files.ok_or_else(|| missing("files", "FsStore"))?;
		let (homepage, secret, rotation_key, password_keys, groups) = declared
			.with_state::<(
				Option<Res<RuntimeConfig>>,
				SecretQuery,
				Query<&GroupHost>,
			), _>({
				let (secret, rotation_key, password_keys) = (
					self.secret.clone(),
					self.rotation_key.clone(),
					self.password_keys.clone(),
				);
				move |entity, (config, secrets, groups)| {
					(
						config.and_then(|config| config.homepage.clone()),
						secrets.nearest(entity, &secret),
						secrets.nearest(entity, &rotation_key),
						secrets.nearest(entity, &password_keys),
						groups.get(entity).ok().cloned(),
					)
				}
			})
			.await?;
		let url = self.url.or(homepage).ok_or_else(|| {
			bevyhow!(
				"a `<PdsService/>` names its public `url`, or its package a \
				 homepage (`<RuntimeConfig homepage>`)"
			)
		})?;
		let signer = match &self.rotation_kms {
			Some(arn) => Self::kms(arn).await?,
			None => PlcSigner::ensure(&rotation_key).await?,
		};
		let mut options = PdsHostOptions::new(
			&url.to_string(),
			TableStore::declared(&world, tables, "`<PdsService/>`").await?,
			StoreRef::resolve::<BlobStore>(&world, files).await?,
			HostSecret::ensure(&secret).await?,
			signer,
		);
		if !self.handle_domains.is_empty() {
			options.handle_domains = self.handle_domains;
		}
		if let Some(directory) = &self.plc_directory {
			options.resolver.plc_directory =
				directory.to_string().trim_end_matches('/').into();
		}
		options.keep_passwords(PasswordVerifier::ensure(&password_keys).await?);
		options.mail = match self.mail {
			Some(mail) => Some(
				StoreRef::resolve::<MailSender>(world, mail).await.map_err(
					|_| {
						bevyhow!(
							"a `<PdsService/>`'s `mail` names what carries \
							 it, ie `mail=$entity:mail` beside a \
							 `<SmtpMail bx:ref=\"mail\"/>`"
						)
					},
				)?,
			),
			None => None,
		};
		options.invite_only = self.invite_only;
		options.relays = self.relays;
		options.proxy = self.proxy;
		options.limits = self.limits;
		options.private = PrivateCollections(self.private);
		options.groups = groups;
		PdsHost::new(options)
	}

	#[cfg(feature = "aws")]
	async fn kms(arn: &str) -> Result<PlcSigner> {
		PlcSigner::new(KmsSigner::open(arn).await?).xok()
	}

	#[cfg(not(feature = "aws"))]
	async fn kms(arn: &str) -> Result<PlcSigner> {
		bevybail!(
			"this build reaches no KMS key `{arn}`: add its `aws` feature"
		)
	}

	/// Tend every PDS declared here for as long as this process serves
	/// anything, from the moment it does: what a stopped process left undone
	/// is taken up at once.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	pub(crate) fn tend_while_listening(
		_ev: On<Insert<Listening>>,
		services: Query<(Entity, &PdsHostCell), With<Self>>,
		mut commands: Commands,
	) {
		use core::sync::atomic::Ordering;
		for (entity, cell) in &services {
			if cell.tended.swap(true, Ordering::Relaxed) {
				continue;
			}
			commands.entity(entity).queue_async_local(
				async move |declared: AsyncEntity| -> Result {
					loop {
						if !declared.is_alive().await {
							return OK;
						}
						if let Err(err) = async {
							Self::host_of(&declared).await?.tend().await
						}
						.await
						{
							error!("tending the PDS: {err}");
						}
						time_ext::sleep(Self::TEND).await;
					}
				},
			);
		}
	}

	/// The answer of the PDS the route `cx` calls speaks for, which hands on
	/// what the call left owing once it is on its way.
	async fn answer(cx: ActionContext<Request>) -> Result<Response> {
		let route = cx.caller.clone();
		let host = Self::host(&route).await?;
		// boxed, else every future holding this one carries the whole of a
		// host's answer on the stack
		let response = Box::pin(host.answer(cx.take())).await;
		Self::settle_after(&route, host).await;
		response.xok()
	}

	/// Hand on what a call `route` answered left `host` owing, once the
	/// answer is on its way.
	pub async fn settle_after(route: &AsyncEntity, host: PdsHost) {
		route
			.world()
			.run_async_local(async move |_| {
				if let Err(err) = host.settle_owed().await {
					// tried again when the host is next tended
					debug!("settling what a call left owing: {err}");
				}
			})
			.await;
	}
}

/// `<ServePds/>`: every address the network calls a PDS at, mounted at the
/// root of a url space for the [`PdsService`] above it, or the only one.
///
/// ```bsx
/// <HttpServer>
/// 	<Router><ServePds/></Router>
/// </HttpServer>
/// ```
///
/// Served over any server, its handles beneath it reaching the same one
/// (`*.pds.example`), since the network asks each handle's own address whose
/// it is. The event stream (`com.atproto.sync.subscribeRepos`) needs a server
/// holding a websocket: natively either backend. An archive is larger than
/// the one without the `hyper` feature reads, and each upload holds one of
/// the server's [`max_in_flight`](ServerLimits::max_in_flight) as it arrives.
///
/// Where a person lets an app in and begins an account are `<PdsPages/>`
/// beside it, without which only its operator does either.
#[template]
pub fn ServePds() -> impl Bundle {
	children![
		(PathPartial::new(Nsid::xrpc_path("*method")), PdsXrpcRoute),
		(PathPartial::new("oauth/par"), PdsRequestSignIn),
		(PathPartial::new("oauth/token"), PdsToken),
		(PathPartial::new("oauth/revoke"), PdsRevokeToken),
		(
			PathPartial::new(".well-known/oauth-protected-resource"),
			PdsProtectedResource
		),
		(
			PathPartial::new(".well-known/oauth-authorization-server"),
			PdsAuthorizationServer
		),
		(PathPartial::new(".well-known/atproto-did"), PdsHandleDid),
		(PathPartial::new(".well-known/did.json"), PdsDidDocument),
	]
}

/// Every method of the protocol.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsXrpcRoute(cx: ActionContext<Request>) -> Result<Response> {
	PdsService::answer(cx).await
}

/// Where an app asks to sign a person in, before it sends them to do so.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsRequestSignIn(cx: ActionContext<Request>) -> Result<Response> {
	PdsService::answer(cx).await
}

/// Where an app a person let in takes and renews its tokens.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsToken(cx: ActionContext<Request>) -> Result<Response> {
	PdsService::answer(cx).await
}

/// Where an app gives its tokens up.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsRevokeToken(cx: ActionContext<Request>) -> Result<Response> {
	PdsService::answer(cx).await
}

/// Which server signs people in for this one.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsProtectedResource(
	cx: ActionContext<Request>,
) -> Result<Response> {
	PdsService::answer(cx).await
}

/// How this server signs people in.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsAuthorizationServer(
	cx: ActionContext<Request>,
) -> Result<Response> {
	PdsService::answer(cx).await
}

/// Whose the handle asked for is.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsHandleDid(cx: ActionContext<Request>) -> Result<Response> {
	PdsService::answer(cx).await
}

/// The host's own document, which its did is read from.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PdsDidDocument(cx: ActionContext<Request>) -> Result<Response> {
	PdsService::answer(cx).await
}
