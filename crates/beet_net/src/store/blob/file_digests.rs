//! Digests of large files, remembered while the files stay as they are.
use beet_core::prelude::*;
use std::sync::LazyLock;
use std::sync::Mutex;

/// The MD5 of each large file this process digested, with the [`FileMark`](fs_ext::FileMark) it
/// was digested at.
///
/// A file's digest is its version, which every read of it over http names, so
/// without this a player seeking into a film has the server read the whole
/// film for each part it asks for. Only what the filesystem cannot tell apart
/// is trusted: a file is digested again once its mark moves, and one changed
/// so lately that a second change could share its mark is not remembered.
pub(super) struct FileDigests(
	Mutex<HashMap<AbsPath, (fs_ext::FileMark, SmolStr)>>,
);

impl FileDigests {
	/// The smallest file remembered: one shorter is digested in a millisecond
	/// or two.
	const MIN_SIZE: u64 = 1024 * 1024;

	/// How many files are remembered, all forgotten past it.
	const MAX_FILES: usize = 1024;

	/// This process's digests, by absolute path whichever store asks.
	pub fn global() -> &'static Self {
		static DIGESTS: LazyLock<FileDigests> =
			LazyLock::new(|| FileDigests(default()));
		&DIGESTS
	}

	/// The size and MD5 hex digest of the file at `path`, read a chunk at a
	/// time where it is not remembered. Blocks.
	///
	/// ## Errors
	/// Errors when the file is missing or cannot be read.
	pub fn digest(&self, path: &AbsPath) -> Result<(u64, SmolStr)> {
		let mark = fs_ext::FileMark::of(path)?;
		if let Some((known, md5)) = self.lock().get(path)
			&& *known == mark
		{
			return (mark.size(), md5.clone()).xok();
		}
		let md5 = SmolStr::from(digest_ext::hex_file::<md5::Md5>(path)?);
		if mark.size() >= Self::MIN_SIZE
			&& mark.is_settled()
			// unchanged while it was read
			&& fs_ext::FileMark::of(path)? == mark
		{
			let mut digests = self.lock();
			if digests.len() >= Self::MAX_FILES {
				digests.clear();
			}
			digests.insert(path.clone(), (mark.clone(), md5.clone()));
		}
		(mark.size(), md5).xok()
	}

	fn lock(
		&self,
	) -> std::sync::MutexGuard<'_, HashMap<AbsPath, (fs_ext::FileMark, SmolStr)>>
	{
		self.0
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A large file at rest is digested once, again once it changes, and a
	/// file changed a moment ago each time.
	#[beet_core::test]
	fn remembers_a_file_at_rest() {
		let digests = FileDigests(default());
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("large.bin");
		let mut body = vec![7u8; FileDigests::MIN_SIZE as usize];
		let digest_of = |body: &[u8]| {
			(
				body.len() as u64,
				SmolStr::from(digest_ext::hex::<md5::Md5>(body)),
			)
		};
		fs_ext::write(&path, &body).unwrap();
		digests.digest(&path).unwrap().xpect_eq(digest_of(&body));
		digests.lock().len().xpect_eq(0);
		// at rest
		std::thread::sleep(
			fs_ext::FileMark::SETTLED + Duration::from_millis(100),
		);
		digests.digest(&path).unwrap().xpect_eq(digest_of(&body));
		digests.lock().len().xpect_eq(1);
		// changed in place, its size the same
		body[0] = 8;
		fs_ext::write(&path, &body).unwrap();
		digests.digest(&path).unwrap().xpect_eq(digest_of(&body));
		// one it holds is answered without reading the file
		let mark = fs_ext::FileMark::of(&path).unwrap();
		digests.lock().insert(path.clone(), (mark, "known".into()));
		digests.digest(&path).unwrap().1.xpect_eq("known");
		fs_ext::remove(&path).unwrap();
		digests.digest(&path).unwrap_err();
	}
}
