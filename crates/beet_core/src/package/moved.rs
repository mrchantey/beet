//! [`MovedRecord`]: `org.beet.moved`, where a package an account no longer
//! has went.
use crate::prelude::*;

/// `org.beet.moved`, the package an account's own went to, keyed by the name
/// it had there: written in the package's space, and in the public repo where
/// the package was published, so whoever could read the package can read
/// where it is now. Its releases stay as they were.
///
/// A runtime opening the old address opens the new one in its place, and
/// asks the user before what they saved for the package goes with it, since
/// that is kept by the package's account ([`UpstreamRecord::space_key`],
/// [`AuthorizationRecord`]). A record naming the address it is kept at says
/// the package is there, one come back.
///
/// ```
/// # use beet_core::prelude::*;
/// let moved = MovedRecord::new(
/// 	PackageAddress::parse("@did:web:garden.example/site").unwrap(),
/// )
/// .unwrap();
/// // what the user followed there is what they follow here
/// moved
/// 	.follow(&PackageAddress::parse("@did:web:ada.example/site@1.2").unwrap())
/// 	.unwrap()
/// 	.as_str()
/// 	.xpect_eq("@did:web:garden.example/site@1.2");
/// // a handle can be let go of and taken by another, so a did names it
/// MovedRecord::new(PackageAddress::parse("@garden.example/site").unwrap())
/// 	.unwrap_err();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedRecord {
	/// Where the package is now, by did and never a version.
	pub package: PackageAddress,
	/// When it went.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl AtprotoRecord for MovedRecord {
	const COLLECTION: Nsid = nsid!("org.beet.moved");
}

impl MovedRecord {
	/// The most moves followed from one address, past which two accounts
	/// are naming each other.
	pub const MAX_FOLLOWED: usize = 8;

	/// A package gone to `package` now.
	///
	/// ## Errors
	/// Errors where the address names no package, a version or a branch, or
	/// an account by anything but its did.
	pub fn new(package: PackageAddress) -> Result<Self> {
		let parts = package.parts();
		if parts.name.is_none()
			|| !parts
				.account
				.as_ref()
				.is_some_and(|account| account.starts_with("did:"))
		{
			bevybail!(
				"`{package}` names no account by did and package, which a \
				 package moves to"
			);
		}
		if parts.requirement.is_some() || parts.branch.is_some() {
			bevybail!(
				"`{package}` names a version or branch, and a package moves \
				 with all of them"
			);
		}
		Self {
			package,
			created_at: Timestamp::now(),
		}
		.xok()
	}

	/// The key the package called `name` is kept at.
	pub fn rkey(name: &PackageName) -> Rkey {
		Rkey::parse(name.as_str()).expect("a package's name is a record key")
	}

	/// `address`, of the package as it was, where the package is now: the
	/// same version or branch of it.
	pub fn follow(&self, address: &PackageAddress) -> Result<PackageAddress> {
		let parts = address.parts();
		// what follows the account and the package's name, as written
		let named = match (&parts.account, &parts.name) {
			(Some(account), Some(name)) => format!("@{account}/{name}"),
			(None, Some(name)) => name.to_string(),
			_ => bevybail!("`{address}` names no package to follow"),
		};
		let suffix = address.as_str().strip_prefix(&named).unwrap_or_default();
		PackageAddress::parse(&format!("{}{suffix}", self.package))
	}

	/// The lexicon form of the record.
	pub fn value_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("MovedRecord".into()),
			description: Some(
				"Where a package the account no longer has went, keyed by \
				 the name it had."
					.into(),
			),
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new(
					"package",
					ValueSchema::String(default()),
				)
				.with_description(SmolStr::from(
					"Where the package is now, by did, in the address \
					 grammar a dependency uses.",
				)),
				NamedFieldSchema::new(
					"createdAt",
					ValueSchema::string_format(StringFormat::Datetime),
				)
				.with_description(SmolStr::from("When it went.")),
			],
		})
	}
}
