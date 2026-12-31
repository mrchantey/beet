//! [`KnownBlobRefs`]: what files were named by, while they stay as they are.
use crate::prelude::*;
use beet_core::prelude::*;

/// What each file of a store hashed to, remembered while the file stays as it
/// is, so naming a directory again after one edit reads the edited file alone.
///
/// Only what the filesystem cannot tell apart is trusted: a file is read again
/// once its [`FileMark`](fs_ext::FileMark) moves, and one changed so lately that
/// a second change could share its mark is read each time. A store with no
/// filesystem beneath it, ie one in memory or a bucket, says nothing of a file
/// short of its content, so each of its files is read each time.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let store = BlobStore::temp();
/// let path = fwd_path!("a.txt");
/// store.insert(&path, "a").await?;
/// let mut known = KnownBlobRefs::default();
/// let blob = known.name(&KnownBlobRefs::default(), &store, &path).await?;
/// // named again from what the last pass knew
/// let mut again = KnownBlobRefs::default();
/// again.name(&known, &store, &path).await?.xpect_eq(blob);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Default, Clone)]
pub struct KnownBlobRefs {
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	files: HashMap<FwdPath, (fs_ext::FileMark, BlobRef)>,
}

impl KnownBlobRefs {
	/// The reference the file at `path` in `store` hashes to, `previous`'s
	/// where the file has not changed since, else read through once
	/// ([`BlobSource::blob_ref`]). It is known from here on, so a pass over a
	/// directory that names every file into a new `Self` forgets the files
	/// that went.
	///
	/// ## Errors
	/// Errors with a `404` [`HttpError`] when there is none, and with
	/// [`BlobAltered`] where it changed while it was read.
	pub async fn name(
		&mut self,
		previous: &Self,
		store: &BlobStore,
		path: &FwdPath,
	) -> Result<BlobRef> {
		cfg_if! {
			if #[cfg(all(feature = "std", not(target_arch = "wasm32")))] {
				let Some(file) = store.local_path(path) else {
					return Self::read(store, path).await;
				};
				let mark = fs_ext::FileMark::of(&file).ok();
				if let Some(mark) = &mark
					&& let Some((known, blob)) = previous.files.get(path)
					&& known == mark
				{
					self.files
						.insert(path.clone(), (mark.clone(), blob.clone()));
					return blob.clone().xok();
				}
				let blob = Self::read(store, path).await?;
				if let Some(mark) = mark
					&& mark.is_settled()
					// unchanged while it was read
					&& fs_ext::FileMark::of(&file)
						.is_ok_and(|after| after == mark)
				{
					self.files.insert(path.clone(), (mark, blob.clone()));
				}
				blob.xok()
			} else {
				let _ = previous;
				Self::read(store, path).await
			}
		}
	}

	async fn read(store: &BlobStore, path: &FwdPath) -> Result<BlobRef> {
		BlobSource::open_sized(store, path).await?.blob_ref().await
	}
}

#[cfg(all(test, feature = "fs", not(target_arch = "wasm32")))]
mod test {
	use super::*;

	/// A file at rest is read once, again once it changes, and one changed a
	/// moment ago each time.
	#[beet_core::test]
	async fn reads_a_file_at_rest_once() {
		let dir = TempDir::new().unwrap();
		let counting = CountingBlobStore::new(FsStore::new(dir.path().clone()));
		let store = BlobStore::new(counting.clone());
		let paths = [fwd_path!("a.txt"), fwd_path!("b.txt")];
		for path in &paths {
			store.insert(path, path.to_string()).await.unwrap();
		}
		let mut known = KnownBlobRefs::default();
		// names both files, answering how many were read
		let mut pass = async || {
			let before = counting.calls(BlobOp::GetRange);
			let mut next = KnownBlobRefs::default();
			for path in &paths {
				let bytes = store.get(path).await.unwrap();
				next.name(&known, &store, path)
					.await
					.unwrap()
					.xpect_eq(BlobRef::of(&bytes, MediaType::Text));
			}
			known = next;
			counting.calls(BlobOp::GetRange) - before
		};
		pass().await.xpect_eq(2);
		// just written, so another write could still share its mark
		pass().await.xpect_eq(2);
		let last = dir.path().join("b.txt");
		while !fs_ext::FileMark::of(&last).unwrap().is_settled() {
			time_ext::sleep_millis(50).await;
		}
		pass().await.xpect_eq(2);
		pass().await.xpect_eq(0);
		// the same length, so only the mark tells
		store.insert(&paths[0], "z.txt").await.unwrap();
		pass().await.xpect_eq(1);
	}
}
