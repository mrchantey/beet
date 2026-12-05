//! [`PackageUri`]: a package on a PDS, as a store uri names it.
use crate::prelude::*;
use core::fmt;

/// A package on an account's PDS, the [`StoreUri::Atproto`] arm: the repo it
/// is read from, the package and its variant (`PackageVariant`: a branch
/// written `#`, a release `@`), and the PDS answering.
///
/// ```text
/// at://<did>/<name>                           the public repo, its `latest` release
/// at://<did>/<name>@<version>                 one release, `@latest` the newest
/// at:space/<did>/<type>/<name>                the package's space, its `main` branch
/// at:space/<did>/<type>/<name>#<branch>       another branch
/// at:space/<did>/<type>/<name>@<version>      a release frozen in the space
/// ..?pds=<store uri>                          a PDS emulated in that store
/// ```
///
/// The space's type is `org.beet.space.package` for a published package and
/// any other a rehearsal names. Without `pds` the did's own PDS answers over
/// xrpc; with it the PDS is an emulated one laid out in that store, ie a
/// source directory's `.beet/pds` (`?pds=fs:.beet/pds`), which is how a
/// runtime boots from a compiled package with no network.
///
/// ```
/// # use beet_core::prelude::*;
/// let uri = StoreUri::parse(
/// 	"at:space/did:web:localhost/org.beet.space.package/todos#dev?pds=fs:.beet/pds",
/// )
/// .unwrap();
/// let StoreUri::Atproto(package) = &uri else { panic!() };
/// package.name.as_str().xpect_eq("todos");
/// package.variant.to_string().xpect_eq("#dev");
/// uri.to_string().xpect_contains("?pds=fs:.beet/pds");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[reflect(opaque, Clone, PartialEq, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
pub struct PackageUri {
	/// The account.
	pub did: Did,
	/// The type of the package's space it is read from, `None` for the
	/// account's public repo.
	pub space: Option<Nsid>,
	/// The package.
	pub name: PackageName,
	/// Its variant, written after the name: a space defaults to its `main`
	/// branch, the public repo, which holds releases alone, to `latest`.
	pub variant: PackageVariant,
	/// The store an emulated PDS is laid out in, `None` for the did's own PDS.
	pub pds: Option<Box<StoreUri>>,
}

impl PackageUri {
	/// The scheme of the public repo's form.
	pub const PUBLIC_PREFIX: &'static str = "at://";
	/// The query param naming an emulated PDS's store.
	const PDS_PARAM: &'static str = "?pds=";

	/// Whether `value` is written in this grammar, ie starts `at://` or
	/// `at:space/`.
	pub fn is_package_uri(value: &str) -> bool {
		value.starts_with(Self::PUBLIC_PREFIX)
			|| value.starts_with(SpaceRef::PREFIX)
	}

	/// Parse a package uri, see the type docs for its forms.
	///
	/// ## Errors
	/// Errors on a malformed locator, name, version or branch, and on a
	/// branch of the public repo.
	pub fn parse(value: &str) -> Result<Self> {
		let (locator, pds) = match value.split_once(Self::PDS_PARAM) {
			Some((locator, pds)) => {
				(locator, Some(Box::new(StoreUri::parse(pds)?)))
			}
			None => (value, None),
		};
		let (did, space, package) =
			if let Some(rest) = locator.strip_prefix(Self::PUBLIC_PREFIX) {
				match rest.split('/').collect::<Vec<_>>().as_slice() {
					[did, package] => (*did, None, *package),
					_ => bevybail!(
						"`{value}` is no package uri: expected \
						 `at://<did>/<name>[@<version>]`"
					),
				}
			} else if let Some(rest) = locator.strip_prefix(SpaceRef::PREFIX) {
				match rest.split('/').collect::<Vec<_>>().as_slice() {
					[did, r#type, package] => {
						(*did, Some(Nsid::parse(r#type)?), *package)
					}
					_ => bevybail!(
						"`{value}` is no package uri: expected \
						 `at:space/<did>/<type>/<name>[#<branch>|@<version>]`"
					),
				}
			} else {
				bevybail!(
					"`{value}` is no package uri: expected `at://..` or \
					 `at:space/..`"
				);
			};
		let (name, variant) = PackageVariant::parse_or(
			package,
			Self::default_variant(space.as_ref()),
		)?;
		if space.is_none() && !variant.is_release() {
			bevybail!(
				"`{value}` names a branch of the public repo, which holds \
				 releases alone: read a branch from the package's space"
			);
		}
		Self {
			did: Did::parse(did)?,
			space,
			name,
			variant,
			pds,
		}
		.xok()
	}

	/// The variant an unwritten one means: a space's `main` branch, the
	/// public repo's `latest` release.
	fn default_variant(space: Option<&Nsid>) -> PackageVariant {
		match space {
			Some(_) => PackageVariant::Branch(BranchName::MAIN),
			None => PackageVariant::Latest,
		}
	}

	/// This uri with a filesystem [`pds`](Self::pds) store pinned to `dir`,
	/// see [`StoreUri::rooted_at`].
	pub fn rooted_at(&self, dir: &AbsPath) -> Self {
		Self {
			pds: self.pds.as_ref().map(|pds| Box::new(pds.rooted_at(dir))),
			..self.clone()
		}
	}
}

/// Writes the variant only where it is not the default.
impl fmt::Display for PackageUri {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match &self.space {
			Some(r#type) => {
				write!(f, "{}{}/{type}/", SpaceRef::PREFIX, self.did)?
			}
			None => write!(f, "{}{}/", Self::PUBLIC_PREFIX, self.did)?,
		}
		write!(f, "{}", self.name)?;
		if self.variant != Self::default_variant(self.space.as_ref()) {
			write!(f, "{}", self.variant)?;
		}
		match &self.pds {
			Some(pds) => write!(f, "{}{pds}", Self::PDS_PARAM),
			None => Ok(()),
		}
	}
}

impl TryFrom<SmolStr> for PackageUri {
	type Error = BevyError;
	fn try_from(value: SmolStr) -> Result<Self> { Self::parse(&value) }
}

impl From<PackageUri> for SmolStr {
	fn from(uri: PackageUri) -> SmolStr { SmolStr::new(uri.to_string()) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn round_trips_every_form() {
		for uri in [
			"at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/todos",
			"at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/todos@1.2.3",
			"at:space/did:web:localhost/org.beet.space.package/todos",
			"at:space/did:web:localhost/org.beet.space.package/todos#dev?pds=memory://pds/a",
		] {
			PackageUri::parse(uri).unwrap().to_string().xpect_eq(uri);
		}
		PackageUri::parse("at://did:web:localhost/todos@latest")
			.unwrap()
			.to_string()
			.xpect_eq("at://did:web:localhost/todos");
		PackageUri::parse("at://did:web:localhost/todos#dev")
			.unwrap_err()
			.to_string()
			.xpect_contains("a branch of the public repo");
		PackageUri::parse("at://did:web:localhost")
			.unwrap_err()
			.to_string()
			.xpect_contains("expected `at://<did>/<name>");
		PackageUri::parse("at://nodid/todos").unwrap_err();
	}
}
