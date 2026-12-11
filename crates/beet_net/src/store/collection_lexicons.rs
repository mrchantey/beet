//! [`CollectionLexicons`]: the lexicons of collections another package or
//! app defined, read once and kept.
#[cfg(feature = "atproto")]
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;

/// The lexicon of each collection another package or app defined
/// (`<Collection from="public">`), fetched through its authority
/// (`LexiconResolver`, under the `atproto` feature) on first use and kept by
/// NSID with the cid it was read at, so its fields are read once per process.
/// A lexicon that cannot be fetched is refused by name, never guessed.
///
/// A lexicon given up front ([`with_lexicon`](Self::with_lexicon)) stands in
/// for the account publishing it, ie a local fixture for another account.
#[derive(Debug, Default, Clone, Resource)]
pub struct CollectionLexicons {
	/// Each lexicon read, by NSID.
	cache: Arc<Mutex<HashMap<Nsid, CachedLexicon>>>,
}

/// One lexicon as it was read.
#[derive(Debug, Clone)]
struct CachedLexicon {
	/// The content id of the record it was read from.
	cid: SmolStr,
	doc: LexiconDoc,
}

impl CollectionLexicons {
	/// These lexicons with `doc`, read at `cid`, standing in for its
	/// publisher.
	pub fn with_lexicon(
		self,
		cid: impl Into<SmolStr>,
		doc: LexiconDoc,
	) -> Self {
		self.insert(cid.into(), doc);
		self
	}

	fn insert(&self, cid: SmolStr, doc: LexiconDoc) {
		self.cache
			.lock()
			.unwrap()
			.insert(doc.id.clone(), CachedLexicon { cid, doc });
	}

	/// The cid the lexicon of `collection` was read at, `None` before it is.
	pub fn cid(&self, collection: &Nsid) -> Option<SmolStr> {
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
		let cached = self.cache.lock().unwrap().get(collection).cloned();
		let doc = match cached {
			Some(cached) => cached.doc,
			None => self.fetch(collection).await.map_err(|err| {
				bevyhow!(
					"the collection `{collection}` is another's, and its \
					 lexicon cannot be fetched: {err}"
				)
			})?,
		};
		doc.record_schema()
	}

	/// Fetch the lexicon of `collection` through its authority, keeping it.
	#[cfg(feature = "atproto")]
	async fn fetch(&self, collection: &Nsid) -> Result<LexiconDoc> {
		let (_, entry) =
			LexiconResolver::default().resolve_entry(collection).await?;
		self.insert(entry.cid.to_string().into(), entry.value.clone());
		entry.value.xok()
	}

	/// No lexicon is fetched without the `atproto` feature.
	#[cfg(not(feature = "atproto"))]
	async fn fetch(&self, collection: &Nsid) -> Result<LexiconDoc> {
		bevybail!(
			"this runtime reads no lexicon over the network, built without \
			 `atproto`, and `{collection}`'s was not given"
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
		let lexicons = CollectionLexicons::default()
			.with_lexicon("bafyprofile", profile());
		let profile = Nsid::parse("app.bsky.actor.profile").unwrap();
		lexicons
			.record_schema(&profile)
			.await
			.unwrap()
			.default_value()
			.xpect_eq(value!({}));
		lexicons.cid(&profile).unwrap().xpect_eq("bafyprofile");
		CollectionLexicons::default()
			.record_schema(&Nsid::parse("com.example.nothing").unwrap())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`com.example.nothing` is another's");
	}
}
