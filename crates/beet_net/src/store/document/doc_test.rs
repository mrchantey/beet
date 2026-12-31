//! The document conformance suite every [`DocProvider`] runs: [`run`] for
//! what each must answer alike, and a case of its own for each capability one
//! may lack.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// What a document says.
#[derive(
	Debug, Clone, PartialEq, Reflect, LexiconDef, Serialize, Deserialize,
)]
pub struct Words(pub String);

/// A picture beside what it says.
#[derive(
	Debug, Clone, PartialEq, Reflect, LexiconDef, Serialize, Deserialize,
)]
pub struct Photo(pub BlobRef);

/// How far along it is.
#[derive(
	Debug, Clone, PartialEq, Reflect, LexiconDef, Serialize, Deserialize,
)]
#[reflect(DocIndexes)]
pub struct Progress {
	/// From nothing to one.
	pub done: f64,
	/// What it is about.
	pub subject: Option<SmolStr>,
}

impl DocIndexes for Progress {
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::over("progress_by_subject", &Self::DEF, [
			"subject",
		])]
	}
}

impl Progress {
	/// `done`, about nothing.
	pub fn new(done: f64) -> Self {
		Self {
			done,
			subject: None,
		}
	}
}

/// A document saying `words`.
pub fn words(words: impl Into<String>) -> DocumentRecord {
	DocumentRecord::default()
		.with(&Words(words.into()))
		.unwrap()
}

fn path(path: &str) -> FwdPath { FwdPath::new(path).unwrap() }

/// Everything any backing answers alike, beneath folders of its own.
pub async fn run(store: DocStore) {
	round_trip(&store).await;
	crosses_the_limit(&store).await;
	keeps_a_file(&store).await;
	keeps_an_unknown_component(&store).await;
	refuses_a_stale_write(&store).await;
	lists_a_folder(&store).await;
}

/// A file given with the write naming it is read by the document's path, and
/// is still there when that is written again without it given.
async fn keeps_a_file(store: &DocStore) {
	let path = path("files/post");
	let photo = DocumentBlob::new(b"a photo".to_vec(), MediaType::Png);
	let record = words("see it").with(&Photo(photo.blob.clone())).unwrap();
	let write = DocWrite::set(path.clone(), record, Precondition::Absent)
		.with_blobs([photo.clone()]);
	store.apply(vec![write]).await.unwrap();
	store
		.edit(&path, |record| record.insert(&Words("look".into())))
		.await
		.unwrap();
	let Photo(blob) = store
		.get::<Photo>(&path)
		.await
		.unwrap()
		.unwrap()
		.into_value();
	store
		.get_blob(&path, &blob)
		.await
		.unwrap()
		.xpect_eq(photo.bytes);
	store.remove(&path).await.unwrap();
}

/// [`run`] and [`applies_a_batch_whole`].
pub async fn run_all(store: DocStore) {
	applies_a_batch_whole(&store).await;
	run(store).await;
}

/// A document with a short text, a long one and a scene body each read back
/// as written, each version its own.
async fn round_trip(store: &DocStore) {
	let mut scene = SceneBody::root(default());
	for key in ["0/p.0", "0/h1.0", "0/p.1"] {
		scene
			.entities
			.insert(EntityKey::parse(key).unwrap(), default());
	}
	let long = "long ".repeat(40_000);
	let mut with_scene = words("a scene");
	with_scene
		.insert_value(SceneBody::DEF, AtprotoValue::from_serde(&scene).unwrap())
		.unwrap();
	let short = path("round_trip/short");
	store.get::<()>(&short).await.unwrap().xpect_none();
	let cid = store.create(&short, words("short")).await.unwrap();
	store
		.create(
			&path("round_trip/long"),
			words(long.clone()).with(&Progress::new(0.25)).unwrap(),
		)
		.await
		.unwrap();
	store
		.create(&path("round_trip/scene"), with_scene)
		.await
		.unwrap();

	let document = store.get::<Words>(&short).await.unwrap().unwrap();
	document.path().clone().xpect_eq(short.clone());
	document.cid().clone().xpect_eq(cid.clone());
	document.0.as_str().xpect_eq("short");
	let document = store
		.get::<Words>(&path("round_trip/long"))
		.await
		.unwrap()
		.unwrap();
	document.0.as_str().xpect_eq(long.as_str());
	document
		.get::<Progress>()
		.unwrap()
		.xpect_eq(Progress::new(0.25));
	// loaded with nothing asked for, then the one component fetched
	let document = store
		.get::<()>(&path("round_trip/long"))
		.await
		.unwrap()
		.unwrap();
	document
		.get::<Words>()
		.unwrap_err()
		.to_string()
		.xpect_contains("kept in a blob");
	store
		.load::<Words>(&document)
		.await
		.unwrap()
		.0
		.len()
		.xpect_eq(long.len());
	let document = store
		.get::<Words>(&path("round_trip/scene"))
		.await
		.unwrap()
		.unwrap();
	store
		.load::<SceneBody>(&document)
		.await
		.unwrap()
		.xpect_eq(scene);

	// a different version, then none
	let next = store.set(&short, words("shorter")).await.unwrap();
	next.xpect_not_eq(cid);
	store.remove(&short).await.unwrap();
	store.get::<()>(&short).await.unwrap().xpect_none();
	store.remove(&short).await.unwrap();
}

/// A document growing past what its row holds and shrinking back reads the
/// same on either side.
async fn crosses_the_limit(store: &DocStore) {
	let at = path("limit/post");
	store
		.create(&at, words("w").with(&Progress::new(0.5)).unwrap())
		.await
		.unwrap();
	for (len, spilled) in [(80_000, 1), (3, 0), (90_000, 1)] {
		store
			.edit(&at, move |record| record.insert(&Words("w".repeat(len))))
			.await
			.unwrap();
		let document = store.get::<()>(&at).await.unwrap().unwrap();
		document.record().spilled().unwrap().len().xpect_eq(spilled);
		let document =
			store.get::<(Words, Progress)>(&at).await.unwrap().unwrap();
		document.0.0.len().xpect_eq(len);
		document.1.clone().xpect_eq(Progress::new(0.5));
	}
	// an edit of what is beside it leaves the blob named
	store
		.edit(&at, |record| record.insert(&Progress::new(1.)))
		.await
		.unwrap();
	let document = store.get::<(Words, Progress)>(&at).await.unwrap().unwrap();
	document.0.0.len().xpect_eq(90_000);
	document.1.done.xpect_eq(1.);
}

/// An edit keeps a component no type here reads, its floats included.
async fn keeps_an_unknown_component(store: &DocStore) {
	let at = path("unknown/item");
	let price = DefId::parse("com.example.shop#price").unwrap();
	let value = AtprotoValue::from_serde(&value!({ "dollars": 5.25 })).unwrap();
	let mut record = words("a chair");
	record.insert_value(price.clone(), value.clone()).unwrap();
	store.create(&at, record).await.unwrap();
	store
		.edit(&at, |record| record.insert(&Words("a stool".into())))
		.await
		.unwrap();
	let document = store.get::<Words>(&at).await.unwrap().unwrap();
	document.0.as_str().xpect_eq("a stool");
	document
		.record()
		.get_value(&price)
		.cloned()
		.xpect_eq(Some(value));
}

/// A write over a version since replaced is a conflict naming the path, and
/// writes nothing.
async fn refuses_a_stale_write(store: &DocStore) {
	let at = path("stale/item");
	let first = store.create(&at, words("first")).await.unwrap();
	store.set(&at, words("second")).await.unwrap();
	for err in [
		store.create(&at, words("again")).await.unwrap_err(),
		store
			.set_if(&at, words("third"), Precondition::Matches(first.clone()))
			.await
			.unwrap_err(),
		store
			.remove_if(&at, Precondition::Matches(first))
			.await
			.unwrap_err(),
	] {
		TableError::is_conflict(&err).xpect_true();
		err.to_string().xpect_contains("stale/item");
	}
	store
		.get::<Words>(&at)
		.await
		.unwrap()
		.unwrap()
		.0
		.as_str()
		.xpect_eq("second");
}

/// A folder's documents and no other's come by name, a page at a time either
/// way, between two of them where asked.
async fn lists_a_folder(store: &DocStore) {
	for name in [
		"chat/posts/a",
		"chat/posts/b",
		"chat/posts/c",
		"chat/posts/d",
		"chat/actors/ann",
		"chatter/posts/z",
	] {
		store
			.create(&path(&format!("lists/{name}")), words(name))
			.await
			.unwrap();
	}
	let posts = path("lists/chat/posts");
	let names = async |scan: DocScan| {
		store
			.list_all::<Words>(scan)
			.await
			.unwrap()
			.into_iter()
			.map(|document| {
				document
					.path()
					.as_str()
					.xref()
					.xpect_eq(format!("lists/{}", document.0).as_str());
				document.path().segments().last().unwrap().to_string()
			})
			.collect::<Vec<_>>()
			.join(" ")
	};
	let beneath = |folder: &FwdPath| DocScan::beneath(folder.clone());
	names(beneath(&posts)).await.xpect_eq("a b c d");
	names(beneath(&posts).limit(3).reverse())
		.await
		.xpect_eq("d c b a");
	names(beneath(&posts).after(posts.join(&path("b"))))
		.await
		.xpect_eq("c d");
	names(
		beneath(&posts)
			.from(posts.join(&path("b")))
			.before(posts.join(&path("d"))),
	)
	.await
	.xpect_eq("b c");
	names(beneath(&path("lists/chat")))
		.await
		.xpect_eq("ann a b c d");
	names(beneath(&path("lists/nobody"))).await.xpect_eq("");
	// one page alone, and where the next begins
	let page = store
		.list::<Words>(beneath(&posts).limit(2).reverse())
		.await
		.unwrap();
	page.rows.len().xpect_eq(2);
	let page = store
		.list::<Words>(
			beneath(&posts).limit(2).reverse().with_cursor(page.cursor),
		)
		.await
		.unwrap();
	page.rows[0].0.as_str().xpect_eq("chat/posts/b");
}

/// Every write of a batch lands or none does, for a backing with
/// [`Capability::AtomicApply`].
pub async fn applies_a_batch_whole(store: &DocStore) {
	let at = |name: &str| path(&format!("batch/{name}"));
	store.create(&at("one"), words("one")).await.unwrap();
	let set = |name: &str, over: Precondition| {
		DocWrite::set(at(name), words("next"), over)
	};
	store
		.apply(vec![
			set("two", Precondition::Absent),
			set("one", Precondition::Absent),
		])
		.await
		.unwrap_err()
		.xmap(|err| TableError::is_conflict(&err))
		.xpect_true();
	store.get::<()>(&at("two")).await.unwrap().xpect_none();
	let cids = store
		.apply(vec![
			set("two", Precondition::Absent),
			DocWrite::remove(at("one"), Precondition::Any),
		])
		.await
		.unwrap();
	cids[1].clone().xpect_none();
	let two = store.get::<()>(&at("two")).await.unwrap().unwrap();
	Some(two.cid().clone()).xpect_eq(cids[0].clone());
	store.get::<()>(&at("one")).await.unwrap().xpect_none();
}
