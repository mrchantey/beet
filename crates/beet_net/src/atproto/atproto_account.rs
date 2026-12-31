//! `<AtprotoAccount/>`: an account declared once and named from anywhere.
#[cfg(feature = "atproto")]
use crate::prelude::*;
use beet_core::prelude::*;

/// How this package signs in as an account whose repo it reads or writes,
/// the account named by its actor document:
///
/// ```html
/// <AtprotoAccount bx:ref="beetmania" actor="actors/beetmania.md"
/// 	secret="BEETMANIA_BEET_ORG_OAUTH"/>
/// ```
///
/// Who the account is, its handle and did, is an [`AtprotoIdentity`], which
/// the actor document's frontmatter holds and the package's listing carries,
/// so it lands beside this as the entry does and no scene is fetched for it.
/// An entry with no document to name spreads its own, one or the other:
///
/// ```html
/// <AtprotoAccount secret="BEETMANIA_BEET_ORG_OAUTH"
/// 	{AtprotoIdentity{handle:"beetmania.beet.org", did:"did:plc:7bxw2ljdoqcny4rio7oiqsru"}}/>
/// ```
///
/// Plain data registered in every build, so a document declaring accounts
/// loads whole anywhere: the served site and the deploy verbs both read them.
/// Under the `atproto` feature the account's [`Pds`] lands with its identity,
/// an `XrpcPds` whose PDS is resolved from the did on first use, so
/// declaring an account costs nothing until something reads its repo.
///
/// A person's session lives in this machine's per-user store, outside every
/// checkout, since its refresh token is single use:
///
/// ```html
/// <AtprotoAccount actor="actors/beetmania.md"
/// 	secret="BEETMANIA_BEET_ORG_OAUTH" session_store="User"/>
/// ```
///
/// `secret` names the secret holding the account's atproto OAuth session
/// (`AtprotoSession`), whose `kind` is the credential it holds:
/// `oauth_public`, a person's login, or `oauth_confidential`, an unattended
/// deploy's. `session_store` picks the [`SessionStore`] it is read through,
/// and each rotated session is written back through the same store. Without
/// one the public repo reads and every write, and every space read, refuses.
///
/// `client` makes the account's logins a confidential client's: the https
/// origin of the site serving its metadata (`<AtprotoClientRoutes/>`), whose
/// private key `client_key` names, read the same way. Accounts sharing a
/// site share its client.
///
/// `beet atproto/login <handle>` (`AtprotoRoutes`) signs in and keeps the
/// session.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Get, SetWith, Component, Reflect,
)]
// the actor is read off the package's listing, never fetched with the entry
#[reflect(Component, Default, LazyReferences)]
pub struct AtprotoAccount {
	/// The actor document saying who the account is, `None` where its
	/// [`AtprotoIdentity`] is spread beside this. One or the other, which
	/// the compile of a package holds each of its documents to.
	#[set_with(unwrap_option)]
	actor: Option<DocPath>,
	/// The secret holding the account's atproto OAuth session.
	#[set_with(unwrap_option, into)]
	secret: Option<SmolStr>,
	/// The store the session is read from and rotated into.
	session_store: SessionStore,
	/// The https origin of the site serving the account's confidential
	/// client, `None` for a public client's logins.
	#[set_with(unwrap_option, into)]
	client: Option<SmolStr>,
	/// The secret holding the confidential client's private key.
	#[set_with(unwrap_option, into)]
	client_key: Option<SmolStr>,
	/// Repost every announcement this account contributed to.
	auto_repost: bool,
}

/// Where an [`AtprotoAccount`]'s session is read and rotated, chosen where
/// its secret is declared.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum SessionStore {
	/// The nearest ancestor [`SecretStore`], else the launch's environment
	/// (a `secrets.toml` record with `role = "env_var"`, each rotation
	/// rolled into the record it was loaded from): a deployed stack's
	/// parameter, a test's memory store.
	#[default]
	Nearest,
	/// This machine's per-user store (`UserSecretStore`), outside every
	/// checkout, so each machine signs in once and no worktree holds a
	/// spent copy, or this browser's (`BrowserSecretStore`); the nearest
	/// store in a build with neither, ie a Worker's.
	User,
}

/// The declared accounts, by what other declarations know them by.
#[derive(SystemParam)]
pub struct AtprotoAccountQuery<'w, 's> {
	accounts: Query<
		'w,
		's,
		(Entity, &'static AtprotoAccount, &'static AtprotoIdentity),
	>,
	/// Those no identity landed on, for the error that would list them.
	unlanded: Query<'w, 's, &'static AtprotoAccount, Without<AtprotoIdentity>>,
	stores: AncestorQuery<'w, 's, &'static SecretStore>,
}

impl AtprotoAccountQuery<'_, '_> {
	/// The one account known by `handle` or `did`, an error listing the
	/// declared handles otherwise, and each actor whose document gave its
	/// account none.
	pub fn by_handle(
		&self,
		account: &str,
	) -> Result<(Entity, &AtprotoAccount, &AtprotoIdentity)> {
		self.accounts
			.iter()
			.find(|(_, _, identity)| {
				identity.handle == account || identity.did.as_str() == account
			})
			.ok_or_else(|| {
				let unlanded = self
					.unlanded
					.iter()
					.filter_map(|account| account.actor().as_ref())
					.map(|actor| {
						format!(", and the actor `{actor}` gave its none")
					})
					.collect::<String>();
				bevyhow!(
					"no `<AtprotoAccount/>` is `{account}`, the declared \
					 handles are: {}{unlanded}",
					self.accounts
						.iter()
						.map(|(_, _, identity)| identity.handle.as_str())
						.collect::<Vec<_>>()
						.join(", ")
				)
			})
	}

	/// The one account that signs in, ie names a `secret`, where a command
	/// is given none, `described` what the account is for.
	///
	/// ## Errors
	/// Errors where none or several do, listing them.
	pub fn only_signed_in(
		&self,
		described: &str,
	) -> Result<(Entity, &AtprotoAccount, &AtprotoIdentity)> {
		let signed_in = self
			.accounts
			.iter()
			.filter(|(_, account, _)| account.secret().is_some())
			.collect::<Vec<_>>();
		match signed_in.as_slice() {
			[only] => (*only).xok(),
			[] => bevybail!(
				"{described} is no declared account: an `<AtprotoAccount/>` \
				 naming a `secret` is, signed in by `beet atproto/login`"
			),
			several => bevybail!(
				"{described} could be any of {}: name one",
				several
					.iter()
					.map(|(_, _, identity)| identity.handle.as_str())
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// Every declared account.
	pub fn iter(
		&self,
	) -> impl Iterator<Item = (Entity, &AtprotoAccount, &AtprotoIdentity)> {
		self.accounts.iter()
	}

	/// The store `entity`'s secrets are read through: the nearest ancestor
	/// [`SecretStore`], else the launch's environment.
	pub fn store(&self, entity: Entity) -> SecretStore {
		self.stores
			.get(entity)
			.cloned()
			.unwrap_or_else(|_| SecretStore::new(EnvSecretStore))
	}

	/// The store an account declared on `entity` keeps its session in, where
	/// it chose `store`.
	pub fn session_store(
		&self,
		entity: Entity,
		store: &SessionStore,
	) -> SecretStore {
		match store {
			SessionStore::Nearest => self.store(entity),
			SessionStore::User => {
				cfg_if! {
					if #[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))] {
						SecretStore::new(crate::prelude::UserSecretStore::default())
					} else if #[cfg(all(feature = "json", feature = "std", target_arch = "wasm32"))] {
						match js_runtime::environment().is_browser() {
							true => SecretStore::new(crate::prelude::BrowserSecretStore::default()),
							false => self.store(entity),
						}
					} else {
						self.store(entity)
					}
				}
			}
		}
	}
}

/// Observer: land the [`Pds`] of a declared account on its entity once both
/// its [`AtprotoIdentity`] and how it signs in are there, writing through its
/// session where it names one.
#[cfg(feature = "atproto")]
pub(super) fn attach_account(
	ev: On<Insert<(AtprotoAccount, AtprotoIdentity)>>,
	accounts: AtprotoAccountQuery,
	resolver: Option<Res<DidResolver>>,
	mut commands: Commands,
) {
	let Ok((_, account, identity)) = accounts.accounts.get(ev.entity) else {
		// an account whose actor is still to land, or an actor document's own:
		// one whose actor never does is an error to whatever asks for its
		// PDS ([`PdsQuery`]), and one naming nobody is refused as its package
		// compiles
		return;
	};
	let auth = account.secret().as_ref().map(|secret| {
		AtprotoOAuth::new(
			identity.did.clone(),
			StoredSecret::new(
				accounts.session_store(ev.entity, account.session_store()),
				SecretRef::new(secret.clone()),
			),
		)
	});
	commands.entity(ev.entity).try_insert(Pds::new(
		XrpcPds::new(identity.did.clone())
			.with_resolver(resolver.as_deref().cloned().unwrap_or_default())
			.with_auth(auth),
	));
}
