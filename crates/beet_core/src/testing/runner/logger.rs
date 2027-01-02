use itertools::Itertools;

use crate::prelude::*;
use crate::testing::runner::*;
use crate::testing::utils::*;

#[allow(unused)]
pub(super) fn log_suite_running(
	requests: Populated<(Entity, &TestRunnerConfig), Added<TestRunnerConfig>>,
) -> Result {
	for (_entity, config) in requests {
		// watch mode (terminal clear) is std/TUI only; the device never sets it.
		#[cfg(feature = "std")]
		if config.watch {
			terminal_ext::clear().ok();
		}

		if config.quiet {
			continue;
		}

		let mut out = Vec::new();

		out.push("🌱 beet test 🌱".to_string());

		crate::cross_log!("\n{}\n", out.join("\n"));
	}
	Ok(())
}

/// Collects test outcomes once all tests have finished running
pub(super) fn log_case_outcomes(
	requests: Populated<
		(Entity, &TestRunnerConfig, &Children),
		With<TestRunnerConfig>,
	>,
	just_finished: Populated<(&Test, &TestOutcome), Added<TestOutcome>>,
) -> Result {
	for (_entity, config, children) in requests {
		if config.quiet || config.no_incremental || !config.log_cases {
			continue;
		}
		let color = !config.no_color;

		let just_finished = children
			.iter()
			.filter_map(|child| just_finished.get(child).ok())
			.collect::<Vec<_>>();

		for (test, outcome) in &just_finished {
			if outcome.is_skip() && !config.log_skipped {
				continue;
			}
			let time = TermStyle::new()
				.dimmed()
				.or_plain(color)
				.paint(time_ext::pretty_print_duration(test.elapsed()));
			let heading = test_heading_log(&outcome.ansi_str(color), &test);
			format!("{heading} {time}").xprint_display();
		}
	}
	Ok(())
}

/// The ` RUNS ` line naming a test as it starts.
pub(super) fn log_case_runs(test: &Test, color: bool) -> String {
	let prefix = TermStyle::new()
		.fg(TermColor::Black)
		.on(TermColor::Yellow)
		.bold()
		.or_plain(color)
		.paint(" RUNS ");
	test_heading_log(&prefix, test)
}

/// Collects test outcomes once all tests have finished running
pub(super) fn log_file_outcomes(
	requests: Populated<
		(Entity, &TestRunnerConfig, &Children),
		With<TestRunnerConfig>,
	>,
	just_finished: Populated<(&Test, &TestOutcome), Added<TestOutcome>>,
	running: Query<&Test, Without<TestOutcome>>,
	finished: Query<(&Test, &TestOutcome)>,
) -> Result {
	for (_entity, config, children) in requests {
		if config.quiet || config.no_incremental || config.log_cases {
			continue;
		}
		let color = !config.no_color;

		// get newly finished tests
		let just_finished = children
			.iter()
			.filter_map(|child| just_finished.get(child).ok())
			.collect::<Vec<_>>();

		// get files that have tests still running
		let running = children
			.iter()
			.filter_map(|child| running.get(child).ok())
			.map(|test| test.source_file)
			.collect::<HashSet<_>>();

		// collect files with newly finished tests that are now complete
		let files_to_log = just_finished
			.iter()
			.map(|(test, _)| test.source_file)
			.filter(|file| !running.contains(file))
			.collect::<HashSet<_>>();

		// collect all finished tests for files that should be logged
		let finished = children
			.iter()
			.filter_map(|child| finished.get(child).ok())
			.fold(HashMap::new(), |mut map, (test, outcome)| {
				if files_to_log.contains(test.source_file) {
					map.entry(test.short_file())
						.or_insert_with(Vec::new)
						.push((test, outcome));
				}
				map
			});

		for (short_file, finished) in
			finished.into_iter().sorted_by_key(|a| a.0)
		{
			use TestOutcome::*;
			if finished.iter().any(|(_test, outcome)| outcome.is_fail()) {
				// if any failed, fall back to individual logging
				for (test, outcome) in finished {
					test_heading_log(&outcome.ansi_str(color), &test)
						.xprint_display();
				}
			} else {
				let outcome =
					finished.iter().fold(Pass, |acc, (_, outcome)| {
						match (acc, outcome) {
							(Pass, Pass) => Pass,
							(_, Fail(_)) => {
								Fail(outcome.as_fail().unwrap().clone())
							}
							(acc, Skip(reason)) => {
								if acc.is_fail() {
									acc
								} else {
									Skip(reason.clone())
								}
							}
							(acc, _) => acc,
						}
					});
				if !outcome.is_skip() {
					format!(
						"{} {}",
						outcome.ansi_str(color),
						short_file.to_string()
					)
					.xprint_display();
				}
			}
		}
	}
	Ok(())
}

fn test_heading_log(prefix: &str, test: &Test) -> String {
	format!("{} {}", prefix, test.short_file_and_name())
}

pub(super) fn log_suite_outcome(
	requests: Populated<
		(&TestRunnerConfig, &SuiteOutcome, &Children),
		Added<SuiteOutcome>,
	>,
	tests: Query<(&Test, &TestOutcome, Option<&TestCaseParams>)>,
) -> Result {
	for (config, outcome, children) in requests {
		if config.quiet {
			continue;
		}
		let color = !config.no_color;

		let mut out = Vec::new();
		if outcome.num_fail() != 0 {
			for (test, case_outcome, _) in
				children.iter().filter_map(|child| tests.get(child).ok())
			{
				if let TestOutcome::Fail(fail) = case_outcome {
					out.push(String::new());
					out.push(failed_heading(test, fail, color));
					out.push(String::new());
					// Source-line context reads the file from disk, so it is
					// std-only; the device has no filesystem.
					#[cfg(feature = "std")]
					{
						out.push(failed_file_context(test, fail, color)?);
						out.push(String::new());
					}
					out.push(failed_stacktrace(test, fail, color));
					out.push(String::new());
				}
			}
		}
		if !outcome.unattributed().is_empty() {
			out.push(String::new());
			out.push(
				TermStyle::red()
					.or_plain(color)
					.paint("Faults outside every test, which fail the suite:"),
			);
			out.extend(
				outcome
					.unattributed()
					.iter()
					.map(|escape| format!("- {escape}")),
			);
			out.push(String::new());
		}
		let slow = children
			.iter()
			.filter_map(|child| tests.get(child).ok())
			.filter(|(_, outcome, _)| **outcome == TestOutcome::Pass)
			.filter_map(|(test, _, params)| {
				slow_test(test, config.timeout_of(params))
			})
			.collect::<Vec<_>>();
		if !slow.is_empty() {
			out.push(
				TermStyle::yellow()
					.or_plain(color)
					.paint("Passed in over half their time limit:"),
			);
			out.extend(slow);
			out.push(String::new());
		}
		out.push(run_stats(outcome, config));
		crate::cross_log!("\n{}\n", out.join("\n"));
	}

	Ok(())
}

/// The line naming a passing test that a machine half as fast would fail,
/// having run for more than half its `timeout`.
fn slow_test(test: &Test, timeout: Duration) -> Option<String> {
	(test.elapsed() > timeout / 2).then(|| {
		format!(
			"- {}, {} of {}",
			test.short_file_and_name(),
			time_ext::pretty_print_duration(test.elapsed()),
			time_ext::pretty_print_duration(timeout),
		)
	})
}

fn test_stats(outcome: &SuiteOutcome, color: bool) -> String {
	let mut stats = Vec::new();
	if outcome.num_fail() > 0 {
		stats.push(
			TermStyle::red()
				.bold()
				.or_plain(color)
				.paint(format!("{} failed", outcome.num_fail())),
		);
	}
	if outcome.num_skip() > 0 {
		stats.push(
			TermStyle::yellow()
				.bold()
				.or_plain(color)
				.paint(format!("{} skipped", outcome.num_skip())),
		);
	}
	if outcome.num_pass() > 0 {
		stats.push(
			TermStyle::green()
				.bold()
				.or_plain(color)
				.paint(format!("{} passed", outcome.num_pass())),
		);
	}
	if outcome.num_ran() == 0 {
		stats.push(
			TermStyle::yellow()
				.bold()
				.or_plain(color)
				.paint("no tests ran"),
		);
	}

	stats.join(", ")
}

fn run_stats(outcome: &SuiteOutcome, config: &TestRunnerConfig) -> String {
	let color = !config.no_color;
	let duration = config.started().elapsed();
	let time = time_ext::pretty_print_duration(duration);
	let time = TermStyle::blue().bold().or_plain(color).paint(time);
	let test_stats = test_stats(outcome, color);
	format!("{} in {}", test_stats, time)
}

#[cfg(feature = "std")]
fn failed_file_context(
	test: &Test,
	outcome: &TestFail,
	color: bool,
) -> Result<String> {
	const LINE_CONTEXT_SIZE: usize = 2;
	const TAB_SPACES: usize = 2;

	// the panic location may sit in a dependency (an absolute path) or be
	// unreadable on wasm; fall back to no source context rather than failing the
	// whole suite log (which would mask the actual test error).
	let path = AbsPath::from_workspace(&outcome.path(test));
	let Ok(file) = fs_ext::read_to_string(path) else {
		return Ok(String::new());
	};
	let lines = file.split('\n').collect::<Vec<_>>();
	let max_digits = lines.len().to_string().len();

	let start = outcome.start(test);

	let mut output = Vec::new();
	// line number is one-indexed
	let buffer_start_line = usize::max(
		0,
		(start.line() as usize).saturating_sub(LINE_CONTEXT_SIZE + 1),
	);
	let buffer_end_line = usize::min(
		lines.len() - 1,
		(start.line() as usize) + LINE_CONTEXT_SIZE,
	);
	for i in buffer_start_line..buffer_end_line {
		let curr_line_no = i + 1;
		let is_err_line = curr_line_no == start.line() as usize;
		let prefix = if is_err_line {
			TermStyle::red().or_plain(color).paint(">")
		} else {
			" ".to_string()
		};

		let buffer = {
			let line_digits = curr_line_no.to_string().len();
			let len = max_digits.saturating_sub(line_digits);
			" ".repeat(len)
		};
		let line_prefix = TermStyle::new()
			.dimmed()
			.or_plain(color)
			.paint(format!("{}{}|", curr_line_no, buffer));

		// replace tabs with spaces
		let line_with_spaces = lines[i].replace("\t", &" ".repeat(TAB_SPACES));

		output.push(format!("{} {}{}", prefix, line_prefix, line_with_spaces));
		if is_err_line {
			let empty_line_prefix = TermStyle::new()
				.dimmed()
				.or_plain(color)
				.paint(format!("{}|", " ".repeat(2 + max_digits)));
			let col_buffer = " ".repeat(start.col() as usize);
			let up_arrow = TermStyle::red().or_plain(color).paint("^");
			output.push(format!(
				"{}{}{}",
				empty_line_prefix, col_buffer, up_arrow
			));
		}
	}

	output.join("\n").xok()
}

fn failed_heading(test: &Test, outcome: &TestFail, color: bool) -> String {
	let title = TermStyle::red()
		.or_plain(color)
		.paint(test.short_file_and_name());
	let reason = fail_reason(outcome, color);
	format!("{}\n{}", title, reason)
}

fn fail_reason(outcome: &TestFail, color: bool) -> String {
	let bold = TermStyle::new().bold().or_plain(color);
	match outcome {
		TestFail::Err { message } => {
			format!("{} {}", bold.paint("Returned error:"), message)
		}
		TestFail::ExpectedPanic { message } => {
			if let Some(message) = message {
				format!("{} {}", bold.paint("Expected panic:"), message)
			} else {
				bold.paint("Expected panic")
			}
		}
		TestFail::Panic(panic) => {
			if let Some(payload) = &panic.payload {
				format!("{}\n{}", bold.paint(""), payload)
			} else {
				bold.paint("Panic - opaque payload")
			}
		}
		TestFail::Timeout {
			elapsed,
			escapes,
			stalls,
		} => {
			let time = time_ext::pretty_print_duration(*elapsed);
			let time = TermStyle::blue().or_plain(color).paint(time);
			let mut lines =
				vec![format!("{} {}", bold.paint("Timed out after:"), time)];
			if !escapes.is_empty() {
				lines
					.push(bold.paint("Faults that escaped during the window:"));
				lines
					.extend(escapes.iter().map(|escape| format!("- {escape}")));
			}
			if !stalls.is_empty() {
				lines.push(bold.paint(
					"Tests that held the runner's thread meanwhile, another's \
					 time never counted as this one's:",
				));
				lines.extend(stalls.iter().map(|stall| {
					format!(
						"- {} for {}",
						stall.test,
						time_ext::pretty_print_duration(stall.held)
					)
				}));
			}
			lines.join("\n")
		}
		#[cfg(all(feature = "std", feature = "testing"))]
		TestFail::Escaped(escapes) => {
			let mut lines = vec![bold.paint(
				"Passed, but faulted outside its catch scope (a spawned task, \
				 an unhandled error):",
			)];
			lines.extend(escapes.iter().map(|escape| format!("- {escape}")));
			lines.join("\n")
		}
	}
}

fn failed_stacktrace(test: &Test, outcome: &TestFail, color: bool) -> String {
	let prefix = TermStyle::new().dimmed().or_plain(color).paint("at");
	let path = TermStyle::cyan()
		.or_plain(color)
		.paint(outcome.path(test).to_string());
	let start = outcome.start(test);
	let line_loc = TermStyle::new().dimmed().or_plain(color).paint(format!(
		":{}:{}",
		start.line(),
		start.col()
	));
	format!("{} {}{}", prefix, path, line_loc)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn run_tests(tests: Vec<TestDescAndFn>) {
		let mut app = App::new().with_plugins((
			// ensure the `App` exits even with an update loop
			MinimalPlugins,
			TestPlugin,
		));
		app.world_mut().spawn((
			TestRunnerConfig::from_cli_str("--quiet").unwrap(),
			tests_bundle(tests),
		));
		app.run();
	}

	/// A test is slow by its own limit.
	#[crate::test]
	fn names_a_slow_test() {
		let mut test = Test::new(test_ext::new_auto_desc());
		test.tick(Duration::from_secs(3));
		slow_test(&test, Duration::from_secs(5))
			.unwrap()
			.xpect_contains("3.000 s of 5.000 s");
		slow_test(&test, Duration::from_secs(6)).xpect_none();
	}

	#[crate::test]
	fn works_sync() {
		run_tests(vec![
			test_ext::new_auto(|| Ok(())),
			test_ext::new_auto(|| Ok(())).with_should_panic(),
		]);
	}
}
