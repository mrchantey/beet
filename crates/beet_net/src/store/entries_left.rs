//! [`EntriesLeft`]: the saved entries a collection's changed fields leave
//! behind.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// The saved entries of one collection that no longer fit one of its fields,
/// counted and never quoted.
///
/// A change of a `<Collection>`'s fields rewrites nothing saved, so an entry
/// saved before it may hold a field since renamed, or a word since taken out.
/// Nothing is lost by it, so this is said and never refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypePath)]
pub struct EntriesLeft {
	/// The collection.
	pub collection: Nsid,
	/// The field, dotted through nested ones with `[]` for an item's.
	pub field: SmolStr,
	/// How it no longer fits.
	pub misfit: EntryMisfit,
	/// How many entries.
	pub entries: usize,
}

/// How a saved entry no longer fits its collection's fields.
#[derive(
	Debug,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Serialize,
	Deserialize,
	TypePath,
)]
pub enum EntryMisfit {
	/// It holds a field the collection no longer declares.
	Undeclared,
	/// It holds a value the field no longer takes.
	Refused,
}

impl EntriesLeft {
	/// The guide to changing a list's fields, which every line names.
	pub const GUIDE: &'static str =
		"https://beet.org/docs/how-to/change-a-list";
	/// How many entries are checked before other work has its turn.
	const ENTRIES_AT_ONCE: usize = 64;

	/// Read every saved entry of the collection `decl` declares in `store`
	/// against its fields, one answer for each field and misfit.
	///
	/// An entry is judged as a change of it would be: a field declared since
	/// reads its default, so is never one left behind.
	///
	/// ## Errors
	/// Errors where the store does not answer.
	pub async fn read(
		store: &TableStore,
		decl: &CollectionDecl,
	) -> Result<Vec<Self>> {
		let Some(fields) = &decl.fields else {
			return Ok(Vec::new());
		};
		let rows = store
			.scan_all(decl.name.as_str(), Scan::default())
			.await?
			.into_iter();
		let mut counts = BTreeMap::<(SmolStr, EntryMisfit), usize>::default();
		for (idx, row) in rows.enumerate() {
			if idx % Self::ENTRIES_AT_ONCE == Self::ENTRIES_AT_ONCE - 1 {
				async_ext::yield_now().await;
			}
			let (key, _, row) = row.into_parts();
			// one that does not read at all is its own failure, said as it
			// is read
			let Ok(entry) = Rkey::parse(key.as_str()).and_then(|key| {
				StoredRecord::from_row(key, row.into_json_form())
			}) else {
				continue;
			};
			let found = fields
				.validate_stored_in(
					SchemaResolver::default(),
					&mut decl.complete(entry.value),
				)
				.await;
			let refused = found
				.refused
				.iter()
				.map(|error| (&error.path, EntryMisfit::Refused));
			// a field misfitting twice in one entry is one entry's
			for misfit in found
				.undeclared
				.iter()
				.map(|path| (path, EntryMisfit::Undeclared))
				.chain(refused)
				.map(|(path, misfit)| (Self::field(fields, path), misfit))
				.collect::<BTreeSet<_>>()
			{
				*counts.entry(misfit).or_default() += 1;
			}
		}
		counts
			.into_iter()
			.map(|((field, misfit), entries)| Self {
				collection: decl.name.clone(),
				field,
				misfit,
				entries,
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// What the entries `store` keeps of the collection `decl` declares leave
	/// to say: everything still left behind as a server `starts`, and after
	/// that only what a change of the fields newly leaves.
	///
	/// The entries are read where the fields are others than they were at the
	/// last read, or something was left behind by then, so one since put right
	/// is no longer said. What the fields were is kept beside the list
	/// ([`CollectionFields`]); where the entries cannot be read, what was
	/// left at the last read is answered.
	///
	/// ## Errors
	/// Errors where the entries are read for the first time under these
	/// fields and the store does not answer.
	pub async fn follow(
		store: &TableStore,
		decl: &CollectionDecl,
		starts: bool,
	) -> Result<Vec<Self>> {
		let Some(fields) = CollectionFields::digest(decl)? else {
			return Ok(Vec::new());
		};
		let table = store.table::<CollectionFields>();
		let kept = table
			.get(decl.name.as_str())
			.await?
			.filter(|kept| kept.fields == fields);
		if let Some(kept) = &kept
			&& (kept.left.is_empty() || !starts)
		{
			return Ok(Vec::new());
		}
		let left = match (Self::read(store, decl).await, &kept) {
			(Err(_), Some(kept)) => return kept.left.clone().xok(),
			(left, _) => left?,
		};
		let read = CollectionFields {
			collection: decl.name.clone(),
			fields,
			left,
		};
		if kept.as_ref() != Some(&read) {
			table.put(read.clone()).await?;
		}
		read.left.xok()
	}

	/// The field of `schema` at `path`, in the schema's words alone: a key an
	/// entry wrote, ie a map's, is an item's like a list's.
	fn field(schema: &ValueSchema, path: &FieldPath) -> SmolStr {
		let mut field = String::new();
		for (idx, segment) in path.iter().enumerate() {
			let holder = schema.get_field_schema(&path[..idx]).ok();
			let is_field = !holder.is_some_and(|holder| {
				matches!(
					holder.through_references(default()),
					ValueSchema::Map(_) | ValueSchema::Any
				)
			});
			match segment {
				FieldSegment::ObjectKey(key) if is_field => {
					if !field.is_empty() {
						field.push('.');
					}
					field.push_str(key);
				}
				_ => field.push_str("[]"),
			}
		}
		field.into()
	}
}

impl core::fmt::Display for EntriesLeft {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let Self {
			collection,
			field,
			misfit,
			entries,
		} = self;
		let (entries, holds, takes) = match entries {
			1 => ("1 entry".into(), "holds", "takes"),
			entries => (format!("{entries} entries"), "hold", "take"),
		};
		match misfit {
			EntryMisfit::Undeclared => write!(
				f,
				"{entries} of `{collection}` {holds} `{field}`, which is no \
				 longer one of its fields: no page shows it, and it is still \
				 answered to whoever may read the list"
			),
			EntryMisfit::Refused => write!(
				f,
				"{entries} of `{collection}` {holds} a `{field}` its fields \
				 no longer allow, and {takes} no change until it is set to \
				 one they do"
			),
		}?;
		write!(f, ", see {}", Self::GUIDE)
	}
}

/// What a collection's fields were as its entries were last read against them
/// ([`EntriesLeft::follow`]), and what they left behind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct CollectionFields {
	/// The collection, its row's key.
	collection: Nsid,
	/// The digest of its fields.
	fields: SmolStr,
	/// What they left behind.
	left: Vec<EntriesLeft>,
}

impl CollectionFields {
	/// The digest of `decl`'s fields, `None` where it declares none.
	fn digest(decl: &CollectionDecl) -> Result<Option<SmolStr>> {
		decl.fields
			.as_ref()
			.map(|fields| {
				Value::from_serde(fields)?
					.to_string()
					.as_bytes()
					.xmap(digest_ext::stable_id)
					.xok()
			})
			.transpose()
	}
}

/// Kept apart from the package's collections, as a [`RecordWriter`]'s own log
/// is.
impl TableStoreRow for CollectionFields {
	fn table_name() -> SmolStr { "collection_fields".into() }
	fn key(&self) -> TableKey { self.collection.as_str().into() }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A collection of `fields`.
	fn decl(fields: Vec<NamedFieldSchema>) -> CollectionDecl {
		CollectionDecl {
			fields: Some(ValueSchema::Struct(StructSchema {
				fields,
				..default()
			})),
			..RecordWriter::counter_decl()
		}
	}

	fn text(name: &str) -> NamedFieldSchema {
		NamedFieldSchema::new(name, ValueSchema::String(default()))
	}

	fn number(name: &str) -> NamedFieldSchema {
		NamedFieldSchema::new(name, ValueSchema::U64(default()))
	}

	/// Tables holding `entries` of [`decl`]'s collection.
	async fn holding(
		decl: &CollectionDecl,
		entries: impl IntoIterator<Item = Value>,
	) -> TableStore {
		let store = TableStore::new(InMemoryTableStore::new());
		for (idx, value) in entries.into_iter().enumerate() {
			let row = StoredRecord {
				key: Rkey::parse(&format!("entry{idx}")).unwrap(),
				value,
				author: None,
				labels: Vec::new(),
			}
			.into_row(&decl.name)
			.unwrap();
			store
				.put(decl.name.as_str(), row, Precondition::Absent)
				.await
				.unwrap();
		}
		store
	}

	async fn said(
		store: &TableStore,
		decl: &CollectionDecl,
		starts: bool,
	) -> Vec<String> {
		EntriesLeft::follow(store, decl, starts)
			.await
			.unwrap()
			.iter()
			.map(ToString::to_string)
			.collect()
	}

	/// A field renamed and one of another kind are each said once, with how
	/// many entries hold it, and nothing an entry wrote.
	#[beet_core::test]
	async fn counts_what_no_longer_fits() {
		let before = decl(vec![text("title"), text("pages")]);
		let store = holding(&before, [
			value!({ "title": "secret", "pages": "many" }),
			value!({ "title": "secret" }),
		])
		.await;
		said(&store, &before, true).await.xpect_empty();
		let after = decl(vec![text("summary"), number("pages")]);
		let lines = said(&store, &after, true).await;
		lines
			.join("\n")
			.xpect_contains("hold `title`, which is no longer one of its fields")
			.xpect_contains("2 entries of")
			.xpect_contains("1 entry of")
			.xpect_contains("holds a `pages` its fields no longer allow")
			.xpect_contains(EntriesLeft::GUIDE)
			.xnot()
			.xpect_contains("secret");
		lines.len().xpect_eq(2);
		// going back is the same change the other way
		said(&store, &before, true).await.xpect_empty();
	}

	/// What is left is said at each start until it is put right, and only at
	/// a start where the fields are as they were.
	#[beet_core::test]
	async fn says_it_until_it_is_settled() {
		let before = decl(vec![text("title")]);
		let store = holding(&before, [value!({ "title": "one" })]).await;
		let after = decl(vec![text("summary")]);
		for (starts, lines) in [(false, 1), (false, 0), (true, 1)] {
			said(&store, &after, starts).await.len().xpect_eq(lines);
		}
		let key = Rkey::parse("entry0").unwrap();
		let row = StoredRecord {
			key,
			value: value!({ "summary": "one" }),
			author: None,
			labels: Vec::new(),
		}
		.into_row(&after.name)
		.unwrap();
		store
			.put(after.name.as_str(), row, Precondition::Any)
			.await
			.unwrap();
		said(&store, &after, true).await.xpect_empty();
	}

	/// A key an entry wrote in a map is no field's name.
	#[beet_core::test]
	async fn names_no_key_an_entry_wrote() {
		let votes = |value: ValueSchema| {
			decl(vec![NamedFieldSchema::new(
				"votes",
				ValueSchema::Map(MapSchema::uniform(value)),
			)])
		};
		let store = holding(&votes(ValueSchema::String(default())), [
			value!({ "votes": { "ada": "yes" } }),
		])
		.await;
		said(&store, &votes(ValueSchema::U64(default())), true)
			.await
			.join("")
			.xpect_contains("`votes[]`")
			.xnot()
			.xpect_contains("ada");
	}
}
