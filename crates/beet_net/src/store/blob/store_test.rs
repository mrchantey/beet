//! The suite every [`BlobProvider`] passes, for a provider in this crate or in
//! a downstream's.
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_net::prelude::*;
//! async_ext::block_on(store_test::run(InMemoryBlobStore::new()));
//! ```
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// A conditional write checked and written as one step: absent on an
/// existing object, matches on a changed one, and removes alike.
async fn conditional(store: &BlobStore) {
	let path = fwd_path!("conditional/object");
	let is_conflict = |err: BevyError| {
		err.downcast_ref::<BlobConflict>().is_some().xpect_true();
	};
	store.get_versioned(&path).await.unwrap().xpect_none();
	let first = store
		.insert_if(&path, "one".into(), BlobCondition::Absent)
		.await
		.unwrap();
	let (bytes, version) =
		store.get_versioned(&path).await.unwrap().unwrap();
	bytes.xpect_eq(Bytes::from("one"));
	version.clone().xpect_eq(first.clone());
	store
		.insert_if(&path, "two".into(), BlobCondition::Absent)
		.await
		.unwrap_err()
		.xmap(is_conflict);
	let second = store
		.insert_if(
			&path,
			"two".into(),
			BlobCondition::Matches(first.clone()),
		)
		.await
		.unwrap();
	store
		.insert_if(
			&path,
			"three".into(),
			BlobCondition::Matches(first.clone()),
		)
		.await
		.unwrap_err()
		.xmap(is_conflict);
	store.get(&path).await.unwrap().xpect_eq(Bytes::from("two"));
	store
		.remove_if(&path, BlobCondition::Matches(first.clone()))
		.await
		.unwrap_err()
		.xmap(is_conflict);
	store
		.remove_if(&path, BlobCondition::Absent)
		.await
		.unwrap_err()
		.xmap(is_conflict);
	store
		.remove_if(&path, BlobCondition::Matches(second))
		.await
		.unwrap();
	store.remove_if(&path, BlobCondition::Any).await.unwrap();
	store.remove_if(&path, BlobCondition::Absent).await.unwrap();
	store
		.remove_if(&path, BlobCondition::Matches(first))
		.await
		.unwrap_err()
		.xmap(is_conflict);
}

/// Runs the standard store provider test suite.
pub async fn run(provider: impl BlobProvider) {
	let store = BlobStore::new(provider);
	store.store_remove().await.ok();
	store.store_exists().await.unwrap().xpect_false();
	store.store_try_create().await.unwrap();
	run_objects(&store).await;
	store.store_remove().await.unwrap();
	store.store_exists().await.unwrap().xpect_false();
}

/// Runs every case but the store's lifecycle, for a store provisioned
/// rather than made by its test (a deployed bucket or table), leaving it
/// as empty as it found it.
pub async fn run_objects(store: &BlobStore) {
	let store = store.clone();
	let path = fwd_path!("test_path");
	let body = Bytes::from("test_body");
	store.exists(&path).await.unwrap().xpect_false();
	// a miss names what was missed, so whoever reports it says which
	store
		.get(&path)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("test_path");
	store.remove(&path).await.xpect_err();
	store.insert(&path, body.clone()).await.unwrap();
	store.store_exists().await.unwrap().xpect_true();
	store.exists(&path).await.unwrap().xpect_true();
	store.list().await.unwrap().xpect_eq(vec![path.clone()]);
	store.get(&path).await.unwrap().xpect_eq(body.clone());
	store.get(&path).await.unwrap().xpect_eq(body.clone());
	// the stat matches a local digest of the same bytes, whichever backend
	let stat = BlobStat::of(&body);
	store
		.stat(&path)
		.await
		.unwrap()
		.xpect_eq(Some(stat.clone()));
	store.size(&path).await.unwrap().xpect_eq(Some(9));
	store
		.size(&fwd_path!("missing"))
		.await
		.unwrap()
		.xpect_none();
	store
		.list_stats()
		.await
		.unwrap()
		.xpect_eq(vec![(path.clone(), stat)]);

	// one folder's children by name, a missing folder empty
	let leaf = fwd_path!("folder/nested/leaf.txt");
	let file = fwd_path!("folder/file.txt");
	store.insert(&leaf, body.clone()).await.unwrap();
	store.insert(&file, body.clone()).await.unwrap();
	store
		.list_folder(&FwdPath::default())
		.await
		.unwrap()
		.xpect_eq(BlobFolder {
			folders: vec!["folder".into()],
			files: vec!["test_path".into()],
		});
	store
		.list_folder(&fwd_path!("folder"))
		.await
		.unwrap()
		.xpect_eq(BlobFolder {
			folders: vec!["nested".into()],
			files: vec!["file.txt".into()],
		});
	store
		.list_folder(&fwd_path!("missing"))
		.await
		.unwrap()
		.xpect_eq(BlobFolder::default());
	// a subfolder lists its own keys, never a sibling sharing its name's start
	let sibling = fwd_path!("folder.txt");
	store.insert(&sibling, body.clone()).await.unwrap();
	let mut listed = store
		.with_subfolder(fwd_path!("folder"))
		.list()
		.await
		.unwrap();
	listed.sort();
	listed.xpect_eq(vec![
		fwd_path!("file.txt"),
		fwd_path!("nested/leaf.txt"),
	]);
	store.remove(&sibling).await.unwrap();
	store.remove(&leaf).await.unwrap();
	store.remove(&file).await.unwrap();

	store.remove(&path).await.unwrap();
	store.get(&path).await.xpect_err();
	store.stat(&path).await.unwrap().xpect_none();
	conditional(&store).await;

	// a file moves in from another store by its source, whole or not at
	// all, and is read back by range
	let file = Bytes::from_static(b"from another store");
	let source = BlobSource::of_bytes(file.clone())
		.await
		.unwrap()
		.with_part_size(5);
	store.insert_from(&path, source.clone()).await.unwrap();
	store.get(&path).await.unwrap().xpect_eq(file.clone());
	for (range, expected) in [
		(0..4, &file[..4]),
		(5..12, &file[5..12]),
		(12..100, &file[12..]),
		(100..200, &[]),
	] {
		store
			.get_range(&path, range)
			.await
			.unwrap()
			.xpect_eq(Bytes::copy_from_slice(expected));
	}
	store
		.get_range(&fwd_path!("missing"), 0..4)
		.await
		.unwrap_err()
		.downcast_ref::<HttpError>()
		.unwrap()
		.status_code
		.xpect_eq(StatusCode::NOT_FOUND);
	// a source that is not what it says leaves what was there
	store
		.insert_from(&path, source.with_cid(Cid::raw(b"other")))
		.await
		.xpect_err();
	store.get(&path).await.unwrap().xpect_eq(file.clone());
	store.list().await.unwrap().xpect_eq(vec![path.clone()]);
	store
		.cid(&path)
		.await
		.unwrap()
		.xpect_eq(Some(Cid::raw(&file)));
	// one moved within the store is gone from where it was
	let moved = fwd_path!("folder/moved");
	store
		.move_from(&moved, BlobSource::open(&store, &path).await.unwrap())
		.await
		.unwrap();
	store.get(&moved).await.unwrap().xpect_eq(file);
	store.cid(&path).await.unwrap().xpect_none();
	store.remove(&moved).await.unwrap();
}
