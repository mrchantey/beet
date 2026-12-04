//! [`PdsDirectory`]: where a reader finds another account's repos.
use crate::prelude::*;
use beet_core::prelude::*;

/// Where a reader finds another account's repos, as seen by one account: a
/// handle resolved to its did, a did to its public repo, and the spaces of
/// other accounts it may read. What the package resolver and a runtime opening
/// a dependency's pin read through, beside the account's own [`Pds`], which
/// reaches its own repos without asking.
///
/// Offline by default, knowing only the accounts it is given
/// ([`with_account`](Self::with_account)), an [`EmulatorPds`] each, which is
/// how a test publishes fixture packages and depends on them, and how a mirror
/// or an offline copy stands in for an account. [`network`](Self::network)
/// resolves every other account over the network (behind `atproto`): a
/// handle through DNS, a did through its document, its public repo read
/// anonymously through `XrpcPds`, and another account's space through the
/// reader's own session, whose space credential the space's host grants to a
/// member and refuses a stranger.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let other = Pds::new(EmulatorPds::new(
/// 	Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb")?,
/// 	BlobStore::temp(),
/// ));
/// let directory = PdsDirectory::default().with_account("bob.test", other.clone());
/// directory.did("bob.test").await?.xpect_eq(other.did().clone());
/// directory.public(other.did())?.did().clone().xpect_eq(other.did().clone());
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Default, Clone)]
pub struct PdsDirectory {
	/// Each known account's public repo.
	accounts: HashMap<Did, Pds>,
	/// Each known handle's did.
	handles: HashMap<SmolStr, Did>,
	/// The spaces of known accounts this reader holds a credential for, as
	/// a member holds one.
	credentials: HashSet<SpaceRef>,
	/// Resolve an account it does not know over the network.
	#[cfg(feature = "atproto")]
	network: bool,
}

impl PdsDirectory {
	/// A directory knowing every account over the network, its handles,
	/// public repos and the spaces the reader is a member of.
	#[cfg(feature = "atproto")]
	pub fn network() -> Self {
		Self {
			network: true,
			..default()
		}
	}

	/// [`network`](Self::network) where this build speaks atproto, else an
	/// offline directory: what a launch and the compile verbs read through.
	pub fn network_or_offline() -> Self {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				Self::network()
			} else {
				Self::default()
			}
		}
	}

	/// Know the account `pds` is a repo of by `handle`: a test's fixture
	/// account, a mirror, an offline copy.
	pub fn with_account(mut self, handle: &str, pds: Pds) -> Self {
		let did = pds.did().clone();
		self.handles.insert(Self::normalize(handle), did.clone());
		self.accounts.insert(did, pds);
		self
	}

	/// Hold a credential for `space`, a known account's, as a member does.
	pub fn with_space_credential(mut self, space: SpaceRef) -> Self {
		self.credentials.insert(space);
		self
	}

	/// A handle as it is compared, lowercase with no leading `@`.
	fn normalize(handle: &str) -> SmolStr {
		handle.trim_start_matches('@').to_ascii_lowercase().into()
	}

	/// The did `account` names, a did as it stands or a handle resolved.
	///
	/// ## Errors
	/// Errors when the handle resolves to no account.
	pub async fn did(&self, account: &str) -> Result<Did> {
		if account.starts_with("did:") {
			return Did::parse(account);
		}
		if let Some(did) = self.handles.get(&Self::normalize(account)) {
			return did.clone().xok();
		}
		#[cfg(feature = "atproto")]
		if self.network {
			return HandleResolver::default().resolve(account).await;
		}
		bevybail!(
			"`@{account}` resolves to no account this reader knows: an \
			 offline reader knows only the accounts it was given"
		)
	}

	/// `did`'s public repo, read anonymously.
	///
	/// ## Errors
	/// Errors when the account is unknown to an offline directory.
	pub fn public(&self, did: &Did) -> Result<Pds> {
		if let Some(pds) = self.accounts.get(did) {
			return pds.public();
		}
		#[cfg(feature = "atproto")]
		if self.network {
			return Pds::new(XrpcPds::new(did.clone())).xok();
		}
		bevybail!(
			"{did} is no account this reader knows: an offline reader knows \
			 only the accounts it was given"
		)
	}

	/// `did`'s public repo as `reader` reaches it, its own through its own
	/// handle.
	///
	/// ## Errors
	/// Errors when the account is unknown to an offline directory.
	pub fn public_of(&self, reader: &Pds, did: &Did) -> Result<Pds> {
		match did == reader.did() {
			true => reader.public(),
			false => self.public(did),
		}
	}

	/// The repo `scope` of `did`, as `reader` reaches it: the public repo
	/// anonymously, a space only with a credential for it, `None` without.
	/// The reader's own repos are its own to reach.
	///
	/// ## Errors
	/// Errors when the account is unknown to an offline directory.
	pub fn repo(
		&self,
		reader: &Pds,
		did: &Did,
		scope: &RepoScope,
	) -> Result<Option<Pds>> {
		if did == reader.did() {
			return reader.scoped(scope.clone())?.xsome().xok();
		}
		let RepoScope::Space { space, .. } = scope else {
			return self.public(did)?.xsome().xok();
		};
		if let Some(pds) = self.accounts.get(did) {
			return match self.credentials.contains(space) {
				true => pds.scoped(scope.clone())?.xsome(),
				false => None,
			}
			.xok();
		}
		// the reader's session asks the space's host for a credential, which
		// it grants a member
		#[cfg(feature = "atproto")]
		if self.network && reader.id() == XrpcPds::ID {
			return reader.scoped(scope.clone())?.xsome().xok();
		}
		self.public(did)?;
		None.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn account(did: &str) -> Pds {
		Pds::new(EmulatorPds::new(
			Did::parse(did).unwrap(),
			BlobStore::temp(),
		))
	}

	#[beet_core::test]
	async fn reads_a_space_with_a_credential_alone() {
		let reader = account("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa");
		let owner = account("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb");
		let space = SpaceRef::package(owner.did().clone(), "widgets").unwrap();
		let scope = RepoScope::space(space.clone(), owner.did().clone());
		let stranger =
			PdsDirectory::default().with_account("owner.test", owner.clone());
		stranger
			.repo(&reader, owner.did(), &scope)
			.unwrap()
			.xpect_none();
		stranger
			.clone()
			.with_space_credential(space)
			.repo(&reader, owner.did(), &scope)
			.unwrap()
			.unwrap()
			.scope()
			.clone()
			.xpect_eq(scope);
		stranger
			.repo(&reader, owner.did(), &RepoScope::Public)
			.unwrap()
			.unwrap()
			.did()
			.clone()
			.xpect_eq(owner.did().clone());
	}

	#[beet_core::test]
	async fn refuses_an_unknown_handle() {
		PdsDirectory::default()
			.did("nobody.test")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("resolves to no account");
	}
}
