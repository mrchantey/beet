use crate::prelude::*;

/// Cross-platform process exit, callable from any thread mid-frame.
/// - Unix: flushes stdout and stderr, then `_exit`s
/// - Other native: `std::process::exit`
/// - Wasm: `js_runtime::exit`
///
/// Unix skips `exit`'s atexit handlers and shared library destructors, which
/// tear a library down beneath any thread still running in it: a GPU driver
/// compiling one of bevy's async pipelines segfaults when a short-lived scene
/// exits mid-compile. Like `std::process::exit`, no Rust destructor runs either
/// way, so the stdio flush is all the teardown an exit performs.
///
/// A test suite exited before it has reported fails, naming the test, whatever
/// `exit_code` says: see [`exit_child`] for a test that means to.
pub fn exit(exit_code: i32) {
	#[cfg(feature = "testing")]
	let exit_code = crate::testing::SuiteGuard::exit_code(exit_code);
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			js_runtime::exit(exit_code);
		} else if #[cfg(unix)] {
			use std::io::Write;
			// a closed pipe has nowhere to flush to, the exit proceeds regardless
			std::io::stdout().flush().ok();
			std::io::stderr().flush().ok();
			// SAFETY: `_exit` takes no pointers and is safe from any thread
			unsafe { libc::_exit(exit_code) }
		} else {
			std::process::exit(exit_code);
		}
	}
}

/// The exit code `status` stands for, 128 and the signal's number for a
/// process a signal killed, as a shell's `$?` answers, and -1 where it says
/// neither.
#[cfg(not(target_arch = "wasm32"))]
pub fn exit_code(status: std::process::ExitStatus) -> i32 {
	cfg_if! {
		if #[cfg(unix)] {
			use std::os::unix::process::ExitStatusExt;
			let signal = status.signal().map(|signal| 128 + signal);
		} else {
			let signal = None;
		}
	}
	status.code().or(signal).unwrap_or(-1)
}

/// Where `program` is: itself where it is a path, else the first in the
/// directories of `path`, a `PATH`, that this user may run, those with no
/// `PATH` being `/bin` and `/usr/bin`. A relative one is found from `cwd` and
/// answered as it was given.
///
/// ## Errors
/// Errors as an exec would, where none is found, or none may be run.
#[cfg(all(unix, feature = "std"))]
pub fn find_program(
	program: impl AsRef<std::ffi::OsStr>,
	path: Option<&std::ffi::OsStr>,
	cwd: &std::path::Path,
) -> std::io::Result<std::path::PathBuf> {
	let program = std::path::Path::new(program.as_ref());
	let candidates =
		match program.as_os_str().as_encoded_bytes().contains(&b'/') {
			true => vec![program.to_path_buf()],
			false => {
				std::env::split_paths(
					path.unwrap_or(std::ffi::OsStr::new("/bin:/usr/bin")),
				)
				// an empty entry is the directory it starts in
				.map(|entry| match entry.as_os_str().is_empty() {
					true => std::path::PathBuf::from("."),
					false => entry,
				})
				.map(|entry| entry.join(program))
				.collect()
			}
		};
	let mut refused = libc::ENOENT;
	for found in candidates
		.into_iter()
		.filter(|found| cwd.join(found).is_file())
	{
		let place = std::ffi::CString::new(
			cwd.join(&found).as_os_str().as_encoded_bytes(),
		)?;
		// SAFETY: reads one C string, alive for the call
		match unsafe { libc::access(place.as_ptr(), libc::X_OK) } {
			0 => return found.xok(),
			_ => refused = libc::EACCES,
		}
	}
	Err(std::io::Error::from_raw_os_error(refused))
}

/// Whether the process `pid` runs, one that has exited and is yet to be
/// reaped having ended.
#[cfg(all(target_os = "linux", feature = "std"))]
pub fn is_running(pid: u32) -> bool {
	fs_ext::read_to_string(format!("/proc/{pid}/stat"))
		// `pid (name) state ..`, a name holding any byte
		.is_ok_and(|stat| {
			stat.rsplit_once(") ")
				.is_some_and(|(_, stat)| !stat.starts_with(['Z', 'X']))
		})
}

/// The cgroup this process is in, by its path in the hierarchy, ie
/// `/system.slice/beet.service`. `None` where the machine has no unified one.
#[cfg(feature = "std")]
pub fn cgroup() -> Option<SmolStr> {
	fs_ext::read_to_string("/proc/self/cgroup")
		.ok()?
		.lines()
		.find_map(|line| line.strip_prefix("0::"))
		.map(SmolStr::from)
}

/// The systemd service a process in the cgroup at `path` is of, by its name:
/// what stops as the service does, whoever started it. `None` in a login or a
/// scope, a user's own systemd being the service of neither.
#[cfg(feature = "std")]
pub fn service_of(path: &str) -> Option<&str> {
	path.rsplit('/')
		.find(|unit| {
			[".service", ".scope", ".slice"]
				.iter()
				.any(|kind| unit.ends_with(kind))
		})
		.filter(|unit| unit.ends_with(".service") && !unit.starts_with("user@"))
}

/// This test binary run again as a child with `args`, ie a test name and a
/// marker flag, for a test that needs a second process.
///
/// Every `BEET_*` variable is scrubbed: a test sets one process-wide (the
/// vault fixture's throwaway `BEET_AGE_IDENTITY`), and the child's runner
/// would otherwise open the nearest `secrets.toml` with it. A variable the
/// child is told by is set on the returned command after.
#[cfg(not(target_arch = "wasm32"))]
pub fn this_test(
	args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> Result<std::process::Command> {
	let mut cmd = std::process::Command::new(std::env::current_exe()?);
	for key in env_ext::beet_var_names() {
		cmd.env_remove(key.as_str());
	}
	cmd.args(args);
	cmd.xok()
}

/// [`exit`] from a test in a [`this_test`] child, whose suite is only there to
/// run it and is meant to go no further.
#[cfg(not(target_arch = "wasm32"))]
pub fn exit_child(exit_code: i32) {
	#[cfg(feature = "testing")]
	crate::testing::SuiteGuard::release();
	exit(exit_code);
}

#[cfg(all(test, unix))]
mod test {
	use crate::prelude::*;
	use std::io::Write;

	/// A `BEET_*` variable a test set process-wide never reaches the child,
	/// whose runner would otherwise read it at launch.
	#[crate::test]
	fn this_test_scrubs_beet_vars() {
		const KEY: &str = "BEET_TEST_THIS_TEST_SCRUB";
		// SAFETY: test-only, a name no other test reads
		unsafe { env_ext::set_var(KEY, "leaked") }.unwrap();
		process_ext::this_test(["some_test"])
			.unwrap()
			.get_envs()
			.any(|(key, value)| key == KEY && value.is_none())
			.xpect_true();
	}

	/// The first on the `PATH` this user may run, one that may not be passed
	/// over and a directory never one.
	#[cfg(feature = "uuid")]
	#[cfg(all(unix, feature = "std"))]
	#[crate::test]
	fn finds_a_program_as_an_exec_does() {
		use std::os::unix::fs::PermissionsExt;
		let parent = TempDir::new().unwrap();
		for (place, mode) in [
			("refused/radio", 0o644),
			("runs/radio", 0o755),
			("refused/tuner", 0o644),
		] {
			fs_ext::write(parent.join(place), "").unwrap();
			std::fs::set_permissions(
				parent.join(place),
				std::fs::Permissions::from_mode(mode),
			)
			.unwrap();
		}
		fs_ext::create_dir_all(parent.join("refused/dial")).unwrap();
		let find = |program: &str| {
			process_ext::find_program(
				program,
				Some(std::ffi::OsStr::new("refused:runs")),
				parent.path().as_ref(),
			)
			.map_err(|err| err.kind())
		};
		find("radio").xpect_eq(Ok("runs/radio".into()));
		find("./runs/radio").xpect_eq(Ok("./runs/radio".into()));
		find("tuner").xpect_eq(Err(std::io::ErrorKind::PermissionDenied));
		find("dial").xpect_eq(Err(std::io::ErrorKind::NotFound));
		// with no `PATH` the system's own
		process_ext::find_program("sh", None, std::path::Path::new("/"))
			.unwrap()
			.xpect_eq(std::path::PathBuf::from("/bin/sh"));
	}

	/// A service is found however deep beneath it the process is held, and a
	/// login's or a terminal's own scope is none.
	#[crate::test]
	fn finds_the_service_it_is_of() {
		let user = "/user.slice/user-1000.slice/user@1000.service";
		for (path, service) in [
			("/system.slice/beet.service", Some("beet.service")),
			("/system.slice/beet.service/runtime", Some("beet.service")),
			(
				&format!("{user}/app.slice/beet.service"),
				Some("beet.service"),
			),
			(&format!("{user}/app.slice/foot-12.scope"), None),
			(user, None),
			("/user.slice/user-1000.slice/session-2.scope", None),
			("/", None),
		] {
			process_ext::service_of(path).xpect_eq(service);
		}
	}

	/// Marks the child run of [`exit_skips_library_teardown`].
	const CHILD_FLAG: &str = "--process-ext-exit-child";

	/// Exits from a child run of this test binary: its unterminated stdout line
	/// is flushed, and no atexit handler runs, the teardown that segfaulted a
	/// GPU driver mid-compile when a short-lived scene exited.
	#[crate::test]
	fn exit_skips_library_teardown() {
		if env_ext::args().iter().any(|arg| arg == CHILD_FLAG) {
			extern "C" fn on_exit() {
				let marker = b"ATEXIT";
				// SAFETY: writes a static buffer to the stdout fd
				unsafe { libc::write(1, marker.as_ptr().cast(), marker.len()) };
			}
			// SAFETY: registers a plain `extern "C"` fn
			unsafe { libc::atexit(on_exit) };
			std::io::stdout().write_all(b"answer").unwrap();
			process_ext::exit_child(3);
		}
		let output = process_ext::this_test([
			"exit_skips_library_teardown",
			"--quiet",
			CHILD_FLAG,
		])
		.unwrap()
		.output()
		.unwrap();
		output.status.code().xpect_eq(Some(3));
		String::from_utf8_lossy(&output.stdout)
			.xpect_contains("answer")
			.xnot()
			.xpect_contains("ATEXIT");
	}
}

/// The lines of this process's stdin, without their newlines, read on a
/// thread of its own so the executor is never blocked.
///
/// The thread ends as stdin closes, or at the next line once the receiver is
/// gone. One parked reading cannot be interrupted, and dies with the process.
#[cfg(not(target_arch = "wasm32"))]
pub fn stdin_lines() -> async_channel::Receiver<String> {
	let (sender, lines) = async_channel::unbounded::<String>();
	std::thread::spawn(move || {
		for line in std::io::stdin().lines() {
			let Ok(line) = line else { break };
			if sender.send_blocking(line).is_err() {
				break;
			}
		}
	});
	lines
}
