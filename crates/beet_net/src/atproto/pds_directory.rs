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

	/// The package `name` of the repo `pds` where it is now, each move its
	/// accounts recorded since followed ([`MovedRecord`]) to the same scope
	/// of the next, a public repo to a public repo and a space to a space.
	///
	/// ## Errors
	/// Errors when a repo does not read, when the package went to an account
	/// this reader cannot reach or a space it holds no credential for, and
	/// when two accounts each say it is at the other.
	pub async fn follow(
		&self,
		pds: Pds,
		name: PackageName,
	) -> Result<FollowedPackage> {
		let mut found = FollowedPackage {
			pds,
			name,
			moved_from: Vec::new(),
		};
		loop {
			let here = found.address()?;
			let Some(moved) = found
				.pds
				.get::<MovedRecord>(&MovedRecord::rkey(&found.name))
				.await?
			else {
				return found.xok();
			};
			let there = moved.value.package;
			if there == here {
				return found.xok();
			}
			if found.moved_from.contains(&there)
				|| found.moved_from.len() == MovedRecord::MAX_FOLLOWED
			{
				bevybail!(
					"`{here}` moved to `{there}`, and following it from \
					 `{}` arrives nowhere",
					found.moved_from.first().unwrap_or(&here)
				);
			}
			let parts = there.parts();
			let (Some(account), Some(name)) = (parts.account, parts.name)
			else {
				bevybail!("`{here}` moved to `{there}`, which is no package");
			};
			let did = Did::parse(&account)?;
			let pds = match found.pds.scope() {
				RepoScope::Public => self.public_of(&found.pds, &did)?,
				RepoScope::Space { .. } => {
					let space = SpaceRef::package(did.clone(), name.as_str())?;
					self.repo(
						&found.pds,
						&did,
						&RepoScope::space(space, did.clone()),
					)?
					.ok_or_else(|| {
						bevyhow!(
							"`{here}` moved to `{there}`, whose space this \
							 reader holds no credential for"
						)
					})?
				}
			};
			found.moved_from.push(here);
			found.pds = pds;
			found.name = name;
		}
	}
}

/// A package where it is now, what [`PdsDirectory::follow`] answers.
#[derive(Debug, Clone)]
pub struct FollowedPackage {
	/// The repo it is read from.
	pub pds: Pds,
	/// Its name there.
	pub name: PackageName,
	/// Where it was before, by account and name, the address followed first,
	/// none where it never moved.
	pub moved_from: Vec<PackageAddress>,
}

impl FollowedPackage {
	/// Where it is, by account and name.
	///
	/// ## Errors
	/// Errors where its account and name form no address.
	pub fn address(&self) -> Result<PackageAddress> {
		PackageAddress::parse(&format!("@{}/{}", self.pds.did(), self.name))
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

	/// A package followed across two moves, one that came back read where it
	/// is, and two accounts naming each other refused.
	#[beet_core::test]
	async fn follows_a_moved_package() {
		let [first, second, third] = ["a", "b", "c"]
			.map(|letter| account(&format!("did:plc:{}", letter.repeat(24))));
		let directory = [&first, &second, &third].into_iter().fold(
			PdsDirectory::default(),
			|directory, pds| {
				directory.with_account(pds.did().as_str(), pds.clone())
			},
		);
		let name = |name: &str| PackageName::parse(name).unwrap();
		let moves = async |from: &Pds, was: &str, to: &Pds, is: &str| {
			let to = PackageAddress::parse(&format!("@{}/{is}", to.did()));
			from.put(&Rkeyed::new(
				MovedRecord::rkey(&name(was)),
				MovedRecord::new(to.unwrap()).unwrap(),
			))
			.await
			.unwrap();
		};
		let follow = async || {
			directory.follow(first.clone(), name("site")).await
		};
		follow().await.unwrap().moved_from.xpect_empty();
		moves(&first, "site", &second, "site").await;
		moves(&second, "site", &third, "garden").await;
		let found = follow().await.unwrap();
		found.pds.did().clone().xpect_eq(third.did().clone());
		found.name.clone().xpect_eq(name("garden"));
		found
			.moved_from
			.iter()
			.map(|address| address.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				format!("@{}/site", first.did()),
				format!("@{}/site", second.did()),
			]);
		// back where it began, which is no loop once that account says so
		moves(&third, "garden", &first, "site").await;
		follow()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("arrives nowhere");
		moves(&first, "site", &first, "site").await;
		follow().await.unwrap().moved_from.xpect_empty();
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
