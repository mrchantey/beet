//! [`UpstreamRecord`]: `org.beet.upstream`, the package the user's space for
//! someone else's package layers over.
use crate::prelude::*;

/// `org.beet.upstream`, key `self`: the package a space follows, written
/// with the first record the space holds, so a visit that writes nothing
/// creates no space (design items 139 and 154). What it follows is the
/// address's own grammar, the one a dependency uses: `@did:plc:abc/site`
/// follows `latest`, `@did:plc:abc/site@1.2` a requirement, `#main` a
/// branch.
///
/// It records nothing it resolved: the release a device last laid its
/// patches over changes with every release, so storing it would be a write
/// on a read, and it is the device's cache.
///
/// A component too, on a linked package's root, saying what the records
/// of the tree beneath it follow, which their first write to the user's space
/// writes.
///
/// ```
/// # use beet_core::prelude::*;
/// let upstream = UpstreamRecord::new(
/// 	PackageAddress::parse("@did:plc:7bxw2ljdoqcny4rio7oiqsru/site").unwrap(),
/// );
/// let key = upstream.space_key().unwrap();
/// key.as_str().xpect_starts_with("site~");
/// key.as_str().len().xpect_eq("site~".len() + UpstreamRecord::DID_DIGEST_LEN);
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Component, TypePath, Serialize, Deserialize,
)]
pub struct UpstreamRecord {
	/// The package followed, by did, so a handle change moves nothing.
	pub package: PackageAddress,
}

impl AtprotoRecord for UpstreamRecord {
	const COLLECTION: Nsid = nsid!("org.beet.upstream");
}

impl UpstreamRecord {
	/// How many characters of its account's did digest a space key holds.
	pub const DID_DIGEST_LEN: usize = 13;

	/// The space following `package`.
	pub fn new(package: PackageAddress) -> Self { Self { package } }

	/// The one key the record lives at.
	pub fn rkey() -> Rkey { Rkey::SELF }

	/// The key of the user's space for the package followed, an
	/// `org.beet.space.package` of the user's account: its name, `~` and the first
	/// [`DID_DIGEST_LEN`](Self::DID_DIGEST_LEN) characters of the base32
	/// sortable sha-256 of its account's did ([`Rkey::digest`]), unique per
	/// upstream, stable across a handle change and a legal key.
	///
	/// ## Errors
	/// Errors when the address names no package or names its account by
	/// anything but a did.
	pub fn space_key(&self) -> Result<Rkey> {
		let parts = self.package.parts();
		let (Some(account), Some(name)) = (parts.account, parts.name) else {
			bevybail!(
				"`{}` names no account and package, which a space following \
				 it is named by",
				self.package
			);
		};
		if !account.starts_with("did:") {
			bevybail!(
				"`{}` names its account by handle, and a space follows a \
				 package by did, so a handle change moves nothing",
				self.package
			);
		}
		let digest = Rkey::digest(&account);
		Rkey::parse(&format!(
			"{name}~{}",
			&digest.as_str()[..Self::DID_DIGEST_LEN]
		))
	}

	/// The space `account` keeps what it saves for the package followed in,
	/// its own package too, so a package named as one of the account's own is
	/// never handed that one's space.
	///
	/// ## Errors
	/// Errors as [`space_key`](Self::space_key) does.
	pub fn space_of(&self, account: Did) -> Result<SpaceRef> {
		SpaceRef::package(account, self.space_key()?.as_str())
	}

	/// The lexicon form of the record.
	pub fn value_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("UpstreamRecord".into()),
			description: Some(
				"The package a space of the user's layers its patches and records \
				 over, key self."
					.into(),
			),
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new(
					"package",
					ValueSchema::String(default()),
				)
				.with_description(SmolStr::from(
					"The package followed, by did, in the address grammar \
						 a dependency uses.",
				)),
			],
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn upstream(address: &str) -> UpstreamRecord {
		UpstreamRecord::new(PackageAddress::parse(address).unwrap())
	}

	#[crate::test]
	fn keys_a_space_by_name_and_did() {
		let site = upstream("@did:plc:7bxw2ljdoqcny4rio7oiqsru/site");
		let key = site.space_key().unwrap();
		// one did, every package and every follow rule share its digest
		upstream("@did:plc:7bxw2ljdoqcny4rio7oiqsru/site@1.2")
			.space_key()
			.unwrap()
			.xpect_eq(key.clone());
		upstream("@did:plc:xfhml5eyathkdgloyiresv4d/site")
			.space_key()
			.unwrap()
			.xpect_not_eq(key);
		upstream("@beetmania.beet.org/site")
			.space_key()
			.unwrap_err()
			.to_string()
			.xpect_contains("by handle");
		upstream("site")
			.space_key()
			.unwrap_err()
			.to_string()
			.xpect_contains("names no account");
	}
}
