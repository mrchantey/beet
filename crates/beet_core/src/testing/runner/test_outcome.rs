//! Test outcome types for the test runner.
//!
//! This module defines the types used to represent the outcome of a test,
//! including pass, skip, and various failure modes.

use crate::prelude::*;
use crate::testing::runner::*;
use crate::testing::utils::*;

/// The outcome of running a test.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(storage = "SparseSet")]
pub(crate) enum TestOutcome {
	/// The test either returned ok, or was expected to panic and did so.
	Pass,
	/// The test was skipped for some reason.
	Skip(TestSkip),
	/// The test failed.
	Fail(TestFail),
}
impl TestOutcome {
	/// Returns the outcome prefix for the test, colored when `color` is set:
	/// - pass: " PASS "
	/// - skip: " SKIP "
	/// - fail: " FAIL "
	pub fn ansi_str(&self, color: bool) -> String {
		let (label, bg) = match self {
			TestOutcome::Pass => (" PASS ", TermColor::Green),
			TestOutcome::Skip(_) => (" SKIP ", TermColor::Yellow),
			TestOutcome::Fail(_) => (" FAIL ", TermColor::Red),
		};
		TermStyle::new()
			.fg(TermColor::Black)
			.on(bg)
			.bold()
			.or_plain(color)
			.paint(label)
	}
}

/// Reasons why a test was skipped.
///
/// Applied to test entities either upon spawn or after applying a filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TestSkip {
	/// The test has a `#[no_run]` attribute.
	NoRun,
	/// The test has a `#[compile_fail]` attribute.
	CompileFail,
	/// The test has an `#[ignore]` attribute.
	Ignore(Option<&'static str>),
	/// The test was filtered out by user-specified filters.
	FailedFilter,
	/// The test needs a real browser dom (`#[beet_core::test(browser)]`) and
	/// this host is not one.
	RequiresBrowser,
	/// A browser host runs only browser-marked tests; everything else is
	/// covered by the native and deno suites.
	NonBrowser,
}

/// Reasons why a test failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TestFail {
	/// The test returned an [`Err(String)`].
	Err {
		/// The error message.
		message: String,
	},
	/// The test did not panic but was expected to.
	ExpectedPanic {
		/// The expected panic message, if specified.
		message: Option<String>,
	},
	/// The test panicked unexpectedly.
	Panic(PanicBody),
	/// The test timed out.
	Timeout {
		/// How long the test ran before timing out.
		elapsed: Duration,
		/// Faults that escaped every catch scope during this suite's run, eg
		/// from a task the test spawned, a `Drop`, or a JS callback. A timeout
		/// is the usual symptom of such an escape (the test hangs awaiting work
		/// that died), so every escape in the window is listed, whichever test
		/// it was attributed to.
		escapes: Vec<FaultBody>,
		/// Every test that held the runner's thread while this one ran,
		/// starving it, often the cause rather than this test.
		stalls: Vec<RunnerStall>,
	},
	/// The test passed, but code it ran faulted outside its catch scope: a
	/// panic in a task it spawned, or an error its world's default handler
	/// only logged.
	#[cfg(all(feature = "std", feature = "testing"))]
	Escaped(Vec<FaultBody>),
}

impl TestFail {
	/// Gets the file path of the failure location.
	///
	/// Returns the fault location if available, otherwise the test file path.
	pub fn path(&self, test: &Test) -> SmolPath {
		self.location()
			.map(|location| location.path().clone())
			.unwrap_or_else(|| test.path())
	}

	/// Gets the start location of the failure.
	///
	/// Returns the fault location if available, otherwise the test location.
	pub fn start(&self, test: &Test) -> LineCol {
		self.location()
			.map(FileSpan::start)
			.unwrap_or_else(|| test.start())
	}

	/// Where the fault happened: the panic's location, or the first located
	/// escape's.
	fn location(&self) -> Option<&FileSpan> {
		match self {
			TestFail::Panic(panic) => panic.location.as_ref(),
			#[cfg(all(feature = "std", feature = "testing"))]
			TestFail::Escaped(escapes) => escapes.iter().find_map(FaultBody::location),
			_ => None,
		}
	}

	/// Returns `true` if this is a timeout failure.
	#[cfg(test)]
	pub fn is_timeout(&self) -> bool {
		matches!(self, TestFail::Timeout { .. })
	}
}

impl Into<TestOutcome> for TestFail {
	fn into(self) -> TestOutcome { TestOutcome::Fail(self) }
}
impl Into<TestOutcome> for TestSkip {
	fn into(self) -> TestOutcome { TestOutcome::Skip(self) }
}

impl TestOutcome {
	/// Returns `true` if this is a fail outcome.
	pub fn is_fail(&self) -> bool { matches!(self, TestOutcome::Fail(_)) }

	/// A pass becomes a fail when anything escaped in the test's `scope`.
	#[cfg(all(feature = "std", feature = "testing"))]
	pub fn with_escapes(self, scope: TestScope) -> Self {
		match self {
			TestOutcome::Pass => match PanicContext::escaped_in(scope) {
				escapes if escapes.is_empty() => TestOutcome::Pass,
				escapes => TestFail::Escaped(escapes).into(),
			},
			other => other,
		}
	}

	/// The timeout it is, where the test of `scope` was ended by its limit.
	#[cfg(all(feature = "std", feature = "testing"))]
	pub fn with_limit(self, scope: TestScope) -> Self {
		match scope.take_limit() {
			Some(elapsed) => TestFail::Timeout {
				elapsed,
				escapes: PanicContext::escaped_in(scope),
				stalls: default(),
			}
			.into(),
			None => self,
		}
	}

	/// Returns `true` if this is a skip outcome.
	pub fn is_skip(&self) -> bool { matches!(self, TestOutcome::Skip(_)) }

	/// Returns the failure details if this is a fail outcome.
	pub fn as_fail(&self) -> Option<&TestFail> {
		if let TestOutcome::Fail(fail) = self {
			Some(fail)
		} else {
			None
		}
	}

	/// Creates a [`TestOutcome`] from a panic result and whether the test should panic.
	///
	/// The `should_panic` parameter is retrieved via [`Test::should_panic`].
	pub fn from_panic_result(
		result: PanicResult,
		should_panic: ShouldPanic,
	) -> Self {
		match (result, should_panic) {
			(PanicResult::Ok, ShouldPanic::No) => {
				//ok
				TestOutcome::Pass
			}
			(PanicResult::Ok, ShouldPanic::Yes) => {
				//ok but should have panicked
				TestOutcome::Fail(TestFail::ExpectedPanic { message: None })
			}
			(PanicResult::Ok, ShouldPanic::YesWithMessage(message)) => {
				//ok but should have panicked
				TestOutcome::Fail(TestFail::ExpectedPanic {
					message: Some(message.to_string()),
				})
			}
			(PanicResult::Err(message), _) => {
				// errored
				TestOutcome::Fail(TestFail::Err { message })
			}
			(
				PanicResult::Panic(_),
				ShouldPanic::Yes | ShouldPanic::YesWithMessage(_),
			) => {
				// panicked and should have
				TestOutcome::Pass
			}
			(PanicResult::Panic(panic), ShouldPanic::No) => {
				// panicked but shouldnt have
				TestOutcome::Fail(TestFail::Panic(panic))
			}
		}
	}
}
