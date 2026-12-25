//! [`AtprotoSignInRoutes`]: what a site serves so its user signs in from its
//! pages, and the observers that sign them in and out.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// The two files a site serves so a browser signs its user in to their own
/// atproto account with no server of the site's between them and their PDS
/// ([`UserSignIn`]), declared once at a router's root:
///
/// ```bsx
/// <Entity bx:cfg="feature:atproto"><AtprotoSignInRoutes/></Entity>
/// ```
///
/// - [`OAuthPublic::METADATA_PATH`], the client's metadata: who asks, for
///   what ([`SignInScope`]) and where the answer goes, all of it public. Its
///   address at the package's homepage (`<RuntimeConfig homepage>`) is the
///   client's id, which the user's server reads as they sign in, so a
///   permission added to the package is asked for once the site serves it.
/// - [`OAuthPublic::CALLBACK_PATH`], the page the user's server returns them
///   to: it boots the package's runtime, which finishes the sign in and goes
///   back to the page it began on before it loads anything else.
///
/// Neither reads a request, so a host of plain files serves both. A page of
/// a site under `http://127.0.0.1` signs in without the metadata, as a client
/// the protocol keeps for development.
///
/// The page's user then signs in with a [`SignIn`], ie a
/// `<UserAccountControl/>` or a script's `target.sign_in(account)`, or begins
/// an account at a provider with a [`CreateAccount`].
#[template]
pub fn AtprotoSignInRoutes() -> impl Bundle {
	children![
		(
			route::exchange(
				OAuthPublic::METADATA_PATH,
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| -> Result<Response> {
						AtprotoSignInRoutes::metadata(&cx.caller).await
					},
				),
			),
			HttpMethod::Get,
		),
		(
			route::new(OAuthPublic::CALLBACK_PATH, FixedPage),
			BootPolicy::Immediate,
			RouteMeta {
				visibility: RouteVisibility::Unlisted,
				..default()
			},
			children![rsx! { <p>"Signing you in…"</p> }],
		),
	]
}

impl AtprotoSignInRoutes {
	/// The client metadata of the site `route` is served by.
	async fn metadata(route: &AsyncEntity) -> Result<Response> {
		let scope = SignInScope::of(route).await?;
		let (site, name) = route
			.with_state::<Res<RuntimeConfig>, _>(|_, config| {
				Ok::<_, BevyError>((
					config.absolute_url("/")?.to_string(),
					config.title.clone(),
				))
			})
			.await??;
		OAuthPublic::metadata(&site, &name, &scope)
			.xmap(|metadata| Response::ok_text(metadata.to_json_string()))
			.with_content_type(MediaType::Json)
			.xok()
	}

	/// Observer: sign the runtime's user in for the package a [`SignIn`]
	/// reaches, leaving the page for their server.
	pub(crate) fn sign_in(ev: On<SignIn>, mut commands: Commands) {
		let account = ev.account.clone();
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity, sign_in| {
				let (scope, package) = Self::asked(&entity).await?;
				let url = sign_in
					.begin(&account, &scope, package, Self::here()?)
					.await?;
				Self::leave(&url)
			},
		);
	}

	/// Observer: ask a provider what it says of the accounts it gives.
	pub(crate) fn offer_account(ev: On<OfferAccount>, mut commands: Commands) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let provider = ev.provider.clone();
		commands.queue_async_local(async move |_: AsyncWorld| -> Result {
			reply.signal(AtprotoSignIn::offer(&provider).await);
			OK
		});
	}

	/// Observer: send the runtime's user to a provider to begin an account,
	/// for the package a [`CreateAccount`] reaches.
	pub(crate) fn create_account(
		ev: On<CreateAccount>,
		mut commands: Commands,
	) {
		let provider = ev.provider.clone();
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity, sign_in| {
				let (scope, package) = Self::asked(&entity).await?;
				let url = sign_in
					.begin_account(&provider, &scope, package, Self::here()?)
					.await?;
				Self::leave(&url)
			},
		);
	}

	/// What the package `entity` is under asks of its user, and its address.
	async fn asked(entity: &AsyncEntity) -> Result<(String, PackageAddress)> {
		let scope = SignInScope::of(entity).await?;
		let package = entity
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)?.address()
			})
			.await??;
		(scope, package).xok()
	}

	/// Observer: sign the runtime's user out, every page of the origin
	/// told.
	pub(crate) fn sign_out(ev: On<SignOut>, mut commands: Commands) {
		Self::answer(
			&mut commands,
			ev.entity,
			&ev.reply,
			async move |entity, sign_in| {
				sign_in.sign_out().await?;
				sign_in.restore(entity.world()).await
			},
		);
	}

	/// Answer `reply` with the outcome of `func` over the runtime's
	/// [`UserSignIn`], refused in a runtime that keeps no account.
	fn answer<Func>(
		commands: &mut Commands,
		entity: Entity,
		reply: &EventReply<Result>,
		func: Func,
	) where
		Func: 'static + Send + AsyncFnOnce(AsyncEntity, UserSignIn) -> Result,
	{
		let Some(reply) = reply.claim() else {
			return;
		};
		commands.queue(move |world: &mut World| {
			let Some(sign_in) = world.get_resource::<UserSignIn>().cloned()
			else {
				return reply.signal(Err(bevyhow!(
					"this runtime signs nobody in: open the page in a browser, \
					 whose runtime is one person's"
				)));
			};
			let Ok(mut entity) = world.get_entity_mut(entity) else {
				return reply.signal(Err(bevyhow!(
					"{entity} was despawned before its sign in"
				)));
			};
			entity.run_async_local(async move |entity: AsyncEntity| {
				reply.signal(func(entity, sign_in).await);
			});
		});
	}

	/// The page the user is on, within its origin.
	fn here() -> Result<String> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				format!(
					"{}{}",
					document_ext::location_path(),
					document_ext::location_hash()
				)
				.xok()
			} else {
				"/".to_string().xok()
			}
		}
	}

	/// Leave the page for the user's server.
	fn leave(url: &str) -> Result {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				document_ext::assign_location(url)
			} else {
				bevybail!("only a browser leaves its page for {url}")
			}
		}
	}
}

/// The atproto scope a package's pages ask of the user signing in to them,
/// no more than the package uses:
///
/// - `atproto`, which every session has;
/// - each [`Permission`] a `<Collection from="public">` declares, its writes
///   to the user's public repo. A home collection's are the user's to
///   authorize on the device, where their home is;
/// - the package's own space in their account, where a [`PackageSpaceStore`]
///   keeps their records there;
/// - each method of the package's records service ([`RecordsClient`]), where
///   the package serves collections of its own at its homepage, so a change
///   there is made as the user.
#[derive(SystemParam)]
pub struct SignInScope<'w, 's> {
	linked: LinkedPackageQuery<'w, 's>,
	accounts: PdsQuery<'w, 's>,
	spaces: Query<'w, 's, Entity, With<PackageSpaceStore>>,
	records: Query<'w, 's, (), With<RecordsRoute>>,
	config: Option<Res<'w, RuntimeConfig>>,
}

impl SignInScope<'_, '_> {
	/// The scope asked by the package `entity` is under.
	///
	/// ## Errors
	/// Errors where no package is linked above it.
	pub async fn of(entity: &AsyncEntity) -> Result<String> {
		entity
			.with_state::<SignInScope, _>(|entity, query| query.get(entity))
			.await?
	}

	/// See [`of`](Self::of).
	pub fn get(&self, entity: Entity) -> Result<String> {
		let linked = self.linked.get(entity)?;
		let collections = linked
			.package()
			.body()
			.try_get::<Collections>()?
			.unwrap_or_default();
		let mut scopes = vec![AtprotoOAuth::ATPROTO.to_string()];
		scopes.extend(
			collections
				.0
				.iter()
				.filter(|decl| decl.from == Some(CollectionSource::Public))
				.flat_map(|decl| &decl.permissions)
				.map(ToString::to_string),
		);
		if self.spaces.iter().any(|store| self.accounts.is_user(store)) {
			scopes.push(AtprotoOAuth::package_scope(
				&linked.package().package().name,
			));
		}
		let serves_records = !self.records.is_empty()
			&& collections
				.0
				.iter()
				.any(|decl| decl.owner == Owner::Package);
		let host = self
			.config
			.as_ref()
			.and_then(|config| config.homepage.as_ref())
			.and_then(|homepage| homepage.authority());
		if let Some(host) = host.filter(|_| serves_records) {
			let service = RecordsClient::service(host);
			scopes.extend(
				[
					RecordsClient::GET_RECORD,
					RecordsClient::LIST_RECORDS,
					RecordsClient::CHANGE_RECORD,
				]
				.map(|method| {
					AtprotoOAuth::rpc_scope(&method, &service).to_string()
				}),
			);
		}
		scopes.join(" ").xok()
	}
}
