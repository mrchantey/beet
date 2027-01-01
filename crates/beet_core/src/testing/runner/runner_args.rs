//! Test runner configuration parsed from CLI input.
//!
//! [`TestRunnerConfig`] is the single source of truth for all test runner
//! parameters, parsed upfront from CLI arguments.

use crate::prelude::*;

/// CLI arguments parsed into a typed configuration for the test runner.
///
/// This is a [`Component`] spawned alongside test bundles. All parameters
/// are parsed eagerly at construction time rather than lazily extracted.
#[derive(Debug, Clone, Component)]
pub struct TestRunnerConfig {
	/// The instant this was created, for timing.
	started: Instant,
	/// Clear the terminal on run and always exit ok for cleaner output when in watch mode.
	pub watch: bool,
	/// Do not log test cases or file outcomes as they complete.
	pub no_incremental: bool,
	/// Log the name of individual test cases, not files
	pub log_cases: bool,
	/// Log each test name before running it.
	pub log_runs: bool,
	/// Log each skipped test.
	pub log_skipped: bool,
	/// Disable ANSI colored output.
	pub no_color: bool,
	/// Suppress all logger output.
	pub quiet: bool,
	/// Glob pattern filter for test selection. Empty by default (every test
	/// passes); the embedded build can populate it directly since
	/// [`GlobFilter`] is no_std. Patterns are wrapped in wildcards, so `foo`
	/// matches `/foo.rs`, unless `--exact` was passed.
	pub filter: GlobFilter,
	/// Run only ignored tests.
	pub ignored: bool,
	/// Run both ignored and non-ignored tests.
	pub include_ignored: bool,
	/// Timeout per test in milliseconds.
	pub timeout_ms: u64,
	/// Tests in flight at once, libtest's `--test-threads`. Here they are
	/// tasks interleaved on the one runner thread, so the cap is what keeps a
	/// test's timeout measuring its own work rather than the whole suite's.
	pub test_threads: usize,
}

impl Default for TestRunnerConfig {
	fn default() -> Self {
		Self {
			started: Instant::now(),
			watch: false,
			no_incremental: false,
			log_cases: false,
			log_runs: false,
			log_skipped: false,
			no_color: false,
			quiet: false,
			filter: GlobFilter::default(),
			ignored: false,
			include_ignored: false,
			timeout_ms: Self::DEFAULT_TIMEOUT_MS,
			test_threads: Self::default_test_threads(),
		}
	}
}

impl TestRunnerConfig {
	/// Default per-test timeout in milliseconds.
	const DEFAULT_TIMEOUT_MS: u64 = 5_000;

	/// The default for [`test_threads`](Self::test_threads), as libtest's: the
	/// host's parallelism, or eight where it cannot say.
	fn default_test_threads() -> usize {
		const FALLBACK: usize = 8;
		cfg_if! {
			if #[cfg(feature = "std")] {
				std::thread::available_parallelism()
					.map(core::num::NonZero::get)
					.unwrap_or(FALLBACK)
			} else {
				FALLBACK
			}
		}
	}

	/// Creates a config from a [`CliArgs`] instance, its positionals
	/// [whole](CliArgs::parse_whole_tokens).
	///
	/// A test is selected by positional args and `--include`, and dropped by
	/// `--exclude` or libtest's `--skip`, each a glob over its name or source
	/// file.
	///
	/// ## Errors
	///
	/// Errors on a bare `--skip` or `--exclude`: libtest's `--skip NAME` would
	/// read here as a flag then a filter, running only `NAME`, so its pattern
	/// is written `--skip=NAME`, which libtest reads alike.
	#[cfg(feature = "std")]
	pub fn from_cli_args(args: CliArgs) -> Result<Self> {
		let params = args.params;
		for name in ["skip", "exclude"] {
			if params
				.inputs(name)
				.any(|input| matches!(input, ParamInput::Bare))
			{
				bevybail!(
					"`--{name}` takes its pattern as `--{name}=NAME`: `--{name} NAME` runs only `NAME`"
				);
			}
		}

		// read raw rather than through a contract: the runner merges
		// positional args into its include filter

		// Parse boolean flags
		let watch = params.contains("watch");
		let no_incremental = params.contains("no-incremental");
		let log_runs = params.contains("log-runs");
		let log_skipped = params.contains("log-skipped");
		let no_color = params.contains("no-color");
		let quiet = params.contains("quiet");
		let exact = params.contains("exact");
		let log_cases = params.contains("log-cases");
		let ignored = params.contains("ignored");
		let include_ignored = params.contains("include-ignored");

		// Parse timeout
		let timeout_ms = params
			.get("timeout-ms")
			.and_then(|val| val.parse::<u64>().ok())
			.unwrap_or(Self::DEFAULT_TIMEOUT_MS);
		// zero would never start a test
		let test_threads = params
			.get("test-threads")
			.and_then(|val| val.parse::<usize>().ok())
			.unwrap_or_else(Self::default_test_threads)
			.max(1);

		// Build the glob filter: the selection, named then positional, then
		// the exclusions, last so a skip always beats a selection
		let mut filter = GlobFilter::default()
			.extend_include(params.get_all("include"))
			.extend_include(&args.path)
			.extend_exclude(params.get_all("exclude"))
			.extend_exclude(params.get_all("skip"));
		// Wrap patterns in wildcards unless exact mode
		if !exact {
			filter.wrap_all_with_wildcard();
		}

		Self {
			started: Instant::now(),
			watch,
			no_incremental,
			log_cases,
			log_runs,
			log_skipped,
			no_color,
			quiet,
			ignored,
			include_ignored,
			filter,
			timeout_ms,
			test_threads,
		}
		.xok()
	}

	/// Creates a config by parsing a CLI-style string. The test-only entry
	/// point: a real run reads the process args through [`Self::from_env`].
	#[cfg(all(test, feature = "std"))]
	pub fn from_cli_str(args: &str) -> Result<Self> {
		Self::from_cli_args(CliArgs::parse_whole_tokens(
			args.split_whitespace().map(SmolStr::new),
		))
	}

	/// Creates a config from environment CLI arguments.
	#[cfg(feature = "std")]
	pub fn from_env() -> Self {
		Self::from_cli_args(CliArgs::parse_whole_tokens(env_ext::args()))
			.unwrap_or_exit()
	}

	/// Returns the instant this was created.
	pub fn started(&self) -> Instant { self.started }

	/// Timeout per test.
	pub fn timeout(&self) -> Duration { Duration::from_millis(self.timeout_ms) }

	/// Whether `test` passes the filter, the last rule matching its name or
	/// its source file deciding, so excluding a name drops it from a file
	/// that is included.
	pub(crate) fn passes_filter(&self, test: &super::Test) -> bool {
		let name = test.name.to_string();
		self.filter.passes_any([name.as_str(), test.source_file])
	}
}

#[cfg(all(test, feature = "std"))]
mod test {
	use crate::prelude::*;

	/// A flag never takes the token after it: `--watch src` watches and
	/// filters by `src`, where once the filter was swallowed as the flag's
	/// value.
	#[crate::test]
	fn a_flag_never_takes_the_next_token() {
		let args = TestRunnerConfig::from_cli_str("--watch src").unwrap();
		args.watch.xpect_true();
		args.filter
			.passes("crates/beet_core/src/lib.rs")
			.xpect_true();
		args.filter
			.passes("crates/beet_core/tests/a.rs")
			.xpect_false();
	}

	/// A filter is one pattern over a path, never its segments, by which
	/// `beet_core/src/utils` once ran every file under any `src`.
	#[crate::test]
	fn a_filter_keeps_its_slashes() {
		for args in ["beet_core/src/utils", "--include *beet_core/src/utils*"] {
			let args = TestRunnerConfig::from_cli_str(args).unwrap();
			args.filter
				.passes("crates/beet_core/src/utils/cli_args.rs")
				.xpect_true();
			args.filter
				.passes("crates/beet_core/src/lib.rs")
				.xpect_false();
		}
	}
}
