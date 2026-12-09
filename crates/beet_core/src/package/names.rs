//! The validated names a package, its branches and runtimes go by, and its
//! address; its [`Version`] is beet's one semver type.
use crate::prelude::*;

/// A package's name: lowercase `a-z0-9` and dashes, starting with a letter,
/// never a dot, so it is a url segment, an rkey prefix and a space key as it
/// stands. No name is reserved.
///
/// ```
/// # use beet_core::prelude::*;
/// PackageName::parse("todo-list").unwrap();
/// PackageName::parse("Todo").unwrap_err();
/// PackageName::from_dir_name("My Site 2").as_str().xpect_eq("my-site-2");
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct PackageName(SmolStr);

impl PackageName {
	/// Parse a name, refusing any but lowercase letters, digits and dashes
	/// starting with a letter.
	pub fn parse(text: &str) -> Result<Self> {
		match Self::is_canonical(text) {
			true => Self(SmolStr::new(text)).xok(),
			false => bevybail!(
				"`{text}` is no package name: lowercase `a-z0-9` and dashes, \
				 starting with a letter"
			),
		}
	}

	/// Whether `text` is a name by these rules, so a literal can be checked
	/// as the code builds.
	pub const fn is_canonical(text: &str) -> bool {
		let bytes = text.as_bytes();
		if bytes.is_empty() || !bytes[0].is_ascii_lowercase() {
			return false;
		}
		let mut i = 0;
		while i < bytes.len() {
			let byte = bytes[i];
			if !(byte.is_ascii_lowercase()
				|| byte.is_ascii_digit()
				|| byte == b'-')
			{
				return false;
			}
			i += 1;
		}
		true
	}

	/// The name an implicit package takes from its directory: lowercased,
	/// every run of other characters a dash, `package` when nothing is left.
	pub fn from_dir_name(dir: &str) -> Self {
		let mut name = String::new();
		for char in dir.chars().map(|char| char.to_ascii_lowercase()) {
			match char.is_ascii_lowercase() || char.is_ascii_digit() {
				true => name.push(char),
				false if !name.is_empty() && !name.ends_with('-') => {
					name.push('-')
				}
				false => {}
			}
		}
		let name = name
			.trim_matches('-')
			.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
		match name.is_empty() {
			true => Self(SmolStr::new_static("package")),
			false => Self(SmolStr::new(name)),
		}
	}
}

/// A branch's name, the rules of a [`PackageName`], so it never starts with a
/// digit (a version always does), and never `latest`, the release that
/// name means: a branch and a release share the rkey form `<name>:<..>`, so
/// the two must never collide. `main` is the default.
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct BranchName(SmolStr);

impl BranchName {
	/// The branch a compile writes when the launch names none.
	pub const MAIN: Self = Self(SmolStr::new_inline("main"));

	/// Parse a name under a [`PackageName`]'s rules, refusing
	/// [`PackageVariant::LATEST`].
	pub fn parse(text: &str) -> Result<Self> {
		if text == PackageVariant::LATEST {
			bevybail!(
				"`{text}` is no branch name: `{text}` is the newest release"
			);
		}
		PackageName::parse(text)
			.map(|name| Self(name.0))
			.map_err(|_| {
				bevyhow!(
					"`{text}` is no branch name: lowercase `a-z0-9` and \
					 dashes, starting with a letter"
				)
			})
	}
}

impl Default for BranchName {
	fn default() -> Self { Self::MAIN }
}

/// A runtime's name, the rules of a [`PackageName`].
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct RuntimeName(SmolStr);

impl RuntimeName {
	/// Parse a name under a [`PackageName`]'s rules.
	pub fn parse(text: &str) -> Result<Self> {
		PackageName::parse(text).map(|name| Self(name.0))
	}

	/// A name already known to be one, ie a literal
	/// [`PackageName::is_canonical`] checked as the code builds.
	pub const fn from_canonical(text: &'static str) -> Self {
		Self(SmolStr::new_static(text))
	}
}

/// A runtime name literal, checked as the code builds:
/// `<Wasm runtime="beet-ui"/>`.
impl FromLit for RuntimeName {
	fn from_lit<L: StaticStr>() -> Self {
		const {
			assert!(
				PackageName::is_canonical(L::TEXT),
				"a runtime name literal is lowercase `a-z0-9` and dashes, starting with a letter"
			)
		};
		RuntimeName::from_canonical(L::TEXT)
	}
}

/// A package's variant: one of its branches, or one of its releases, a
/// version or `latest`, which is what a runtime, a store or an address reads
/// of a package beside its name.
///
/// Written after the name, a branch with `#` and a release with `@`, and
/// stored at one rkey form, `<name>:<variant>`, for both:
///
/// ```text
/// todos#main      the branch `main`: its branch record and the package
///                 record compiled from it, both at `todos:main`
/// todos@1.2.3     the release frozen at `1.2.3`, at `todos:1.2.3`
/// todos@latest    the newest release with no prerelease, at `todos:latest`
/// ```
///
/// The two never collide in the rkey because a version always starts with a
/// digit, a branch never does ([`BranchName`]), and no branch is named
/// `latest`.
///
/// ```
/// # use beet_core::prelude::*;
/// let name = PackageName::parse("todos").unwrap();
/// PackageVariant::Latest.rkey(&name).as_str().xpect_eq("todos:latest");
/// PackageVariant::parse("todos#dev").unwrap().1.xpect_eq(PackageVariant::Branch(
/// 	BranchName::parse("dev").unwrap(),
/// ));
/// PackageVariant::parse("todos@latest").unwrap().1.xpect_eq(PackageVariant::Latest);
/// PackageVariant::parse("todos#latest").unwrap_err();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PackageVariant {
	/// A branch, `#<branch>`: its branch record, the working files, and the
	/// package record compiled from it, both at `<name>:<branch>`.
	Branch(BranchName),
	/// A release, `@<version>`: a package record frozen at this version, at
	/// `<name>:<version>`.
	Version(Version),
	/// The newest release with no prerelease, `@latest`, a copy of that
	/// version at `<name>:latest`.
	Latest,
}

impl PackageVariant {
	/// How `latest` is written, after `@` and in its rkey.
	pub const LATEST: &'static str = "latest";

	/// The rkey this variant of the package `name` lives at,
	/// `<name>:<variant>`.
	pub fn rkey(&self, name: &PackageName) -> Rkey {
		match self {
			Self::Branch(branch) => format!("{name}:{branch}"),
			Self::Version(version) => format!("{name}:{version}"),
			Self::Latest => format!("{name}:{}", Self::LATEST),
		}
		.xmap(|rkey| Rkey::parse(&rkey))
		.expect("a package name, a branch and a version are rkey safe")
	}

	/// Whether this is a release rather than a branch.
	pub fn is_release(&self) -> bool { !matches!(self, Self::Branch(_)) }

	/// Read `<name>`, `<name>#<branch>`, `<name>@<version>` or
	/// `<name>@latest`, `default` where no variant is written.
	pub fn parse_or(text: &str, default: Self) -> Result<(PackageName, Self)> {
		if let Some((name, branch)) = text.split_once('#') {
			return (
				PackageName::parse(name)?,
				Self::Branch(BranchName::parse(branch)?),
			)
				.xok();
		}
		if let Some((name, version)) = text.split_once('@') {
			let variant = match version {
				Self::LATEST => Self::Latest,
				version => Self::Version(Version::parse(version)?),
			};
			return (PackageName::parse(name)?, variant).xok();
		}
		(PackageName::parse(text)?, default).xok()
	}

	/// The package and variant a record of `collection` at `rkey` is, a
	/// pin's: a package record a branch, a release a version or `latest`.
	///
	/// ## Errors
	/// Errors when `collection` holds no package's variants, or `rkey` is no
	/// `<name>:<variant>`.
	#[cfg(feature = "serde")]
	pub fn of_record(
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<(PackageName, Self)> {
		let Some((name, variant)) = rkey.as_str().split_once(':') else {
			bevybail!("`{rkey}` is no `<package>:<variant>` rkey");
		};
		let name = PackageName::parse(name)?;
		let variant = match collection {
			collection if *collection == PackageRecord::COLLECTION => {
				Self::Branch(BranchName::parse(variant)?)
			}
			collection if *collection == ReleaseRecord::COLLECTION => {
				match variant {
					Self::LATEST => Self::Latest,
					version => Self::Version(Version::parse(version)?),
				}
			}
			collection => bevybail!(
				"`{collection}` holds no package's variants: a package record \
				 or a release"
			),
		};
		(name, variant).xok()
	}

	/// [`parse_or`](Self::parse_or) defaulting to [`Latest`](Self::Latest).
	pub fn parse(text: &str) -> Result<(PackageName, Self)> {
		Self::parse_or(text, Self::Latest)
	}
}

impl core::fmt::Display for PackageVariant {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Branch(branch) => write!(f, "#{branch}"),
			Self::Version(version) => write!(f, "@{version}"),
			Self::Latest => write!(f, "@{}", Self::LATEST),
		}
	}
}

/// One variant of one account's package, `<did>/<name><variant>`: what a
/// running package's documents are held, built and their schemas located
/// under, so one path in two packages, or two variants of one, never meet.
///
/// ```
/// # use beet_core::prelude::*;
/// let key = PackageKey::new(
/// 	&Did::parse("did:web:alice.test").unwrap(),
/// 	&PackageName::parse("todos").unwrap(),
/// 	&PackageVariant::Branch(BranchName::MAIN),
/// );
/// key.as_str().xpect_eq("did:web:alice.test/todos#main");
/// PackageKey::parse("did:web:alice.test/todos#main").unwrap().xpect_eq(key);
/// PackageKey::parse("did:web:alice.test/todos").unwrap_err();
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct PackageKey(SmolStr);

impl PackageKey {
	/// The key of `name` at `variant` on the account `did`.
	pub fn new(
		did: &Did,
		name: &PackageName,
		variant: &PackageVariant,
	) -> Self {
		Self(format!("{did}/{name}{variant}").into())
	}

	/// The key of the package variant the record at `uri` is, a pin's.
	///
	/// ## Errors
	/// Errors as [`PackageVariant::of_record`] does.
	#[cfg(feature = "serde")]
	pub fn of_record(uri: &AtUri) -> Result<Self> {
		let (name, variant) =
			PackageVariant::of_record(uri.collection(), uri.rkey())?;
		Self::new(uri.did(), &name, &variant).xok()
	}

	/// Parse `<did>/<name><variant>`, its variant written.
	///
	/// ## Errors
	/// Errors on a malformed did, name or variant, and on no variant.
	pub fn parse(text: &str) -> Result<Self> {
		let Some((did, package)) = text.split_once('/') else {
			bevybail!("`{text}` is no package key: `<did>/<name><variant>`");
		};
		Did::parse(did)?;
		if !package.contains(['#', '@']) {
			bevybail!(
				"`{text}` is no package key: its variant is unwritten, \
				 `#<branch>` or `@<version>`"
			);
		}
		PackageVariant::parse(package)?;
		Self(SmolStr::new(text)).xok()
	}
}

impl PackageUri {
	/// The repo this names, the package's space or the public repo.
	pub fn scope(&self) -> Result<RepoScope> {
		match &self.space {
			Some(r#type) => RepoScope::space(
				SpaceRef::keyed(
					self.did.clone(),
					r#type.clone(),
					self.name.as_str(),
				)?,
				self.did.clone(),
			),
			None => RepoScope::Public,
		}
		.xok()
	}
}

/// An Automerge change hash; a set of them is a point in a document's
/// history.
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct ChangeHash(SmolStr);

impl ChangeHash {
	/// Parse a hash, hex digits only.
	pub fn parse(text: &str) -> Result<Self> {
		match !text.is_empty()
			&& text.bytes().all(|byte| byte.is_ascii_hexdigit())
		{
			true => Self(SmolStr::new(text)).xok(),
			false => bevybail!("`{text}` is no change hash: hex digits"),
		}
	}
}

/// A package's address. A leading `@` separates an account, a handle or a
/// did, from one of this account's package names.
///
/// ```text
/// my-package               a package on this account, its latest release
/// my-package@0.1           a Cargo requirement, caret
/// my-package#main          a branch's package record, for development
/// @beetmania.beet.org      beetmania.beet.org's home package, the one its home record names
/// @beetmania.beet.org/foo-bar@0.1
/// @did:plc:abc/foo-bar
/// ```
///
/// Parsed from the right: `#branch`, then `@requirement`, then `/name`, then
/// the account. Absent both a requirement and a branch it means the
/// package's `latest` release.
///
/// ```
/// # use beet_core::prelude::*;
/// let address = PackageAddress::parse("@beetmania.beet.org/foo-bar@0.1").unwrap();
/// let parts = address.parts();
/// parts.account.unwrap().as_str().xpect_eq("beetmania.beet.org");
/// parts.name.unwrap().as_str().xpect_eq("foo-bar");
/// parts.requirement.unwrap().to_string().xpect_eq("^0.1");
/// PackageAddress::parse("my-package#main").unwrap().parts().branch.unwrap()
/// 	.xpect_eq(BranchName::MAIN);
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct PackageAddress(SmolStr);

/// A [`PackageAddress`] read apart.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PackageAddressParts {
	/// The account, a handle or a did, absent for this account's own.
	pub account: Option<SmolStr>,
	/// The package, absent for an account's home package.
	pub name: Option<PackageName>,
	/// A version requirement.
	pub requirement: Option<VersionReq>,
	/// A branch, for development.
	pub branch: Option<BranchName>,
}

impl PackageAddress {
	/// Parse an address, see the type docs for its forms.
	pub fn parse(text: &str) -> Result<Self> {
		Self::read(text)?;
		Self(SmolStr::new(text)).xok()
	}

	/// The address read apart.
	pub fn parts(&self) -> PackageAddressParts {
		Self::read(&self.0).unwrap_or_default()
	}

	fn read(text: &str) -> Result<PackageAddressParts> {
		let mut parts = PackageAddressParts::default();
		let (rest, branch) = match text.rsplit_once('#') {
			Some((rest, branch)) => (rest, Some(BranchName::parse(branch)?)),
			None => (text, None),
		};
		parts.branch = branch;
		let (account, package) = match rest.strip_prefix('@') {
			Some(rest) => match rest.split_once('/') {
				Some((account, package)) => (Some(account), Some(package)),
				None => (Some(rest), None),
			},
			None => (None, Some(rest)),
		};
		if let Some(account) = account {
			if account.is_empty() {
				bevybail!("`{text}` names no account after its `@`");
			}
			parts.account = Some(SmolStr::new(account));
		}
		if let Some(package) = package {
			let (name, requirement) = match package.split_once('@') {
				Some((name, requirement)) => {
					(name, Some(VersionReq::parse(requirement)?))
				}
				None => (package, None),
			};
			parts.name = Some(PackageName::parse(name)?);
			parts.requirement = requirement;
		}
		if parts.name.is_none()
			&& (parts.requirement.is_some() || parts.branch.is_some())
		{
			bevybail!(
				"`{text}` names an account's home package, which takes no \
				 requirement or branch"
			);
		}
		parts.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn reads_every_address_form() {
		let parts = |text: &str| PackageAddress::parse(text).unwrap().parts();
		parts("my-package")
			.name
			.unwrap()
			.as_str()
			.xpect_eq("my-package");
		parts("@beetmania.beet.org").name.xpect_none();
		parts("@did:plc:abc/foo-bar")
			.account
			.unwrap()
			.as_str()
			.xpect_eq("did:plc:abc");
		PackageAddress::parse("@beetmania.beet.org#main").unwrap_err();
		PackageAddress::parse("Bad").unwrap_err();
	}
}
