use crate::prelude::*;
use crate::testing::runner::*;

/// Added to the [`TestRunnerConfig`] entity once all tests have completed
#[derive(Component)]
pub(crate) struct SuiteOutcome {
	num_pass: usize,
	num_skip: usize,
	num_fail: usize,
	/// Escapes outside every test during the suite's run, which fail the
	/// suite since no test can own them.
	unattributed: Vec<FaultBody>,
}

impl SuiteOutcome {
	/// number of tests that passed
	pub fn num_pass(&self) -> usize { self.num_pass }
	/// number of tests that were skipped
	pub fn num_skip(&self) -> usize { self.num_skip }
	/// number of tests that failed
	pub fn num_fail(&self) -> usize { self.num_fail }
	/// number of tests that were run (not skipped)
	pub fn num_ran(&self) -> usize { self.num_pass + self.num_fail }
	/// Escapes outside every test during the suite's run.
	pub fn unattributed(&self) -> &[FaultBody] { &self.unattributed }
	/// Whether a test failed or anything escaped outside every test.
	pub fn is_fail(&self) -> bool {
		self.num_fail > 0 || !self.unattributed.is_empty()
	}
	/// Creates a new outcome by tallying pass/skip/fail counts from the given tests.
	pub fn new(tests: &[(&Test, &TestOutcome)]) -> Self {
		let mut num_pass = 0;
		let mut num_skip = 0;
		let mut num_fail = 0;
		for (_test, outcome) in tests {
			match outcome {
				TestOutcome::Pass => num_pass += 1,
				TestOutcome::Skip(_) => num_skip += 1,
				TestOutcome::Fail(_) => num_fail += 1,
			}
		}
		Self {
			num_pass,
			num_skip,
			num_fail,
			unattributed: Vec::new(),
		}
	}
}

/// Insert final when no tests to run
pub(crate) fn insert_suite_outcome(
	mut commands: Commands,
	// matches runners even if the config was not just added
	runners: Populated<
		(Entity, &TestRunnerConfig, Option<&Children>),
		Without<SuiteOutcome>,
	>,
	// listener query, running this system on a match
	_listener: Populated<
		(),
		Or<(
			// config added, but may not have children if no tests to run
			Added<TestRunnerConfig>,
			// individual test finished
			Added<TestOutcome>,
		)>,
	>,
	all_finished: Query<(&Test, &TestOutcome)>,
	still_running: Query<(), (With<Test>, Without<TestOutcome>)>,
) {
	for (entity, config, children) in runners {
		let Some(children) = children else {
			commands
				.entity(entity)
				.insert(SuiteOutcome::new(&[]).with_unattributed(config));
			continue;
		};

		let still_running = children
			.iter()
			.filter_map(|child| still_running.get(child).ok())
			.count();
		if still_running > 0 {
			continue;
		}
		let all_finished = children
			.iter()
			.filter_map(|child| all_finished.get(child).ok())
			.collect::<Vec<_>>();
		commands
			.entity(entity)
			.insert(SuiteOutcome::new(&all_finished).with_unattributed(config));
	}
}

/// A task can outlive its test and fault after the test passed: once every
/// test of a suite has finished, fail each pass whose scope escaped since.
#[cfg(all(feature = "std", feature = "testing"))]
pub(crate) fn fail_late_escapes(
	runners: Query<&Children, (With<TestRunnerConfig>, Without<SuiteOutcome>)>,
	still_running: Query<(), (With<Test>, Without<TestOutcome>)>,
	mut tests: Query<(&mut TestOutcome, &TestScope)>,
) {
	for children in runners {
		if children.iter().any(|child| still_running.contains(child)) {
			continue;
		}
		for child in children.iter() {
			if let Ok((mut outcome, scope)) = tests.get_mut(child)
				&& *outcome == TestOutcome::Pass
			{
				*outcome = TestOutcome::Pass.with_escapes(*scope);
			}
		}
	}
}

impl SuiteOutcome {
	/// Collect the escapes outside every test since `config`'s suite started.
	fn with_unattributed(self, config: &TestRunnerConfig) -> Self {
		cfg_if! {
			if #[cfg(all(feature = "std", feature = "testing"))] {
				Self {
					unattributed: PanicContext::unattributed_since(
						config.started(),
					),
					..self
				}
			} else {
				let _ = config;
				self
			}
		}
	}
}

pub(crate) fn trigger_timeouts(
	mut commands: Commands,
	stalls: Res<RunnerStalls>,
	configs: Query<&TestRunnerConfig>,
	mut query: Query<
		(
			Entity,
			&mut Test,
			&TestRunning,
			&ChildOf,
			Option<&TestCaseParams>,
		),
		Without<TestOutcome>,
	>,
) -> Result {
	// another test's hold is time this one never had the thread
	let frame = stalls.take_frame();
	for (entity, mut test, running, parent, test_params) in query.iter_mut() {
		let config = configs.get(parent.0)?;
		let timeout = config.timeout_of(test_params);

		let share = frame.own_share(test.name.as_slice());
		test.tick(share);
		let elapsed = test.elapsed();
		if elapsed >= timeout {
			// a hang is the usual symptom of a panic that escaped every catch
			// scope (a spawned task, a Drop, a JS callback); attach any escapes
			// from this suite's window so the report carries the payload
			let escapes = PanicContext::escaped_since(config.started());
			commands.entity(entity).insert(TestOutcome::Fail(
				TestFail::Timeout {
					elapsed,
					escapes,
					stalls: stalls.since(running.started),
				},
			));
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	async fn did_timeout(test: TestDescAndFn) -> bool {
		test_runner_ext::run(Some("--timeout-ms=10"), test)
			.await
			.as_fail()
			.unwrap()
			.is_timeout()
	}

	fn loop_sync() {
		let elapsed = Instant::now();
		loop {
			if elapsed.elapsed().as_millis() > 100 {
				panic!("should timeout");
			}
		}
	}

	#[crate::test]
	async fn timeout_non_send_sync() {
		did_timeout(TestDescAndFn {
			desc: test_ext::new_auto_desc(),
			testfn: TestFn::DynTestFn(Box::new(|| loop_sync().xok())),
		})
		.await
		.xpect_false();
	}

	// Note: We cannot timeout pure synchronous Send+Sync tests (StaticTestFn)
	// because they might call `register_test`, which uses thread-local
	// storage. If we spawn the test in a separate thread for timeout enforcement,
	// the async test registration happens in the wrong thread and is lost.
	// Therefore, we rely on `trigger_timeouts` for async tests only.

	#[crate::test]
	async fn timeout_async() {
		did_timeout(test_ext::new_auto(|| {
			// it never ends by itself, so no neighbour's hold lets it
			register_test(
				TestCaseParams::new(),
				core::future::pending::<Result<(), String>>(),
			);
			Ok(())
		}))
		.await
		.xpect_true();
	}

	/// A panic raised while the test is suspended (here a task the test
	/// spawned) escapes every catch scope and cannot be attributed under
	/// concurrency; the test hangs, and its timeout report must carry the
	/// escaped panic text rather than reporting a bare timeout.
	#[crate::test]
	async fn timeout_reports_escaped_panics() {
		let test = test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				let mut app = App::new();
				app.add_plugins(AsyncPlugin);
				app.world_mut().run_async_local(async |_world| {
					panic!("spawned task pizza");
					#[allow(unreachable_code)]
					Ok::<(), BevyError>(())
				});
				// drive this `App`'s own runtime so the task is polled and
				// panics: each world owns its executor, so nothing else will
				// ever reach a task on an `App` nobody updates
				AsyncRunner::tick(app.world()).await;
				// the panic landed while this test is suspended; hang until the
				// runner times the test out
				core::future::pending::<()>().await;
				#[allow(unreachable_code)]
				Ok::<(), String>(())
			});
			Ok(())
		});

		let outcome =
			test_runner_ext::run(Some("--timeout-ms=200"), test).await;
		let TestOutcome::Fail(TestFail::Timeout { escapes, .. }) = &outcome
		else {
			panic!("expected timeout, got {outcome:?}");
		};
		escapes
			.iter()
			.any(|escape| escape.to_string().contains("spawned task pizza"))
			.xpect_true();
	}

	/// An error a task ends with fails the test that spawned it, whichever
	/// thread polls the task: a worker's, or the test's own beneath its catch
	/// scope.
	#[crate::test]
	async fn an_error_a_task_ends_with_fails_its_test() {
		let escaped = async |spawn: fn(&mut World)| {
			let test = test_ext::new_auto(move || {
				register_test(TestCaseParams::new(), async move {
					let mut world = AsyncPlugin::world();
					spawn(&mut world);
					AsyncRunner::settle_async_tasks(&mut world).await;
					Ok::<(), String>(())
				});
				Ok(())
			});
			match test_runner_ext::run(None, test).await {
				TestOutcome::Fail(TestFail::Escaped(escapes)) => {
					escapes.iter().map(ToString::to_string).collect::<Vec<_>>()
				}
				outcome => panic!("expected an escape, got {outcome:?}"),
			}
		};
		let spawns: [fn(&mut World); 3] = [
			|world| {
				world
					.run_async(async |_| -> Result { bevybail!("lost pizza") });
			},
			|world| {
				world.run_async_local(async |_| -> Result {
					bevybail!("lost pizza")
				});
			},
			// a task no error handler hears of
			|world| {
				world
					.resource::<AsyncSpawner>()
					.spawn_local(async { panic!("lost pizza") })
					.detach();
			},
		];
		for spawn in spawns {
			let escapes = escaped(spawn).await;
			escapes.len().xpect_eq(1);
			escapes[0].xref().xpect_contains("lost pizza");
		}
	}

	/// An escape a test excuses by what it says fails it no more, and any
	/// other still does.
	#[crate::test]
	async fn an_excused_escape_leaves_the_others() {
		let test = test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				let mut world = AsyncPlugin::world();
				for lost in ["lost pizza", "lost pasta"] {
					world.run_async_local(async move |_| -> Result {
						bevybail!("{lost}")
					});
				}
				AsyncRunner::settle_async_tasks(&mut world).await;
				TestScope::excuse_escapes("lost pizza");
				Ok::<(), String>(())
			});
			Ok(())
		});
		let TestOutcome::Fail(TestFail::Escaped(escapes)) =
			test_runner_ext::run(None, test).await
		else {
			panic!("expected an escape");
		};
		escapes.len().xpect_eq(1);
		escapes[0].to_string().xpect_contains("lost pasta");
	}

	/// A test holding the runner's thread starves every test in flight, so
	/// the starved one's timeout report names the test that held it.
	#[crate::test]
	async fn timeout_reports_runner_stalls() {
		let hold = RunnerStalls::THRESHOLD * 2;
		let stalling = test_ext::new_auto(move || {
			register_test(TestCaseParams::new(), async move {
				// CPU bound work never taken off the executor
				let start = Instant::now();
				while start.elapsed() < hold {}
				Ok::<(), String>(())
			});
			Ok(())
		});
		let stalling_name = stalling.desc.name.to_string();
		let starved = test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				core::future::pending::<()>().await;
				Ok::<(), String>(())
			});
			Ok(())
		});
		let outcomes = test_runner_ext::run_all(
			Some("--timeout-ms=200 --test-threads=2"),
			vec![stalling, starved],
		)
		.await;
		let stalls = outcomes
			.iter()
			.find_map(|outcome| match outcome {
				TestOutcome::Fail(TestFail::Timeout { stalls, .. }) => {
					Some(stalls)
				}
				_ => None,
			})
			.unwrap();
		stalls.len().xpect_eq(1);
		stalls[0].test.xref().xpect_eq(stalling_name);
		stalls[0].held.xpect_greater_or_equal_to(hold);
	}

	/// Another test's holds on the thread are not charged to a starved test,
	/// though their sum is past its timeout.
	#[crate::test]
	async fn runner_stalls_skip_the_starved_clock() {
		let stalling = test_ext::new_auto(|| {
			register_test(TestCaseParams::new().with_timeout_ms(5000), async {
				for _ in 0..4 {
					let start = Instant::now();
					while start.elapsed()
						< RunnerStalls::THRESHOLD + Duration::from_millis(50)
					{
					}
					// next frame
					time_ext::sleep_millis(1).await;
				}
				Ok::<(), String>(())
			});
			Ok(())
		});
		let starved = test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				time_ext::sleep_millis(1000).await;
				Ok::<(), String>(())
			});
			Ok(())
		});
		test_runner_ext::run_all(
			Some("--timeout-ms=600 --test-threads=2"),
			vec![stalling, starved],
		)
		.await
		.xpect_eq(vec![TestOutcome::Pass, TestOutcome::Pass]);
	}

	/// Two tests holding the thread in the same frames are each charged their
	/// own holds, however long the frames they make together.
	#[crate::test]
	async fn busy_tests_are_each_charged_their_own_time() {
		let busy = || {
			test_ext::new_auto(|| {
				register_test(TestCaseParams::new(), async {
					for _ in 0..6 {
						let start = Instant::now();
						while start.elapsed() < Duration::from_millis(200) {}
						// next frame
						time_ext::sleep_millis(1).await;
					}
					Ok::<(), String>(())
				});
				Ok(())
			})
		};
		test_runner_ext::run_all(
			Some("--timeout-ms=600 --test-threads=2"),
			vec![busy(), busy()],
		)
		.await
		.iter()
		.all(|outcome| outcome.as_fail().is_some_and(TestFail::is_timeout))
		.xpect_true();
	}

	#[crate::test]
	async fn per_test_timeout_overrides_suite() {
		// Suite timeout is 10ms, but per-test timeout is 1000ms
		// Test sleeps for 50ms, so suite would timeout but per-test won't
		let test = test_ext::new_auto(|| {
			register_test(TestCaseParams::new().with_timeout_ms(1000), async {
				time_ext::sleep_millis(50).await;
				Ok::<(), String>(())
			});
			Ok(())
		});

		test_runner_ext::run(Some("--timeout-ms=10"), test)
			.await
			.xpect_eq(TestOutcome::Pass);
	}

	#[crate::test]
	async fn per_test_timeout_enforced() {
		// it never ends by itself, so no neighbour's hold lets it
		let test = test_ext::new_auto(|| {
			register_test(
				TestCaseParams::new().with_timeout_ms(10),
				core::future::pending::<Result<(), String>>(),
			);
			Ok(())
		});

		test_runner_ext::run(Some("--timeout-ms=5000"), test)
			.await
			.as_fail()
			.unwrap()
			.is_timeout()
			.xpect_true();
	}

	#[crate::test]
	async fn macro_timeout_enforced() {
		// Test that per-test timeout from macro attribute works
		let test = test_ext::new_auto(|| {
			register_test(
				TestCaseParams::new().with_timeout_ms(10),
				core::future::pending::<Result<(), String>>(),
			);
			Ok(())
		});

		test_runner_ext::run(Some("--timeout-ms=5000"), test)
			.await
			.as_fail()
			.unwrap()
			.is_timeout()
			.xpect_true();
	}

	#[crate::test]
	async fn macro_timeout_not_reached() {
		// Test that per-test timeout allows test to complete if under limit
		let test = test_ext::new_auto(|| {
			register_test(TestCaseParams::new().with_timeout_ms(5000), async {
				time_ext::sleep_millis(10).await;
				Ok::<(), String>(())
			});
			Ok(())
		});

		test_runner_ext::run(Some("--timeout-ms=10"), test)
			.await
			.xpect_eq(TestOutcome::Pass);
	}

	#[crate::test]
	async fn macro_timeout_sync() {
		// Test that per-test timeout works with sync wrapper for async test
		let test = test_ext::new_auto(|| {
			register_test(TestCaseParams::new().with_timeout_ms(5000), async {
				time_ext::sleep_millis(10).await;
				Ok::<(), String>(())
			});
			Ok(())
		});

		test_runner_ext::run(Some("--timeout-ms=10"), test)
			.await
			.xpect_eq(TestOutcome::Pass);
	}
}
