//! [`PackageResolver`]: a dependency's address resolved to the record it
//! pins.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Resolves a [`Dependency`]'s address to the record it pins, over scoped
/// [`Pds`] handles: the account's own repos through its own handle, another
/// account's through a [`PdsDirectory`], a published bucket or a local
/// `.beet/pds/` read exactly as a hosted repo is.
///
/// What is asked for decides where it resolves (design item 107):
///
/// - `@handle` alone names the account's home package, its home record read
///   from the public repo (design item 104);
/// - a version requirement, Cargo's grammar, resolves to the newest release
///   it matches, the public repo's first and then the package's space where
///   the resolver holds a credential for it; absent, to the release `latest`
///   names, never `latest` itself, which moves. A release compiled by a
///   binary reflecting one of its types differently ([`TypeSchemas`]) is
///   passed over, so what is resolved is what this binary can read;
/// - `#branch` resolves to that branch's package record in the space, which
///   always needs a credential.
///
/// The pin is the record's [`StrongRef`] alone ([`ResolvedDependency`]), its
/// uri saying by its form whether it names a space, and every record read is
/// verified against the cid its repo answered with. A pin is kept from one
/// compile to the next ([`check`](Self::check)) and re-read every time: a
/// release whose cid no longer matches is refused naming both cids, and
/// nothing re-pins silently.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_scene::prelude::*;
/// # async_ext::block_on(async {
/// let source = BlobStore::temp();
/// source
/// 	.insert(
/// 		&fwd_path!("widgets/main.bsx"),
/// 		r#"<Package name="widgets" version="1.2.0"/>"#,
/// 	)
/// 	.await?;
/// let pds = PackageLoader::local_pds(&source);
/// let parsers = DocParsers::of(&ScenePlugin.into_world());
/// let compiled = PackageCompiler::new(parsers.clone(), pds.clone())
/// 	.compile(&source, &fwd_path!("widgets/main.bsx"))
/// 	.await?;
/// PackageReleaser::new(parsers.clone(), pds.clone()).release(&compiled.package_record).await?;
/// let pin = PackageResolver::new(parsers, pds, default())
/// 	.resolve(&PackageAddress::parse("widgets@1")?)
/// 	.await?;
/// pin.version.to_string().xpect_eq("1.2.0");
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct PackageResolver {
	/// What this binary reads, its types a release's are compared with.
	parsers: DocParsers,
	/// The resolving account's repo, any scope.
	pds: Pds,
	/// Where another account's repos are read.
	directory: PdsDirectory,
}

impl PackageResolver {
	/// A resolver for the account `pds` is a repo of, reading other accounts
	/// through `directory`, passing over a release the types of `parsers`
	/// cannot read.
	pub fn new(parsers: DocParsers, pds: Pds, directory: PdsDirectory) -> Self {
		Self {
			parsers,
			pds,
			directory,
		}
	}

	/// Where another account's repos are read.
	pub fn directory(&self) -> &PdsDirectory { &self.directory }

	/// The account `address` names, this one where it names none.
	///
	/// ## Errors
	/// Errors when its handle resolves to no account.
	pub async fn did(&self, address: &PackageAddress) -> Result<Did> {
		match address.parts().account {
			Some(account) => self.directory.did(&account).await,
			None => self.pds.did().clone().xok(),
		}
	}

	/// Resolve `address` to the record it pins, in the account a package that
	/// moved is at now ([`MovedRecord`]).
	///
	/// ## Errors
	/// Errors when its account or home record does not resolve, when a
	/// branch is asked for without a credential for the package's space,
	/// when no release matches, naming those there are, and when this binary
	/// can read none that does, naming each and the types it reflects
	/// differently.
	pub async fn resolve(
		&self,
		address: &PackageAddress,
	) -> Result<ResolvedDependency> {
		let parts = address.parts();
		let did = self.did(address).await?;
		let name = match parts.name {
			Some(name) => name,
			None => self.home(&did).await.map_err(|err| {
				bevyhow!("`{address}` names a home package: {err}")
			})?,
		};
		if let Some(branch) = parts.branch {
			let space = self.space(&did, &name)?.ok_or_else(|| {
				bevyhow!(
					"`{address}` names a branch, read from the package's \
					 space, and this account holds no credential for it"
				)
			})?;
			let FollowedPackage {
				pds: space, name, ..
			} = self.directory.follow(space, name).await?;
			let did = space.did().clone();
			return Self::pin(
				&space,
				&did,
				&name,
				&PackageVariant::Branch(branch),
			)
			.await;
		}
		let requirement = parts.requirement;
		let FollowedPackage {
			pds: public, name, ..
		} = self
			.directory
			.follow(self.directory.public_of(&self.pds, &did)?, name)
			.await?;
		let did = public.did().clone();
		let mut searched = Vec::new();
		let mut misread = Vec::new();
		for repo in [Some(public), self.space(&did, &name)?]
			.into_iter()
			.flatten()
		{
			let found =
				self.matching(&repo, &name, requirement.as_ref()).await?;
			if let Some(version) = found.version {
				return Self::pin(
					&repo,
					&did,
					&name,
					&PackageVariant::Version(version),
				)
				.await;
			}
			searched.push(found.released);
			misread.extend(found.misread);
		}
		if !misread.is_empty() {
			bevybail!(
				"`{address}` matches only what this binary cannot read: {}",
				misread.join("; ")
			);
		}
		let released = searched.concat();
		bevybail!(
			"`{address}` matches no release{}",
			match released.is_empty() {
				true => format!(
					": `{name}` has none in {did}'s public repo{}",
					match searched.len() {
						1 =>
							", and this account holds no credential for its \
						      space",
						_ => " or its space",
					}
				),
				false => format!(
					", `{name}` being released at {}",
					released
						.iter()
						.map(Version::to_string)
						.collect::<Vec<_>>()
						.join(", ")
				),
			}
		)
	}

	/// The pin `previous` of `address` re-read: kept where it is a release
	/// that still matches what `address` asks for, `None` where it must be
	/// resolved again, a branch's package record (pinned again each compile,
	/// since no repo keeps its earlier record) or a release `address` no
	/// longer asks for.
	///
	/// ## Errors
	/// Errors when the pinned release is gone, or no longer hashes to its
	/// pin, naming both cids: nothing re-pins silently.
	pub async fn check(
		&self,
		address: &PackageAddress,
		previous: &ResolvedDependency,
	) -> Result<Option<ResolvedDependency>> {
		let uri = &previous.record.uri;
		if uri.collection() != &ReleaseRecord::COLLECTION {
			return None.xok();
		}
		let parts = address.parts();
		let (name, _) =
			PackageVariant::of_record(uri.collection(), uri.rkey())?;
		let asked =
			parts.requirement.as_ref().is_none_or(|requirement| {
				requirement.matches(&previous.version)
			}) && parts.branch.is_none()
				&& self.leads_to(address, &previous.did, &name).await?;
		if !asked {
			return None.xok();
		}
		let repo = self
			.directory
			.repo(&self.pds, uri.did(), uri.scope())?
			.ok_or_else(|| {
				bevyhow!(
					"`{address}` is pinned at {uri}, and this account holds \
					 no credential for its space"
				)
			})?;
		let found = repo
			.get_record(uri.collection(), uri.rkey())
			.await?
			.ok_or_else(|| {
				bevyhow!("`{address}` is pinned at {uri}, which is gone")
			})?;
		if found.cid != previous.record.cid || found.value.cid() != found.cid {
			bevybail!(
				"`{address}` is pinned at {} but {uri} now reads {}: the \
				 release was rewritten since it was pinned, so it is refused; \
				 resolving again is an explicit act (`beet compile --update`)",
				previous.record.cid,
				found.value.cid()
			);
		}
		previous.clone().xsome().xok()
	}

	/// Whether `address` names the package `name` of `did`, where it is or was
	/// on the way to where its accounts say it went.
	async fn leads_to(
		&self,
		address: &PackageAddress,
		did: &Did,
		name: &PackageName,
	) -> Result<bool> {
		let asked_did = self.did(address).await?;
		let asked = address.parts().name;
		if &asked_did == did && asked.as_ref().is_none_or(|asked| asked == name)
		{
			return true.xok();
		}
		// a home package is its account's own to name
		let Some(asked) = asked else {
			return false.xok();
		};
		let public = self.directory.public_of(&self.pds, &asked_did)?;
		let found = self.directory.follow(public, asked).await?;
		let pinned = PackageAddress::parse(&format!("@{did}/{name}"))?;
		(found.address()? == pinned || found.moved_from.contains(&pinned)).xok()
	}

	/// Whether the release `pin` names is published: the public repo of its
	/// account holds the same record at the same rkey.
	///
	/// ## Errors
	/// Errors when the public repo does not read.
	pub async fn is_published(&self, pin: &ResolvedDependency) -> Result<bool> {
		let uri = &pin.record.uri;
		self.directory
			.public_of(&self.pds, uri.did())?
			.get_record(uri.collection(), uri.rkey())
			.await?
			.is_some_and(|found| found.cid == pin.record.cid)
			.xok()
	}

	/// The package the home record of `did` names.
	async fn home(&self, did: &Did) -> Result<PackageName> {
		self.directory
			.public_of(&self.pds, did)?
			.home_package()
			.await?
			.ok_or_else(|| {
				bevyhow!("{did} has no home record, so names no package")
			})
	}

	/// `did`'s space of the package `name`, `None` without a credential.
	fn space(&self, did: &Did, name: &PackageName) -> Result<Option<Pds>> {
		let space = SpaceRef::package(did.clone(), name.as_str())?;
		self.directory.repo(
			&self.pds,
			did,
			&RepoScope::space(space, did.clone()),
		)
	}

	/// The newest release of `name` in `repo` that `requirement` matches, or
	/// from the one `latest` names down where there is none, and that this
	/// binary can read.
	async fn matching(
		&self,
		repo: &Pds,
		name: &PackageName,
		requirement: Option<&VersionReq>,
	) -> Result<MatchedRelease> {
		let prefix = format!("{name}:");
		let mut released = repo
			.list_records(&ReleaseRecord::COLLECTION)
			.await?
			.into_iter()
			.filter_map(|entry| {
				entry
					.uri
					.rkey()
					.as_str()
					.strip_prefix(prefix.as_str())
					.and_then(|version| Version::parse(version).ok())
					.map(|version| (version, entry))
			})
			.collect::<Vec<_>>();
		released.sort_by(|(a, _), (b, _)| a.cmp(b));
		// the version `latest` names, never `latest`, which moves
		let latest = match requirement {
			Some(_) => None,
			None => repo
				.get::<ReleaseRecord>(&PackageVariant::Latest.rkey(name))
				.await?
				.map(|latest| latest.value.body().get::<Package>())
				.transpose()?
				.map(|package| package.version),
		};
		let matches = |version: &Version| match (requirement, &latest) {
			(Some(requirement), _) => requirement.matches(version),
			(None, Some(latest)) => {
				version == latest
					|| (version < latest && !version.is_prerelease())
			}
			(None, None) => false,
		};

		let mut found = MatchedRelease::default();
		for (version, entry) in released
			.iter()
			.rev()
			.filter(|(version, _)| matches(version))
		{
			match self.misreads(entry)? {
				Some(why) => {
					found.misread.push(format!("`{name}@{version}` {why}"))
				}
				None => {
					found.version = Some(version.clone());
					break;
				}
			}
		}
		found.released =
			released.into_iter().map(|(version, _)| version).collect();
		found.xok()
	}

	/// Why this binary cannot read the release `entry`, each type it
	/// reflects differently named, `None` where it can.
	fn misreads(&self, entry: &RecordEntry) -> Result<Option<String>> {
		let schemas = match EntityBodyRecord::try_from(entry.value.clone())
			.and_then(|body| body.try_get::<TypeSchemas>())
		{
			Ok(schemas) => schemas.unwrap_or_default(),
			Err(err) => return format!("does not read: {err}").xsome().xok(),
		};
		let misread = schemas
			.misread_by(&self.parsers.types().read(), self.parsers.def_ids())?;
		(!misread.is_empty())
			.then(|| {
				format!(
					"holds {}, reflected differently here",
					misread
						.iter()
						.map(|def| format!("`{def}`"))
						.collect::<Vec<_>>()
						.join(", ")
				)
			})
			.xok()
	}

	/// The record of `name` at `variant` in `repo`, read and verified, as a
	/// pin.
	async fn pin(
		repo: &Pds,
		did: &Did,
		name: &PackageName,
		variant: &PackageVariant,
	) -> Result<ResolvedDependency> {
		let package =
			PackageLoader::new(repo.clone()).read(name, variant).await?;
		ResolvedDependency {
			did: did.clone(),
			version: package.package().version.clone(),
			record: package.record().clone(),
		}
		.xok()
	}
}

/// What one repo holds of a package for a requirement.
#[derive(Default)]
struct MatchedRelease {
	/// The newest matching release this binary reads.
	version: Option<Version>,
	/// Each newer matching release it does not, and why.
	misread: Vec<String>,
	/// Every version released there.
	released: Vec<Version>,
}

/// Fixture accounts, each with its own source directory and its own PDS
/// under its own did, publishing packages the others depend on.
#[cfg(all(test, feature = "bsx"))]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// One account: its sources and its repos, laid out in `store`.
	#[derive(Clone)]
	pub(crate) struct Account {
		pub handle: &'static str,
		pub source: BlobStore,
		pub store: BlobStore,
		pub pds: Pds,
	}

	impl Account {
		fn new(handle: &'static str, did: &str) -> Self {
			let store = BlobStore::temp();
			Self {
				handle,
				source: BlobStore::temp(),
				pds: Pds::new(EmulatorPds::new(
					Did::parse(did).unwrap(),
					store.clone(),
				)),
				store,
			}
		}

		pub fn alice() -> Self {
			Self::new("alice.test", "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa")
		}

		pub fn bob() -> Self {
			Self::new("bob.test", "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb")
		}

		/// Write `files` into the account's sources, replacing any there.
		pub async fn write(&self, files: &[(&str, &str)]) -> &Self {
			for (path, text) in files {
				self.source
					.insert(&FwdPath::new(path).unwrap(), text.to_string())
					.await
					.unwrap();
			}
			self
		}

		/// Remove the file at `path` from the account's sources.
		pub async fn remove(&self, path: &str) -> &Self {
			self.source
				.remove(&FwdPath::new(path).unwrap())
				.await
				.unwrap();
			self
		}

		/// A compiler of this account's sources into its own repos, reading
		/// the others through `directory`.
		pub fn compiler(&self, directory: &PdsDirectory) -> PackageCompiler {
			let world = ScenePlugin.into_world();
			world
				.resource::<AppTypeRegistry>()
				.write()
				.register::<RequireCfg>();
			PackageCompiler::new(DocParsers::of(&world), self.pds.clone())
				.with_directory(directory.clone())
		}

		/// Compile the package entered at `entry`.
		pub async fn compile(
			&self,
			entry: &str,
			directory: &PdsDirectory,
		) -> Result<CompileReport> {
			self.compiler(directory)
				.compile(&self.source, &FwdPath::new(entry)?)
				.await
		}

		/// Compile then release the package entered at `entry`.
		pub async fn release(
			&self,
			entry: &str,
			directory: &PdsDirectory,
		) -> Result<ReleaseReport> {
			let compiled = self.compile(entry, directory).await?;
			PackageReleaser::new(default(), self.pds.clone())
				.with_directory(directory.clone())
				.release(&compiled.package_record)
				.await
		}

		/// Compile, release then publish the package entered at `entry`,
		/// its home where `as_home`.
		pub async fn publish(
			&self,
			entry: &str,
			directory: &PdsDirectory,
			as_home: bool,
		) -> Result<ReleaseReport> {
			let released = self.release(entry, directory).await?;
			PackageReleaser::new(default(), self.pds.clone())
				.with_directory(directory.clone())
				.publish(&released.record, as_home)
				.await
		}

		/// The space of this account's package `name`.
		pub fn space(&self, name: &str) -> SpaceRef {
			SpaceRef::package(self.pds.did().clone(), name).unwrap()
		}

		/// The package record of `name`'s `main`, as compiled.
		pub async fn package_record(&self, name: &str) -> PackageRecord {
			self.pds
				.package_space(name)
				.unwrap()
				.get::<PackageRecord>(
					&Rkey::parse(&format!("{name}:main")).unwrap(),
				)
				.await
				.unwrap()
				.unwrap()
				.value
		}

		/// Every file of `name`'s `main`, as compiled.
		pub async fn files(&self, name: &str) -> FileIndex {
			FolderStore::new(self.pds.package_space(name).unwrap())
				.files_of(self.package_record(name).await.body())
				.await
				.unwrap()
		}
	}

	/// A directory knowing every account of `accounts`.
	pub(crate) fn directory(accounts: &[&Account]) -> PdsDirectory {
		accounts
			.iter()
			.fold(PdsDirectory::default(), |directory, account| {
				directory.with_account(account.handle, account.pds.clone())
			})
	}

	/// Bob's `widgets` at `version`: its card exported from `ui/`, a badge
	/// its card uses and an internal document it does not export.
	pub(crate) fn widgets(version: &str) -> Vec<(String, String)> {
		vec![
			(
				"widgets/main.bsx".into(),
				format!(
					r#"<Package name="widgets" version="{version}">
	<Export path="ui/Card.bsx"/>
</Package>"#
				),
			),
			(
				"widgets/ui/Card.bsx".into(),
				format!(
					r#"<StringField name="title" required/>
<section>{{$prop:title}} v{version}<Instance document="ui/Badge.bsx"/><slot/></section>"#
				),
			),
			("widgets/ui/Badge.bsx".into(), "<b>badge</b>".into()),
			("widgets/ui/Note.bsx".into(), "<i>widgets note</i>".into()),
			("widgets/ui/Internal.bsx".into(), "<p>internal</p>".into()),
		]
	}

	/// Write Bob's `widgets` at `version` and publish it.
	pub(crate) async fn publish_widgets(bob: &Account, version: &str) {
		let files = widgets(version);
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		bob.write(&files)
			.await
			.publish("widgets/main.bsx", &directory(&[bob]), false)
			.await
			.unwrap();
	}

	/// Alice's `todos`, declaring `dependencies` under its package, its body
	/// `body`.
	pub(crate) fn todos(dependencies: &str, body: &str) -> String {
		format!(
			r#"<Package name="todos" version="1.0.0">{dependencies}</Package>
{body}"#
		)
	}

	/// What `address` resolves to for `account` reading through
	/// `directory`.
	async fn resolve(
		account: &Account,
		directory: &PdsDirectory,
		address: &str,
	) -> Result<ResolvedDependency> {
		PackageResolver::new(default(), account.pds.clone(), directory.clone())
			.resolve(&PackageAddress::parse(address).unwrap())
			.await
	}

	#[beet_core::test]
	async fn resolves_a_requirement_across_versions() {
		let (alice, bob) = (Account::alice(), Account::bob());
		for version in ["1.0.0", "1.2.0", "2.0.0-beta.1", "2.0.0"] {
			publish_widgets(&bob, version).await;
		}
		let directory = directory(&[&alice, &bob]);
		let version = async |address: &str| {
			resolve(&alice, &directory, address)
				.await
				.unwrap()
				.version
				.to_string()
		};
		version("@bob.test/widgets@1").await.xpect_eq("1.2.0");
		version("@bob.test/widgets@=1.0.0").await.xpect_eq("1.0.0");
		version("@bob.test/widgets@2.0.0-beta")
			.await
			.xpect_eq("2.0.0");
		// absent, the version `latest` names, pinned by its own rkey
		let latest = resolve(&alice, &directory, "@bob.test/widgets")
			.await
			.unwrap();
		latest.version.to_string().xpect_eq("2.0.0");
		latest
			.record
			.uri
			.to_string()
			.xpect_contains("/org.beet.release/widgets:2.0.0");
		resolve(&alice, &directory, "@bob.test/widgets@3")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("matches no release")
			.xpect_contains("1.0.0, 1.2.0, 2.0.0-beta.1, 2.0.0");
	}

	/// Bob's widgets went to another account: his address resolves to the
	/// release there, what was pinned where they were stays pinned, and so
	/// does what his address pinned there.
	#[beet_core::test]
	async fn resolves_a_moved_package_where_it_is() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let garden =
			Account::new("garden.test", "did:plc:cccccccccccccccccccccccc");
		let directory = directory(&[&alice, &bob, &garden]);
		publish_widgets(&bob, "1.0.0").await;
		let address = "@bob.test/widgets@1";
		let before = resolve(&alice, &directory, address).await.unwrap();
		publish_widgets(&garden, "1.1.0").await;
		let to = format!("@{}/widgets", garden.pds.did());
		bob.pds
			.put(&Rkeyed::new(
				MovedRecord::rkey(&PackageName::parse("widgets").unwrap()),
				MovedRecord::new(PackageAddress::parse(&to).unwrap()).unwrap(),
			))
			.await
			.unwrap();
		let after = resolve(&alice, &directory, address).await.unwrap();
		after.did.clone().xpect_eq(garden.pds.did().clone());
		after.version.to_string().xpect_eq("1.1.0");
		let resolver = PackageResolver::new(
			default(),
			alice.pds.clone(),
			directory.clone(),
		);
		let address = PackageAddress::parse(address).unwrap();
		for pin in [before, after] {
			resolver
				.check(&address, &pin)
				.await
				.unwrap()
				.xpect_eq(Some(pin));
		}
	}

	/// One type as two binaries reflect it.
	mod narrow {
		use beet_core::prelude::*;
		#[derive(Debug, Default, Clone, Component, Reflect)]
		#[reflect(Component, Default)]
		pub struct Gauge {
			pub level: u8,
		}
	}
	mod wide {
		use beet_core::prelude::*;
		#[derive(Debug, Default, Clone, Component, Reflect)]
		#[reflect(Component, Default)]
		pub struct Gauge {
			pub level: u8,
			pub label: SmolStr,
		}
	}

	/// The parsers of a binary registering `T`.
	fn registering<T: bevy::reflect::GetTypeRegistration>() -> DocParsers {
		let world = ScenePlugin.into_world();
		world.resource::<AppTypeRegistry>().write().register::<T>();
		DocParsers::of(&world)
	}

	/// Bob's binary gained a field on a type his widgets hold between two
	/// releases, so Alice's, which has not, takes the one before it, and is
	/// told which type and release it cannot read where she asks for no
	/// other. A binary leaving the type out reads either.
	#[beet_core::test]
	async fn passes_over_a_release_it_cannot_read() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let directory = directory(&[&alice, &bob]);
		for (parsers, version) in [
			(registering::<narrow::Gauge>(), "1.0.0"),
			(registering::<wide::Gauge>(), "1.1.0"),
		] {
			let entry = format!(
				r#"<Package name="widgets" version="{version}"/><Gauge level=3/>"#
			);
			bob.write(&[("widgets/main.bsx", &entry)]).await;
			let compiler = PackageCompiler::new(parsers, bob.pds.clone());
			let compiled = compiler
				.compile(&bob.source, &fwd_path!("widgets/main.bsx"))
				.await
				.unwrap();
			let releaser = compiler.releaser();
			let released =
				releaser.release(&compiled.package_record).await.unwrap();
			releaser.publish(&released.record, false).await.unwrap();
		}
		let resolve = async |parsers: DocParsers, address: &str| {
			PackageResolver::new(parsers, alice.pds.clone(), directory.clone())
				.resolve(&PackageAddress::parse(address).unwrap())
				.await
				.map(|pin| pin.version.to_string())
				.map_err(|err| err.to_string())
		};
		for (parsers, version) in [
			(registering::<narrow::Gauge>(), "1.0.0"),
			(registering::<wide::Gauge>(), "1.1.0"),
			(default(), "1.1.0"),
		] {
			for address in ["@bob.test/widgets@1", "@bob.test/widgets"] {
				resolve(parsers.clone(), address)
					.await
					.unwrap()
					.xpect_eq(version);
			}
		}
		resolve(registering::<narrow::Gauge>(), "@bob.test/widgets@1.1")
			.await
			.unwrap_err()
			.xpect_contains("`widgets@1.1.0` holds `")
			.xpect_contains("gauge`, reflected differently here");
	}

	/// Bob changes his widgets and never touches their version, so a caret
	/// requirement takes his fix and never the break released after it.
	#[beet_core::test]
	async fn a_requirement_never_takes_a_break() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let directory = directory(&[&alice, &bob]);
		let entry = r#"<Package name="widgets" version="0.2.3"><Export path="Card.bsx"/></Package>"#;
		for (card, version) in [
			(
				r#"<StringField name="title"/><p>{$prop:title}</p>"#,
				"0.2.3",
			),
			(
				r#"<StringField name="title"/><b>{$prop:title}</b>"#,
				"0.2.4",
			),
			(
				r#"<StringField name="heading"/><b>{$prop:heading}</b>"#,
				"0.3.0",
			),
		] {
			bob.write(&[
				("widgets/main.bsx", entry),
				("widgets/Card.bsx", card),
			])
			.await
			.publish("widgets/main.bsx", &directory, false)
			.await
			.unwrap()
			.package
			.version
			.to_string()
			.xpect_eq(version);
		}
		let compile = async |requirement: &str| {
			alice
				.write(&[(
					"todos/main.bsx",
					&todos(
						&format!(
							r#"<Dependency package="@bob.test/widgets@{requirement}"/>"#
						),
						r#"<Instance document="widgets/Card.bsx" props={title:"Hi"}/>"#,
					),
				)])
				.await
				.compiler(&directory)
				.with_update(true)
				.compile(&alice.source, &fwd_path!("todos/main.bsx"))
				.await
		};
		compile("^0.2.3").await.unwrap();
		alice
			.package_record("todos")
			.await
			.body()
			.get::<Dependencies>()
			.unwrap()
			.0[&PackageName::parse("widgets").unwrap()]
			.resolved
			.clone()
			.unwrap()
			.version
			.to_string()
			.xpect_eq("0.2.4");
		// what it was kept from
		compile("0.3")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("title");
	}

	#[beet_core::test]
	async fn resolves_a_handle_through_its_home_record() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let directory = directory(&[&alice, &bob]);
		resolve(&alice, &directory, "@bob.test")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has no home record");
		let files = widgets("1.0.0");
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		bob.write(&files)
			.await
			.publish("widgets/main.bsx", &directory, true)
			.await
			.unwrap();
		resolve(&alice, &directory, "@bob.test")
			.await
			.unwrap()
			.record
			.uri
			.to_string()
			.xpect_contains("/org.beet.release/widgets:1.0.0");
	}

	/// A release never published is in its package's space alone, which a
	/// member reads and a stranger cannot.
	#[beet_core::test]
	async fn resolves_a_private_release_for_a_member_alone() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let files = widgets("1.0.0");
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		bob.write(&files)
			.await
			.release("widgets/main.bsx", &directory(&[&bob]))
			.await
			.unwrap();
		let stranger = directory(&[&alice, &bob]);
		resolve(&alice, &stranger, "@bob.test/widgets@1")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no credential for its space");
		let member = stranger.with_space_credential(bob.space("widgets"));
		resolve(&alice, &member, "@bob.test/widgets@1")
			.await
			.unwrap()
			.record
			.uri
			.to_string()
			.xpect_contains("org.beet.space.package");
	}

	#[beet_core::test]
	async fn refuses_an_unresolvable_address() {
		let alice = Account::alice();
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					"\n\t<Dependency package=\"@nobody.test/widgets\"/>\n",
					"<p/>",
				),
			)])
			.await
			.compile("todos/main.bsx", &directory(&[&alice]))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("main.bsx:2:2")
			.xpect_contains("`@nobody.test` resolves to no account");
	}

	/// Alice depends on Bob's published `widgets` by address and on her
	/// own `gadgets` by path: each pinned, and the entry's load set holding
	/// the card Bob exports and the badge it uses, fetched from his repo.
	#[beet_core::test]
	async fn depends_by_address_and_by_path() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		let report = alice
			.write(&[
				(
					"todos/main.bsx",
					&todos(
						r#"<Dependency package="@bob.test/widgets@1"/><Dependency path="../gadgets"/>"#,
						r#"<Instance document="widgets/Card" props={title:"hi"}/><Instance document="gadgets/Dial.bsx"/>"#,
					),
				),
				(
					"gadgets/main.bsx",
					r#"<Package name="gadgets" version="0.1.0"><Export name="." path="*"/></Package>"#,
				),
				("gadgets/Dial.bsx", "<p>dial</p>"),
			])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		report.dependencies.len().xpect_eq(1);
		let record = alice.package_record("todos").await;
		let pins = record.body().get::<Dependencies>().unwrap().0;
		let pin = |key: &str| {
			pins[&PackageName::parse(key).unwrap()]
				.resolved
				.clone()
				.unwrap()
		};
		pin("widgets").did.xpect_eq(bob.pds.did().clone());
		pin("widgets")
			.record
			.uri
			.to_string()
			.xpect_contains("/org.beet.release/widgets:1.0.0");
		pin("gadgets")
			.record
			.uri
			.to_string()
			.xpect_contains("/org.beet.package/gadgets:main");
		// main, the card, its badge, the dial
		alice
			.files("todos")
			.await
			.load_set(&fwd_path!("main.bsx"))
			.unwrap()
			.scenes
			.len()
			.xpect_eq(4);
	}

	/// What a dependency does not export is private: naming it is refused
	/// at its position, and an instance's props are checked against the exported
	/// card's schema, read from Bob's repo.
	#[beet_core::test]
	async fn hides_what_is_not_exported() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		let compile = async |body: &str| {
			alice
				.write(&[(
					"todos/main.bsx",
					&todos(
						r#"<Dependency package="@bob.test/widgets@1"/>"#,
						body,
					),
				)])
				.await
				.compile("todos/main.bsx", &directory)
				.await
				.map_err(|err| err.to_string())
		};
		compile(r#"<Instance document="widgets/ui/Internal.bsx"/>"#)
			.await
			.unwrap_err()
			.xpect_contains("main.bsx:2:1")
			.xpect_contains(
				"`widgets/ui/Internal.bsx` is private to `widgets`",
			);
		compile(r#"<Instance document="widgets/Card.bsx"/>"#)
			.await
			.unwrap_err()
			.xpect_contains("main.bsx:2:1")
			.xpect_contains("title");
		compile(
			r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
		)
		.await
		.unwrap();
	}

	/// A `.` import gives every name a dependency exports unprefixed,
	/// stored through its prefix, and one a file of the package already
	/// takes is refused.
	#[beet_core::test]
	async fn imports_a_prelude() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		let main = todos(
			r#"<Dependency package="@bob.test/widgets@1"/><Import name="." from="widgets"/>"#,
			r#"<Instance document="Card" props={title:"hi"}/>"#,
		);
		alice
			.write(&[("todos/main.bsx", &main)])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		let files = alice.files("todos").await;
		let scene = files.scene(&fwd_path!("main.bsx")).unwrap();
		alice
			.pds
			.package_space("todos")
			.unwrap()
			.get::<SceneRecord>(&scene.record.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<Imports>()
			.unwrap()
			.0
			.contains_key(&fwd_path!("widgets/Card.bsx"))
			.xpect_true();
		alice
			.write(&[("todos/Card.bsx", "<p>mine</p>")])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("main.bsx:1:82")
			.xpect_contains(
				"gives `Card.bsx` unprefixed, which is already a file of this package",
			);
	}

	/// Two dependencies answering to one prefix are refused until one takes
	/// an alias.
	#[beet_core::test]
	async fn refuses_a_collision_without_an_alias() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		let compile = async |dependencies: &str| {
			alice
				.write(&[
					("todos/main.bsx", &todos(dependencies, "<p/>")),
					(
						"widgets/main.bsx",
						r#"<Package name="widgets" version="0.1.0"/>"#,
					),
				])
				.await
				.compile("todos/main.bsx", &directory)
				.await
				.map_err(|err| err.to_string())
		};
		compile(
			r#"<Dependency package="@bob.test/widgets@1"/><Dependency path="../widgets"/>"#,
		)
		.await
		.unwrap_err()
		.xpect_contains("`widgets` names two dependencies: give one an `alias`");
		compile(
			r#"<Dependency package="@bob.test/widgets@1"/><Dependency alias="mine" path="../widgets"/>"#,
		)
		.await
		.unwrap();
	}

	/// A pinned release is re-read at every compile: rewritten in Bob's
	/// store, it is refused naming both cids, until a compile updates.
	#[beet_core::test]
	async fn refuses_a_rewritten_release() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		publish_widgets(&bob, "1.1.0").await;
		let directory = directory(&[&alice, &bob]);
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					r#"<Dependency package="@bob.test/widgets@=1.0.0"/>"#,
					"<p/>",
				),
			)])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		let pinned = alice
			.package_record("todos")
			.await
			.body()
			.get::<Dependencies>()
			.unwrap()
			.0[&PackageName::parse("widgets").unwrap()]
			.resolved
			.clone()
			.unwrap();
		// 1.1.0's body written over 1.0.0's rkey
		let public = bob.pds.public().unwrap();
		let other = public
			.get_record(
				&ReleaseRecord::COLLECTION,
				&Rkey::parse("widgets:1.1.0").unwrap(),
			)
			.await
			.unwrap()
			.unwrap();
		let rewritten = public
			.put_record(
				&ReleaseRecord::COLLECTION,
				Rkeyed::new(Rkey::parse("widgets:1.0.0").unwrap(), other.value),
			)
			.await
			.unwrap();
		alice
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("rewritten since it was pinned")
			.xpect_contains(pinned.record.cid.as_str())
			.xpect_contains(rewritten.cid.as_str());
		alice
			.compiler(&directory)
			.with_update(true)
			.compile(&alice.source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap();
	}

	/// A file moved behind an unchanged export breaks no dependent: its
	/// scenes are the same records, only the pin moving.
	#[beet_core::test]
	async fn a_file_moved_behind_its_export_breaks_no_dependent() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					r#"<Dependency package="@bob.test/widgets@1"/>"#,
					r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
				),
			)])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		let before = alice.files("todos").await;
		let card = widgets("1.1.0").remove(1).1;
		bob.remove("widgets/ui/Card.bsx")
			.await
			.write(&[
				(
					"widgets/main.bsx",
					r#"<Package name="widgets" version="1.1.0"><Export path="cards/Card.bsx"/></Package>"#,
				),
				("widgets/cards/Card.bsx", &card.replace("ui/Badge", "../ui/Badge")),
			])
			.await
			.publish("widgets/main.bsx", &directory, false)
			.await
			.unwrap();
		alice
			.compiler(&directory)
			.with_update(true)
			.compile(&alice.source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap();
		let after = alice.package_record("todos").await;
		before
			.scenes()
			.collect::<Vec<_>>()
			.xpect_eq(alice.files("todos").await.scenes().collect::<Vec<_>>());
		after.body().get::<Dependencies>().unwrap().0
			[&PackageName::parse("widgets").unwrap()]
			.resolved
			.clone()
			.unwrap()
			.version
			.to_string()
			.xpect_eq("1.1.0");
	}

	/// A `#branch` dependency compiles while developing, and a release
	/// refuses it.
	#[beet_core::test]
	async fn refuses_a_branch_dependency_at_release() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let files = widgets("1.0.0");
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		bob.write(&files)
			.await
			.compile("widgets/main.bsx", &directory(&[&bob]))
			.await
			.unwrap();
		let directory = directory(&[&alice, &bob])
			.with_space_credential(bob.space("widgets"));
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					r#"<Dependency package="@bob.test/widgets#main"/>"#,
					r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
				),
			)])
			.await;
		alice.compile("todos/main.bsx", &directory).await.unwrap();
		alice
			.release("todos/main.bsx", &directory)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"a branch, whose pin goes stale at its next compile",
			);
	}

	/// A publish refuses a dependency on a release that is not itself
	/// published, and publishes once it is.
	#[beet_core::test]
	async fn refuses_to_publish_over_an_unpublished_dependency() {
		let (alice, bob) = (Account::alice(), Account::bob());
		let files = widgets("1.0.0");
		let files = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		bob.write(&files)
			.await
			.release("widgets/main.bsx", &directory(&[&bob]))
			.await
			.unwrap();
		let directory = directory(&[&alice, &bob])
			.with_space_credential(bob.space("widgets"));
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					r#"<Dependency package="@bob.test/widgets@1"/>"#,
					"<p/>",
				),
			)])
			.await
			.publish("todos/main.bsx", &directory, false)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("which is not published: publish it first");
		bob.publish("widgets/main.bsx", &directory, false)
			.await
			.unwrap();
		alice
			.publish("todos/main.bsx", &directory, false)
			.await
			.unwrap();
	}

	/// The version of Bob's widgets `account`'s `todos` links.
	async fn pinned_version(account: &Account) -> String {
		account
			.package_record("todos")
			.await
			.body()
			.get::<Dependencies>()
			.unwrap()
			.0[&PackageName::parse("widgets").unwrap()]
			.resolved
			.clone()
			.unwrap()
			.version
			.to_string()
	}

	/// The pins are committed beside the entry, so a clone compiling into a
	/// fresh space links the release the commit linked though a newer one
	/// matches, and `--update` resolves again, rewriting them.
	#[beet_core::test]
	async fn a_clone_links_the_committed_pin() {
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					r#"<Dependency package="@bob.test/widgets@1"/>"#,
					"<p/>",
				),
			)])
			.await
			.compile("todos/main.bsx", &directory(&[&alice, &bob]))
			.await
			.unwrap();
		let pins = async |account: &Account| {
			account
				.source
				.get(&fwd_path!("todos/derived/dependencies.json"))
				.await
				.unwrap()
				.to_vec()
				.xmap(String::from_utf8)
				.unwrap()
		};
		pins(&alice).await.xpect_contains("widgets:1.0.0");

		// the same sources over a fresh repo, once Bob released again
		publish_widgets(&bob, "1.1.0").await;
		let clone = Account {
			source: alice.source.clone(),
			..Account::alice()
		};
		let directory = directory(&[&clone, &bob]);
		clone
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap()
			.package_record
			.uri
			.to_string()
			.xpect_contains("todos:main");
		pinned_version(&clone).await.xpect_eq("1.0.0");
		clone
			.compiler(&directory)
			.with_update(true)
			.compile(&clone.source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap();
		pinned_version(&clone).await.xpect_eq("1.1.0");
		pins(&clone).await.xpect_contains("widgets:1.1.0");
	}
}
