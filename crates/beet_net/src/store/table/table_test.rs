//! The table conformance suite every [`TableProvider`] runs: [`run`] for a
//! backend holding any table, [`run_records`] for one holding record tables
//! only (a PDS).
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A row keyed by a string it carries, in a table it names itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct NamedRow {
	/// The row's key.
	pub key: String,
	/// A counter or tag.
	pub value: i64,
}

impl NamedRow {
	/// The row `key` holding `value`.
	pub fn new(key: impl Into<String>, value: i64) -> Self {
		Self {
			key: key.into(),
			value,
		}
	}
}

impl TableStoreRow for NamedRow {
	fn table_name() -> SmolStr { "named_rows".into() }
	fn key(&self) -> TableKey { self.key.as_str().into() }
}

/// A second table, to prove tables disjoint and batches spanning them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct OtherRow {
	/// The row's key.
	pub key: String,
}

impl TableStoreRow for OtherRow {
	fn table_name() -> SmolStr { "other_rows".into() }
	fn key(&self) -> TableKey { self.key.as_str().into() }
}

/// A row with a secondary index over two of its fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct IndexedRow {
	/// The row's key.
	pub key: String,
	/// The first indexed field, any scalar.
	pub group: Value,
	/// The second indexed field.
	pub rank: i64,
}

/// A plain table rather than a collection, so its rows hold any value, a
/// float beyond the data model's included.
impl TableStoreRow for IndexedRow {
	fn table_name() -> SmolStr { "indexed_rows".into() }
	fn key(&self) -> TableKey { self.key.as_str().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![
			TableIndex::new("by_group", ["group", "rank"]),
			TableIndex::new("by_rank", ["rank"]),
		]
	}
}

/// A row naming a blob.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct NamedBlob {
	key: String,
	blob: BlobRef,
}

impl TableStoreRow for NamedBlob {
	fn table_name() -> SmolStr { "named_blobs".into() }
	fn key(&self) -> TableKey { self.key.as_str().into() }
}

/// A record body, a float among its fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct Note {
	/// The note's text.
	pub text: String,
	/// A float, which crosses as the data model's float object.
	pub scale: f64,
}

impl AtprotoRecord for Note {
	const COLLECTION: Nsid = nsid!("com.example.note");
}

/// A record body naming another collection than its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct Mislabeled {
	#[serde(rename = "$type")]
	/// The collection it claims.
	pub r#type: SmolStr,
}

impl AtprotoRecord for Mislabeled {
	const COLLECTION: Nsid = nsid!("com.example.note");
}

/// Values in ascending order, every kind an index holds, ties across
/// kinds and the integers a float cannot represent included.
pub fn ordered_values() -> Vec<Value> {
	vec![
		Value::Null,
		Value::Float(-1e300),
		Value::Int(i64::MIN),
		Value::Int(-9_007_199_254_740_993),
		Value::Float(-9_007_199_254_740_992.0),
		Value::Int(-3),
		Value::Float(-0.5),
		Value::Int(0),
		Value::Float(0.25),
		Value::Int(1),
		Value::Float(1.5),
		Value::Int(9_007_199_254_740_992),
		Value::Int(9_007_199_254_740_993),
		Value::Int(i64::MAX),
		Value::Float(1e300),
		Value::Str("".into()),
		Value::Str("\0".into()),
		Value::Str("A".into()),
		Value::Str("Z".into()),
		Value::Str("a".into()),
		Value::Str("a\0b".into()),
		Value::Str("ab".into()),
		Value::Str("é".into()),
		Value::Str("日本".into()),
	]
}

/// Keys whose byte order differs from any case-folded, numeric or
/// code-point-insensitive order, in byte order.
pub fn ordered_keys() -> Vec<&'static str> {
	let mut keys = vec![
		"10", "9", "A", "B", "Z", "_", "a", "aa", "b", "z", "~", "é", "ê",
		"日本", "😀",
	];
	keys.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
	keys
}

/// The url of `path` on a Worker under `wrangler dev`.
#[cfg(feature = "std")]
pub fn wrangler_dev_url(path: &str) -> String {
	format!("http://127.0.0.1:8787/{path}")
}

/// A client of the `{ServeTables}` a Worker under `wrangler dev` mounts at
/// `path` on `127.0.0.1:8787`, signing with this launch's runtime key record,
/// which the Worker is started with from the same shell (`--var
/// BEET_RUNTIME_KEY:$BEET_RUNTIME_KEY`), so both hold one ring.
///
/// ## Panics
/// Panics naming the record when this launch has none, since a key minted
/// here is one the Worker never holds.
#[cfg(feature = "std")]
pub async fn wrangler_dev(path: &str) -> TableWireClient {
	wrangler_dev_mount(wrangler_dev_url(path)).await
}

/// [`wrangler_dev`] at the mount `url`, for a Worker beside the one there.
#[cfg(feature = "std")]
pub async fn wrangler_dev_mount(url: String) -> TableWireClient {
	if env_ext::var(RuntimeKey::ENV).is_err() {
		panic!(
			"no `{}` in this launch: set it in the shell that starts the \
			 Worker and runs the test, drawn from `SecretValue::ALPHABET` \
			 (`export {0}=$(tr -dc 'a-km-zA-HJ-NP-Z2-9' < /dev/urandom | head \
			 -c 32)`, then `wrangler dev --var {0}:${0}`)",
			RuntimeKey::ENV
		);
	}
	TableWireClient::connect(
		TableWireTransport::http(
			url,
			RuntimeKeyClient::new(RuntimeKeyring::local(
				RuntimeKey::LABEL,
				RuntimeKey::ENV,
			)),
		)
		.unwrap(),
	)
	.await
	.unwrap()
}

/// A local server answering `serve` behind a fresh memory keyring's
/// verify, as `{ServeTables}` stands behind `RequireRuntimeKey`: its url and
/// the keyring a client signs with.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub async fn signed_mount<Fut>(
	serve: impl 'static + Send + Sync + Clone + Fn(Request) -> Fut,
) -> (String, RuntimeKeyring)
where
	Fut: 'static + Send + Future<Output = Response>,
{
	let keyring = RuntimeKeyring::memory(RuntimeKey::LABEL).unwrap();
	let verifier = keyring.clone();
	let url = HttpServer::spawn_test(exchange_ext::handler_async(
		move |request: Request| {
			let (verifier, serve) = (verifier.clone(), serve.clone());
			async move {
				match verifier.verify(request).await {
					Ok(request) => serve(request).await,
					Err(refusal) => refusal.into_response(),
				}
			}
		},
	))
	.await;
	(url, keyring)
}

/// A signed client of [`signed_mount`] serving `serve`.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub async fn signed_client<Fut>(
	serve: impl 'static + Send + Sync + Clone + Fn(Request) -> Fut,
) -> TableWireClient
where
	Fut: 'static + Send + Future<Output = Response>,
{
	let (url, keyring) = signed_mount(serve).await;
	TableWireClient::connect(
		TableWireTransport::http(&url, RuntimeKeyClient::new(keyring)).unwrap(),
	)
	.await
	.unwrap()
}

/// Runs the whole suite against `store`, a backend holding any table,
/// leaving it removed.
pub async fn run(store: TableStore) {
	store.store_remove().await.ok();
	store.store_try_create().await.unwrap();
	run_rows(&store).await;
	store.store_remove().await.unwrap();
}

/// Runs every case but the store's lifecycle, for a store whose creation and
/// removal are its operator's (a Worker's bucket binding), leaving it as
/// empty as it found it.
pub async fn run_rows(store: &TableStore) {
	let store = store.clone();
	round_trip(&store).await;
	preconditions(&store).await;
	concurrent_writes(&store).await;
	scans(&store).await;
	partitions(&store).await;
	tables(&store).await;
	records(&store).await;
	atomic_apply(&store).await;
	indexes(&store).await;
	an_index_added_finds_every_row(&store).await;
	index_paths(&store).await;
	expiry(&store).await;
	row_blobs(&store).await;
}

/// Runs the cases a record-only backend (a PDS) answers: record tables,
/// their preconditions and scans, everything keyed by rkey.
pub async fn run_records(store: TableStore) {
	records(&store).await;
	let notes = store.table::<Rkeyed<Note>>();
	let note = |key: &str, text: &str| {
		Rkeyed::new(Rkey::parse(key).unwrap(), Note {
			text: text.into(),
			scale: 1.0,
		})
	};
	let cid = notes.push(note("a", "one")).await.unwrap();
	notes.push(note("a", "two")).await.xpect_conflict();
	notes
		.put_if(note("a", "two"), Precondition::Matches(Cid::raw(b"x")))
		.await
		.xpect_conflict();
	notes
		.put_if(note("a", "two"), Precondition::Matches(cid))
		.await
		.unwrap();
	for key in ["b", "c", "d"] {
		notes.push(note(key, key)).await.unwrap();
	}
	let page = notes.scan(Scan::default().limit(2)).await.unwrap();
	page.rows.len().xpect_eq(2);
	notes
		.scan_all(Scan::default().reverse())
		.await
		.unwrap()
		.into_iter()
		.map(|note| note.rkey().to_string())
		.collect::<Vec<_>>()
		.xpect_eq(vec!["d", "c", "b", "a"]);
	for key in ["a", "b", "c", "d"] {
		notes.remove(key).await.unwrap();
	}
}

/// What a conflict asserts.
trait XpectConflict {
	fn xpect_conflict(self);
}
impl<T: core::fmt::Debug> XpectConflict for Result<T> {
	#[track_caller]
	fn xpect_conflict(self) {
		let err = self.unwrap_err();
		if !TableError::is_conflict(&err) {
			panic!("expected a conflict, found: {err}");
		}
	}
}

/// What a refusal of `capability` asserts.
#[track_caller]
fn xpect_unsupported<T: core::fmt::Debug>(
	result: Result<T>,
	capability: Capability,
) {
	let err = result.unwrap_err();
	match TableError::of(&err) {
		Some(TableError::Unsupported {
			capability: refused,
			..
		}) if *refused == capability => {}
		_ => panic!("expected {capability} refused, found: {err}"),
	}
}

async fn round_trip(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	rows.name().xpect_eq("named_rows");
	rows.get("missing").await.unwrap().xpect_none();
	rows.exists("missing").await.unwrap().xpect_false();
	let row = NamedRow::new("one", 7);
	let cid = rows.put(row.clone()).await.unwrap();
	cid.clone()
		.xpect_eq(Row::from_serde(&row).unwrap().cid().unwrap());
	rows.get("one").await.unwrap().xpect_eq(Some(row.clone()));
	rows.get_with_cid("one")
		.await
		.unwrap()
		.xpect_eq(Some((row.clone(), cid.clone())));
	// the erased read answers the cid stored, not one recomputed
	let stored = store.get("named_rows", "one").await.unwrap().unwrap();
	stored.cid().clone().xpect_eq(cid);
	stored.key().as_str().xpect_eq("one");
	// bytes, floats at their extremes, the widest integers, nesting and an
	// empty map survive
	let rich = Row::from_value(value!({
		"bytes": (Value::Bytes(vec![0, 159, 255])),
		"float": 0.5,
		"floats": [(1e300), (f64::MIN_POSITIVE)],
		"max": (u64::MAX),
		"negative": (-3i64),
		"nested": { "list": [true, null, "text"], "empty": {} }
	}))
	.unwrap();
	let rich = StoredRow::new("rich", rich).unwrap();
	store
		.put("named_rows", rich.clone(), Precondition::Any)
		.await
		.unwrap();
	let back = store.get("named_rows", "rich").await.unwrap().unwrap();
	back.cid().clone().xpect_eq(rich.cid().clone());
	back.row().cid().unwrap().xpect_eq(rich.cid().clone());
	// tables are disjoint
	store
		.table::<OtherRow>()
		.list()
		.await
		.unwrap()
		.xpect_empty();
	rows.list()
		.await
		.unwrap()
		.xpect_eq(vec![TableKey::from("one"), TableKey::from("rich")]);
	rows.remove("one").await.unwrap();
	rows.remove("rich").await.unwrap();
	// removing a missing row under `Any` succeeds
	rows.remove("one").await.unwrap();
	rows.get("one").await.unwrap().xpect_none();
}

async fn preconditions(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	// absent on an existing row
	let first = rows.push(NamedRow::new("k", 1)).await.unwrap();
	rows.push(NamedRow::new("k", 2)).await.xpect_conflict();
	let err = rows.push(NamedRow::new("k", 2)).await.unwrap_err();
	match TableError::of(&err) {
		Some(TableError::Conflict {
			table, key, found, ..
		}) => {
			table.as_str().xpect_eq("named_rows");
			key.as_str().xpect_eq("k");
			found.clone().xpect_eq(Some(first.clone()));
		}
		_ => panic!("expected a conflict, found {err}"),
	}
	rows.get("k").await.unwrap().unwrap().value.xpect_eq(1);
	// matches the current row
	let second = rows
		.put_if(NamedRow::new("k", 2), Precondition::Matches(first.clone()))
		.await
		.unwrap();
	// matches a changed row
	rows.put_if(NamedRow::new("k", 3), Precondition::Matches(first.clone()))
		.await
		.xpect_conflict();
	rows.get("k").await.unwrap().unwrap().value.xpect_eq(2);
	// matches a missing row
	rows.put_if(
		NamedRow::new("gone", 1),
		Precondition::Matches(first.clone()),
	)
	.await
	.xpect_conflict();
	rows.exists("gone").await.unwrap().xpect_false();
	// any
	rows.put(NamedRow::new("k", 4)).await.unwrap();
	// removes
	rows.remove_if("k", Precondition::Matches(second))
		.await
		.xpect_conflict();
	rows.remove_if("k", Precondition::Absent)
		.await
		.xpect_conflict();
	let current = rows.get_with_cid("k").await.unwrap().unwrap().1;
	rows.remove_if("k", Precondition::Matches(current))
		.await
		.unwrap();
	rows.remove_if("k", Precondition::Absent).await.unwrap();
	rows.remove_if("k", Precondition::Matches(first))
		.await
		.xpect_conflict();
}

/// Many writers each read, increment and conditionally write one counter,
/// retrying on conflict: under conditional writes no increment is lost.
async fn concurrent_writes(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	rows.put(NamedRow::new("counter", 0)).await.unwrap();
	let writers = 8;
	let increments = 3;
	(0..writers)
		.map(|_| {
			let rows = rows.clone();
			async move {
				for _ in 0..increments {
					loop {
						let (mut row, cid) =
							rows.get_with_cid("counter").await?.unwrap();
						row.value += 1;
						// yield between the read and the write, so writers
						// interleave even on a single threaded executor
						async_ext::yield_now().await;
						match rows.put_if(row, Precondition::Matches(cid)).await
						{
							Ok(_) => break,
							Err(err) if TableError::is_conflict(&err) => {}
							Err(err) => return Err(err),
						}
					}
				}
				Ok::<_, BevyError>(())
			}
		})
		.xmap(async_ext::try_join_all)
		.await
		.unwrap();
	rows.get("counter")
		.await
		.unwrap()
		.unwrap()
		.value
		.xpect_eq(writers * increments);
	rows.remove("counter").await.unwrap();
}

async fn scans(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	let keys = ordered_keys();
	// written out of order
	for (idx, key) in keys.iter().enumerate().rev() {
		rows.put(NamedRow::new(*key, idx as i64)).await.unwrap();
	}
	let key_of = |rows: Vec<NamedRow>| {
		rows.into_iter().map(|row| row.key).collect::<Vec<_>>()
	};
	// the whole table in byte order, either direction
	key_of(rows.get_all().await.unwrap()).xpect_eq(keys.clone());
	let mut reversed = keys.clone();
	reversed.reverse();
	key_of(rows.scan_all(Scan::default().reverse()).await.unwrap())
		.xpect_eq(reversed.clone());
	// bounds
	let between = |from: &str, to: &str| {
		keys.iter()
			.filter(|key| {
				key.as_bytes() >= from.as_bytes()
					&& key.as_bytes() <= to.as_bytes()
			})
			.copied()
			.collect::<Vec<_>>()
	};
	key_of(
		rows.scan_all(Scan::default().from("B").through("b"))
			.await
			.unwrap(),
	)
	.xpect_eq(between("B", "b"));
	key_of(
		rows.scan_all(Scan::default().after("B").before("b"))
			.await
			.unwrap(),
	)
	.xpect_eq(between("Z", "aa"));
	key_of(
		rows.scan_all(Scan::default().from("a").through("é").reverse())
			.await
			.unwrap(),
	)
	.xpect_eq(between("a", "é").into_iter().rev().collect::<Vec<_>>());
	// pages across their boundaries, either direction
	for limit in [1, 2, 4, 7] {
		for reverse in [false, true] {
			let mut scan = Scan::default().limit(limit);
			if reverse {
				scan = scan.reverse();
			}
			let mut seen = Vec::new();
			loop {
				let page = rows.scan(scan.clone()).await.unwrap();
				(page.rows.len() <= limit).xpect_true();
				seen.extend(key_of(page.rows));
				match page.cursor {
					Some(cursor) => scan = scan.with_cursor(Some(cursor)),
					None => break,
				}
			}
			seen.xpect_eq(match reverse {
				false => keys.clone(),
				true => reversed.clone(),
			});
		}
	}
	// a bounded, paged scan
	let mut scan = Scan::default().from("A").before("é").limit(3);
	let mut seen = Vec::new();
	loop {
		let page = rows.scan(scan.clone()).await.unwrap();
		seen.extend(key_of(page.rows));
		match page.cursor {
			Some(cursor) => scan = scan.with_cursor(Some(cursor)),
			None => break,
		}
	}
	seen.xpect_eq(
		keys.iter()
			.filter(|key| {
				key.as_bytes() >= "A".as_bytes()
					&& key.as_bytes() < "é".as_bytes()
			})
			.copied()
			.collect::<Vec<_>>(),
	);
	// the first few in either direction, paging only as far as they reach
	key_of(
		rows.scan_first(Scan::default().reverse().before("b"), 3)
			.await
			.unwrap(),
	)
	.xpect_eq(vec!["aa", "a", "_"]);
	key_of(rows.scan_first(Scan::default(), 2).await.unwrap())
		.xpect_eq(keys[..2].to_vec());
	// bounds holding no key answer none
	rows.scan_all(Scan::default().from("b").before("b"))
		.await
		.unwrap()
		.xpect_empty();
	rows.scan_all(Scan::default().from("b").through("B"))
		.await
		.unwrap()
		.xpect_empty();
	for key in keys {
		rows.remove(key).await.unwrap();
	}
	rows.list().await.unwrap().xpect_empty();
}

/// A partition lists the tables holding a row, sorted, an emptied one
/// dropped.
async fn tables(store: &TableStore) {
	let listed = store.partition("listed").unwrap();
	listed.tables().await.unwrap().xpect_empty();
	let named = listed.table::<NamedRow>();
	let other = listed.table::<OtherRow>();
	named.put(NamedRow::new("k", 1)).await.unwrap();
	other.put(OtherRow { key: "o".into() }).await.unwrap();
	listed
		.tables()
		.await
		.unwrap()
		.xpect_eq(vec![SmolStr::from("named_rows"), "other_rows".into()]);
	other.remove("o").await.unwrap();
	listed
		.tables()
		.await
		.unwrap()
		.xpect_eq(vec![SmolStr::from("named_rows")]);
	named.remove("k").await.unwrap();
	listed.tables().await.unwrap().xpect_empty();
}

async fn partitions(store: &TableStore) {
	let root = store.table::<NamedRow>();
	let left = store.partition("left").unwrap();
	let right = store.partition("did:plc:right").unwrap();
	let child = left.partition("child").unwrap();
	left.table::<NamedRow>()
		.put(NamedRow::new("x", 1))
		.await
		.unwrap();
	right
		.table::<NamedRow>()
		.put(NamedRow::new("x", 2))
		.await
		.unwrap();
	child
		.table::<NamedRow>()
		.put(NamedRow::new("x", 3))
		.await
		.unwrap();
	root.get("x").await.unwrap().xpect_none();
	left.table::<NamedRow>()
		.get("x")
		.await
		.unwrap()
		.unwrap()
		.value
		.xpect_eq(1);
	right
		.table::<NamedRow>()
		.get("x")
		.await
		.unwrap()
		.unwrap()
		.value
		.xpect_eq(2);
	child
		.table::<NamedRow>()
		.get("x")
		.await
		.unwrap()
		.unwrap()
		.value
		.xpect_eq(3);
	left.table::<NamedRow>()
		.list()
		.await
		.unwrap()
		.xpect_eq(vec![TableKey::from("x")]);
	// a partition named like a root table is still its own
	let named = store.partition("named_rows").unwrap();
	named
		.table::<NamedRow>()
		.put(NamedRow::new("y", 4))
		.await
		.unwrap();
	root.list().await.unwrap().xpect_empty();
	named.table::<NamedRow>().remove("y").await.unwrap();
	for partition in [&left, &right, &child] {
		partition.table::<NamedRow>().remove("x").await.unwrap();
	}
	store.partition("a b").unwrap_err();
	store.partition("").unwrap_err();
	store.partition("a/../b").unwrap_err();
}

async fn records(store: &TableStore) {
	let notes = store.table::<Rkeyed<Note>>();
	notes.name().xpect_eq("com.example.note");
	let note = Rkeyed::new(Rkey::parse("3mw72aaeuj22n").unwrap(), Note {
		text: "hi".into(),
		scale: 0.5,
	});
	// a record written through a table answers its record's cid
	let cid = notes.put(note.clone()).await.unwrap();
	let record = AtprotoValue::from_serde(&*note)
		.unwrap()
		.into_record(&Note::COLLECTION)
		.unwrap();
	cid.xpect_eq(record.cid());
	notes
		.get(note.rkey())
		.await
		.unwrap()
		.xpect_eq(Some(note.clone()));
	// the float crossed as the data model's float object
	store
		.get("com.example.note", note.rkey())
		.await
		.unwrap()
		.unwrap()
		.row()
		.get_path(&FieldPath::parse("scale.$type"))
		.unwrap()
		.cloned()
		.xpect_eq(Some(Value::from("org.beet.core#float")));
	// the typed path refuses a body naming another collection
	store
		.table::<Rkeyed<Mislabeled>>()
		.put(Rkeyed::new(Rkey::parse("x").unwrap(), Mislabeled {
			r#type: "com.example.other".into(),
		}))
		.await
		.unwrap_err();
	// the erased path refuses what is not a record of its collection
	let erased = |key: &str, row: Value| {
		StoredRow::new(key, Row::from_value(row).unwrap()).unwrap()
	};
	for (key, row, reason) in [
		(
			"x",
			value!({ "$type": "com.example.note", "scale": 0.5 }),
			"no floats",
		),
		("x", value!({ "text": "hi" }), "no `$type`"),
		(
			"x",
			value!({ "$type": "com.example.other" }),
			"declares `$type",
		),
		("a~b c", value!({ "$type": "com.example.note" }), "rkey"),
	] {
		store
			.put("com.example.note", erased(key, row), Precondition::Any)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(reason);
	}
	// and the same through a batch
	store
		.apply(vec![TableWrite::Put {
			table: "com.example.note".into(),
			row: erased("x", value!({ "text": "hi" })),
			precondition: Precondition::Any,
		}])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("no `$type`");
	// a valid erased record is stored
	store
		.put(
			"com.example.note",
			erased(
				"valid",
				value!({ "$type": "com.example.note", "text": "hi" }),
			),
			Precondition::Any,
		)
		.await
		.unwrap();
	notes.remove("valid").await.unwrap();
	notes.remove(note.rkey()).await.unwrap();
}

async fn atomic_apply(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	let others = store.table::<OtherRow>();
	let batch = |precondition: Precondition| {
		vec![
			rows.put_write(NamedRow::new("a", 1), Precondition::Absent)
				.unwrap(),
			others
				.put_write(OtherRow { key: "b".into() }, Precondition::Any)
				.unwrap(),
			rows.put_write(NamedRow::new("c", 3), precondition).unwrap(),
		]
	};
	if !store.supports(Capability::AtomicApply) {
		xpect_unsupported(
			store.apply(batch(Precondition::Any)).await,
			Capability::AtomicApply,
		);
		rows.list().await.unwrap().xpect_empty();
		return;
	}
	// a precondition failing midway lands nothing
	store
		.apply(batch(Precondition::Matches(Cid::raw(b"nope"))))
		.await
		.xpect_conflict();
	rows.list().await.unwrap().xpect_empty();
	others.list().await.unwrap().xpect_empty();
	// a batch whose preconditions all hold lands whole, across tables
	store.apply(batch(Precondition::Absent)).await.unwrap();
	rows.list().await.unwrap().len().xpect_eq(2);
	others.get("b").await.unwrap().xpect_some();
	// removes batch too
	let cid = rows.get_with_cid("a").await.unwrap().unwrap().1;
	store
		.apply(vec![
			rows.remove_write("a", Precondition::Matches(cid)),
			rows.remove_write("c", Precondition::Any),
			others.remove_write("b", Precondition::Any),
		])
		.await
		.unwrap();
	rows.list().await.unwrap().xpect_empty();
	others.list().await.unwrap().xpect_empty();
}

/// Removing a partition's store removes that partition and those beneath
/// it, leaving the declaration's own and every other.
pub async fn removes_a_partition_alone(store: &TableStore) {
	let ids = ["lobby", "lobby/inner", "lobbyist", "other"];
	store
		.table::<NamedRow>()
		.put(NamedRow::new("k", 0))
		.await
		.unwrap();
	for id in ids {
		store
			.partition(id)
			.unwrap()
			.table::<NamedRow>()
			.put(NamedRow::new("k", 1))
			.await
			.unwrap();
	}
	store
		.partition("lobby")
		.unwrap()
		.store_remove()
		.await
		.unwrap();
	let held = async |partition: Option<&str>| {
		match partition {
			Some(id) => store.partition(id).unwrap(),
			None => store.clone(),
		}
		.table::<NamedRow>()
		.get("k")
		.await
		.unwrap()
		.is_some()
	};
	held(None).await.xpect_true();
	held(Some("lobby")).await.xpect_false();
	held(Some("lobby/inner")).await.xpect_false();
	held(Some("lobbyist")).await.xpect_true();
	held(Some("other")).await.xpect_true();
}

/// A late SQLite index-creation error rolls back earlier writes, unlike a
/// precondition failure caught before the batch starts writing.
#[cfg(feature = "sqlite")]
pub async fn sql_errors_roll_back(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	rows.put(NamedRow::new("existing", 1)).await.unwrap();
	let original = rows.get_with_cid("existing").await.unwrap().unwrap();
	let change = rows
		.put_write(NamedRow::new("existing", 2), Precondition::Any)
		.unwrap();
	let inserted =
		StoredRow::new("new", Row::from_value(value!({"value": 3})).unwrap())
			.unwrap();
	let err = store
		.apply(vec![change.clone(), TableWrite::Put {
			table: TableSpec {
				name: "rollback_failure".into(),
				// Valid fields, but more columns than SQLite permits in an
				// index. This fails in SQL after the first write has landed.
				indexes: vec![TableIndex::new("too_wide", vec!["value"; 3000])],
			},
			row: inserted.clone(),
			precondition: Precondition::Absent,
		}])
		.await
		.unwrap_err();
	err.to_string()
		.to_lowercase()
		.xpect_contains("too many columns");
	rows.get_with_cid("existing")
		.await
		.unwrap()
		.unwrap()
		.xpect_eq(original);
	store
		.get("rollback_failure", "new")
		.await
		.unwrap()
		.xpect_none();

	// A failed transaction leaves the database usable for later batches.
	store
		.apply(vec![change, TableWrite::Put {
			table: "rollback_failure".into(),
			row: inserted.clone(),
			precondition: Precondition::Absent,
		}])
		.await
		.unwrap();
	rows.get("existing")
		.await
		.unwrap()
		.unwrap()
		.value
		.xpect_eq(2);
	store
		.get("rollback_failure", "new")
		.await
		.unwrap()
		.unwrap()
		.xpect_eq(inserted);
}

async fn indexes(store: &TableStore) {
	let rows = store.table::<IndexedRow>();
	if !store.supports(Capability::Indexes) {
		xpect_unsupported(
			rows.scan_index("by_rank", IndexScan::default()).await,
			Capability::Indexes,
		);
		return;
	}
	// one row per value kind, so the backend's order is checked against the
	// encoding's for each
	let values = ordered_values();
	for (idx, group) in values.iter().enumerate().rev() {
		rows.put(IndexedRow {
			key: format!("k{idx:02}"),
			group: group.clone(),
			rank: (idx % 3) as i64,
		})
		.await
		.unwrap();
	}
	let keys = |rows: Vec<IndexedRow>| {
		rows.into_iter().map(|row| row.key).collect::<Vec<_>>()
	};
	let all = |scan: IndexScan| {
		let rows = rows.clone();
		async move {
			let mut scan = scan;
			let mut seen = Vec::new();
			loop {
				let page =
					rows.scan_index("by_group", scan.clone()).await.unwrap();
				seen.extend(page.rows);
				match page.cursor {
					Some(cursor) => scan = scan.with_cursor(Some(cursor)),
					None => break,
				}
			}
			seen
		}
	};
	let expected = (0..values.len())
		.map(|idx| format!("k{idx:02}"))
		.collect::<Vec<_>>();
	keys(all(IndexScan::default()).await).xpect_eq(expected.clone());
	keys(all(IndexScan::default().limit(5)).await).xpect_eq(expected.clone());
	keys(all(IndexScan::default().limit(4).reverse()).await)
		.xpect_eq(expected.iter().rev().cloned().collect::<Vec<_>>());
	// a prefix is a range
	keys(all(IndexScan::default().eq([Value::Str("a".into())])).await)
		.xpect_eq(vec![format!(
			"k{:02}",
			values
				.iter()
				.position(|value| *value == Value::Str("a".into()))
				.unwrap()
		)]);
	// ranks tie, so rows order by rank then key
	let by_rank = rows
		.scan_index("by_rank", IndexScan::default().eq([1i64]))
		.await
		.unwrap();
	keys(by_rank.rows).xpect_eq(
		(0..values.len())
			.filter(|idx| idx % 3 == 1)
			.map(|idx| format!("k{idx:02}"))
			.collect::<Vec<_>>(),
	);
	let lowest = rows
		.scan_index(
			"by_rank",
			IndexScan::default().after([0i64]).before([2i64]),
		)
		.await
		.unwrap();
	lowest.rows.iter().all(|row| row.rank == 1).xpect_true();
	// an update moves a row within the index, a remove drops it
	let first = rows.get("k00").await.unwrap().unwrap();
	rows.put(IndexedRow { rank: 2, ..first }).await.unwrap();
	rows.scan_index("by_rank", IndexScan::default().eq([2i64]))
		.await
		.unwrap()
		.rows
		.iter()
		.any(|row| row.key == "k00")
		.xpect_true();
	for idx in 0..values.len() {
		rows.remove(format!("k{idx:02}")).await.unwrap();
	}
	rows.scan_index("by_group", IndexScan::default())
		.await
		.unwrap()
		.rows
		.xpect_empty();
	// an indexed field holding a list is refused
	rows.put(IndexedRow {
		key: "list".into(),
		group: value!([1]),
		rank: 0,
	})
	.await
	.unwrap_err();
}

/// A row type that declares an index more, or its indexes in another order,
/// finds the rows written before it did, and one that declares fewer the rows
/// written after.
async fn an_index_added_finds_every_row(store: &TableStore) {
	if !store.supports(Capability::Indexes) {
		return;
	}
	let index = |field: &str| TableIndex::new(format!("by_{field}"), [field]);
	let declared = |fields: &[&str]| {
		TableSpec::new("grown_rows")
			.with_indexes(fields.iter().map(|field| index(field)))
	};
	let write = async |spec: &TableSpec, key: &str, rank: i64| {
		let row =
			Row::from_value(value!({ "color": "red", "rank": rank })).unwrap();
		store
			.apply(vec![TableWrite::Put {
				table: spec.clone(),
				row: StoredRow::new(key, row).unwrap(),
				precondition: Precondition::Any,
			}])
			.await
			.unwrap();
	};
	let found = async |spec: &TableSpec, field: &str| {
		store
			.scan_index(
				spec.clone(),
				&format!("by_{field}"),
				IndexScan::default(),
			)
			.await
			.unwrap()
			.rows
			.iter()
			.map(|row| row.key().to_string())
			.collect::<Vec<_>>()
	};
	let none = declared(&[]);
	write(&none, "a", 3).await;
	let color = declared(&["color"]);
	write(&color, "b", 2).await;
	found(&color, "color").await.xpect_eq(vec!["a", "b"]);
	// beside one already there, then before it
	let both = declared(&["color", "rank"]);
	found(&both, "rank").await.xpect_eq(vec!["b", "a"]);
	let turned = declared(&["rank", "color"]);
	write(&turned, "c", 1).await;
	found(&turned, "rank").await.xpect_eq(vec!["c", "b", "a"]);
	found(&turned, "color").await.xpect_eq(vec!["a", "b", "c"]);
	// one of the name over another field
	let renamed = TableSpec::new("grown_rows")
		.with_indexes([TableIndex::new("by_color", ["rank"])]);
	store
		.scan_index(renamed, "by_color", IndexScan::default())
		.await
		.unwrap()
		.rows
		.iter()
		.map(|row| row.key().to_string())
		.collect::<Vec<_>>()
		.xpect_eq(vec!["c", "b", "a"]);
	for key in ["a", "b", "c"] {
		store
			.apply(vec![TableWrite::Remove {
				table: none.clone(),
				key: key.into(),
				precondition: Precondition::Any,
			}])
			.await
			.unwrap();
	}
}

/// An index over a table of documents, each component of a row one segment of
/// a path however many dots its name holds.
async fn index_paths(store: &TableStore) {
	if !store.supports(Capability::Indexes) {
		return;
	}
	let post = def_id!("com.example.chat#post");
	let meta = def_id!("com.example.page#docMeta");
	let table = TableSpec::new("com.example.document").with_indexes([
		TableIndex::over("by_content", &post, ["content"]),
		TableIndex::over("by_author", &meta, [
			FieldPath::parse("authors.[0]"),
			FieldPath::parse("title"),
		]),
	]);
	let document = |key: &str, components: Value| {
		let mut row = value!({ "$type": "com.example.document" });
		row.merge(components);
		StoredRow::new(key, Row::from_value(row).unwrap()).unwrap()
	};
	let scan = |index: &'static str, scan: IndexScan| {
		let (store, table) = (store.clone(), table.clone());
		async move {
			store
				.scan_index(table, index, scan)
				.await
				.unwrap()
				.rows
				.into_iter()
				.map(|row| row.key().to_string())
				.collect::<Vec<_>>()
		}
	};
	for row in [
		document(
			"ada",
			value!({
				"com.example.page#docMeta": { "title": "Ada" }
			}),
		),
		document(
			"p1",
			value!({
				"com.example.chat#post": { "content": "sow" },
				"com.example.page#docMeta": {
					"title": "Second", "authors": ["ada", "grace"]
				}
			}),
		),
		document(
			"p2",
			value!({
				"com.example.chat#post": { "content": "reap" },
				"com.example.page#docMeta": { "title": "First", "authors": ["ada"] }
			}),
		),
		document(
			"p3",
			value!({
				"com.example.chat#post": { "content": "till" },
				"com.example.page#docMeta": { "title": "Third", "authors": ["grace"] }
			}),
		),
		document(
			"p4",
			value!({
				"com.example.chat#post": {},
				"com.example.page#docMeta": { "title": "Unsigned", "authors": [] }
			}),
		),
	] {
		store
			.put(table.clone(), row, Precondition::Any)
			.await
			.unwrap();
	}
	// one without the component or the field is null, so first
	scan("by_content", default())
		.await
		.xpect_eq(vec!["ada", "p4", "p2", "p1", "p3"]);
	scan("by_content", IndexScan::default().eq(["sow"]))
		.await
		.xpect_eq(vec!["p1"]);
	// a first author, never a second
	scan("by_author", IndexScan::default().eq(["ada"]))
		.await
		.xpect_eq(vec!["p2", "p1"]);
	scan("by_author", IndexScan::default().eq(["grace"]))
		.await
		.xpect_eq(vec!["p3"]);
	scan("by_author", IndexScan::default().eq([Value::Null]))
		.await
		.xpect_eq(vec!["ada", "p4"]);

	// a row that can hold nothing at a path is refused, a batch whole
	let astray = || {
		document(
			"p5",
			value!({
				"com.example.page#docMeta": { "authors": "ada" }
			}),
		)
	};
	store
		.put(table.clone(), astray(), Precondition::Any)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("com.example.page#docMeta.authors` is a string");
	if store.supports(Capability::AtomicApply) {
		store
			.apply(vec![
				TableWrite::Put {
					table: table.clone(),
					row: document("p6", value!({})),
					precondition: Precondition::Any,
				},
				TableWrite::Put {
					table: table.clone(),
					row: astray(),
					precondition: Precondition::Any,
				},
			])
			.await
			.unwrap_err();
	}
	for key in ["p5", "p6"] {
		store.get(table.clone(), key).await.unwrap().xpect_none();
	}
	// a path no store may take is refused by each
	for path in [
		FieldPath::default(),
		FieldPath::new([0]),
		FieldPath::new(["a\"b"]),
		FieldPath::new(["a", ""]),
	] {
		store
			.put(
				TableSpec::new("com.example.document")
					.with_indexes([TableIndex::new("invalid", [path])]),
				document("p5", value!({})),
				Precondition::Any,
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("invalid field");
	}
	for key in ["ada", "p1", "p2", "p3", "p4"] {
		store
			.remove(table.clone(), key, Precondition::Any)
			.await
			.unwrap();
	}
}

/// Blobs written with the rows naming them, and swept once none does, by a
/// store with atomic batches and refused by one without.
async fn row_blobs(store: &TableStore) {
	let partition = store.partition("row-blobs").unwrap();
	if !store.supports(Capability::AtomicApply) {
		RowBlobs::new(partition, BlobStore::temp())
			.unwrap_err()
			.to_string()
			.xpect_contains("row-blobs");
		return;
	}
	let row_blobs = RowBlobs::new(partition.clone(), BlobStore::temp())
		.unwrap()
		.with_grace(Duration::ZERO);
	let rows = partition.table::<NamedBlob>();
	let write = async |text: &'static str| {
		let row = NamedBlob {
			key: "k".into(),
			blob: BlobRef::of(text.as_bytes(), MediaType::Text),
		};
		let write = rows.put_write(row, Precondition::Any).unwrap();
		row_blobs
			.apply(vec![text.into()], vec![write])
			.await
			.unwrap();
	};
	write("first").await;
	write("second").await;
	row_blobs.sweep().await.unwrap().unnamed.xpect_eq(1);
	row_blobs
		.sweep()
		.await
		.unwrap()
		.removed
		.xpect_eq(vec![Cid::raw(b"first")]);
	// beside a sweep there has been, and what it removed named again
	write("first").await;
	row_blobs.sweep().await.unwrap().named.xpect_eq(1);
	row_blobs.sweep().await.unwrap().named.xpect_eq(1);
	rows.remove("k").await.unwrap();
	for _ in 0..2 {
		row_blobs.sweep().await.unwrap();
	}
	row_blobs.blobs().list().await.unwrap().xpect_empty();
	// leave the store as empty as it was found
	for table in partition.tables().await.unwrap() {
		let rows = partition.scan_all(table.clone(), default()).await;
		for row in rows.unwrap() {
			partition
				.remove(table.clone(), row.key(), Precondition::Any)
				.await
				.unwrap();
		}
	}
}

/// Expired rows are gone from every read, and a write treats them as absent.
async fn expiry(store: &TableStore) {
	let rows = store.table::<NamedRow>();
	for key in ["a", "b", "c"] {
		rows.put(NamedRow::new(key, 1)).await.unwrap();
	}
	store
		.expire("named_rows", vec!["a".into(), "b".into(), "missing".into()])
		.await
		.unwrap();
	rows.get("a").await.unwrap().xpect_none();
	rows.list()
		.await
		.unwrap()
		.xpect_eq(vec![TableKey::from("c")]);
	rows.push(NamedRow::new("a", 2)).await.unwrap();
	rows.get("a").await.unwrap().unwrap().value.xpect_eq(2);
	for key in ["a", "c"] {
		rows.remove(key).await.unwrap();
	}
}
