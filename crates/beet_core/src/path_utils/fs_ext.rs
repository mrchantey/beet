//! Cross-platform file system utilities, including
//! wrappers around [`std::fs`], [`async_fs`] and [`js_runtime`]
//! with ergonomics better suited to the application layer:
//! - outputs the file path on fs error
//! - creates missing directories when writing files
use crate::prelude::*;
use futures_lite::Stream;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitStatus;
use std::sync::Arc;

/// The workspace relative directory for this file,
/// internally using the `file!()` macro.
/// ## Example
///
/// ```rust
/// # use beet_core::prelude::*;
/// let dir = dir!();
/// ```
#[macro_export]
macro_rules! dir {
	() => {
		std::path::Path::new(file!()).parent().unwrap()
	};
}

/// Get the current working directory
pub fn current_dir() -> FsResult<PathBuf> {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			return js_runtime::cwd().xinto::<PathBuf>().xok();
		} else {
			return std::env::current_dir().map_err(|e| FsError::io(".", e));
		}
	}
}

/// The current user's home directory: `HOME`, or `USERPROFILE` on windows.
/// Errors naming both when neither is set, ie a container or a browser tab.
///
/// The one reading of "home" in beet: the `~` a store uri expands and the
/// config directory an identity file lives in both come through here.
pub fn home_dir() -> Result<PathBuf> {
	env_ext::var("HOME")
		.or_else(|_| env_ext::var("USERPROFILE"))
		.map(|home| PathBuf::from(home.as_str()))
		.map_err(|_| {
			bevyhow!(
				"no home directory: neither `HOME` nor `USERPROFILE` is set"
			)
		})
}

/// `path` with a leading `~`, alone or before a `/`, read as [`home_dir`], so
/// what is authored never spells a user's home. Any other `~foo` is a name.
///
/// ## Errors
/// Errors when the path is under `~` and there is no home directory.
pub fn expand_home(path: &str) -> Result<SmolStr> {
	match path.strip_prefix('~') {
		Some(rest) if rest.is_empty() || rest.starts_with('/') => {
			SmolStr::from(format!("{}{rest}", home_dir()?.to_string_lossy()))
		}
		_ => path.into(),
	}
	.xok()
}

/// The user's config directory: `XDG_CONFIG_HOME` when set, else
/// `~/.config` under [`home_dir`].
pub fn config_dir() -> Result<PathBuf> {
	match env_ext::var("XDG_CONFIG_HOME") {
		Ok(dir) if !dir.is_empty() => PathBuf::from(dir.as_str()).xok(),
		_ => home_dir().map(|home| home.join(".config")),
	}
}

/// The user's data directory: `XDG_DATA_HOME` when set, else
/// `~/.local/share` under [`home_dir`]. What lives here is the user's own and
/// shared by every checkout, ie a signed in session.
pub fn data_dir() -> Result<PathBuf> {
	match env_ext::var("XDG_DATA_HOME") {
		Ok(dir) if !dir.is_empty() => PathBuf::from(dir.as_str()).xok(),
		_ => home_dir().map(|home| home.join(".local/share")),
	}
}

/// The user's state directory: `XDG_STATE_HOME` when set, else
/// `~/.local/state` under [`home_dir`]. What lives here is this machine's
/// alone and outlasts a login, ie the socket of what a person left running.
pub fn state_dir() -> Result<PathBuf> {
	match env_ext::var("XDG_STATE_HOME") {
		Ok(dir) if !dir.is_empty() => PathBuf::from(dir.as_str()).xok(),
		_ => home_dir().map(|home| home.join(".local/state")),
	}
}

/// The user's cache directory: `XDG_CACHE_HOME` when set, else `~/.cache`
/// under [`home_dir`]. What lives here is derived and may be deleted.
pub fn cache_dir() -> Result<PathBuf> {
	match env_ext::var("XDG_CACHE_HOME") {
		Ok(dir) if !dir.is_empty() => PathBuf::from(dir.as_str()).xok(),
		_ => home_dir().map(|home| home.join(".cache")),
	}
}

/// The directory of the user's login session, `XDG_RUNTIME_DIR`: theirs alone,
/// in memory, and gone with their last login, ie where a socket or a session's
/// credential is kept. `None` where no login gave them one.
pub fn runtime_dir() -> Option<PathBuf> {
	env_ext::var("XDG_RUNTIME_DIR")
		.ok()
		.filter(|dir| fs_ext::is_dir(dir.as_str()))
		.map(|dir| PathBuf::from(dir.as_str()))
}

/// Copy a directory recursively, creating it if it doesnt exist
/// This also provides consistent behavior with the `cp` command:
/// -
pub fn copy_recursive(
	source: impl AsRef<Path>,
	destination: impl AsRef<Path>,
) -> FsResult {
	let source = source.as_ref();
	let destination = destination.as_ref();

	fs_ext::create_dir_all(&destination)?;
	for entry in ReadDir::all(source)? {
		let file_name = path_ext::file_name(&entry)?;
		if entry.is_dir() {
			fs_ext::copy_recursive(&entry, destination.join(file_name))?;
		} else {
			fs_ext::copy(&entry, destination.join(file_name))?;
		}
	}
	Ok(())
}

/// Copy a single file, creating the destination's parent directories if needed.
/// Returns the number of bytes copied. The runner's filesystem on wasm copies
/// none, so there it is read whole and written.
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> FsResult<u64> {
	let from = from.as_ref();
	let to = to.as_ref();
	if let Some(parent) = to.parent() {
		fs_ext::create_dir_all(parent)?;
	}
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let bytes = fs_ext::read(from)?;
			fs_ext::write(to, &bytes)?;
			Ok(bytes.len() as u64)
		} else {
			fs::copy(from, to).map_err(|err| FsError::io(from, err))
		}
	}
}

/// Move the file or directory at `from` to `to`, atomic within one filesystem
/// and refused across two. A file replaces any file there.
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> FsResult {
	let from = from.as_ref();
	let to = to.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			js_runtime::rename(&from.to_string_lossy(), &to.to_string_lossy())
				.map_err(|err| FsError::io(from, err))
		} else {
			fs::rename(from, to).map_err(|err| FsError::io(from, err))
		}
	}
}

/// The size of a file in bytes, from its metadata.
pub fn file_size(path: impl AsRef<Path>) -> FsResult<u64> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			js_runtime::file_size(&path.to_string_lossy())
				.ok_or_else(|| FsError::file_not_found(path))
		} else {
			fs::metadata(path)
				.map(|meta| meta.len())
				.map_err(|err| FsError::io(path, err))
		}
	}
}

/// What the filesystem says of a file's content without reading it: its size,
/// when it last changed and which file it is. Equal marks are one content,
/// but for a file changed twice within the clock's own step
/// ([`is_settled`](Self::is_settled)).
///
/// ```
/// # use beet_core::prelude::*;
/// let dir = TempDir::new().unwrap();
/// let path = dir.path().join("song.wav");
/// fs_ext::write(&path, "la").unwrap();
/// let mark = fs_ext::FileMark::of(&path).unwrap();
/// mark.size().xpect_eq(2);
/// (fs_ext::FileMark::of(&path).unwrap() == mark).xpect_true();
/// fs_ext::write(&path, "la la").unwrap();
/// (fs_ext::FileMark::of(&path).unwrap() == mark).xpect_false();
/// ```
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMark {
	size: u64,
	modified: std::time::SystemTime,
	/// When the inode last changed, which no write can set back, and the
	/// device and inode, which a file renamed over this one does not share.
	#[cfg(unix)]
	inode: (i64, i64, u64, u64),
}

#[cfg(not(target_arch = "wasm32"))]
impl FileMark {
	/// How long a file is at rest before its mark is its content's alone,
	/// longer than the step of any filesystem's clock.
	pub const SETTLED: core::time::Duration =
		core::time::Duration::from_secs(2);

	/// The mark of the file at `path`, followed where it is a link.
	pub fn of(path: impl AsRef<Path>) -> FsResult<Self> {
		let path = path.as_ref();
		let meta = fs::metadata(path).map_err(|err| FsError::io(path, err))?;
		Self {
			size: meta.len(),
			modified: meta.modified().map_err(|err| FsError::io(path, err))?,
			#[cfg(unix)]
			inode: {
				use std::os::unix::fs::MetadataExt;
				(meta.ctime(), meta.ctime_nsec(), meta.dev(), meta.ino())
			},
		}
		.xok()
	}

	/// The file's size in bytes.
	pub fn size(&self) -> u64 { self.size }

	/// Whether the file last changed long enough ago that another change
	/// would be another mark. A time in the future is never settled.
	pub fn is_settled(&self) -> bool {
		let now = std::time::SystemTime::now();
		let at_rest = |since: std::time::SystemTime| {
			now.duration_since(since)
				.is_ok_and(|rest| rest > Self::SETTLED)
		};
		cfg_if! {
			if #[cfg(unix)] {
				// a write may set the modified time to any, never this one
				let changed = std::time::UNIX_EPOCH
					+ core::time::Duration::new(
						self.inode.0.max(0) as u64,
						self.inode.1 as u32,
					);
				at_rest(changed)
			} else {
				at_rest(self.modified)
			}
		}
	}
}

/// Checks if a path exists on the filesystem.
pub fn exists(path: impl AsRef<Path>) -> FsResult<bool> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			return js_runtime::exists(&path.to_string_lossy()).xok();
		} else {
			match fs::exists(path) {
				Ok(val) => Ok(val),
				// a path beneath a file names nothing
				Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => {
					Ok(false)
				}
				Err(err) => Err(FsError::io(path, err)),
			}
		}
	}
}

/// Whether `path` holds no entries. A missing path reads as empty, so a caller
/// guarding against mirroring nothing treats "absent" and "present but bare" the
/// same.
pub fn is_dir_empty(path: impl AsRef<Path>) -> FsResult<bool> {
	match exists(&path)? {
		true => ReadDir::all(&path).map(|entries| entries.is_empty()),
		false => Ok(true),
	}
}

/// Whether `path` is a directory. A missing path reads as `false`.
pub fn is_dir(path: impl AsRef<Path>) -> bool {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			js_runtime::is_dir(&path.to_string_lossy())
		} else {
			fs::metadata(path).map(|meta| meta.is_dir()).unwrap_or(false)
		}
	}
}

/// The symbolic links directly in the directory `path`, one naming nothing
/// included, which a [`ReadDir`] skips. Always empty on wasm, which has no link
/// metadata.
pub fn symlinks(path: impl AsRef<Path>) -> FsResult<Vec<PathBuf>> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let _ = path;
			Ok(Vec::new())
		} else {
			fs::read_dir(path)
				.map_err(|err| FsError::io(path, err))?
				.map(|entry| {
					entry
						.map(|entry| entry.path())
						.map_err(|err| FsError::io(path, err))
				})
				.filter(|entry| entry.as_ref().map_or(true, is_symlink))
				.collect()
		}
	}
}

/// Whether `path` is a symbolic link, without following it. Always false on
/// wasm, which has no link metadata.
pub fn is_symlink(path: impl AsRef<Path>) -> bool {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let _ = path;
			false
		} else {
			fs::symlink_metadata(path)
				.map(|meta| meta.file_type().is_symlink())
				.unwrap_or(false)
		}
	}
}

/// Async version of [`exists`].
pub async fn exists_async(path: impl AsRef<Path>) -> FsResult<bool> {
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		fs_ext::exists(path)
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		let path = path.as_ref();
		match async_fs::metadata(path).await {
			Ok(_) => Ok(true),
			// absent, or beneath a file, which names nothing
			Err(err)
				if matches!(
					err.kind(),
					std::io::ErrorKind::NotFound
						| std::io::ErrorKind::NotADirectory
				) =>
			{
				Ok(false)
			}
			Err(err) => Err(FsError::io(path, err)),
		}
	}
}

/// Creates a directory and all parent directories if they don't exist.
pub fn create_dir_all(path: impl AsRef<Path>) -> FsResult<()> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			return js_runtime::create_dir_all(&path.to_string_lossy()).xok();
		} else {
			return fs::create_dir_all(path).map_err(|err| FsError::io(path, err));
		}
	}
}

/// Async version of [`create_dir_all`].
pub async fn create_dir_all_async(path: impl AsRef<Path>) -> FsResult<()> {
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		fs_ext::create_dir_all(path)
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		let path = path.as_ref();
		async_fs::create_dir_all(path)
			.await
			.map_err(|err| FsError::io(path, err))
	}
}

/// Remove a file or a directory and all it holds. A symlink is removed
/// itself, never what it points to, which may be gone.
pub fn remove(path: impl AsRef<Path>) -> FsResult {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			// the runner's recursive remove (`Deno.removeSync`); a missing path errors,
			// matching the native `fs::metadata` probe below.
			js_runtime::remove(&path.to_string_lossy())
		} else {
			match fs::symlink_metadata(path) {
				Ok(meta) => {
					if meta.is_dir() {
						fs::remove_dir_all(path)
							.map_err(|err| FsError::io(path, err))?;
					} else {
						fs::remove_file(path).map_err(|err| FsError::io(path, err))?;
					}
					Ok(())
				}
				Err(err) => Err(FsError::io(path, err)),
			}
		}
	}
}

/// Async version of [`remove`].
pub async fn remove_async(path: impl AsRef<Path>) -> FsResult {
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		fs_ext::remove(path)
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		let path = path.as_ref();
		match async_fs::symlink_metadata(path).await {
			Ok(meta) => {
				if meta.is_dir() {
					async_fs::remove_dir_all(path)
						.await
						.map_err(|err| FsError::io(path, err))?;
				} else {
					async_fs::remove_file(path)
						.await
						.map_err(|err| FsError::io(path, err))?;
				}
				Ok(())
			}
			Err(err) => Err(FsError::io(path, err)),
		}
	}
}

/// The workspace root a launch resolves every relative path against, set by a
/// launch that has one (cargo's own `[env]` block, the wasm runner) and read by
/// [`workspace_root`].
///
/// It lives here rather than in `env_ext` because `env_ext` owns the mechanism
/// of reading an environment and this is a *path* concern: the one name beet
/// resolves paths against, beside the function that resolves them.
///
/// `BEET_`-prefixed like every other variable beet owns, which is what lets
/// [`ChildProcess::without_launch_env`](crate::prelude::ChildProcess) catch it
/// in the prefix scrub rather than by name. It was once bare `WORKSPACE_ROOT`,
/// and the exception cost a hard-coded list of "the ones the prefix cannot
/// reach" that no longer has anything in it.
pub const WORKSPACE_ROOT: &str = "BEET_WORKSPACE_ROOT";

/// 1. tries to get the [`WORKSPACE_ROOT`] env var.
/// 2. if wasm, returns an empty path (the store root is the ambient origin — a bucket
///    root on a Cloudflare Worker, the served page origin in a browser — so paths
///    resolve relative to an empty root; a js runtime with a real root sets it).
/// 3. Otherwise return the closest ancestor (inclusive) that contains a `Cargo.lock` file
/// 4. Otherwise returns cwd
///
/// ## Panics
/// - The current directory is not found
/// - Insufficient permissions to access the current directory
pub fn workspace_root() -> PathBuf {
	if let Ok(root_str) = env_ext::var(WORKSPACE_ROOT) {
		return PathBuf::from(root_str.as_str());
	}
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			// no filesystem/workspace in a js runtime (browser, Cloudflare Worker): the
			// store root is the ambient origin, so paths resolve relative to an empty root.
			// A js runtime with a real root sets BEET_WORKSPACE_ROOT above; panicking here made
			// serving any site from a Worker impossible.
			return PathBuf::new();
		} else {
			use std::ffi::OsString;
			let path = current_dir().unwrap();
			let mut path_ancestors = path.as_path().ancestors();
			while let Some(p) = path_ancestors.next() {
				if std::fs::read_dir(p).unwrap().any(|p| {
					p.map(|p| p.file_name() == OsString::from("Cargo.lock"))
						.unwrap_or(false)
				}) {
					return PathBuf::from(p);
				}
			}
			// If no workspace root is found, fall back to the current directory
			return path;
		}
	}
}

/// Reads a file as bytes.
pub fn read(path: impl AsRef<Path>) -> FsResult<Vec<u8>> {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			return js_runtime::read_file(&path.as_ref().to_string_lossy())
				.ok_or_else(|| FsError::file_not_found(path.as_ref()));
		} else {
			return std::fs::read(&path).map_err(|e| FsError::io(path, e));
		}
	}
}
/// Async version of [`read`].
pub async fn read_async(path: impl AsRef<Path>) -> FsResult<Vec<u8>> {
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		fs_ext::read(path)
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		async_fs::read(&path)
			.await
			.map_err(|e| FsError::io(path, e))
	}
}

/// Reads `len` bytes of a file from `offset`, fewer where the file ends
/// first, so a large file is read a part at a time rather than whole.
pub fn read_range(
	path: impl AsRef<Path>,
	offset: u64,
	len: usize,
) -> FsResult<Vec<u8>> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			// the runner's fs reads whole files only
			let bytes = fs_ext::read(path)?;
			let start = (offset as usize).min(bytes.len());
			let end = start.saturating_add(len).min(bytes.len());
			bytes[start..end].to_vec().xok()
		} else {
			use std::io::Read;
			use std::io::Seek;
			let mut file =
				fs::File::open(path).map_err(|err| FsError::io(path, err))?;
			file.seek(std::io::SeekFrom::Start(offset))
				.map_err(|err| FsError::io(path, err))?;
			let mut bytes = Vec::with_capacity(len);
			file.take(len as u64)
				.read_to_end(&mut bytes)
				.map_err(|err| FsError::io(path, err))?;
			bytes.xok()
		}
	}
}

/// Reads a file as a UTF-8 string.
pub fn read_to_string(path: impl AsRef<Path>) -> FsResult<String> {
	fs_ext::read(path.as_ref()).and_then(|bytes| {
		String::from_utf8(bytes).map_err(|e| FsError::other(path.as_ref(), e))
	})
}
/// Async version of [`read_to_string`].
pub async fn read_to_string_async(path: impl AsRef<Path>) -> FsResult<String> {
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		fs_ext::read_to_string(path)
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		async_fs::read_to_string(&path)
			.await
			.map_err(|e| FsError::io(path, e))
	}
}

/// Read a file and infer the [`MediaType`] from the file extension.
pub fn read_media(path: impl AsRef<Path>) -> FsResult<MediaBytes> {
	let path = path.as_ref();
	let media_type = MediaType::from_path(path);
	let bytes = fs_ext::read(path)?;
	Ok(MediaBytes::new(media_type, bytes))
}

/// Async version of [`read_media`].
pub async fn read_media_async(path: impl AsRef<Path>) -> FsResult<MediaBytes> {
	let path = path.as_ref();
	let media_type = MediaType::from_path(path);
	let bytes = fs_ext::read_async(path).await?;
	Ok(MediaBytes::new(media_type, bytes))
}

/// Stream a file as byte chunks.
///
/// On native with the `fs` feature, reads asynchronously in 64 KiB
/// chunks via [`async_fs::File`]. Otherwise falls back to reading the
/// entire file synchronously and yielding a single chunk.
pub fn read_stream(
	path: impl AsRef<Path>,
) -> FsResult<
	Pin<Box<dyn Stream<Item = Result<Vec<u8>, BevyError>> + Send + Sync>>,
> {
	let path = path.as_ref().to_path_buf();

	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		let bytes = fs_ext::read(&path)?;
		Ok(Box::pin(futures_lite::stream::once(Ok(bytes))))
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		use futures_lite::io::AsyncReadExt;
		// 64 KiB — matches the Linux kernel's default pipe/socket buffer size, ensuring a full
		// buffer drain in a single syscall. Also a round multiple of the 4 KiB page size (16 pages),
		// and comfortably fits in L2 cache. A reliable general-purpose default for async I/O.
		const CHUNK_SIZE: usize = 64 * 1024;
		// Validate path exists synchronously to return an early error.
		if !std::fs::exists(&path).unwrap_or(false) {
			return Err(FsError::file_not_found(&path));
		}
		let stream =
			futures_lite::stream::unfold(None::<async_fs::File>, move |file| {
				let path = path.clone();
				async move {
					let mut file = match file {
						Some(file) => file,
						None => match async_fs::File::open(&path).await {
							Ok(file) => file,
							Err(err) => {
								return Some((
									Err(BevyError::from(FsError::io(
										&path, err,
									))),
									None,
								));
							}
						},
					};
					let mut buf = vec![0u8; CHUNK_SIZE];
					match file.read(&mut buf).await {
						Ok(0) => None,
						Ok(num) => {
							buf.truncate(num);
							Some((Ok(buf), Some(file)))
						}
						Err(err) => Some((
							Err(BevyError::from(FsError::io(&path, err))),
							None,
						)),
					}
				}
			});
		Ok(Box::pin(stream))
	}
}

/// Stream a file as UTF-8 string chunks via [`TextStream`].
///
/// Internally calls [`read_stream`] and pipes bytes through
/// [`stream_ext::bytes_to_text`] for cross-boundary UTF-8 decoding.
pub fn read_stream_string(
	path: impl AsRef<Path>,
) -> FsResult<crate::utils::TextStream> {
	let byte_stream = fs_ext::read_stream(path)?;
	crate::utils::stream_ext::bytes_to_text(byte_stream).xok()
}

#[extend::ext]
impl ExitStatus {
	fn xresult(&self) -> bevy::prelude::Result<()> {
		if self.success() {
			Ok(())
		} else {
			bevybail!("Process exited with non-zero status: {}", self)
		}
	}
}

/// Run a 'touch' command for the provided path
pub fn touch(path: impl AsRef<Path>) -> bevy::prelude::Result {
	std::process::Command::new("touch")
		.arg(path.as_ref())
		.status()?
		.xresult()?
		.xok()
}

/// Create or truncate the file at `path`, its directories first, answering
/// the open file for writing, ie a child process's log. Native only, since a
/// browser holds no file handle.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_file(path: impl AsRef<Path>) -> FsResult<fs::File> {
	let path = path.as_ref();
	if let Some(parent) = path.parent() {
		fs_ext::create_dir_all(parent)?;
	}
	fs::File::create(path).map_err(|err| FsError::io(path, err))
}

/// Write a file, ensuring the path exists
pub fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> FsResult {
	let path = path.as_ref();
	if let Some(parent) = path.parent() {
		fs_ext::create_dir_all(parent)?;
	}
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let path = path.to_string_lossy();
			match js_runtime::write_file(&path, data.as_ref()) {
				Some(err) => Err(FsError::other(path.as_ref(), err)),
				None => Ok(()),
			}
		} else {
			fs::write(path, data).map_err(|err| FsError::io(path, err))?;
			Ok(())
		}
	}
}

/// Append to a file, creating it and its directory where missing, so a
/// large file is written a part at a time.
pub fn append(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> FsResult {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			// the runner's fs writes whole files only
			let mut bytes = match fs_ext::exists(path)? {
				true => fs_ext::read(path)?,
				false => Vec::new(),
			};
			bytes.extend_from_slice(data.as_ref());
			fs_ext::write(path, bytes)
		} else {
			use std::io::Write;
			if let Some(parent) = path.parent() {
				fs_ext::create_dir_all(parent)?;
			}
			fs::OpenOptions::new()
				.create(true)
				.append(true)
				.open(path)
				.and_then(|mut file| file.write_all(data.as_ref()))
				.map_err(|err| FsError::io(path, err))
		}
	}
}

/// Write a file only its owner may read, creating its directory: the shape a
/// private key needs, since `ssh` refuses a group- or world-readable one and
/// an age identity must never be one. On unix the file is `0600` from the
/// moment it exists; elsewhere this is a plain [`write`].
///
/// Written whole or not at all, as [`write_replacing`] is, and flushed to the
/// disk before it replaces the old one: a crash part way leaves the old value,
/// ie the one refresh token a session holds. A symlink at `path` is kept, the
/// file it names replaced.
pub fn write_private(
	path: impl AsRef<Path>,
	data: impl AsRef<[u8]>,
) -> FsResult {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(unix)] {
			use std::io::Write;
			use std::os::unix::fs::OpenOptionsExt;
			if let Some(parent) = path.parent() {
				fs_ext::create_dir_all(parent)?;
			}
			let target = match path.is_symlink() {
				true => fs::canonicalize(path)
					.map_err(|err| FsError::io(path, err))?,
				false => path.to_path_buf(),
			};
			let temp = replacing_path(&target);
			// one a crashed process of this pid left
			fs::remove_file(&temp).ok();
			fs::OpenOptions::new()
				.write(true)
				.create_new(true)
				.mode(0o600)
				.open(&temp)
				.and_then(|mut file| {
					file.write_all(data.as_ref())?;
					file.sync_all()
				})
				.and_then(|_| fs::rename(&temp, &target))
				.map_err(|err| {
					fs::remove_file(&temp).ok();
					FsError::io(path, err)
				})
		} else {
			fs_ext::write(path, data)
		}
	}
}

/// Create a directory (and its parents) that only its owner may enter, what
/// a browser profile holding session cookies or a directory of identity
/// files needs. On unix the directory itself is `0700` (an existing one
/// tightened to it); elsewhere this is a plain [`create_dir_all`].
pub fn create_dir_private(path: impl AsRef<Path>) -> FsResult {
	let path = path.as_ref();
	fs_ext::create_dir_all(path)?;
	cfg_if! {
		if #[cfg(unix)] {
			use std::os::unix::fs::PermissionsExt;
			fs::set_permissions(path, fs::Permissions::from_mode(0o700))
				.map_err(|err| FsError::io(path, err))?;
		}
	}
	Ok(())
}

/// Let only the owner read and write the file at `path`, ie a unix socket,
/// whose file decides who connects. On unix it is `0600`; elsewhere this does
/// nothing.
pub fn set_private(path: impl AsRef<Path>) -> FsResult {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(unix)] {
			use std::os::unix::fs::PermissionsExt;
			fs::set_permissions(path, fs::Permissions::from_mode(0o600))
				.map_err(|err| FsError::io(path, err))?;
		}
	}
	let _ = path;
	Ok(())
}

/// Whether only the owner may read `path`: what [`write_private`] leaves and
/// what a private key must stay, since `age -d -o` and a shell redirect
/// write `0644`. On unix no group or other bit is set; elsewhere always true.
pub fn is_private(path: impl AsRef<Path>) -> FsResult<bool> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(unix)] {
			use std::os::unix::fs::PermissionsExt;
			fs::metadata(path)
				.map(|meta| meta.permissions().mode() & 0o077 == 0)
				.map_err(|err| FsError::io(path, err))
		} else {
			let _ = path;
			Ok(true)
		}
	}
}

/// Async version of write: Write a file, ensuring the path exists.
/// Falls back to `fs_ex::write` without the feature flag
pub async fn write_async(
	path: impl AsRef<Path>,
	data: impl AsRef<[u8]>,
) -> FsResult {
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	{
		fs_ext::write(path, data)
	}
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	{
		let path = path.as_ref();
		if let Some(parent) = path.parent() {
			fs_ext::create_dir_all_async(parent).await?;
		}
		async_fs::write(path, data)
			.await
			.map_err(|err| FsError::io(path, err))?;
		Ok(())
	}
}

/// The suffix of the temporary file [`write_replacing`] renames into place, so
/// a listing in flight can skip it.
pub const REPLACING_SUFFIX: &str = ".beet-replacing";

/// Write a file whole or not at all, ensuring the path exists: the data
/// lands in a sibling temporary file, named with [`REPLACING_SUFFIX`], renamed
/// over `path`, so a concurrent reader sees the old content or the new and
/// never a torn write. On wasm a plain [`write()`], the runner's fs having no
/// rename.
pub fn write_replacing(
	path: impl AsRef<Path>,
	data: impl AsRef<[u8]>,
) -> FsResult {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			fs_ext::write(path, data)
		} else {
			let mut file = ReplacingFile::create(path)?;
			file.append(data)?;
			file.commit()
		}
	}
}

/// A file written a part at a time and seen only once it is whole: the parts
/// land in a sibling temporary file, named with [`REPLACING_SUFFIX`], which
/// [`commit`](Self::commit) renames over the path. Dropped before that, by a
/// failure or a cancelled task, it removes what it wrote and leaves the path
/// as it was. Not on wasm, whose runner has neither an append nor a rename.
///
/// ```
/// # use beet_core::prelude::*;
/// let dir = TempDir::new().unwrap();
/// let path = dir.join("large.bin");
/// let mut file = fs_ext::ReplacingFile::create(&path).unwrap();
/// file.append("one ").unwrap();
/// file.append("two").unwrap();
/// fs_ext::exists(&path).unwrap().xpect_false();
/// file.commit().unwrap();
/// fs_ext::read_to_string(&path).unwrap().xpect_eq("one two");
/// ```
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct ReplacingFile {
	/// The path replaced.
	path: PathBuf,
	/// Where the parts land until then.
	temp: PathBuf,
	file: fs::File,
}

#[cfg(not(target_arch = "wasm32"))]
impl ReplacingFile {
	/// An empty file to replace `path`, its directory created where missing.
	pub fn create(path: impl AsRef<Path>) -> FsResult<Self> {
		let path = path.as_ref();
		if let Some(parent) = path.parent() {
			fs_ext::create_dir_all(parent)?;
		}
		let temp = replacing_path(path);
		Self {
			file: fs::File::create(&temp)
				.map_err(|err| FsError::io(&temp, err))?,
			path: path.to_path_buf(),
			temp,
		}
		.xok()
	}

	/// A copy of the file at `from` to replace `path`, made by the filesystem
	/// (a reflink where it has them) and keeping the permissions of `from`.
	pub fn copy_of(
		from: impl AsRef<Path>,
		path: impl AsRef<Path>,
	) -> FsResult<Self> {
		let from = from.as_ref();
		// opened first, so a missing source leaves no directory behind
		fs::File::open(from).map_err(|err| FsError::io(from, err))?;
		let this = Self::create(path)?;
		fs::copy(from, &this.temp).map_err(|err| FsError::io(from, err))?;
		this.xok()
	}

	/// Write `data` after what was written before.
	pub fn append(&mut self, data: impl AsRef<[u8]>) -> FsResult {
		use std::io::Write;
		self.file
			.write_all(data.as_ref())
			.map_err(|err| FsError::io(&self.temp, err))
	}

	/// The file as written so far, to check before it is committed.
	pub fn temp_path(&self) -> &Path { &self.temp }

	/// Replace the path with what was written, in one step.
	pub fn commit(self) -> FsResult {
		// what the drop then removes is already gone
		fs::rename(&self.temp, &self.path)
			.map_err(|err| FsError::io(&self.path, err))
	}
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for ReplacingFile {
	fn drop(&mut self) { fs::remove_file(&self.temp).ok(); }
}

/// A temporary sibling of `path` no other write uses, named with
/// [`REPLACING_SUFFIX`].
#[cfg(not(target_arch = "wasm32"))]
fn replacing_path(path: &Path) -> PathBuf {
	use core::sync::atomic::AtomicU64;
	use core::sync::atomic::Ordering;
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let name = path
		.file_name()
		.map(|name| name.to_string_lossy().to_string())
		.unwrap_or_default();
	path.with_file_name(format!(
		".{name}.{}-{}{REPLACING_SUFFIX}",
		std::process::id(),
		NEXT.fetch_add(1, Ordering::Relaxed)
	))
}

/// A directory locked by [`lock_dir`], until dropped.
#[derive(Debug)]
pub struct DirLock(
	/// `None` where the directory could not be locked.
	#[allow(dead_code, reason = "held for its drop")]
	Option<fs::File>,
);

impl DirLock {
	/// Whether the directory is held against other processes.
	pub fn is_held(&self) -> bool { self.0.is_some() }
}

/// Lock the directory at `path` against every other process locking it, ie by
/// another path through a symlink, blocking until it is free: an advisory lock
/// on the directory itself (`flock`), so no lock file is left behind or seen
/// by a watcher. The kernel releases it as the handle closes, however the
/// process ends.
///
/// Nothing is held, and [`DirLock::is_held`] says so, where a directory cannot
/// be opened to lock (anything but unix) or its filesystem has no locks.
///
/// # Errors
/// Errors when the directory cannot be opened, ie is missing.
pub fn lock_dir(path: impl AsRef<Path>) -> FsResult<DirLock> {
	let path = path.as_ref();
	cfg_if! {
		if #[cfg(unix)] {
			let dir =
				fs::File::open(path).map_err(|err| FsError::io(path, err))?;
			match dir.lock() {
				Ok(()) => Ok(DirLock(Some(dir))),
				Err(err) if err.kind() == std::io::ErrorKind::Unsupported => {
					Ok(DirLock(None))
				}
				Err(err) => Err(FsError::io(path, err)),
			}
		} else {
			let _ = path;
			Ok(DirLock(None))
		}
	}
}

/// The file at a path held exclusively by this process, from [`try_lock_file`]
/// until its last clone drops. Every clone is one hold, so a process taking
/// the same lock twice shares it rather than contending with itself.
#[derive(Debug, Clone)]
pub struct FileLock(
	#[allow(dead_code, reason = "held for its drop")] Arc<HeldFile>,
);

/// The open handle a [`FileLock`] holds, released by the kernel as it closes.
#[derive(Debug)]
pub struct HeldFile {
	path: PathBuf,
	#[cfg(not(target_arch = "wasm32"))]
	#[allow(dead_code, reason = "held for its drop")]
	file: fs::File,
}

impl FileLock {
	/// The locked file.
	pub fn path(&self) -> &Path { &self.0.path }

	/// Write `note` into the file after the holder's pid, for whoever finds it
	/// held to read ([`LockHolder::read`]), until the next holder writes its
	/// own.
	///
	/// # Errors
	/// Errors when the file cannot be written.
	pub fn note(&self, note: &str) -> FsResult {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				let _ = note;
				Ok(())
			} else {
				self.0.write_holder(note)
			}
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
impl HeldFile {
	/// Write this process's pid, then `note`, as the file's whole content.
	fn write_holder(&self, note: &str) -> FsResult {
		use std::io::Seek;
		use std::io::Write;
		let content = format!("{} {note}", std::process::id());
		let mut file = &self.file;
		file.set_len(0)
			.and_then(|()| file.rewind())
			.and_then(|()| file.write_all(content.trim_end().as_bytes()))
			.map_err(|err| FsError::io(&self.path, err))
	}
}

/// What the holder of a [`FileLock`] wrote into its file. One that ended
/// leaves it there, and one taking the lock this instant has not written it
/// yet, so it says who holds a lock found held, never whether it is.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LockHolder {
	/// The holder's process, `None` where the file names none.
	pub pid: Option<u32>,
	/// What it noted of its hold ([`FileLock::note`]), empty where nothing.
	pub note: String,
}

impl LockHolder {
	/// The holder the lock file at `path` names, none where it does not read.
	pub fn read(path: impl AsRef<Path>) -> Self {
		let content = fs::read_to_string(path).unwrap_or_default();
		let mut words = content.trim().splitn(2, ' ');
		Self {
			pid: words.next().and_then(|pid| pid.parse().ok()),
			note: words.next().unwrap_or_default().to_string(),
		}
	}
}

/// The file at a path held by this process beside any other sharing it, from
/// [`try_share_file`] until its last clone drops. Every clone is one hold, as
/// a [`FileLock`]'s is.
#[derive(Debug, Clone)]
pub struct SharedFileLock(Arc<SharedFile>);

/// The open handle a [`SharedFileLock`] holds, and how many
/// [`AloneFileLock`]s hold it exclusively.
#[derive(Debug)]
struct SharedFile {
	path: PathBuf,
	#[cfg(not(target_arch = "wasm32"))]
	held: std::sync::Mutex<(fs::File, usize)>,
}

/// A [`SharedFileLock`] no other process shares while this lives
/// ([`SharedFileLock::try_alone`]), shared again as the last one drops.
#[derive(Debug)]
pub struct AloneFileLock(
	#[cfg_attr(target_arch = "wasm32", allow(dead_code))] Arc<SharedFile>,
);

impl SharedFileLock {
	/// Hold the file alone, `None` while another process shares it. The share
	/// is let go for an instant either way, so of two processes asking at once
	/// neither may be answered: ask under a [`FileLock`] of their own.
	///
	/// # Errors
	/// Errors when the lock can be neither taken nor shared again.
	pub fn try_alone(&self) -> FsResult<Option<AloneFileLock>> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Ok(Some(AloneFileLock(self.0.clone())))
			} else {
				let io = |err| FsError::io(&self.0.path, err);
				let mut held =
					self.0.held.lock().unwrap_or_else(|err| err.into_inner());
				if held.1 == 0 {
					held.0.unlock().map_err(io)?;
					match held.0.try_lock() {
						Ok(()) => {}
						Err(fs::TryLockError::WouldBlock) => {
							held.0.lock_shared().map_err(io)?;
							return Ok(None);
						}
						Err(fs::TryLockError::Error(err))
							if err.kind()
								== std::io::ErrorKind::Unsupported => {}
						Err(fs::TryLockError::Error(err)) => {
							return Err(io(err));
						}
					}
				}
				held.1 += 1;
				Ok(Some(AloneFileLock(self.0.clone())))
			}
		}
	}
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for AloneFileLock {
	fn drop(&mut self) {
		let mut held =
			self.0.held.lock().unwrap_or_else(|err| err.into_inner());
		held.1 -= 1;
		if held.1 == 0 {
			// a filesystem with no locks answers neither, and needs neither
			let _ = held.0.unlock().and_then(|()| held.0.lock_shared());
		}
	}
}

/// Share the file at `path` with every other process sharing it, created with
/// its directory where missing, answering `None` while one holds it alone
/// ([`SharedFileLock::try_alone`]). The kernel releases it as the process ends,
/// however it ends. A process already sharing it answers the hold it has, and
/// a wasm runtime, which has no file locks, one it never contends.
///
/// # Errors
/// Errors when the file cannot be created or opened.
pub fn try_share_file(
	path: impl AsRef<Path>,
) -> FsResult<Option<SharedFileLock>> {
	use std::sync::Mutex;
	use std::sync::Weak;
	static SHARED: Mutex<Vec<Weak<SharedFile>>> = Mutex::new(Vec::new());
	let path = path.as_ref().to_path_buf();
	let mut shared = SHARED.lock().unwrap_or_else(|err| err.into_inner());
	shared.retain(|hold| hold.strong_count() > 0);
	if let Some(hold) = shared
		.iter()
		.filter_map(Weak::upgrade)
		.find(|hold| hold.path == path)
	{
		return Ok(Some(SharedFileLock(hold)));
	}
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let hold = Arc::new(SharedFile { path });
		} else {
			let file = open_lock_file(&path)?;
			match file.try_lock_shared() {
				Ok(()) => {}
				Err(fs::TryLockError::WouldBlock) => return Ok(None),
				Err(fs::TryLockError::Error(err))
					if err.kind() == std::io::ErrorKind::Unsupported => {}
				Err(fs::TryLockError::Error(err)) => {
					return Err(FsError::io(&path, err));
				}
			}
			let hold = Arc::new(SharedFile {
				path,
				held: Mutex::new((file, 0)),
			});
		}
	}
	shared.push(Arc::downgrade(&hold));
	Ok(Some(SharedFileLock(hold)))
}

/// The lock file at `path`, created with its directory where missing.
#[cfg(not(target_arch = "wasm32"))]
fn open_lock_file(path: &Path) -> FsResult<fs::File> {
	if let Some(parent) = path.parent() {
		fs_ext::create_dir_all(parent)?;
	}
	fs::OpenOptions::new()
		.create(true)
		.truncate(false)
		.write(true)
		.open(path)
		.map_err(|err| FsError::io(path, err))
}

/// Take an exclusive advisory lock (`flock`) on the file at `path`, created
/// with its directory where missing, answering `None` while another process
/// holds it. The holder's pid is written into the file, so a refusal can name
/// it ([`LockHolder::read`]). The kernel releases the lock as the process ends,
/// however it ends.
///
/// A process already holding the lock answers the hold it has, since flock
/// contends per open file and a second open in one process would refuse
/// itself. So does a process whose parent holds it ([`held_by_parent`]),
/// ie a deploy an elevated launch runs as its child while it waits. A wasm
/// runtime has no file locks and answers a hold it never contends.
///
/// # Errors
/// Errors when the file cannot be created or opened.
pub fn try_lock_file(path: impl AsRef<Path>) -> FsResult<Option<FileLock>> {
	use std::sync::Mutex;
	use std::sync::Weak;
	static HELD: Mutex<Vec<Weak<HeldFile>>> = Mutex::new(Vec::new());
	let path = path.as_ref().to_path_buf();
	let mut held = HELD.lock().unwrap_or_else(|err| err.into_inner());
	held.retain(|hold| hold.strong_count() > 0);
	if let Some(hold) = held
		.iter()
		.filter_map(Weak::upgrade)
		.find(|hold| hold.path == path)
	{
		return Ok(Some(FileLock(hold)));
	}
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			let hold = Arc::new(HeldFile { path });
		} else {
			let file = open_lock_file(&path)?;
			match file.try_lock() {
				Ok(()) => {}
				// written under the parent's hold, its pid left in the file
				Err(fs::TryLockError::WouldBlock) if held_by_parent(&path) => {
					let hold = Arc::new(HeldFile { path, file });
					held.push(Arc::downgrade(&hold));
					return Ok(Some(FileLock(hold)));
				}
				Err(fs::TryLockError::WouldBlock) => return Ok(None),
				Err(fs::TryLockError::Error(err))
					if err.kind() == std::io::ErrorKind::Unsupported => {}
				Err(fs::TryLockError::Error(err)) => {
					return Err(FsError::io(&path, err));
				}
			}
			let hold = Arc::new(HeldFile { path, file });
			hold.write_holder("")?;
		}
	}
	held.push(Arc::downgrade(&hold));
	Ok(Some(FileLock(hold)))
}

/// Whether the lock file at `path` names this process's parent as its
/// holder, a [`try_lock_file`] that a child of the holder writes under: a
/// launch running another as its child waits on it, so the two never write
/// at once.
#[cfg(not(target_arch = "wasm32"))]
fn held_by_parent(path: &Path) -> bool {
	cfg_if! {
		if #[cfg(unix)] {
			LockHolder::read(path).pid
				== Some(std::os::unix::process::parent_id())
		} else {
			let _ = path;
			false
		}
	}
}

/// Write a file only if the data is different from the existing file.
/// If the file does not exist it will be created.
pub fn write_if_diff(
	path: impl AsRef<Path>,
	data: impl AsRef<[u8]>,
) -> FsResult {
	let path = path.as_ref();
	match fs::read(path) {
		Ok(existing_data) if existing_data == data.as_ref() => {
			return Ok(());
		}
		_ => {
			fs_ext::write(path, data)?;
		}
	}
	Ok(())
}

#[cfg(test)]
/// Returns the path to a directory containing some files for testing.
pub fn test_dir() -> PathBuf {
	fs_ext::workspace_root().join(Path::new("tests/test_dir"))
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A path beneath a file names nothing, rather than failing the check.
	#[cfg(feature = "uuid")]
	#[crate::test]
	async fn a_path_beneath_a_file_does_not_exist() {
		let dir = TempDir::new_ws().unwrap();
		let file = dir.join("blob");
		fs_ext::write(&file, "bytes").unwrap();
		fs_ext::exists(file.join("index.html"))
			.unwrap()
			.xpect_false();
		fs_ext::exists_async(file.join("index.html"))
			.await
			.unwrap()
			.xpect_false();
	}

	/// A file is no directory, nor is a path naming nothing, on either target.
	#[cfg(feature = "uuid")]
	#[crate::test]
	fn only_a_directory_is_one() {
		let dir = TempDir::new_ws().unwrap();
		let file = dir.join("blob");
		fs_ext::write(&file, "bytes").unwrap();
		fs_ext::is_dir(dir.path()).xpect_true();
		fs_ext::is_dir(&file).xpect_false();
		fs_ext::is_dir(dir.join("missing")).xpect_false();
	}

	/// A file is copied, moved and refused alike on either target, one that
	/// cannot be written left where it was.
	///
	/// REGRESSION: the runner's filesystem on wasm has no copy, and the write
	/// standing in for it dropped its error.
	#[cfg(feature = "uuid")]
	#[crate::test]
	fn copies_and_moves_a_file() {
		let dir = TempDir::new_ws().unwrap();
		let file = dir.join("film");
		let copy = dir.join("folder/copy");
		let moved = dir.join("folder/moved");
		fs_ext::write(&file, "bytes").unwrap();
		fs_ext::copy(&file, &copy).unwrap().xpect_eq(5);
		fs_ext::rename(&copy, &moved).unwrap();
		fs_ext::exists(&copy).unwrap().xpect_false();
		fs_ext::read_to_string(&moved).unwrap().xpect_eq("bytes");
		// a folder is no place to write a file
		fs_ext::rename(&moved, dir.join("folder")).unwrap_err();
		fs_ext::read_to_string(&moved).unwrap().xpect_eq("bytes");
		// what is not there is told apart from any other failure
		matches!(
			fs_ext::rename(&copy, &moved),
			Err(FsError::FileNotFound { .. })
		)
		.xpect_true();
	}

	/// A directory moves whole, as a file does.
	///
	/// REGRESSION: a move on wasm was a file's copy then its remove, so a
	/// directory was refused as a file not found.
	#[cfg(feature = "uuid")]
	#[crate::test]
	fn moves_a_directory() {
		let dir = TempDir::new_ws().unwrap();
		let from = dir.join("bucket");
		let to = dir.join("elsewhere");
		fs_ext::write(from.join("folder/blob"), "bytes").unwrap();
		fs_ext::rename(&from, &to).unwrap();
		fs_ext::exists(&from).unwrap().xpect_false();
		fs_ext::read_to_string(to.join("folder/blob"))
			.unwrap()
			.xpect_eq("bytes");
	}

	/// A held lock is shared within its process and released with its last
	/// hold; another process is refused, which a test cannot spawn, so the
	/// refusal is the kernel's and the sharing is ours.
	#[cfg(feature = "uuid")]
	#[crate::test]
	fn a_file_lock_is_shared_within_its_process() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("pds.lock");
		let first = fs_ext::try_lock_file(&path).unwrap().unwrap();
		let second = fs_ext::try_lock_file(&path).unwrap().unwrap();
		first.path().xpect_eq(second.path());
		// a wasm runtime has no file locks, so writes no holder
		#[cfg(not(target_arch = "wasm32"))]
		fs_ext::read_to_string(&path)
			.unwrap()
			.xpect_eq(std::process::id().to_string());
		drop((first, second));
		fs_ext::try_lock_file(&path).unwrap().xpect_some();
	}

	/// A holder's note is read beside its pid, and the next holder's file
	/// carries none of it.
	#[cfg(all(not(target_arch = "wasm32"), feature = "uuid"))]
	#[crate::test]
	fn a_lock_file_says_who_holds_it() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("pds.lock");
		let holder = |note: &str| fs_ext::LockHolder {
			pid: Some(std::process::id()),
			note: note.to_string(),
		};
		let lock = fs_ext::try_lock_file(&path).unwrap().unwrap();
		fs_ext::LockHolder::read(&path).xpect_eq(holder(""));
		lock.note("serving a package").unwrap();
		fs_ext::LockHolder::read(&path).xpect_eq(holder("serving a package"));
		drop(lock);
		let _next = fs_ext::try_lock_file(&path).unwrap().unwrap();
		fs_ext::LockHolder::read(&path).xpect_eq(holder(""));
	}

	/// A shared file is held alone only while no other process shares it, and
	/// none shares it meanwhile. Another process is another open file here,
	/// which is what the kernel tells apart.
	#[cfg(all(not(target_arch = "wasm32"), feature = "uuid"))]
	#[crate::test]
	fn a_shared_file_is_held_alone_by_one() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("pds.readers");
		let shared = fs_ext::try_share_file(&path).unwrap().unwrap();
		let other = std::fs::File::open(&path).unwrap();
		other.try_lock_shared().unwrap();
		shared.try_alone().unwrap().xpect_none();
		other.unlock().unwrap();

		let first = shared.try_alone().unwrap().unwrap();
		let second = shared.try_alone().unwrap().unwrap();
		drop(first);
		other.try_lock_shared().is_err().xpect_true();
		drop(second);
		other.try_lock_shared().unwrap();
		other.unlock().unwrap();
		// shared again, not let go
		other.try_lock().is_err().xpect_true();
		drop(shared);
		other.try_lock().unwrap();
	}

	/// A lock file naming this process's parent is the parent's hold, which
	/// a child writes under; one naming this process is no parent's.
	///
	/// REGRESSION: an elevated deploy runs the deploy as its child while it
	/// waits, holding the entry's `.beet/pds/` lock, and its child was
	/// refused the package it was launched to push.
	#[cfg(all(unix, feature = "uuid"))]
	#[crate::test]
	fn a_parents_hold_is_its_childs() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("pds.lock");
		fs_ext::write(&path, std::os::unix::process::parent_id().to_string())
			.unwrap();
		super::held_by_parent(path.as_ref()).xpect_true();
		fs_ext::write(&path, std::process::id().to_string()).unwrap();
		super::held_by_parent(path.as_ref()).xpect_false();
	}

	#[crate::test]
	fn workspace_root() {
		// a checkout's directory is named for its tree (`wt1`), so assert
		// the root holds this crate instead of naming it
		std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
			.starts_with(fs_ext::workspace_root())
			.xpect_true();
		fs_ext::workspace_root()
			.join("Cargo.lock")
			.xmap(fs_ext::exists)
			.unwrap()
			.xpect_true();
	}

	/// The wasm runner hands the module its workspace root, without which
	/// every workspace relative path (a `file!()`, a snapshot) resolves
	/// against the runner's cwd, the crate under test.
	#[cfg(target_arch = "wasm32")]
	#[crate::test]
	fn wasm_runner_passes_workspace_root() {
		env_ext::var(fs_ext::WORKSPACE_ROOT).expect(
			"the wasm runner passed no BEET_WORKSPACE_ROOT: is it this tree's beet-cli?",
		);
		fs_ext::workspace_root()
			.join("Cargo.lock")
			.xmap(fs_ext::exists)
			.unwrap()
			.xpect_true();
	}

	#[crate::test]
	fn to_string() {
		let content =
			fs_ext::read_to_string(fs_ext::test_dir().join("mod.rs")).unwrap();
		content.contains("pub mod included_dir;").xpect_true();

		fs_ext::read_to_string(fs_ext::test_dir().join("foo.rs")).xpect_err();
	}

	#[crate::test]
	fn to_bytes() {
		let bytes = fs_ext::read(fs_ext::test_dir().join("mod.rs")).unwrap();
		bytes.len().xpect_greater_than(10);

		fs_ext::read(fs_ext::test_dir().join("foo.rs")).xpect_err();
	}


	#[crate::test]
	async fn read_stream_matches_read() {
		let path = fs_ext::test_dir().join("mod.rs");
		let expected = fs_ext::read(&path).unwrap();

		let stream = fs_ext::read_stream(&path).unwrap();
		futures_lite::pin!(stream);

		let mut collected = Vec::new();
		while let Some(chunk) = stream.next().await {
			collected.extend_from_slice(&chunk.unwrap());
		}
		collected.xpect_eq(expected);
	}

	#[crate::test]
	async fn read_stream_string_matches_read_to_string() {
		let path = fs_ext::test_dir().join("mod.rs");
		let expected = fs_ext::read_to_string(&path).unwrap();

		let mut stream = fs_ext::read_stream_string(&path).unwrap();

		let mut collected = String::new();
		while let Some(chunk) = stream.next().await {
			collected.push_str(&chunk.unwrap());
		}
		collected.xpect_eq(expected);
	}

	#[crate::test]
	async fn read_stream_missing_file() {
		fs_ext::read_stream("nonexistent_file.txt")
			.is_err()
			.xpect_true();
	}

	#[crate::test]
	async fn read_stream_string_missing_file() {
		fs_ext::read_stream_string("nonexistent_file.txt")
			.is_err()
			.xpect_true();
	}

	#[crate::test]
	fn read_media() {
		let mb = fs_ext::read_media(fs_ext::test_dir().join("mod.rs")).unwrap();
		mb.media_type().xpect_eq(MediaType::Rust);
		mb.bytes().len().xpect_greater_than(10);
	}

	/// A symlink is removed itself, whether what it points to is a directory
	/// or gone.
	#[cfg(feature = "uuid")]
	#[cfg(unix)]
	#[crate::test]
	fn removes_a_symlink_alone() {
		let dir = TempDir::new().unwrap();
		let target = dir.path().join("target");
		fs_ext::write(target.join("kept"), "kept").unwrap();
		for to in [target.clone(), dir.path().join("gone")] {
			let link = dir.path().join("link");
			std::os::unix::fs::symlink(&to, &link).unwrap();
			fs_ext::remove(&link).unwrap();
			std::fs::symlink_metadata(&link).is_err().xpect_true();
		}
		fs_ext::read_to_string(target.join("kept"))
			.unwrap()
			.xpect_eq("kept");
	}

	/// A private file is replaced whole by an owner only one, leaving nothing
	/// beside it, and a symlink to it stays one.
	#[cfg(all(feature = "uuid", unix))]
	#[crate::test]
	fn write_private_replaces_whole() {
		use std::os::unix::fs::MetadataExt;
		use std::os::unix::fs::PermissionsExt;
		let dir = TempDir::new_ws().unwrap();
		let path = dir.path().join("nested/session");
		fs_ext::write(&path, "one, world readable").unwrap();
		std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
			.unwrap();
		let before = std::fs::metadata(&path).unwrap().ino();
		fs_ext::write_private(&path, "two").unwrap();
		fs_ext::read_to_string(&path).unwrap().xpect_eq("two");
		fs_ext::is_private(&path).unwrap().xpect_true();
		(std::fs::metadata(&path).unwrap().ino() == before).xpect_false();

		let link = dir.path().join("link");
		std::os::unix::fs::symlink(&path, &link).unwrap();
		fs_ext::write_private(&link, "three").unwrap();
		std::fs::symlink_metadata(&link)
			.unwrap()
			.is_symlink()
			.xpect_true();
		fs_ext::read_to_string(&path).unwrap().xpect_eq("three");
		std::fs::read_dir(path.parent().unwrap())
			.unwrap()
			.count()
			.xpect_eq(1);
	}

	/// A file appended a part at a time reads back by range, the last range
	/// short where the file ends.
	#[cfg(feature = "uuid")]
	#[crate::test]
	fn append_then_read_range() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.path().join("nested/parts.bin");
		fs_ext::append(&path, b"abc").unwrap();
		fs_ext::append(&path, b"defg").unwrap();
		fs_ext::read(&path).unwrap().xpect_eq(b"abcdefg".to_vec());
		fs_ext::read_range(&path, 2, 3)
			.unwrap()
			.xpect_eq(b"cde".to_vec());
		fs_ext::read_range(&path, 5, 10)
			.unwrap()
			.xpect_eq(b"fg".to_vec());
	}
}
