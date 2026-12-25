//! [`ActiveRuntimeRecord`] and [`SnapshotRecord`]: which runtime keeps a
//! person's records for a package, and the copy it makes at their PDS.
use crate::prelude::*;

/// `org.beet.runtime`, in the user's home: the one runtime keeping their
/// records of a package (`<Collection kept="runtime">`), keyed by the digest of
/// the package's address ([`rkey_of`](Self::rkey_of)). None is written until
/// the user moves off the package's own.
///
/// Each move counts its [`term`](Self::term) up, and every call names the term
/// it was made under, so a runtime that slept through a move is told it is no
/// longer theirs, and a device that did learns where they went.
///
/// ```
/// # use beet_core::prelude::*;
/// let package = PackageAddress::parse("@did:web:garden.example/todos").unwrap();
/// let own = "did:web:todos.example#beet_records";
/// let first = ActiveRuntimeRecord::new(package, own).unwrap();
/// first.term.xpect_eq(1);
/// first.next("did:web:shed.example#beet_records").term.xpect_eq(2);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRuntimeRecord {
	/// The package, by account and name, never a version.
	pub package: PackageAddress,
	/// The runtime's records service, its did and `#fragment`.
	pub service: SmolStr,
	/// Which of the runtimes there were it is, from one.
	pub term: u64,
	/// The records service of the one before it, which it takes them from.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub former: Option<SmolStr>,
	/// The place the copy it began from had come to, where the one before
	/// could not be asked ([`SnapshotRecord::place`]): what that one changed
	/// past it is kept apart until the user says what becomes of it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub copied: Option<u64>,
	/// When it became the user's.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl AtprotoRecord for ActiveRuntimeRecord {
	const COLLECTION: Nsid = nsid!("org.beet.runtime");
}

impl ActiveRuntimeRecord {
	/// The term of the runtime a package names itself, before any move.
	pub const FIRST: u64 = 1;

	/// The runtime `service` as the first of `package`'s, what is so where no
	/// record says otherwise.
	///
	/// ## Errors
	/// Errors where the address names no account by did and package, or a
	/// version or a branch.
	pub fn new(
		package: PackageAddress,
		service: impl Into<SmolStr>,
	) -> Result<Self> {
		let parts = package.parts();
		if parts.name.is_none()
			|| !parts
				.account
				.as_ref()
				.is_some_and(|account| account.starts_with("did:"))
			|| parts.requirement.is_some()
			|| parts.branch.is_some()
		{
			bevybail!(
				"`{package}` is not a package named by its account's did and \
				 no version, which a runtime keeps records for"
			);
		}
		Self {
			package,
			service: service.into(),
			term: Self::FIRST,
			former: None,
			copied: None,
			created_at: Timestamp::now(),
		}
		.xok()
	}

	/// The runtime `service` after this one, taking the records from it.
	pub fn next(&self, service: impl Into<SmolStr>) -> Self {
		Self {
			package: self.package.clone(),
			service: service.into(),
			term: self.term + 1,
			former: Some(self.service.clone()),
			copied: None,
			created_at: Timestamp::now(),
		}
	}

	/// This, begun from the former's copy as it was at `place`.
	pub fn copied(mut self, place: u64) -> Self {
		self.copied = Some(place);
		self
	}

	/// The key the runtime of `package` is kept at, the digest of its address.
	pub fn rkey_of(package: &PackageAddress) -> Rkey {
		Rkey::digest(package.as_str())
	}

	/// The key this is kept at.
	pub fn rkey(&self) -> Rkey { Self::rkey_of(&self.package) }

	/// The lexicon form of the record.
	pub fn value_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("ActiveRuntimeRecord".into()),
			description: Some(
				"The one runtime keeping the user's records of a package, \
				 keyed by the digest of the package's address."
					.into(),
			),
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new(
					"package",
					ValueSchema::String(default()),
				)
				.with_description(SmolStr::from(
					"The package, by did, in the address grammar a dependency \
					 uses.",
				)),
				NamedFieldSchema::new(
					"service",
					ValueSchema::String(default()),
				)
				.with_description(SmolStr::from(
					"The runtime's records service, its did and #fragment.",
				)),
				NamedFieldSchema::new("term", ValueSchema::U64(default()))
					.with_description(SmolStr::from(
						"Which of the runtimes there were it is, from one.",
					)),
				NamedFieldSchema::new("former", ValueSchema::String(default()))
					.optional()
					.with_description(SmolStr::from(
						"The records service of the one before it.",
					)),
				NamedFieldSchema::new("copied", ValueSchema::U64(default()))
					.optional()
					.with_description(SmolStr::from(
						"The place the copy it began from had come to, where \
						 the one before could not be asked.",
					)),
				NamedFieldSchema::new(
					"createdAt",
					ValueSchema::string_format(StringFormat::Datetime),
				)
				.with_description(SmolStr::from(
					"When it became the user's.",
				)),
			],
		})
	}
}

/// `org.beet.snapshot`, in the user's space for a package: one part of the copy
/// their runtime makes there of the records it keeps for them, so the runtime's
/// provider can vanish and another carry on with no more than their sign in.
///
/// A copy is a chain of parts, each holding what changed since the last, read
/// from the first to the last that is [`whole`](Self::whole). A new chain is
/// begun once an old one holds too much that has changed since. Keys sort as
/// the parts follow one another ([`rkey`](Self::rkey)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRecord {
	/// The term of the runtime it is of ([`ActiveRuntimeRecord::term`]).
	pub term: u64,
	/// The chain, by when it was begun.
	pub chain: Tid,
	/// Which of the chain's parts it is, from zero.
	pub part: u32,
	/// The place of the last change in it.
	pub place: u64,
	/// Whether the parts up to here are everything there was at one moment.
	pub whole: bool,
	/// The bytes of records it holds.
	pub bytes: u64,
	/// What it holds, a file only a beet runtime reads.
	pub content: BlobRef,
	/// When it was made.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

impl AtprotoRecord for SnapshotRecord {
	const COLLECTION: Nsid = nsid!("org.beet.snapshot");
}

impl SnapshotRecord {
	/// The key the part is kept at.
	pub fn rkey(&self) -> Rkey {
		Rkey::parse(&format!(
			"{:010}-{}-{:06}",
			self.term, self.chain, self.part
		))
		.expect("numbers and a tid are a record key")
	}

	/// The lexicon form of the record.
	pub fn value_schema() -> ValueSchema {
		let number = |name: &str, description: &str| {
			NamedFieldSchema::new(name, ValueSchema::U64(default()))
				.with_description(SmolStr::from(description))
		};
		ValueSchema::Struct(StructSchema {
			name: Some("SnapshotRecord".into()),
			description: Some(
				"One part of the copy a runtime makes of the records it keeps \
				 for the user."
					.into(),
			),
			allow_additional: false,
			fields: vec![
				number("term", "The term of the runtime it is of."),
				NamedFieldSchema::new(
					"chain",
					ValueSchema::string_format(StringFormat::Tid),
				)
				.with_description(SmolStr::from(
					"The chain of parts it is one of, by when it was begun.",
				)),
				number("part", "Which of the chain's parts it is, from zero."),
				number("place", "The place of the last change in it."),
				NamedFieldSchema::new("whole", ValueSchema::Bool(default()))
					.with_description(SmolStr::from(
						"Whether the parts up to here are everything there was \
						 at one moment.",
					)),
				number("bytes", "The bytes of records it holds."),
				NamedFieldSchema::new(
					"content",
					ValueSchema::reference(BlobRef::DEF),
				)
				.with_description(SmolStr::from("What it holds.")),
				NamedFieldSchema::new(
					"createdAt",
					ValueSchema::string_format(StringFormat::Datetime),
				)
				.with_description(SmolStr::from("When it was made.")),
			],
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn keys_sort_as_parts_follow() {
		let chain = Tid::from_parts(1_700_000_000_000_000, 7);
		let part = |term: u64, chain: Tid, part: u32| {
			SnapshotRecord {
				term,
				chain,
				part,
				place: 0,
				whole: false,
				bytes: 0,
				content: BlobRef::of(b"", MediaType::Json),
				created_at: Timestamp::now(),
			}
			.rkey()
		};
		let keys = vec![
			part(2, chain, 2),
			part(2, chain, 10),
			part(2, Tid::after(chain), 0),
			part(10, chain, 0),
		];
		let mut sorted = keys.clone();
		sorted.sort();
		sorted.xpect_eq(keys);
	}

	#[crate::test]
	fn refuses_a_package_it_cannot_follow() {
		for address in
			["todos", "@garden.example/todos", "@did:web:garden.example/todos@1"]
		{
			ActiveRuntimeRecord::new(
				PackageAddress::parse(address).unwrap(),
				"did:web:todos.example#beet_records",
			)
			.unwrap_err();
		}
	}
}
