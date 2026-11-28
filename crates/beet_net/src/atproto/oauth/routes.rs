//! `atproto`: the sign in verbs, and the two routes a confidential client's
//! site serves.
use crate::prelude::*;
use beet_core::prelude::*;

/// The atproto OAuth verbs, authored under `<Route path="atproto">` beside
/// the entry's declared accounts, and the two routes a confidential client's
/// site serves beside its pages:
///
/// ```bsx
/// <Route path="atproto"><AtprotoLogin/><AtprotoClientKey/></Route>
/// <!-- on the site a confidential client names -->
/// <AtprotoClientMetadata/><AtprotoCallback/>
/// ```
///
/// ```sh
/// beet atproto/login beetmania.beet.org      # sign in, keep the session
/// beet atproto/client-key beetmania.beet.org # mint a confidential client's key
/// ```
///
/// `login` signs the declared account in through its client (public unless
/// the account names a `client`) and writes the session to the account's
/// `secret` through its store; a store that only reads (the launch's
/// environment) has it answered instead, to seal with
/// `beet secrets/set <secret> --role=env_var`. A confidential client's key
/// is minted once with `client-key`, the site deployed, then `login` run
/// once.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[action(route = "login/:account")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoLogin(cx: ActionContext<Request>) -> Result<Response> {
	let account = account_param(&cx.input)?;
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
	};
	let session = login.login(cx.caller.world()).await?.to_secret()?;
	match declared
		.store
		.overwrite(
			&SecretRef::new(secret.clone()),
			&session,
			Some("atproto OAuth session, rotated on refresh"),
			Some(SecretRoll::manual("beet atproto/login")),
		)
		.await
	{
		Ok(()) => Response::ok_text(format!(
			"signed in {account}, the session kept in {}",
			declared.store.describe()
		))
		.xok(),
		Err(err) => {
			warn!(
				"{} would not keep the session ({err}), so it is printed: \
				 seal it with `beet secrets/set {secret} --role=env_var`",
				declared.store.describe()
			);
			Response::ok_text(session).xok()
		}
	}
}

/// Mint the declared account's confidential client key, kept in its
/// `client_key` secret or printed where the store only reads. A key already
/// kept is left alone: rotating it ends every session it signed.
#[action(route = "client-key/:account")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoClientKey(cx: ActionContext<Request>) -> Result<Response> {
	let account = account_param(&cx.input)?;
	let declared = DeclaredAccount::of(&cx.caller, &account).await?;
	let Some(client_key) = declared.client_key.clone() else {
		bevybail!(
			"`{account}` names no `client_key`: a confidential client names \
			 the secret its key is kept in"
		);
	};
	let secret = SecretRef::new(client_key.clone());
	if declared.store.get(&secret).await?.is_some() {
		return Response::ok_text(format!(
			"{client_key} already holds a key in {}",
			declared.store.describe()
		))
		.xok();
	}
	let key = Es256Key::generate()?.secret();
	match declared
		.store
		.create(
			&secret,
			&key,
			Some("atproto OAuth confidential client key"),
			SecretRoll::manual(
				"beet atproto/client-key, then redeploy and sign in again",
			),
		)
		.await
	{
		Ok(()) => Response::ok_text(format!(
			"minted {client_key} in {}",
			declared.store.describe()
		))
		.xok(),
		Err(err) => {
			warn!(
				"{} would not keep the key ({err}), so it is printed: seal it \
				 with `beet secrets/set {client_key} --role=env_var`",
				declared.store.describe()
			);
			Response::ok_text(key.to_string()).xok()
		}
	}
}

/// The client metadata document a confidential client's site serves at
/// `/oauth/client-metadata.json`, built from the declared account naming
/// this site as its `client`, its key read from the `client_key` secret.
#[action(route = "oauth/client-metadata.json")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AtprotoClientMetadata(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let declared = DeclaredAccount::confidential(&cx.caller).await?;
	let client = declared.client().await?.ok_or_else(|| {
		bevyhow!("no `<AtprotoAccount/>` declares a confidential `client`")
	})?;
	Response::ok_text(
		client
			.metadata(&declared.display_name, AtprotoOAuth::SCOPE)?
			.to_json_string(),
	)
	.with_content_type(MediaType::Json)
	.xok()
}

/// The page a confidential client's consent redirects to: it asks the
/// person to paste the address back into the terminal that signed in.
#[action(route = "oauth/callback")]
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
	display_name: SmolStr,
	/// The session's secret, read by the login a native server build has.
	#[cfg_attr(
		not(all(feature = "server", not(target_arch = "wasm32"))),
		expect(dead_code)
	)]
	secret: Option<SmolStr>,
	site: Option<SmolStr>,
	client_key: Option<SmolStr>,
	store: SecretStore,
}

impl DeclaredAccount {
	fn new(account: &AtprotoAccount, store: SecretStore) -> Self {
		Self {
			display_name: account.display_name().clone(),
			secret: account.secret().clone(),
			site: account.client().clone(),
			client_key: account.client_key().clone(),
			store,
		}
	}

	/// The confidential client the account declares, its key read from its
	/// `client_key` secret; `None` for a public client's logins.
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
		let key = Es256Key::from_secret(&key)?;
		OAuthConfidential::new(site, key.thumbprint(), &key)
			.xsome()
			.xok()
	}
}

/// The account a verb names, ie `atproto/login beetmania.beet.org`.
fn account_param(request: &Request) -> Result<SmolStr> {
	request
		.get_param("account")
		.map(str::trim)
		.filter(|account| !account.is_empty())
		.map(SmolStr::new)
		.ok_or_else(|| {
			bevyhow!(
				"an account is required, ie `atproto/login beetmania.beet.org`"
			)
		})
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
				let (entity, declared) = accounts.by_handle(&account)?;
				DeclaredAccount::new(declared, accounts.store(entity)).xok()
			})
			.await
	}

	/// The one confidential client the entry declares.
	async fn confidential(caller: &AsyncEntity) -> Result<DeclaredAccount> {
		caller
			.world()
			.with_state::<AtprotoAccountQuery, _>(move |accounts| {
				let mut clients = accounts
					.iter()
					.filter(|(_, account)| account.client().is_some());
				match (clients.next(), clients.next()) {
					(Some((entity, account)), None) => {
						DeclaredAccount::new(account, accounts.store(entity))
							.xok()
					}
					(Some((_, first)), Some((_, second)))
						if first.client() == second.client()
							&& first.client_key() == second.client_key() =>
					{
						let (entity, account) = accounts
							.iter()
							.find(|(_, account)| account.client().is_some())
							.expect("matched above");
						DeclaredAccount::new(account, accounts.store(entity))
							.xok()
					}
					(Some(_), Some(_)) => bevybail!(
						"several `<AtprotoAccount/>`s declare different \
						 confidential clients: a site serves one"
					),
					(None, _) => bevybail!(
						"no `<AtprotoAccount/>` declares a confidential `client`"
					),
				}
			})
			.await
	}
}
