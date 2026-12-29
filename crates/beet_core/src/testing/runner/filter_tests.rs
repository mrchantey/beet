//! Test filtering based on glob patterns.

use crate::prelude::*;
use crate::testing::runner::*;

/// Filters tests based on request parameters, marking non-matching tests as skipped.
pub(crate) fn filter_tests(
	mut commands: Commands,
	requests: Populated<
		(&TestRunnerConfig, &Children),
		Added<TestRunnerConfig>,
	>,
	tests: Populated<(Entity, &Test, Option<&TestOutcome>), Added<Test>>,
) -> Result {
	for (config, children) in requests {
		for (entity, test, outcome) in
			children.iter().filter_map(|child| tests.get(child).ok())
		{
			// Handle --ignored and --include-ignored flags
			if let Some(TestOutcome::Skip(TestSkip::Ignore(_))) = outcome {
				// Test is marked as ignored
				if config.ignored {
					// --ignored: run ignored tests, remove the skip outcome
					commands.entity(entity).remove::<TestOutcome>();
				} else if !config.include_ignored {
					// Default: keep the skip (already set by try_skip)
					continue;
				} else {
					// --include-ignored: run both, remove the skip outcome
					commands.entity(entity).remove::<TestOutcome>();
				}
			} else if config.ignored {
				// --ignored: skip non-ignored tests
				commands
					.entity(entity)
					.insert(TestOutcome::Skip(TestSkip::FailedFilter));
				continue;
			}

			// Apply glob filter
			if !config.passes_filter(test) {
				commands
					.entity(entity)
					.insert(TestOutcome::Skip(TestSkip::FailedFilter));
			}
		}
	}
	Ok(())
}

// fn test_passes_request
#[cfg(test)]
mod tests {
	use super::*;

	fn passes_filter(args: &str) -> bool {
		let mut world = TestPlugin::world();
		world.spawn((
			TestRunnerConfig::from_cli_str(args).unwrap(),
			tests_bundle(vec![test_ext::new_auto(|| Ok(()))]),
		));
		world.update_local();
		world.query_once::<&TestOutcome>()[0] == &TestOutcome::Pass
	}

	#[crate::test]
	fn works() {
		passes_filter("--quiet").xpect_true();
		passes_filter("filter_tests.rs --quiet").xpect_true();
		passes_filter("foobar --quiet").xpect_false();
		passes_filter("--quiet --include foobar").xpect_false();
		passes_filter("--quiet --include *filter_tests.rs").xpect_true();
	}

	/// An exclude by name drops a test its included file would keep, and
	/// libtest's `--skip=NAME` excludes alike.
	#[crate::test]
	fn excludes_a_name_within_an_included_file() {
		passes_filter("filter_tests.rs --quiet --exclude=test_ext")
			.xpect_false();
		passes_filter("--quiet --skip=test_ext").xpect_false();
		passes_filter("--quiet --skip=foobar").xpect_true();
	}

	/// A bare `--skip` or `--exclude` is refused rather than read as a flag then
	/// a filter, which would run only what it is to leave out.
	#[crate::test]
	fn refuses_a_bare_exclusion() {
		for name in ["skip", "exclude"] {
			TestRunnerConfig::from_cli_str(&format!("--{name} test_ext"))
				.unwrap_err()
				.to_string()
				.xpect_contains(format!("`--{name}=NAME`"));
		}
	}

	#[crate::test]
	fn ignored_flags() {
		// Default: ignored tests are skipped
		let mut world = TestPlugin::world();
		let mut ignored_test = test_ext::new_auto(|| Ok(()));
		ignored_test.desc.ignore = true;
		ignored_test.desc.ignore_message = Some("test is ignored");
		world.spawn((
			TestRunnerConfig::from_cli_str("--quiet").unwrap(),
			tests_bundle(vec![ignored_test]),
		));
		world.update_local();
		let outcome = world.query_once::<&TestOutcome>()[0];
		matches!(outcome, TestOutcome::Skip(TestSkip::Ignore(_))).xpect_true();

		// --include-ignored: ignored tests should run
		let mut world = TestPlugin::world();
		let mut ignored_test = test_ext::new_auto(|| Ok(()));
		ignored_test.desc.ignore = true;
		ignored_test.desc.ignore_message = Some("test is ignored");
		world.spawn((
			TestRunnerConfig::from_cli_str("--quiet --include-ignored")
				.unwrap(),
			tests_bundle(vec![ignored_test]),
		));
		world.update_local();
		let outcome = world.query_once::<&TestOutcome>()[0];
		(outcome == &TestOutcome::Pass).xpect_true();

		// --ignored: only ignored tests run, non-ignored are skipped
		let mut world = TestPlugin::world();
		let mut ignored_test = test_ext::new_auto(|| Ok(()));
		ignored_test.desc.ignore = true;
		ignored_test.desc.ignore_message = Some("test is ignored");
		let normal_test = test_ext::new_auto(|| Ok(()));
		world.spawn((
			TestRunnerConfig::from_cli_str("--quiet --ignored").unwrap(),
			tests_bundle(vec![ignored_test, normal_test]),
		));
		world.update_local();
		let outcomes = world.query_once::<&TestOutcome>();
		(outcomes.len() == 2).xpect_true();
		outcomes
			.iter()
			.any(|o| o == &&TestOutcome::Pass)
			.xpect_true();
		outcomes
			.iter()
			.any(|o| matches!(o, TestOutcome::Skip(TestSkip::FailedFilter)))
			.xpect_true();
	}
}
