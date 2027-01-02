//! Test runner plugin and schedule for beet.

use super::*;
use crate::prelude::*;
use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::time::TimePlugin;

/// Builds the test `App` for the given owned tests.
///
/// std-shaped: `MinimalPlugins`' run-once-and-exit plus [`AppExitPlugin`]'s
/// `process::exit`. The bare-metal build assembles its own `App` + runner +
/// `AppExit`-to-semihosting consumer instead, reusing [`TestPlugin`] and
/// [`tests_bundle`].
#[cfg(feature = "testing")]
fn tests_app(tests: Vec<TestDescAndFn>) -> App {
	let mut app = App::new();
	let guard = SuiteGuardPlugin { total: tests.len() };
	app.add_plugins((SuitePlugins, AppExitPlugin, TestPlugin, guard))
		.spawn((TestRunnerConfig::from_env(), tests_bundle(tests)));
	app
}

/// [`MinimalPlugins`] with the task pools a sixteen core machine gives itself,
/// however few this one has.
///
/// The pools are the process's, shared by every test in flight and every
/// server one leaves running. By default a four core machine has one IO
/// thread, and whichever test computes on it stops every other test's sockets.
#[cfg(any(feature = "testing", feature = "custom_test_frameworks"))]
struct SuitePlugins;

#[cfg(any(feature = "testing", feature = "custom_test_frameworks"))]
impl PluginGroup for SuitePlugins {
	fn build(self) -> bevy::app::PluginGroupBuilder {
		MinimalPlugins.set(TaskPoolPlugin {
			task_pool_options: bevy::app::TaskPoolOptions {
				min_total_threads: 16,
				..default()
			},
		})
	}
}

// On wasm the linker only calls `__wasm_call_ctors` from exported functions
// under "command-style linkage" heuristics; calling it explicitly guarantees
// `inventory`'s registration constructors have run before we collect. It is
// idempotent for inventory-generated constructors. See the inventory docs.
#[cfg(target_family = "wasm")]
unsafe extern "C" {
	fn __wasm_call_ctors();
}

/// Stable-Rust entry point: runs every [`BeetTestCase`] registered via
/// [`inventory`]. Invoked by the `beet_core::test_main!()` macro.
///
/// On wasm this is a no-op: `main` runs during module `init()`, and a wasm
/// suite instead boots through the exported [`test_start`], the same
/// awaited-async-start contract a runtime binary uses, so tests can await real
/// timers, fetches and `postMessage` while the host holds the page open.
#[cfg(feature = "testing")]
pub fn test_main(crate_name: &str) {
	#[cfg(not(target_arch = "wasm32"))]
	tests_app(inventory_tests(crate_name)).run();
	#[cfg(target_arch = "wasm32")]
	let _ = crate_name;
}

/// The wasm suite entry, emitted as an exported async `test_start` by the
/// `test_main!` macro and awaited by the host (deno.ts, browser.js) exactly
/// like a runtime binary's `start`: run the suite via [`App::run_async`], return
/// the exit code. The `test_` prefix avoids colliding with a `start` the lib
/// under test may itself export.
#[cfg(all(feature = "testing", target_arch = "wasm32"))]
pub async fn test_start(crate_name: &str) -> i32 {
	unsafe {
		__wasm_call_ctors();
	}
	let exit = tests_app(inventory_tests(crate_name)).run_async().await;
	SuiteGuard::exit_code(exit.exit_code())
}

/// Runs an explicit set of beet tests, cloning static descriptors.
///
/// Used by the `examples/runner.rs` demo. The nightly
/// `custom_test_frameworks` harness uses [`libtest_runner`] instead.
#[cfg(feature = "testing")]
pub fn test_runner(tests: &[&TestDescAndFn]) {
	tests_app(tests.iter().map(|t| test_ext::clone_static(t)).collect()).run();
}

/// Entry point for the nightly `custom_test_frameworks` test harness,
/// invoked via `#![test_runner(beet_core::libtest_runner)]`. Native only in
/// practice: wasm targets are `harness = false` everywhere, booting through
/// [`test_start`] instead.
#[cfg(feature = "custom_test_frameworks")]
pub fn libtest_runner(tests: &[&test::TestDescAndFn]) {
	let mut app = App::new();
	let guard = SuiteGuardPlugin { total: tests.len() };
	app.add_plugins((SuitePlugins, AppExitPlugin, TestPlugin, guard))
		.spawn((TestRunnerConfig::from_env(), tests_bundle_borrowed(tests)));
	app.run();
}

/// Bevy plugin that sets up the test runner infrastructure.
///
/// Public for hosts that assemble their own test `App`, ie a bare-metal
/// `testing_embedded` binary spawning a [`TestRunnerConfig`] beside a
/// [`tests_bundle`] of its `linkme`-registered cases.
#[derive(Default)]
pub struct TestPlugin;

impl Plugin for TestPlugin {
	fn build(&self, app: &mut App) {
		#[cfg(target_arch = "wasm32")]
		console_error_panic_hook::set_once();

		// a test has no entry to declare its document, so the runner loads a
		// developer's `.env` and the nearest `secrets.<format>` (the source directory's)
		// by convention rather than relying on the caller (`just`, a js host)
		env_ext::load_dotenv().ok();
		#[cfg(feature = "vault")]
		Secrets::load_env_vars_nearest();

		app.install_types::<(AsyncPlugin, TimePlugin)>()
			.init_resource::<RunnerStalls>()
			.install(InsertSchedule::before(Update, RunTests))
			// Force single-threaded execution so `spawn_local` in `run_tests_series`
			// always lands on the runner world's own executor, which only the
			// world's thread reaches. With `bevy_multithreaded`, the default is
			// `MultiThreaded`, which can dispatch systems to worker threads, where
			// a spawn falls back to that thread's local executor, which nothing
			// ticks, so async test tasks would never complete.
			//
			// We could alternatively just mark run_tests_series with NonSendMarker,
			// but thats more error-prone
			.edit_schedule(RunTests, |schedule| {
				schedule.set_executor(SingleThreadedExecutor::new());
			})
			// Timeouts are checked in PreUpdate *before* the async bridge sync
			// point applies test-completion inserts, so a test that finishes
			// right at its deadline is still reported as a timeout rather than
			// racing its own completion.
			.add_systems(
				PreUpdate,
				trigger_timeouts
					.before(async_world_sync_point::<BeetAsyncSyncPoint>),
			)
			.add_systems(
				RunTests,
				(
					log_suite_running,
					filter_tests,
					// in turn, so the second sees the slots the first took
					run_tests_series,
					run_non_send_tests_series,
					#[cfg(all(feature = "std", feature = "testing"))]
					fail_late_escapes,
					insert_suite_outcome,
					log_case_outcomes,
					log_file_outcomes,
					log_suite_outcome,
					exit_on_suite_outcome,
				)
					.chain(),
			);
	}
}

/// Schedule that runs test execution systems.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
pub(crate) struct RunTests;
