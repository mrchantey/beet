//! The profile a session makes for itself.
use beet_core::prelude::*;
use std::fs::File;
use std::path::Path;
use std::time::Duration;

/// A browser profile of one session, removed as it drops.
///
/// A process killed mid-run never drops its own, so each holds a file lock the
/// system frees with the process, and opening a profile first removes those
/// whose lock nobody holds. The system temp dir is often held in memory, where
/// profiles left behind exhaust it.
#[derive(Debug)]
pub struct BrowserProfile {
	dir: TempDir,
	/// Held until the profile drops.
	_lock: File,
}

impl BrowserProfile {
	/// The lock's name within the profile.
	const LOCK: &'static str = ".beet-profile.lock";
	/// The age below which an unlocked profile may be one another process is
	/// still opening.
	const OPENING: Duration = Duration::from_secs(60);

	/// Open a profile in the system temp dir, removing those abandoned there.
	pub fn new() -> Result<Self> {
		Self::sweep(&std::env::temp_dir(), Self::OPENING);
		Self::lock(TempDir::new()?)
	}

	/// The profile's directory.
	pub fn path(&self) -> &AbsPath { self.dir.path() }

	fn lock(dir: TempDir) -> Result<Self> {
		let lock = File::create(dir.path().join(Self::LOCK))?;
		lock.try_lock()?;
		Self { dir, _lock: lock }.xok()
	}

	/// Remove each profile of `parent` older than `opening` that no process
	/// holds, any failure left for the next sweep.
	fn sweep(parent: &Path, opening: Duration) {
		let Ok(entries) = std::fs::read_dir(parent) else {
			return;
		};
		for dir in entries.flatten().map(|entry| entry.path()) {
			if Self::is_abandoned(&dir, opening).unwrap_or(false) {
				Self::remove(&dir).ok();
			}
		}
	}

	/// Remove the abandoned profile `dir`, its lock last, so one that fails
	/// part way, ie as a browser outliving its process writes to it, is still
	/// known as a profile.
	fn remove(dir: &Path) -> Result {
		for entry in std::fs::read_dir(dir)? {
			let entry = entry?;
			if entry.file_name() != Self::LOCK {
				fs_ext::remove(entry.path())?;
			}
		}
		fs_ext::remove(dir)?;
		OK
	}

	/// Whether `dir` is a profile whose process is gone. A directory with no
	/// lock is no profile, so it is never one.
	fn is_abandoned(dir: &Path, opening: Duration) -> std::io::Result<bool> {
		let lock = File::open(dir.join(Self::LOCK))?;
		let age = lock.metadata()?.modified()?.elapsed().unwrap_or_default();
		Ok(age >= opening && lock.try_lock().is_ok())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn sweeps_the_abandoned_alone() {
		let parent = TempDir::new().unwrap();
		let create = |name: &str| {
			let dir = parent.path().join(name);
			std::fs::create_dir(&dir).unwrap();
			dir
		};
		// one held, one whose process is gone and a directory that is no profile
		let held = create("held");
		let lock = File::create(held.join(BrowserProfile::LOCK)).unwrap();
		lock.try_lock().unwrap();
		let abandoned = create("abandoned");
		File::create(abandoned.join(BrowserProfile::LOCK)).unwrap();
		let other = create("other");

		// each may still be opening
		BrowserProfile::sweep(parent.as_ref(), Duration::from_secs(60));
		fs_ext::is_dir(&abandoned).xpect_true();

		BrowserProfile::sweep(parent.as_ref(), Duration::ZERO);
		fs_ext::is_dir(&held).xpect_true();
		fs_ext::is_dir(&abandoned).xpect_false();
		fs_ext::is_dir(&other).xpect_true();
	}

	/// A profile that will not go yet is swept again, a browser's dangling
	/// lock link among what goes.
	#[cfg(unix)]
	#[beet_core::test]
	fn a_failed_removal_is_tried_again() {
		use std::os::unix::fs::PermissionsExt;
		let parent = TempDir::new().unwrap();
		let profile = parent.path().join("profile");
		let busy = profile.join("busy");
		std::fs::create_dir_all(&busy).unwrap();
		File::create(busy.join("file")).unwrap();
		File::create(profile.join(BrowserProfile::LOCK)).unwrap();
		std::os::unix::fs::symlink("gone", profile.join("SingletonLock"))
			.unwrap();
		let set_mode = |mode: u32| {
			std::fs::set_permissions(
				&busy,
				std::fs::Permissions::from_mode(mode),
			)
			.unwrap();
		};
		set_mode(0o555);
		// a process running as root removes it whatever its mode
		let refused = std::fs::remove_file(busy.join("file")).is_err();
		BrowserProfile::sweep(parent.as_ref(), Duration::ZERO);
		fs_ext::exists(profile.join(BrowserProfile::LOCK))
			.unwrap()
			.xpect_eq(refused);
		if refused {
			set_mode(0o755);
		}
		BrowserProfile::sweep(parent.as_ref(), Duration::ZERO);
		fs_ext::is_dir(&profile).xpect_false();
	}

	#[beet_core::test]
	fn removed_as_it_drops() {
		let profile = BrowserProfile::new().unwrap();
		let path = profile.path().clone();
		fs_ext::is_dir(&path).xpect_true();
		drop(profile);
		fs_ext::is_dir(&path).xpect_false();
	}
}
