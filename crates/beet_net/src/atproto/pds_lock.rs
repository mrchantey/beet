//! [`PdsLock`]: which processes read an emulated repo's directory, and which
//! one writes it.
use crate::prelude::*;
use beet_core::prelude::*;

/// This process's place among those using the root of an [`EmulatorPds`], a
/// directory, as one of its readers for as long as any clone lives.
///
/// Three files beside the root say who is there, each a kernel lock, so a
/// process that ends however it ends is gone from all of them:
///
/// - `<root>.lock` is held by the one process writing, for the write alone
///   ([`write`](Self::write)). Another that must write waits for it to end.
/// - `<root>.serving` is held by the one process serving the package, for as
///   long as it does ([`serve`](Self::serve)). No other writes meanwhile
///   ([`PdsHeld`]).
/// - `<root>.readers` is shared by every process reading. A write that drops
///   a blob's last reference deletes it only where no other process reads
///   ([`EmulatorPds`]'s release), so what one opened stays whole while it runs.
///
/// Each process has one hold of each file, however many worlds it runs. A
/// root that is no local directory has none, and no bare metal build does.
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
	#[allow(dead_code, reason = "held for its drop")]
	lock: fs_ext::FileLock,
}

/// A process's claim on a [`PdsLock`]'s root as the one serving its package,
/// until its last clone drops ([`PdsLock::serve`]).
#[derive(Debug, Clone)]
pub struct PdsServing {
	#[cfg(feature = "std")]
	#[allow(dead_code, reason = "held for its drop")]
	lock: fs_ext::FileLock,
}

/// A repo no other process reads while this lives ([`Pds::alone`]).
#[derive(Debug, Default)]
pub struct PdsAlone {
	/// `None` for a repo no other process reads the directory of.
	#[cfg(feature = "std")]
	#[allow(dead_code, reason = "held for its drop")]
	lock: Option<fs_ext::AloneFileLock>,
}

/// Another process serves the package of an [`EmulatorPds`]'s root, or has held
/// it as its one writer for longer than any write takes ([`PdsLock::write`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{root}` is held by another process{holder}, {}", Self::advice(.is_apart))]
pub struct PdsHeld {
	/// The folder held.
	pub root: SmolStr,
	/// The holder as the message says it, ie ` (pid 4021)`, empty where it is
	/// not known.
	pub holder: SmolStr,
	/// Whether the process refused runs on a form of its own, compiled beside
	/// the holder ([`EmulatorPds::refusing`]), so it is refused until it is
	/// started again, whether or not the holder has ended.
	pub is_apart: bool,
}

impl PdsHeld {
	/// Why it is refused, and what to do of it.
	fn advice(is_apart: &bool) -> &'static str {
		match is_apart {
			true => {
				"so this one compiled it for itself and keeps nothing written \
				 here: start it again once that one has ended"
			}
			false => {
				"which alone may write the package while it serves it: stop \
				 it, or run this through it"
			}
		}
	}

	/// The refusal `err` is, when it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

impl PdsLock {
	/// How often a held file is tried again.
	#[cfg(feature = "std")]
	const POLL: Duration = Duration::from_millis(25);
	/// How many times in a row a server finds the claim held before it is
	/// another server's.
	#[cfg(feature = "std")]
	const CLAIMS: usize = 4;
	/// How long another process's write is waited for before it is taken for
	/// one that never ends.
	#[cfg(feature = "std")]
	const LONGEST_WRITE: Duration = Duration::from_secs(120);

	/// Join the readers of `root`, waiting out a write deleting there, `None`
	/// where it is no local directory.
	///
	/// ## Errors
	/// Errors where the directory refuses the file, and where a write deletes
	/// there for longer than any takes.
	pub async fn read(root: &BlobStore) -> Result<Option<Self>> {
		cfg_if! {
			if #[cfg(feature = "std")] {
				let Some(root) = root.write_dir() else {
					return Ok(None);
				};
				let path = format!("{root}.readers");
				let readers = poll_ext::poll_with(
					|| {
						match fs_ext::try_share_file(&path)? {
							Some(readers) => ControlFlow::Break(readers),
							None => ControlFlow::Continue(()),
						}
						.xok()
					},
					Self::LONGEST_WRITE,
					Self::POLL,
				)
				.await?;
				Self { root, readers }.xsome().xok()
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
				loop {
					if let Some(server) =
						fs_ext::LockHolder::elsewhere(self.serving_path())?
					{
						return Err(self.held_by(server).into());
					}
					if let Some(lock) = fs_ext::try_lock_file(&path)? {
						return PdsWriter { lock }.xok();
					}
					if started.elapsed() > Self::LONGEST_WRITE {
						return Err(self
							.held_by(fs_ext::LockHolder::read(&path))
							.into());
					}
					time_ext::sleep(Self::POLL).await;
				}
			} else {
				PdsWriter {}.xok()
			}
		}
	}

	/// Claim the package as the one process serving it, until the answer
	/// drops: any other's write is refused rather than left waiting, while
	/// this one's are each made as any is ([`write`](Self::write)). `None`
	/// while another process serves it.
	///
	/// ## Errors
	/// Errors where the directory refuses the file.
	pub async fn serve(&self) -> Result<Option<PdsServing>> {
		cfg_if! {
			if #[cfg(feature = "std")] {
				// one asking who serves holds the file for an instant, which
				// is not a server
				for _ in 0..Self::CLAIMS {
					if let Some(lock) =
						fs_ext::try_lock_file(self.serving_path())?
					{
						return PdsServing { lock }.xsome().xok();
					}
					time_ext::sleep(Self::POLL).await;
				}
				Ok(None)
			} else {
				PdsServing {}.xsome().xok()
			}
		}
	}

	/// The refusal naming `holder`.
	#[cfg(feature = "std")]
	fn held_by(&self, holder: fs_ext::LockHolder) -> PdsHeld {
		PdsHeld {
			root: self.root.to_string().into(),
			holder: holder
				.pid
				.map(|pid| format!(" (pid {pid})").into())
				.unwrap_or_default(),
			is_apart: false,
		}
	}

	/// Hold the root with no other process reading it, `None` while one does.
	/// Asked by the writer alone ([`write`](Self::write)).
	pub(super) fn try_alone(&self) -> Result<Option<PdsAlone>> {
		cfg_if! {
			if #[cfg(feature = "std")] {
				self.readers
					.try_alone()?
					.map(|lock| PdsAlone { lock: Some(lock) })
					.xok()
			} else {
				PdsAlone::default().xsome().xok()
			}
		}
	}

	#[cfg(feature = "std")]
	fn writer_path(&self) -> String { format!("{}.lock", self.root) }

	#[cfg(feature = "std")]
	fn serving_path(&self) -> String { format!("{}.serving", self.root) }
}

#[cfg(all(test, feature = "fs", not(target_arch = "wasm32")))]
mod test {
	use super::*;

	/// Another process's write is waited for, and a server refuses at once.
	#[beet_core::test]
	async fn a_write_waits_for_a_write_and_never_for_a_server() {
		let dir = TempDir::new().unwrap();
		let root = BlobStore::new(FsStore::new(dir.path().join("pds")));
		let lock = PdsLock::read(&root).await.unwrap().unwrap();
		let other = held_elsewhere(dir.path().join("pds.lock"));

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

		let server = held_elsewhere(dir.path().join("pds.serving"));
		let refusal = lock.write().await.unwrap_err();
		PdsHeld::of(&refusal).unwrap().holder.xpect_eq(" (pid 7)");
		lock.serve().await.unwrap().xpect_none();
		// a server that was killed leaves its file and no lock
		server.unlock().unwrap();
		drop(lock.write().await.unwrap());
		// and the one serving writes as any other does
		let _serving = lock.serve().await.unwrap().unwrap();
		lock.write().await.xpect_ok();
	}

	/// A server asks again where the claim is held for an instant, as one
	/// asking who serves holds it, and a reader where a write deletes.
	#[beet_core::test]
	async fn an_instants_hold_is_waited_out() {
		let dir = TempDir::new().unwrap();
		let root = BlobStore::new(FsStore::new(dir.path().join("pds")));
		let path = dir.path().join("pds.readers");
		let deleting = held_elsewhere(&path);
		let mut read = Box::pin(PdsLock::read(&root));
		futures_lite::future::poll_once(&mut read)
			.await
			.is_none()
			.xpect_true();
		deleting.unlock().unwrap();
		let lock = read.await.unwrap().unwrap();

		let asking = held_elsewhere(dir.path().join("pds.serving"));
		let mut serve = Box::pin(lock.serve());
		futures_lite::future::poll_once(&mut serve)
			.await
			.is_none()
			.xpect_true();
		asking.unlock().unwrap();
		serve.await.unwrap().xpect_some();
	}

	/// The root [`servers_child`] is told to write.
	#[cfg(unix)]
	const CHILD_ROOT: &str = "BEET_TEST_PDS_CHILD_ROOT";

	/// A process a server started is refused as any other is: a server does
	/// not wait on its child, so both could write at once.
	#[cfg(unix)]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_child_of_a_server_is_refused() {
		let dir = TempDir::new().unwrap();
		let path = dir.path().join("pds");
		let root = BlobStore::new(FsStore::new(path.clone()));
		let lock = PdsLock::read(&root).await.unwrap().unwrap();
		let _serving = lock.serve().await.unwrap().unwrap();
		let child = process_ext::this_test(["servers_child", "--ignored"])
			.unwrap()
			.env(CHILD_ROOT, path.as_str())
			.output()
			.unwrap();
		if !child.status.success() {
			panic!("{}", String::from_utf8_lossy(&child.stdout));
		}
		// what the child was told, so one that never ran proves nothing
		fs_ext::read_to_string(dir.path().join("refusal"))
			.unwrap()
			.xpect_eq(format!(" (pid {})", std::process::id()));
	}

	/// The child of the test above, run by it alone.
	#[cfg(unix)]
	#[beet_core::test]
	#[ignore = "the child of `a_child_of_a_server_is_refused`"]
	async fn servers_child() {
		let Ok(path) = env_ext::var(CHILD_ROOT) else {
			return;
		};
		let path = AbsPath::new(path.as_str()).unwrap();
		let root = BlobStore::new(FsStore::new(path.clone()));
		let lock = PdsLock::read(&root).await.unwrap().unwrap();
		let refusal = lock.write().await.unwrap_err();
		fs_ext::write(
			path.parent().unwrap().join("refusal"),
			PdsHeld::of(&refusal).unwrap().holder.as_str(),
		)
		.unwrap();
	}
}
