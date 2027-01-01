use crate::prelude::*;
use std::fs::File;

/// The file at `path` locked as another process would lock it, its holder
/// named as pid 7, until the answer is unlocked or dropped. Every hold
/// [`fs_ext::try_lock_file`] takes in a process is one hold, so this is a file
/// opened beside them, which the kernel tells apart.
///
/// ```
/// # use beet_core::prelude::*;
/// let dir = TempDir::new().unwrap();
/// let path = dir.path().join("pds.lock");
/// let held = held_elsewhere(&path);
/// fs_ext::try_lock_file(&path).unwrap().is_none().xpect_true();
/// drop(held);
/// fs_ext::try_lock_file(&path).unwrap().is_some().xpect_true();
/// ```
pub fn held_elsewhere(path: impl AsRef<std::path::Path>) -> File {
	fs_ext::write(&path, "7").unwrap();
	let file = File::open(&path).unwrap();
	file.try_lock().unwrap();
	file
}
