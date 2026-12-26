//! [`CollectionLexicons`]: the lexicons of collections and shapes another
//! package or app defined, read once and kept.
#[cfg(feature = "atproto")]
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;

/// The lexicon of each collection another package or app defined
/// (`<Collection from="public">`), and of each shape one publishes
/// ([`SchemaDef`]), fetched through its authority (`LexiconResolver`, under
/// the `atproto` feature) on first use and kept by NSID with the cid it was
/// read at, so each is read once per process. A lexicon that cannot be
/// fetched is refused by name, never guessed.
///
/// A lexicon given up front ([`with_lexicon`](Self::with_lexicon)) stands in
/// for the account publishing it, ie a local fixture for another account.
#[derive(Debug, Default, Clone, Resource)]
pub struct CollectionLexicons {
	/// Each lexicon read, by NSID.
	cache: Arc<Mutex<HashMap<Nsid, CachedLexicon>>>,
	/// Whether only the lexicons given are read.
	offline: bool,
}

/// One lexicon as it was read.
#[derive(Debug, Clone)]
struct CachedLexicon {
	/// The content id of the record it was read from.
	cid: Cid,
	doc: LexiconDoc,
}

impl CollectionLexicons {
	/// Lexicons that fetch nothing, answering only those given.
	pub fn offline() -> Self {
		Self {
			offline: true,
			..default()
		}
	}

	/// These lexicons with `doc` standing in for its publisher.
	pub fn with_lexicon(self, doc: LexiconDoc) -> Self {
		let cid = AtprotoValue::from_serde(&doc)
			.expect("a lexicon serializes")
			.cid();
		self.insert(cid, doc);
		self
	}

	fn insert(&self, cid: Cid, doc: LexiconDoc) {
		self.cache
			.lock()
			.unwrap()
			.insert(doc.id.clone(), CachedLexicon { cid, doc });
	}

	/// The cid the lexicon of `collection` was read at, `None` before it is.
	pub fn cid(&self, collection: &Nsid) -> Option<Cid> {
		self.cache
			.lock()
			.unwrap()
			.get(collection)
			.map(|cached| cached.cid.clone())
	}

	/// The record schema the lexicon of `collection` declares, fetched the
	/// first time it is asked for.
	///
	/// ## Errors
	/// Errors naming the collection when its lexicon cannot be fetched, or
	/// declares no record.
	pub async fn record_schema(
		&self,
		collection: &Nsid,
	) -> Result<ValueSchema> {
		self.read(collection)
			.await
			.map_err(|err| {
				bevyhow!(
					"the collection `{collection}` is another's, and its \
					 lexicon cannot be fetched: {err}"
				)
			})?
			.1
			.record_schema()
	}

	/// The lexicon `id` and the cid it was read at, fetched the first time
	/// it is asked for.
	///
	/// ## Errors
	/// Errors when it was not given and cannot be fetched.
	pub async fn read(&self, id: &Nsid) -> Result<(Cid, LexiconDoc)> {
		let cached = self.cache.lock().unwrap().get(id).cloned();
		match cached {
			Some(cached) => (cached.cid, cached.doc).xok(),
			None if self.offline => bevybail!(
				"no lexicon is fetched here, and `{id}`'s was not given"
			),
			None => {
				let (cid, doc) = self.fetch(id).await?;
				self.insert(cid.clone(), doc.clone());
				(cid, doc).xok()
			}
		}
	}

	/// Fetch the lexicon `id` through its authority.
	#[cfg(feature = "atproto")]
	async fn fetch(&self, id: &Nsid) -> Result<(Cid, LexiconDoc)> {
		let (_, entry) = LexiconResolver::default().resolve_entry(id).await?;
		(entry.cid, entry.value).xok()
	}

	/// No lexicon is fetched without the `atproto` feature.
	#[cfg(not(feature = "atproto"))]
	async fn fetch(&self, id: &Nsid) -> Result<(Cid, LexiconDoc)> {
		bevybail!(
			"this runtime reads no lexicon over the network, built without \
			 `atproto`, and `{id}`'s was not given"
		)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A profile's lexicon as its publisher declares it.
	fn profile() -> LexiconDoc {
		let mut set = LexiconSet::default();
		set.insert_collection(
			&Nsid::parse("app.bsky.actor.profile").unwrap(),
			"literal:self",
			&ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new(
						"displayName",
						ValueSchema::String(default()),
					)
					.optional(),
				],
				..default()
			}),
		)
		.unwrap();
		set.get("app.bsky.actor.profile").unwrap().clone()
	}

	#[beet_core::test]
	async fn reads_a_given_lexicon_and_refuses_a_missing_one() {
		let lexicons = CollectionLexicons::offline().with_lexicon(profile());
		let profile = Nsid::parse("app.bsky.actor.profile").unwrap();
		lexicons
			.record_schema(&profile)
			.await
			.unwrap()
			.default_value()
			.xpect_eq(value!({}));
		lexicons.cid(&profile).unwrap().xpect_eq(
			AtprotoValue::from_serde(&self::profile()).unwrap().cid(),
		);
		CollectionLexicons::offline()
			.record_schema(&Nsid::parse("com.example.nothing").unwrap())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`com.example.nothing` is another's");
	}
}
