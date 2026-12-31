//! `atproto`: the sign in verbs, and the two routes a confidential client's
//! site serves.
use crate::prelude::*;
use beet_core::prelude::*;

/// `<AtprotoRoutes/>`: the atproto OAuth verbs as children, authored under
/// `<Route path="atproto">` beside the entry's declared accounts. `login`
/// is native, since it waits on a loopback redirect or a pasted one.
///
/// ```bsx
/// <Route path="atproto" bx:cfg="feature:atproto"><AtprotoRoutes/></Route>
/// ```
///
/// ```sh
/// beet atproto/login beetmania.beet.org      # sign in, keep the session
/// beet atproto/login beetmania.beet.org --public-repo # only what publishing takes
/// beet atproto/client-key beetmania.beet.org # mint a confidential client's key
/// ```
///
/// `login` signs the declared account in through its client (public unless
/// the account names a `client`) and writes the session to the account's
/// `secret` through its [`SessionStore`], this machine's per-user store for
/// `session_store="User"`; a store that refuses (a first login, whose record the
/// environment never held) has it answered instead, to seal with
/// `beet secrets/set <secret> --role=env_var`.
///
/// A confidential client is set up once: `client-key` mints its key and
/// writes the public half into the package store, the site is deployed
/// serving `<AtprotoClientRoutes/>`, then `login` runs once.
#[template]
pub fn AtprotoRoutes() -> impl Bundle {
	Children::spawn((
		Spawn((PathPartial::new("client-key"), AtprotoClientKey)),
		SpawnWith(|spawner: &mut ChildSpawner| {
			#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
			spawner.spawn((PathPartial::new("login"), AtprotoLogin));
			// nothing native to mount in this build
			let _ = spawner;
		}),
	))
}

/// `<AtprotoClientRoutes/>`: the two routes the site a confidential client
/// names serves at its root, beside its pages: the metadata document
/// ([`AtprotoClientMetadata`]) and the consent's landing page
/// ([`AtprotoCallback`]).
///
/// ```bsx
/// <Entity bx:cfg="feature:atproto"><AtprotoClientRoutes/></Entity>
/// ```
#[template]
pub fn AtprotoClientRoutes() -> impl Bundle {
	children![
		(
			PathPartial::new(OAuthConfidential::METADATA_PATH),
			AtprotoClientMetadata,
			// the person's server gives up on it in seconds
			ReleaseRoute
		),
		(
			PathPartial::new(OAuthConfidential::CALLBACK_PATH),
			AtprotoCallback
		)
	]
}

/// Sign a declared account in, see [`AtprotoRoutes`].
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoLogin(
	/// The declared account, by handle or did, ie `beetmania.beet.org`.
	#[param(path)]
	account: SmolStr,
	/// Ask for the public repo alone, all that publishing takes, ie to
	/// publish the lexicon of a space type the whole sign in is refused for
	/// until it is.
	#[param]
	public_repo: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let declared = DeclaredAccount::of(&cx.caller, &account).await?;
	let Some(secret) = declared.secret.clone() else {
		bevybail!(
			"`{account}` names no `secret` to keep its session in: declare \
			 one on its `<AtprotoAccount/>`"
		);
	};
	let login = match declared.client().await? {
		Some(client) => AtprotoSignIn::confidential(account.clone(), client),
		None => AtprotoSignIn::public(account.clone()),
	}
	.with_scope(match public_repo {
		true => AtprotoOAuth::PUBLIC_REPO,
		false => AtprotoOAuth::SCOPE,
	});
	let (resolver, browser) = cx
		.caller
		.world()
		.with(|world: &mut World| {
			(
				world.get_resource::<DidResolver>().cloned(),
				world.get_resource::<LoginBrowser>().copied(),
			)
		})
		.await;
	let login = login.with_resolver(resolver.unwrap_or_default());
	let login = match browser {
		Some(browser) => login.with_presenter(*browser),
		None => login,
	};
	let store = &declared.session_store;
	let kept = login
		.login(cx.caller.world())
		.await?
		.keep(store, &SecretRef::new(secret))
		.await?;
	match kept {
		None => format!(
			"signed in {account}, the session kept in {}",
			store.describe()
		),
		Some(session) => session,
	}
	.xmap(Response::ok_text)
	.xok()
}

/// Mint the declared account's confidential client key, kept in its
/// `client_key` secret or printed where the store refuses, and write its
/// public half to [`OAuthConfidential::KEYS_PATH`] in the package store,
/// committed and deployed with the site. A key already kept is left alone,
/// since rotating it ends every session it signed; its public half is
/// rewritten, so a lost file is restored by running this again.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoClientKey(
	/// The declared account, by handle or did, ie `beetmania.beet.org`.
	#[param(path)]
	account: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let declared = DeclaredAccount::of(&cx.caller, &account).await?;
	let Some(client_key) = declared.client_key.clone() else {
		bevybail!(
			"`{account}` names no `client_key`: a confidential client names \
			 the secret its key is kept in"
		);
	};
	let secret = SecretRef::new(client_key.clone());
	let (key, answer) = match declared.store.get(&secret).await? {
		Some(held) => (
			Es256Key::from_secret(held.expose())?,
			format!(
				"{client_key} already holds a key in {}",
				declared.store.describe()
			),
		),
		None => {
			let key = Es256Key::generate()?;
			let answer = match declared
				.store
				.create(
					&secret,
					&key.secret(),
					Some("atproto OAuth confidential client key"),
					SecretRoll::manual(
						"beet atproto/client-key, then redeploy and sign in again",
					),
				)
				.await
			{
				Ok(()) => format!(
					"minted {client_key} in {}",
					declared.store.describe()
				),
				Err(err) => {
					warn!(
						"{} would not keep the key ({err}), so it is printed: \
						 seal it with `beet secrets/set {client_key} --role=env_var`",
						declared.store.describe()
					);
					key.secret().to_string()
				}
			};
			(key, answer)
		}
	};
	let Some(site) = &declared.site else {
		bevybail!(
			"`{account}` names no `client`, the site serving its confidential \
			 client"
		);
	};
	let keys = OAuthConfidential::new(site, key.thumbprint(), &key)
		.public_keys()?
		.to_json_string();
	package_store(&cx.caller)
		.await?
		.insert(&OAuthConfidential::KEYS_PATH, keys)
		.await?;
	info!(
		"wrote {}: commit it, deploy the site, then `atproto/login {account}`",
		OAuthConfidential::KEYS_PATH
	);
	Response::ok_text(answer).xok()
}

/// The client metadata document a confidential client's site serves at
/// [`OAuthConfidential::METADATA_PATH`], built from the declared account naming
/// this site as its `client` and the public key set `client-key` wrote to
/// the package store, so the site holds no secret.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoClientMetadata(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let declared = DeclaredAccount::confidential(&cx.caller).await?;
	let site = declared.site.as_deref().unwrap_or_default();
	// the client is the site, whichever accounts sign in through it
	let title = cx.world().resource::<RuntimeConfig>().await.title;
	let path = OAuthConfidential::KEYS_PATH;
	let store = package_store(&cx.caller).await?;
	if !store.exists(&path).await? {
		bevybail!(
			"no client key set at {path}: `beet atproto/client-key <handle>` \
			 writes it"
		);
	}
	let keys = Value::parse_json(&String::from_utf8(
		store.get(&path).await?.to_vec(),
	)?)?;
	Response::ok_text(
		OAuthConfidential::metadata(site, &title, AtprotoOAuth::SCOPE, keys)
			.to_json_string(),
	)
	.with_content_type(MediaType::Json)
	.xok()
}

/// The page a confidential client's consent redirects to: it asks the
/// person to paste the address back into the terminal that signed in.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoCallback(_cx: ActionContext<Request>) -> Result<Response> {
	Response::ok_text(
		"Approved. Copy this page's full address from the address bar and \
		 paste it into the terminal running `beet atproto/login`.",
	)
	.xok()
}

/// What a verb reads of one declared account.
struct DeclaredAccount {
	/// The session's secret, read by the login a native server build has.
	#[cfg_attr(
		not(all(feature = "server", not(target_arch = "wasm32"))),
		expect(dead_code)
	)]
	secret: Option<SmolStr>,
	site: Option<SmolStr>,
	client_key: Option<SmolStr>,
	/// The store the client key is read from: the nearest.
	store: SecretStore,
	/// The store the session is kept in, see [`SessionStore`].
	#[cfg_attr(
		not(all(feature = "server", not(target_arch = "wasm32"))),
		expect(dead_code)
	)]
	session_store: SecretStore,
}

impl DeclaredAccount {
	fn new(
		accounts: &AtprotoAccountQuery,
		entity: Entity,
		account: &AtprotoAccount,
	) -> Self {
		Self {
			secret: account.secret().clone(),
			site: account.client().clone(),
			client_key: account.client_key().clone(),
			store: accounts.store(entity),
			session_store: accounts
				.session_store(entity, account.session_store()),
		}
	}

	/// The confidential client the account declares, its key read from its
	/// `client_key` secret; `None` for a public client's logins.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	async fn client(&self) -> Result<Option<OAuthConfidential>> {
		let Some(site) = &self.site else {
			return Ok(None);
		};
		let Some(client_key) = &self.client_key else {
			bevybail!(
				"the confidential client {site} names no `client_key`, the \
				 secret its key is kept in"
			);
		};
		let key = self
			.store
			.require(&SecretRef::new(client_key.clone()), || {
				format!("`beet atproto/client-key` mints {client_key}")
			})
			.await?;
		let key = Es256Key::from_secret(key.expose())?;
		OAuthConfidential::new(site, key.thumbprint(), &key)
			.xsome()
			.xok()
	}
}

/// The store nearest `caller`, the package store a site serves from.
async fn package_store(caller: &AsyncEntity) -> Result<BlobStore> {
	caller
		.with_state::<AncestorQuery<&BlobStore>, _>(|entity, stores| {
			stores.get(entity).cloned().map_err(|_| {
				bevyhow!(
					"no `BlobStore` above {entity} to keep the client keys in"
				)
			})
		})
		.await?
}

impl DeclaredAccount {
	/// The declared account known by `account`.
	async fn of(
		caller: &AsyncEntity,
		account: &str,
	) -> Result<DeclaredAccount> {
		let account = SmolStr::new(account);
		caller
			.world()
			.with_state::<AtprotoAccountQuery, _>(move |accounts| {
				let (entity, declared, _) = accounts.by_handle(&account)?;
				DeclaredAccount::new(&accounts, entity, declared).xok()
			})
			.await
	}

	/// The one confidential client the entry declares: every account
	/// naming a `client` must name the same one, since a site serves one.
	async fn confidential(caller: &AsyncEntity) -> Result<DeclaredAccount> {
		caller
			.world()
			.with_state::<AtprotoAccountQuery, _>(move |accounts| {
				let mut clients = accounts
					.iter()
					.filter(|(_, account, _)| account.client().is_some());
				let Some((entity, first, _)) = clients.next() else {
					bevybail!(
						"no `<AtprotoAccount/>` declares a confidential `client`"
					);
				};
				if clients.any(|(_, other, _)| {
					other.client() != first.client()
						|| other.client_key() != first.client_key()
				}) {
					bevybail!(
						"several `<AtprotoAccount/>`s declare different \
						 confidential clients: a site serves one"
					);
				}
				DeclaredAccount::new(&accounts, entity, first).xok()
			})
			.await
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;

	const CLIENT_KEY: &str = "BEET_TEST_ATPROTO_CLIENT_KEY";

	/// Call `verb` under `root` for the account `a.example.com`.
	async fn call(
		world: &mut World,
		root: Entity,
		verb: impl Bundle,
	) -> Result<String> {
		world
			.spawn((verb, ChildOf(root)))
			.run_async_then(async |entity| {
				entity
					.call::<Request, Response>(
						Request::get("/")
							.with_capture("account", "a.example.com"),
					)
					.await
			})
			.await?
			.unwrap_str()
			.await
			.xok()
	}

	/// Each template mounts its routes.
	#[beet_core::test]
	fn mounts_the_routes() {
		let mut world = World::new();
		let verbs = world.spawn_template(AtprotoRoutes).unwrap().id();
		let site = world.spawn_template(AtprotoClientRoutes).unwrap().id();
		world.flush();
		world
			.entity(verbs)
			.get::<Children>()
			.unwrap()
			.len()
			.xpect_eq(
				match cfg!(all(feature = "server", not(target_arch = "wasm32")))
				{
					true => 2,
					false => 1,
				},
			);
		world
			.entity(site)
			.get::<Children>()
			.unwrap()
			.len()
			.xpect_eq(2);
		world
			.with_state::<Query<&PathPartial, With<ReleaseRoute>>, _>(
				|routes| routes.iter().cloned().collect::<Vec<_>>(),
			)
			.xpect_eq(vec![PathPartial::new(OAuthConfidential::METADATA_PATH)]);
	}

	/// `client-key` mints the key into the account's store and writes its
	/// public half to the package store, which the metadata names with no
	/// secret to read; a second run keeps the key.
	#[beet_core::test]
	async fn serves_the_public_key_alone() {
		let mut world =
			(AsyncPlugin, BootstrapPlugin, AtprotoPlugin).into_world();
		world.resource_mut::<RuntimeConfig>().title = "Almanac".into();
		let package = BlobStore::temp();
		let secrets = SecretStore::new(MemorySecretStore::default());
		let root = world
			.spawn((package.clone(), PackageStore, secrets.clone(), children![
				(
					AtprotoAccount::default()
						.with_client("https://a.example.com")
						.with_client_key(CLIENT_KEY),
					AtprotoIdentity::new(
						"a.example.com",
						Did::parse(EmulatorPds::TEST_DID).unwrap(),
					),
				)
			]))
			.id();
		world.flush();
		call(&mut world, root, AtprotoClientKey)
			.await
			.unwrap()
			.xpect_contains("minted");
		let key = Es256Key::from_secret(
			&secrets
				.get(&SecretRef::new(CLIENT_KEY))
				.await
				.unwrap()
				.unwrap()
				.expose(),
		)
		.unwrap();
		// the site holds no secret
		secrets.delete(&[SecretRef::new(CLIENT_KEY)]).await.unwrap();
		let metadata =
			call(&mut world, root, AtprotoClientMetadata).await.unwrap();
		metadata
			.as_str()
			.xnot()
			.xpect_contains(key.secret().as_str());
		let metadata = Value::parse_json(&metadata).unwrap();
		metadata["client_name"]
			.as_str()
			.unwrap()
			.xpect_eq("Almanac");
		metadata["client_id"]
			.as_str()
			.unwrap()
			.xpect_eq("https://a.example.com/oauth/client-metadata.json");
		metadata["jwks"]["keys"][0]["kid"]
			.as_str()
			.unwrap()
			.xpect_eq(key.thumbprint().as_str());
		// a kept key is never replaced
		secrets
			.create(
				&SecretRef::new(CLIENT_KEY),
				&key.secret(),
				None,
				SecretRoll::Remint,
			)
			.await
			.unwrap();
		call(&mut world, root, AtprotoClientKey)
			.await
			.unwrap()
			.xpect_contains("already holds");
		secrets
			.get(&SecretRef::new(CLIENT_KEY))
			.await
			.unwrap()
			.unwrap()
			.expose()
			.xpect_eq(key.secret().to_string());
	}
}
