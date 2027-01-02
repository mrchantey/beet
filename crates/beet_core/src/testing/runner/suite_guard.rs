//! The process exiting before its suite has reported.
//!
//! A test shares its process with every other, so whatever exits it, ie a
//! scene's own [`AppExit`] reaching an [`AppExitPlugin`], ends them all there,
//! and with the exit code of whatever asked: a `0` read as a suite that
//! passed, having run a part of it. [`SuiteGuard`] fails that exit and names
//! the test it came from.
//!
//! It sees every exit through [`process_ext::exit`], a suite's own app ending
//! for any reason but its outcome, `std::process::exit` and a returning
//! `main`. It does not see:
//! - `_exit` called directly, or `exec` replacing the process
//! - `std::process::exit` where there is no `atexit`, ie on windows
//! - a signal or an abort, which already fails the process
//!
//! It also ends a suite whose test never gives the thread back
//! ([`TURN_GRACE`]), naming it, since nothing can go on to the next.
use crate::prelude::*;
use crate::testing::runner::*;
use crate::testing::utils::*;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
#[cfg(unix)]
use std::sync::atomic::AtomicU32;
#[cfg(unix)]
use std::sync::atomic::Ordering;

/// The suite this process is running, `None` before it starts, and in a child
/// whose test exits it on purpose, see [`process_ext::exit_child`].
static SUITE: Mutex<Option<SuiteState>> = Mutex::new(None);

/// The process [`SUITE`] runs in, which a fork of it copies and is not.
#[cfg(unix)]
static SUITE_PROCESS: AtomicU32 = AtomicU32::new(0);

/// How long past its limit a test's one turn on the thread may go on, at most,
/// before it is taken never to end.
const TURN_GRACE: Duration = Duration::from_secs(60);

enum SuiteState {
	Running {
		/// How many tests it holds.
		total: usize,
		/// How many have yet to report an outcome.
		unreported: usize,
		/// Each test started, in order.
		started: Vec<StartedTest>,
	},
	/// Every test has reported.
	Reported { is_fail: bool },
}

struct StartedTest {
	scope: TestScope,
	name: String,
	is_running: bool,
}

/// Watches over the suite its process was started for, and never one a test
/// runs inside it.
#[derive(Resource)]
pub(crate) struct SuiteGuard;

/// Runs an app's suite under a [`SuiteGuard`].
pub(super) struct SuiteGuardPlugin {
	/// How many tests the suite holds.
	pub total: usize,
}

impl Plugin for SuiteGuardPlugin {
	fn build(&self, app: &mut App) {
		*SuiteGuard::state() = Some(SuiteState::Running {
			total: self.total,
			unreported: self.total,
			started: Vec::new(),
		});
		#[cfg(unix)]
		{
			SUITE_PROCESS.store(std::process::id(), Ordering::Relaxed);
			SuiteGuard::watch_exit();
		}
		#[cfg(not(target_arch = "wasm32"))]
		std::thread::spawn(SuiteGuard::watch_turns);
		app.insert_resource(SuiteGuard).add_systems(
			RunTests,
			(
				SuiteGuard::count_unreported
					.after(filter_tests)
					.before(run_tests_series),
				SuiteGuard::report.after(exit_on_suite_outcome),
			),
		);
	}
}

impl SuiteGuard {
	/// The exit code of a process asked to exit with `exit_code`: a failure,
	/// said on stderr, where its suite has yet to report, and never a success
	/// where that suite failed.
	pub fn exit_code(exit_code: i32) -> i32 {
		// asked before the lock, which a fork may copy held
		#[cfg(unix)]
		if SUITE_PROCESS.load(Ordering::Relaxed) != std::process::id() {
			return exit_code;
		}
		let failed = match &*Self::state() {
			None => false,
			Some(SuiteState::Reported { is_fail }) => *is_fail,
			Some(running) => {
				crate::cross_log_error!("\n{running}");
				true
			}
		};
		match exit_code {
			0 if failed => AppExit::error().exit_code(),
			exit_code => exit_code,
		}
	}

	/// Watch over nothing from now on.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn release() { *Self::state() = None; }

	/// The test of `scope` has been called.
	pub fn started(&self, scope: TestScope, test: &Test) {
		if let Some(SuiteState::Running { started, .. }) = &mut *Self::state() {
			started.push(StartedTest {
				scope,
				name: test.short_file_and_name(),
				is_running: true,
			});
		}
	}

	/// The test of `scope` has run to its end.
	pub fn ended(scope: TestScope) {
		if let Some(SuiteState::Running { started, .. }) = &mut *Self::state()
			&& let Some(test) =
				started.iter_mut().find(|test| test.scope == scope)
		{
			test.is_running = false;
		}
	}

	fn state() -> MutexGuard<'static, Option<SuiteState>> {
		SUITE.lock().unwrap_or_else(PoisonError::into_inner)
	}

	fn count_unreported(
		_listener: Populated<(), Added<TestOutcome>>,
		tests: Query<(), (With<Test>, Without<TestOutcome>)>,
	) {
		if let Some(SuiteState::Running { unreported, .. }) =
			&mut *Self::state()
		{
			*unreported = tests.iter().count();
		}
	}

	fn report(
		suites: Populated<
			(&TestRunnerConfig, &SuiteOutcome),
			Added<SuiteOutcome>,
		>,
	) {
		for (config, outcome) in suites {
			*Self::state() = Some(SuiteState::Reported {
				is_fail: outcome.is_fail() && !config.watch,
			});
		}
	}

	/// How long one turn of a test may go on, a `limit` of a moment having a
	/// grace of one.
	fn longest_turn(limit: Duration) -> Duration {
		limit + (limit * 11).min(TURN_GRACE)
	}

	/// Tell the host whose turn on the thread begins, since wasm has no other
	/// to watch from: it ends the process where the turn never ends.
	#[cfg(target_arch = "wasm32")]
	pub fn turn_started(scope: TestScope, limit: Duration) {
		if let Some(SuiteState::Running { started, .. }) = &*Self::state()
			&& let Some(test) = started.iter().find(|test| test.scope == scope)
		{
			js_runtime::watch_turn(&test.name, Self::longest_turn(limit));
		}
	}

	/// End the process where a test's turn never does, from a thread of its
	/// own, until the suite has reported.
	#[cfg(not(target_arch = "wasm32"))]
	fn watch_turns() {
		loop {
			std::thread::sleep(Duration::from_millis(250));
			let state = Self::state();
			let Some(SuiteState::Running { started, .. }) = &*state else {
				return;
			};
			let Some((scope, limit, elapsed)) = TestScope::open_turn() else {
				continue;
			};
			if elapsed < Self::longest_turn(limit) {
				continue;
			}
			let name = started
				.iter()
				.find(|test| test.scope == scope)
				.map(|test| test.name.as_str())
				.unwrap_or("a test");
			crate::cross_log_error!(
				"\nthe suite ends in a test that never gave the thread back, \
				 {elapsed:.0?} into a turn with a limit of {limit:?}: {name}"
			);
			break;
		}
		Self::release();
		process_ext::exit(AppExit::error().exit_code());
	}

	/// Judge an exit that asks nobody, ie `std::process::exit`.
	#[cfg(unix)]
	fn watch_exit() {
		extern "C" fn on_exit() {
			// what it was asked to exit with is not told
			let exit_code = SuiteGuard::exit_code(0);
			if exit_code != 0 {
				SuiteGuard::release();
				process_ext::exit(exit_code);
			}
		}
		// SAFETY: registers a plain `extern "C"` fn
		unsafe { libc::atexit(on_exit) };
	}
}

impl core::fmt::Display for SuiteState {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let Self::Running {
			total,
			unreported,
			started,
		} = self
		else {
			return write!(f, "every test reported");
		};
		write!(
			f,
			"the process exited before its suite had reported, {unreported} of \
			 {total} tests without an outcome"
		)?;
		let exited_by = TestScope::current()
			.and_then(|scope| started.iter().find(|test| test.scope == scope));
		if let Some(test) = exited_by {
			return write!(f, "\nexited by: {}", test.name);
		}
		// from no test's own code, so any of these
		for test in started.iter().filter(|test| test.is_running) {
			write!(f, "\nwas running: {}", test.name)?;
		}
		Ok(())
	}
}

#[cfg(all(test, unix))]
mod tests {
	use crate::prelude::*;

	/// Marks a [`run_child`], and how it exits.
	const CHILD_FLAG: &str = "--suite-guard-child";

	/// Exits the suite this runs in, or a fork of it, saying it succeeded.
	fn exit_early(way: &str) {
		match way {
			"scene" => {
				let mut app = App::new();
				app.add_plugins((MinimalPlugins, AppExitPlugin));
				app.world_mut().write_message(AppExit::Success);
				app.update();
			}
			"process_ext" => process_ext::exit(0),
			"process" => std::process::exit(0),
			"thread" => {
				std::thread::spawn(|| std::process::exit(0)).join().unwrap();
			}
			"fork" => {
				let mut status = 0;
				// SAFETY: the fork only exits, and is waited for
				unsafe {
					match libc::fork() {
						0 => libc::exit(0),
						fork => libc::waitpid(fork, &mut status, 0),
					};
				}
				status.xpect_eq(0);
			}
			way => panic!("no way to exit is `{way}`"),
		}
	}

	/// A child run of `test`, whose own run there exits it by `way`.
	fn run_child(test: &str, way: &str) -> std::process::Output {
		let way = format!("{CHILD_FLAG}={way}");
		process_ext::this_test([test, "--quiet", &way])
			.unwrap()
			.output()
			.unwrap()
	}

	/// How this process was told to exit, where it is a [`run_child`].
	fn child_way() -> Option<String> {
		env_ext::args().iter().find_map(|arg| {
			arg.strip_prefix(CHILD_FLAG)?
				.strip_prefix('=')
				.map(str::to_string)
		})
	}

	/// Whatever a test exits its process by, the suite fails and names it.
	///
	/// REGRESSION: a scene that ended wrote its [`AppExit`] as its process
	/// would, and the suite it was tested in read as a pass, most of it unrun.
	#[crate::test]
	fn fails_a_suite_exited_early() {
		if let Some(way) = child_way() {
			return exit_early(&way);
		}
		for (way, said) in [
			("scene", "exited by: "),
			("process_ext", "exited by: "),
			("process", "exited by: "),
			// by no test's own code, so each it may have come from
			("thread", "was running: "),
		] {
			let output = run_child("fails_a_suite_exited_early", way);
			output.status.code().xpect_eq(Some(1));
			String::from_utf8_lossy(&output.stderr)
				.xpect_contains("before its suite had reported, 1 of ")
				.xpect_contains(said)
				.xpect_contains("fails_a_suite_exited_early");
		}
	}

	/// A test that never gives the thread back ends its suite, named.
	#[crate::test]
	fn ends_a_suite_that_is_stuck() {
		const TEST: &str = "ends_a_suite_that_is_stuck";
		if child_way().is_some() {
			loop {
				core::hint::spin_loop();
			}
		}
		let way = format!("{CHILD_FLAG}=stuck");
		let output =
			process_ext::this_test([TEST, "--quiet", "--timeout-ms=50", &way])
				.unwrap()
				.output()
				.unwrap();
		output.status.code().xpect_eq(Some(1));
		String::from_utf8_lossy(&output.stderr)
			.xpect_contains("never gave the thread back")
			.xpect_contains(TEST);
	}

	/// A fork is not the suite's process, so it exits as it asks to.
	#[crate::test]
	fn leaves_a_fork_alone() {
		if let Some(way) = child_way() {
			return exit_early(&way);
		}
		run_child("leaves_a_fork_alone", "fork")
			.status
			.code()
			.xpect_eq(Some(0));
	}
}
