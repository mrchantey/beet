//! [`ActiveRuntimeRecord`] and [`RuntimeCopyRecord`]: which runtime keeps a
//! person's records for a package, and the copy it makes at their PDS.
use crate::prelude::*;

/// `org.beet.runtime`, key `self`, in the user's space for a package: the one
/// runtime keeping their records of it (`<Collection kept="runtime">`). None
/// is written until the user moves off the package's own.
///
/// It is beside what the user saves for the package, so a page of any other,
/// granted that one's space and not this, never says where these go.
///
/// Each move counts its [`term`](Self::term) up, and every call names the term
/// it was made under, so a runtime that slept through a move is told it is no
/// longer theirs, and a device that did learns where they went.
///
/// ```
/// # use beet_core::prelude::*;
/// let first = ActiveRuntimeRecord::new("did:web:todos.example#beet_records");
/// first.term.xpect_eq(1);
/// first.next("did:web:shed.example#beet_records").term.xpect_eq(2);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRuntimeRecord {
	/// The runtime's records service, its did and `#fragment`.
	pub service: SmolStr,
	/// Which of the runtimes there were it is, from one.
	pub term: u64,
	/// The records service of the runtime they are to go to next, a move the
	/// user asked for and no device has finished.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub next: Option<SmolStr>,
	/// The records service of the one before it, which it takes them from
	/// where nothing below says otherwise.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub former: Option<SmolStr>,
	/// The records service of the runtime it takes them from, where that is an
	/// earlier one the former never took them all from.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<SmolStr>,
	/// The copy it takes them from, where no runtime could be asked
	/// ([`RuntimeCopyRecord::chain`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub chain: Option<Tid>,
	/// The place in the former's records it goes on from, where that could
	/// not be asked.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub begun_from: Option<u64>,
	/// Whether it began to keep them, so a device may know of a change made
	/// there that what it takes them from never had.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub opened: bool,
	/// Each runtime left without being asked, until it has said what it changed
	/// since and the user what becomes of that.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub left: Vec<LeftRuntime>,
	/// Whether the user wants no copy of the records in this space, so a
	/// runtime that vanishes leaves what their devices hold alone.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub uncopied: bool,
	/// When it became the user's.
	#[serde(with = "timestamp_iso8601")]
	pub created_at: Timestamp,
}

/// A runtime left without being asked ([`ActiveRuntimeRecord::left`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftRuntime {
	/// Its records service.
	pub service: SmolStr,
	/// The term it kept the records under.
	pub term: u64,
	/// The place up to which what it changed was taken along, or was since
	/// taken or declined.
	pub place: u64,
}

impl AtprotoRecord for ActiveRuntimeRecord {
	const COLLECTION: Nsid = nsid!("org.beet.runtime");
}

impl ActiveRuntimeRecord {
	/// The term of the runtime a package names itself, before any move.
	pub const FIRST: u64 = 1;

	/// The runtime `service` as the first, what is so where no record says
	/// otherwise.
	pub fn new(service: impl Into<SmolStr>) -> Self {
		Self {
			service: service.into(),
			term: Self::FIRST,
			next: None,
			former: None,
			source: None,
			chain: None,
			begun_from: None,
			opened: false,
			left: Vec::new(),
			uncopied: false,
			created_at: Timestamp::now(),
		}
	}

	/// The runtime `service` after this one, taking the records from it.
	pub fn next(&self, service: impl Into<SmolStr>) -> Self {
		Self {
			term: self.term + 1,
			former: Some(self.service.clone()),
			left: self.left.clone(),
			uncopied: self.uncopied,
			..Self::new(service)
		}
	}

	/// The runtime `service` in place of this one, which never took the
	/// records: they come from wherever they were to come to it.
	pub fn instead(&self, service: impl Into<SmolStr>) -> Self {
		Self {
			term: self.term + 1,
			former: self.former.clone(),
			source: self.source.clone(),
			chain: self.chain,
			begun_from: self.begun_from,
			opened: self.opened,
			left: self.left.clone(),
			uncopied: self.uncopied,
			..Self::new(service)
		}
	}

	/// This, begun from what was kept up to `place` in the copy `chain`, or
	/// where there is none by [`source`](Self::source), as far as it goes.
	pub fn begun_from(mut self, chain: Option<Tid>, place: u64) -> Self {
		self.chain = chain;
		self.begun_from = Some(place);
		self
	}

	/// The runtime the records are taken from, `None` where a copy or nothing
	/// is.
	pub fn taken_from(&self) -> Option<&SmolStr> {
		match (&self.chain, &self.source, self.begun_from) {
			(Some(_), ..) => None,
			(None, Some(source), _) => Some(source),
			(None, None, Some(_)) => None,
			(None, None, None) => self.former.as_ref(),
		}
	}

	/// The one key the record lives at.
	pub fn rkey() -> Rkey { Rkey::SELF }

	/// The lexicon form of the record.
	pub fn value_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("ActiveRuntimeRecord".into()),
			description: Some(
				"The one runtime keeping the user's records of the package \
				 the space is for, key self."
					.into(),
			),
			allow_additional: false,
			fields: vec![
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
				NamedFieldSchema::new("next", ValueSchema::String(default()))
					.optional()
					.with_description(SmolStr::from(
						"The records service of the runtime they are to go to \
						 next.",
					)),
				NamedFieldSchema::new("former", ValueSchema::String(default()))
					.optional()
					.with_description(SmolStr::from(
						"The records service of the one before it.",
					)),
				NamedFieldSchema::new("source", ValueSchema::String(default()))
					.optional()
					.with_description(SmolStr::from(
						"The records service of the runtime it takes them \
						 from, where that is not the one before it.",
					)),
				NamedFieldSchema::new(
					"chain",
					ValueSchema::string_format(StringFormat::Tid),
				)
				.optional()
				.with_description(SmolStr::from(
					"The copy it takes them from, where no runtime could be \
					 asked.",
				)),
				NamedFieldSchema::new("begunFrom", ValueSchema::U64(default()))
					.optional()
					.with_description(SmolStr::from(
						"The place what it began from had come to, where the \
						 one before could not be asked.",
					)),
				NamedFieldSchema::new("opened", ValueSchema::Bool(default()))
					.optional()
					.with_description(SmolStr::from(
						"Whether it began to keep them.",
					)),
				NamedFieldSchema::new(
					"left",
					ValueSchema::List(ListSchema {
						item: Box::new(LeftRuntime::value_schema()),
						..default()
					}),
				)
				.optional()
				.with_description(SmolStr::from(
					"Each runtime left without being asked, until what it \
					 changed since is taken or declined.",
				)),
				NamedFieldSchema::new("uncopied", ValueSchema::Bool(default()))
					.optional()
					.with_description(SmolStr::from(
						"Whether the user wants no copy of the records in \
						 this space.",
					)),
				NamedFieldSchema::new(
					"createdAt",
					ValueSchema::string_format(StringFormat::Datetime),
				)
				.with_description(SmolStr::from("When it became the user's.")),
			],
		})
	}
}

impl LeftRuntime {
	/// The lexicon form.
	fn value_schema() -> ValueSchema {
		let field = |name: &str, schema: ValueSchema, description: &str| {
			NamedFieldSchema::new(name, schema)
				.with_description(SmolStr::from(description))
		};
		ValueSchema::Struct(StructSchema {
			name: Some("LeftRuntime".into()),
			allow_additional: false,
			fields: vec![
				field(
					"service",
					ValueSchema::String(default()),
					"The runtime's records service.",
				),
				field(
					"term",
					ValueSchema::U64(default()),
					"Which of the runtimes there were it was.",
				),
				field(
					"place",
					ValueSchema::U64(default()),
					"The place up to which its changes were taken or declined.",
				),
			],
			..default()
		})
	}
}

/// `org.beet.runtimeCopy`, in the user's space for a package: one part of the copy
/// their runtime makes there of the records it keeps for them, so the runtime's
/// provider can vanish and another carry on with no more than their sign in.
///
/// A copy is a chain of parts, each holding what changed since the last, read
/// from the first to the last that is [`whole`](Self::whole). A new chain is
/// begun once an old one holds too much that has changed since. Keys sort as
/// the parts follow one another ([`rkey`](Self::rkey)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCopyRecord {
	/// The term of the runtime it is of ([`ActiveRuntimeRecord::term`]).
	pub term: u64,
	/// The chain, by when it was begun.
	pub chain: Tid,
	/// Which of the chain's parts it is, from zero.
	pub part: u32,
	/// The place of the last change in it.
	pub place: u64,
	/// The line of places it is of, which tells a runtime begun again from
	/// the one it was made of.
	pub line: Tid,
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

impl AtprotoRecord for RuntimeCopyRecord {
	const COLLECTION: Nsid = nsid!("org.beet.runtimeCopy");
}

impl RuntimeCopyRecord {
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
			name: Some("RuntimeCopyRecord".into()),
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
				NamedFieldSchema::new(
					"line",
					ValueSchema::string_format(StringFormat::Tid),
				)
				.with_description(SmolStr::from(
					"The line of places it is of.",
				)),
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

	/// The published schema, written by hand, names each field written.
	#[crate::test]
	fn its_schema_names_each_field() {
		let ValueSchema::Struct(schema) = ActiveRuntimeRecord::value_schema()
		else {
			panic!("a record is a struct");
		};
		let service = SmolStr::new_static("did:web:todos.example#beet_records");
		let written = Value::from_serde(&ActiveRuntimeRecord {
			next: Some(service.clone()),
			former: Some(service.clone()),
			source: Some(service.clone()),
			chain: Some(Tid::from_parts(1_700_000_000_000_000, 7)),
			begun_from: Some(1),
			opened: true,
			left: vec![LeftRuntime {
				service: service.clone(),
				term: 1,
				place: 1,
			}],
			uncopied: true,
			..ActiveRuntimeRecord::new(service)
		})
		.unwrap();
		let mut written = written
			.as_map()
			.unwrap()
			.keys()
			.map(ToString::to_string)
			.collect::<Vec<_>>();
		let mut named = schema
			.fields
			.iter()
			.map(|field| field.key.to_string())
			.collect::<Vec<_>>();
		written.sort();
		named.sort();
		written.xpect_eq(named);
	}

	#[crate::test]
	fn keys_sort_as_parts_follow() {
		let chain = Tid::from_parts(1_700_000_000_000_000, 7);
		let part = |term: u64, chain: Tid, part: u32| {
			RuntimeCopyRecord {
				term,
				chain,
				part,
				place: 0,
				line: chain,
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
}
