//! The files this process wrote, told from those anything else did.
use beet_core::prelude::*;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Each file an [`FsStore`](crate::prelude::FsStore) of this process wrote or
/// removed lately, with the [`FileMark`](fs_ext::FileMark) it left there, `None`
/// for one removed: a watcher hears a write whoever made it, and one whose mark
/// is still there is this process's own.
pub(super) struct OwnWrites(
	Mutex<HashMap<AbsPath, (Instant, Option<fs_ext::FileMark>)>>,
);

impl OwnWrites {
	/// How long a write is remembered once there are many: far longer than a
	/// watcher takes to tell of it.
	const REMEMBERED: Duration = Duration::from_secs(60);

	/// How many are remembered before any is forgotten.
	const MANY: usize = 1024;

	/// This process's writes, by absolute path whichever store made them.
	pub fn global() -> &'static Self {
		static WRITES: LazyLock<OwnWrites> =
			LazyLock::new(|| OwnWrites(default()));
		&WRITES
	}

	/// This process wrote or removed the file at `path`, just now. Blocks.
	pub fn note(&self, path: &AbsPath) {
		let mark = fs_ext::FileMark::of(path).ok();
		let mut writes = self.lock();
		if writes.len() >= Self::MANY {
			writes
				.retain(|_, (written, _)| written.elapsed() < Self::REMEMBERED);
		}
		writes.insert(path.clone(), (Instant::now(), mark));
	}

	/// Whether the file at `path` is as this process left it.
	pub fn is_own(&self, path: &AbsPath) -> bool {
		self.lock()
			.get(path)
			.is_some_and(|(_, mark)| *mark == fs_ext::FileMark::of(path).ok())
	}

	fn lock(
		&self,
	) -> MutexGuard<'_, HashMap<AbsPath, (Instant, Option<fs_ext::FileMark>)>>
	{
		self.0
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;

	/// Every way a store writes a file is this process's own, until something
	/// else writes it.
	#[beet_core::test]
	async fn tells_own_writes() {
		let dir = TempDir::new().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let path = fwd_path!("page.md");
		let file = dir.path().join("page.md");
		let is_own = || OwnWrites::global().is_own(&file);
		let by_hand = |text: &str| fs_ext::write(&file, text).unwrap();
		let from = BlobStore::temp();
		from.insert(&path, "streamed").await.unwrap();

		by_hand("by hand");
		is_own().xpect_false();
		store.insert(&path, "saved").await.unwrap();
		is_own().xpect_true();
		by_hand("by hand again");
		is_own().xpect_false();
		store
			.insert_from(&path, BlobSource::open(&from, &path).await.unwrap())
			.await
			.unwrap();
		is_own().xpect_true();
		by_hand("edited");
		store
			.insert_if(&path, "checked".into(), BlobCondition::Any)
			.await
			.unwrap();
		is_own().xpect_true();
		by_hand("once more");
		store.remove(&path).await.unwrap();
		is_own().xpect_true();
		by_hand("back");
		is_own().xpect_false();
	}
}
