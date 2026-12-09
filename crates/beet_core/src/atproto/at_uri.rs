use crate::prelude::*;

/// A record's address: `at://<did>/<collection>/<rkey>` in an account's
/// public repo, or `at:space/<authority>/<type>/<key>/<author>/<collection>/<rkey>`
/// within one member's repo of a space ([`RepoScope`], [`SpaceRef`]). One
/// form per kind and only it parses: the alpha's `at://<did>/space/..` is
/// refused, as the protocol refuses it.
///
/// Always the record form and always did authorities: a handle may move to
/// another account, so an address beet stores or compares names the identity
/// that cannot.
///
/// ```
/// # use beet_core::prelude::*;
/// let uri = AtUri::parse(
/// 	"at://did:plc:xfhml5eyathkdgloyiresv4d/app.bsky.feed.post/3mw72aaeuj22n",
/// )
/// .unwrap();
/// uri.collection().as_str().xpect_eq("app.bsky.feed.post");
/// uri.rkey().as_str().xpect_eq("3mw72aaeuj22n");
/// uri.scope().xpect_eq(RepoScope::Public);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[reflect(@ValueSchema::string_format(StringFormat::AtUri))]
pub struct AtUri {
	/// Whose repo holds the record: the public repo's account, or the member
	/// who wrote it within a space.
	did: Did,
	scope: RepoScope,
	collection: Nsid,
	rkey: Rkey,
}

impl AtUri {
	/// The scheme every public record address carries.
	pub const SCHEME: &'static str = "at://";

	/// The address of `rkey` in `collection` of `did`'s public repo.
	pub fn new(did: Did, collection: Nsid, rkey: Rkey) -> Self {
		Self::scoped(did, RepoScope::Public, collection, rkey)
	}

	/// The address of `rkey` in `collection` of the repo `scope` names when
	/// `account` holds it: `account`'s public repo, or the author's repo
	/// within a space ([`RepoScope::repo`]).
	pub fn scoped(
		account: Did,
		scope: RepoScope,
		collection: Nsid,
		rkey: Rkey,
	) -> Self {
		Self {
			did: scope.repo(&account).clone(),
			scope,
			collection,
			rkey,
		}
	}

	/// Strict parse of the record form, public or within a space.
	pub fn parse(uri: &str) -> Result<Self> {
		if let Some(rest) = uri.strip_prefix(SpaceRef::PREFIX) {
			return match rest.split('/').collect::<Vec<_>>().as_slice() {
				[authority, r#type, key, author, collection, rkey] => {
					let author = Did::parse(author)?;
					Self::scoped(
						author.clone(),
						RepoScope::space(
							SpaceRef::keyed(
								Did::parse(authority)?,
								Nsid::parse(r#type)?,
								key,
							)?,
							author,
						),
						Nsid::parse(collection)?,
						Rkey::parse(rkey)?,
					)
					.xok()
				}
				_ => bevybail!(
					"`{uri}` is not a record address in a space: expected \
					 `at:space/<authority>/<type>/<key>/<author>/<collection>/<rkey>`"
				),
			};
		}
		let Some(rest) = uri.strip_prefix(Self::SCHEME) else {
			bevybail!(
				"`{uri}` is not an at uri: expected the `at://` or `at:space/` scheme"
			);
		};
		match rest.split('/').collect::<Vec<_>>().as_slice() {
			[did, collection, rkey] => Self::new(
				Did::parse(did)?,
				Nsid::parse(collection)?,
				Rkey::parse(rkey)?,
			)
			.xok(),
			_ => bevybail!(
				"`{uri}` is not a record address: expected \
				 `at://<did>/<collection>/<rkey>`, or \
				 `at:space/<authority>/<type>/<key>/<author>/<collection>/<rkey>` \
				 within a space"
			),
		}
	}

	/// Whose repo holds the record: the public repo's account, or the member
	/// who wrote it within a space.
	pub fn did(&self) -> &Did { &self.did }

	/// The repo holding the record.
	pub fn scope(&self) -> &RepoScope { &self.scope }

	/// The record's collection.
	pub fn collection(&self) -> &Nsid { &self.collection }

	/// The record's key within its collection.
	pub fn rkey(&self) -> &Rkey { &self.rkey }
}

impl core::fmt::Display for AtUri {
	fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
		match &self.scope {
			RepoScope::Public => {
				write!(formatter, "{}{}/", Self::SCHEME, self.did)?
			}
			RepoScope::Space { space, author } => {
				write!(formatter, "{space}/{author}/")?
			}
		}
		write!(formatter, "{}/{}", self.collection, self.rkey)
	}
}

impl core::str::FromStr for AtUri {
	type Err = BevyError;
	fn from_str(uri: &str) -> Result<Self> { Self::parse(uri) }
}

impl TryFrom<SmolStr> for AtUri {
	type Error = BevyError;
	fn try_from(uri: SmolStr) -> Result<Self> { Self::parse(&uri) }
}

impl From<AtUri> for SmolStr {
	fn from(uri: AtUri) -> SmolStr { SmolStr::new(uri.to_string()) }
}

/// The atproto view of a [`Uri`]: a lexicon `uri` field names a record or a
/// web page, and this reads which.
impl Uri {
	/// The record this uri addresses, when it is an at uri record address,
	/// public or within a space.
	pub fn at_uri(&self) -> Option<AtUri> {
		(self.as_str().starts_with(AtUri::SCHEME)
			|| self.as_str().starts_with(SpaceRef::PREFIX))
		.then(|| AtUri::parse(self.as_str()).ok())
		.flatten()
	}
}

impl From<AtUri> for Uri {
	fn from(uri: AtUri) -> Self { Self(uri.into()) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	const URI: &str = "at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.document/3mw72aaeuj22n";

	#[crate::test]
	fn round_trips() { AtUri::parse(URI).unwrap().to_string().xpect_eq(URI); }

	#[crate::test]
	fn round_trips_the_space_form() {
		let uri = "at:space/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.space.package/todos/did:plc:xfhml5eyathkdgloyiresv4d/org.beet.branch/todos:main";
		let parsed = AtUri::parse(uri).unwrap();
		parsed.scope().space_ref().unwrap().xpect_eq(
			SpaceRef::package(
				Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap(),
				"todos",
			)
			.unwrap(),
		);
		// the record's repo is its author's
		parsed
			.did()
			.as_str()
			.xpect_eq("did:plc:xfhml5eyathkdgloyiresv4d");
		parsed.collection().as_str().xpect_eq("org.beet.branch");
		parsed.to_string().xpect_eq(uri);
		Uri::parse(uri).unwrap().at_uri().unwrap().xpect_eq(parsed);
		AtUri::parse(
			"at:space/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.space.package/todos/org.beet.branch/todos:main",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("in a space");
	}

	/// The alpha's space form is refused, never read leniently.
	#[crate::test]
	fn refuses_the_alpha_space_form() {
		AtUri::parse(
			"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/space/org.beet.space.package/todos/did:plc:7bxw2ljdoqcny4rio7oiqsru/org.beet.branch/todos:main",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("record address");
	}

	#[crate::test]
	fn rejects_malformed() {
		AtUri::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru/a.b.c/rkey")
			.unwrap_err()
			.to_string()
			.xpect_contains("scheme");
		AtUri::parse("at://did:plc:7bxw2ljdoqcny4rio7oiqsru/a.b.c")
			.unwrap_err()
			.to_string()
			.xpect_contains("record address");
		AtUri::parse("at://did:plc:7bxw2ljdoqcny4rio7oiqsru/a.b.c/rkey/extra")
			.unwrap_err();
		AtUri::parse("at://beetmania.beet.org/a.b.c/rkey")
			.unwrap_err()
			.to_string()
			.xpect_contains("not a did");
	}
}
