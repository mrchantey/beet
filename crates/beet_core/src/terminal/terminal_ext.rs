//! Terminal utilities: the size on every target, the stdout and tty control
//! behind `std`.
#[allow(unused)]
use crate::prelude::*;
#[cfg(feature = "std")]
use std::io::Write;
#[cfg(feature = "std")]
use std::io::stdout;
#[cfg(feature = "std")]
#[allow(unused)]
use std::path::Path;

/// Open the controlling terminal `/dev/tty` for writing.
///
/// The live TUI renders its frames here rather than to `stdout`, leaving
/// `stdout`/`stderr` free for logging (see [`redirect_std_to_file`]). Input is
/// already read from `/dev/tty` for the same separation.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub fn tty_writer() -> std::io::Result<std::fs::File> {
	std::fs::OpenOptions::new().write(true).open("/dev/tty")
}

/// wasm has no controlling terminal; callers fall back to `stdout`.
#[cfg(all(feature = "std", target_arch = "wasm32"))]
pub fn tty_writer() -> std::io::Result<std::fs::File> {
	Err(std::io::Error::new(
		std::io::ErrorKind::Unsupported,
		"no /dev/tty on wasm",
	))
}

/// Redirect this process's `stdout` and `stderr` to `path`, creating any
/// missing parent directories and appending to the file.
///
/// Done at the file-descriptor level (`dup2`), so it captures everything written
/// to fd 1/2: tracing logs, stray `println!`/`eprintln!`, and panic messages
/// (whose default hook writes to `stderr`). The live TUI uses this with a
/// `/dev/tty` frame writer so diagnostics never corrupt the alternate screen.
#[cfg(all(
	feature = "std",
	not(target_arch = "wasm32"),
	feature = "crossterm"
))]
pub fn redirect_std_to_file(path: impl AsRef<Path>) -> Result {
	use std::os::unix::io::AsRawFd;
	let path = path.as_ref();
	if let Some(parent) = path.parent() {
		fs_ext::create_dir_all(parent)?;
	}
	let file = std::fs::OpenOptions::new()
		.create(true)
		.append(true)
		.open(path)?;
	let fd = file.as_raw_fd();
	// point fd 1 (stdout) and fd 2 (stderr) at the log file. The dup'd fds
	// outlive `file`, so leak it to keep the underlying description open.
	if unsafe { libc::dup2(fd, libc::STDOUT_FILENO) } < 0 {
		bevybail!("dup2 stdout: {}", std::io::Error::last_os_error());
	}
	if unsafe { libc::dup2(fd, libc::STDERR_FILENO) } < 0 {
		bevybail!("dup2 stderr: {}", std::io::Error::last_os_error());
	}
	core::mem::forget(file);
	Ok(())
}

/// wasm cannot redirect file descriptors; callers fall back to `stdout`.
#[cfg(all(feature = "std", target_arch = "wasm32"))]
pub fn redirect_std_to_file(_path: impl AsRef<Path>) -> Result {
	bevybail!("redirecting std is not supported on wasm")
}

/// Calls `func` as the process is about to end early, on ctrl+c or a panic.
/// One that ends its task alone is not the process's end, so calls nothing.
#[cfg(feature = "std")]
pub fn on_force_exit(
	func: impl 'static + Send + Sync + Clone + Fn(),
) -> Result {
	#[cfg(all(not(target_arch = "wasm32"), feature = "ctrlc"))]
	{
		let func2 = func.clone();
		ctrlc::set_handler(move || {
			func2();
			std::process::exit(0);
		})?;
	}
	// update_hook when stablizes
	let prev = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |info| {
		if !PanicContext::is_caught() {
			func();
		}
		prev(info);
	}));
	Ok(())
}

/// Calls `func` each time the terminal's window changes size, from a thread
/// of its own. Only unix announces it, so elsewhere `func` is never called.
#[cfg(feature = "std")]
#[allow(unused_variables)]
pub fn on_resize(func: impl 'static + Send + Fn()) -> Result {
	#[cfg(all(unix, feature = "crossterm"))]
	{
		let mut signals = signal_hook::iterator::Signals::new([
			signal_hook::consts::SIGWINCH,
		])?;
		std::thread::spawn(move || {
			for _ in signals.forever() {
				func();
			}
		});
	}
	Ok(())
}

/// Shows the terminal cursor.
///
/// ```
/// # use beet_core::prelude::*;
/// terminal_ext::show_cursor();
/// ```
#[cfg(feature = "std")]
pub fn show_cursor() {
	let mut stdout = stdout();
	stdout.write_all(b"\x1B[?25h").unwrap();
}

/// Hides the terminal cursor.
///
/// ```
/// # use beet_core::prelude::*;
/// terminal_ext::hide_cursor();
/// ```
#[cfg(feature = "std")]
pub fn hide_cursor() {
	let mut stdout = stdout();
	stdout.write_all(b"\x1B[?25l").unwrap();
}

/// Resets the cursor to the home position (0, 0).
///
/// # Examples
///
/// ```no_run
/// # use beet_core::prelude::*;
/// terminal_ext::reset_cursor();
/// ```
#[cfg(feature = "std")]
pub fn reset_cursor() { move_to(0, 0).ok(); }

/// Clears the terminal screen and moves the cursor to the home position.
///
/// # Examples
///
/// ```no_run
/// # use beet_core::prelude::*;
/// terminal_ext::clear().unwrap();
/// ```
///
/// # Errors
///
/// Returns an error if the write or flush operations fail.
#[cfg(feature = "std")]
pub fn clear() -> std::io::Result<()> {
	let mut stdout = stdout();
	stdout.write_all(b"\x1B[2J")?;
	stdout.write_all(b"\x1B[H")?;
	stdout.flush()?;
	Ok(())
}

/// Moves the cursor to the specified position (x, y).
///
/// # Arguments
///
/// * `x` - The column position (0-indexed)
/// * `y` - The row position (0-indexed)
///
/// # Examples
///
/// ```no_run
/// # use beet_core::prelude::*;
/// terminal_ext::move_to(10, 5).unwrap();
/// ```
///
/// # Errors
///
/// Returns an error if the write or flush operations fail.
#[cfg(feature = "std")]
pub fn move_to(x: u16, y: u16) -> std::io::Result<()> {
	let mut stdout = stdout();
	stdout.write_all(format!("\x1B[{};{}H", y + 1, x + 1).as_bytes())?;
	stdout.flush()?;
	Ok(())
}

/// Whether a person reads what this process writes to stdout, rather than a
/// pipe or a file. True where stdout is a console, ie on wasm.
pub fn is_stdout_terminal() -> bool {
	cfg_if! {
		if #[cfg(all(feature = "std", not(target_arch = "wasm32")))] {
			std::io::IsTerminal::is_terminal(&std::io::stdout())
		} else {
			true
		}
	}
}

/// Whether a person reads what this process writes to stderr, see
/// [`is_stdout_terminal`].
pub fn is_stderr_terminal() -> bool {
	cfg_if! {
		if #[cfg(all(feature = "std", not(target_arch = "wasm32")))] {
			std::io::IsTerminal::is_terminal(&std::io::stderr())
		} else {
			true
		}
	}
}

/// Returns the terminal size, defaulting to 80,24 if it could not be determined,
/// as on wasm or without std.
///
/// On unix only the tty ioctl is asked: crossterm's `size` falls back to
/// running `tput` twice when there is no controlling terminal (an agent, a
/// pipe, CI), and the resize system polls this every frame.
pub fn size() -> UVec2 {
	let default_size = UVec2::new(80, 24);
	cfg_if! {
		if #[cfg(all(unix, feature = "crossterm"))] {
			crossterm::terminal::window_size()
				.ok()
				.filter(|size| size.columns > 0 && size.rows > 0)
				.map(|size| UVec2::new(size.columns as u32, size.rows as u32))
				.unwrap_or(default_size)
		} else if #[cfg(all(not(target_arch = "wasm32"), feature = "crossterm"))] {
			crossterm::terminal::size()
				.map(|(cols,rows)|UVec2::new(cols as u32, rows as u32))
				.unwrap_or(default_size)
		}else {
			default_size
		}
	}
}
