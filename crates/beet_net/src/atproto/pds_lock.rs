//! [`PdsLock`]: which processes read an emulated repo's directory, and which
//! one writes it.
use crate::prelude::*;
use beet_core::prelude::*;

/// This process's place among those using the root of an [`EmulatorPds`], a
/// directory, as one of its readers for as long as any clone lives.
///
/// Two files beside the root say who is there, each a kernel lock, so a
/// process that ends however it ends is gone from both:
///
/// - `<root>.lock` is held by the one process writing, for the write alone
///   ([`write`](Self::write)), or for its life where it serves the package
///   ([`serve`](Self::serve)). A process that must write waits for a write to
///   end, and is refused beside a server ([`PdsHeld`]).
/// - `<root>.readers` is shared by every process reading. A write that drops
///   a blob's last reference deletes it only where no other process reads
///   ([`EmulatorPds`]'s release), so what one opened stays whole while it runs.
///
/// Each process has one hold of each file, however many worlds it runs. A
/// root that is no local directory has neither, and no bare metal build does.
#[derive(Debug, Clone)]
pub struct PdsLock {
	#[cfg(feature = "std")]
	root: AbsPath,
	#[cfg(feature = "std")]
	readers: fs_ext::SharedFileLock,
}

/// A process's hold on a [`PdsLock`]'s root as its one writer, until its last
/// clone drops.
#[derive(Debug, Clone)]
pub struct PdsWriter {
	#[cfg(feature = "std")]
	lock: fs_ext::FileLock,
}

/// Another process holds the root of an [`EmulatorPds`] as its one writer
/// ([`PdsLock::write`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
	"`{root}` is written by another process{holder}: one process writes a \
	 package's compiled form at a time, since each write retires the blobs it \
	 no longer names. Stop it, or run this through it"
)]
pub struct PdsHeld {
	/// The folder held.
	pub root: SmolStr,
	/// The holder as the message says it, ie ` (pid 4021)`, empty where it is
	/// not known.
	pub holder: SmolStr,
}

impl PdsHeld {
	/// The refusal `err` is, when it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

impl PdsLock {
	/// What a server notes in the lock it keeps.
	#[cfg(feature = "std")]
	const SERVING: &'static str = "serving";
	/// How often a held file is tried again.
	#[cfg(feature = "std")]
	const POLL: Duration = Duration::from_millis(25);
	/// How long another process's write is waited for before it is taken for
	/// one that never ends.
	#[cfg(feature = "std")]
	const LONGEST_WRITE: Duration = Duration::from_secs(120);

	/// Join the readers of `root`, waiting out a write deleting there, `None`
	/// where it is no local directory.
	///
	/// ## Errors
	/// Errors where the directory refuses the file.
	pub async fn read(root: &BlobStore) -> Result<Option<Self>> {
		cfg_if! {
			if #[cfg(feature = "std")] {
				let Some(root) = root.write_dir() else {
					return Ok(None);
				};
				let path = format!("{root}.readers");
				loop {
					if let Some(readers) = fs_ext::try_share_file(&path)? {
						return Self { root, readers }.xsome().xok();
					}
					time_ext::sleep(Self::POLL).await;
				}
			} else {
				let _ = root;
				Ok(None)
			}
		}
	}

	/// Hold the root as its one writer until the answer drops, waiting for
	/// another process's write to end. A process already holding it shares
	/// that hold.
	///
	/// ## Errors
	/// Errors with a [`PdsHeld`] where another process serves the package, or
	/// holds the root longer than any write takes.
	pub async fn write(&self) -> Result<PdsWriter> {
		cfg_if! {
			if #[cfg(feature = "std")] {
				let path = self.writer_path();
				let started = Instant::now();
				let mut served = false;
				loop {
					if let Some(lock) = fs_ext::try_lock_file(&path)? {
						return PdsWriter { lock }.xok();
					}
					let holder = fs_ext::LockHolder::read(&path);
					let serves = holder.note == Self::SERVING;
					// a server that ended leaves its note until the next
					// holder writes over it, so it is believed the second time
					if (serves && served)
						|| started.elapsed() > Self::LONGEST_WRITE
					{
						return Err(PdsHeld {
							root: self.root.to_string().into(),
							holder: holder
								.pid
								.map(|pid| format!(" (pid {pid})").into())
								.unwrap_or_default(),
						}
						.into());
					}
					served = serves;
					time_ext::sleep(Self::POLL).await;
				}
			} else {
				PdsWriter {}.xok()
			}
		}
	}

	/// [`write`](Self::write) as a process serving the package, which holds
	/// the root for as long as it runs: another is refused rather than left
	/// waiting.
	///
	/// ## Errors
	/// Errors as [`write`](Self::write) does.
	pub async fn serve(&self) -> Result<PdsWriter> {
		let writer = self.write().await?;
		#[cfg(feature = "std")]
		writer.lock.note(Self::SERVING)?;
		writer.xok()
	}

	/// Hold the root with no other process reading it, `None` while one does.
	/// Asked by the writer alone ([`write`](Self::write)).
	#[cfg(feature = "std")]
	pub(super) fn try_alone(&self) -> Result<Option<fs_ext::AloneFileLock>> {
		self.readers.try_alone()?.xok()
	}

	#[cfg(feature = "std")]
	fn writer_path(&self) -> String { format!("{}.lock", self.root) }
}

#[cfg(all(test, feature = "fs", not(target_arch = "wasm32")))]
mod test {
	use super::*;

	/// Another process's write is waited for, and a server refuses at once.
	/// Another process is another open file here, which is what the kernel
	/// tells apart.
	#[beet_core::test]
	async fn a_write_waits_for_a_write_and_never_for_a_server() {
		let dir = TempDir::new().unwrap();
		let root = BlobStore::new(FsStore::new(dir.path().join("pds")));
		let lock = PdsLock::read(&root).await.unwrap().unwrap();
		let path = dir.path().join("pds.lock");
		std::fs::write(&path, "7").unwrap();
		let other = std::fs::File::open(&path).unwrap();
		other.try_lock().unwrap();

		let mut write = Box::pin(lock.write());
		for _ in 0..4 {
			futures_lite::future::poll_once(&mut write)
				.await
				.is_none()
				.xpect_true();
			time_ext::sleep(PdsLock::POLL).await;
		}
		other.unlock().unwrap();
		drop(write.await.unwrap());

		std::fs::write(&path, format!("7 {}", PdsLock::SERVING)).unwrap();
		other.try_lock().unwrap();
		let refusal = lock.write().await.unwrap_err();
		PdsHeld::of(&refusal).unwrap().holder.xpect_eq(" (pid 7)");
		// a server that was killed leaves its note and no lock
		other.unlock().unwrap();
		lock.write().await.xpect_ok();
	}
}
