use crate::prelude::*;
use crate::testing::runner::MaybeAsync;
use crate::testing::runner::TestRunResult;
use crate::testing::runner::*;
use bevy::ecs::system::NonSendMarker;
use bevy::ecs::system::SystemParam;

/// Marks a test whose function has been called, holding one of its suite's
/// [`test_threads`](TestRunnerConfig::test_threads) slots until its
/// [`TestOutcome`] lands. Only a running test's timeout clock advances.
#[derive(Component)]
pub(crate) struct TestRunning {
	/// When its function was called, the start of the window its timeout
	/// reports [`RunnerStalls`] from.
	pub started: Instant,
}

#[track_caller]
pub(super) fn run_tests_series(
	mut commands: Commands,
	async_commands: AsyncCommands,
	stalls: Res<RunnerStalls>,
	#[cfg(feature = "testing")] guard: Option<Res<SuiteGuard>>,
	slots: TestSlots,
	query: Populated<
		(Entity, &Test, &TestFunc, &ChildOf),
		(Without<TestRunning>, Without<TestOutcome>),
	>,
) -> Result {
	let mut free = slots.free();
	for (entity, test, func, parent) in query.iter() {
		let Some(suite) = free.claim(parent.parent()) else {
			continue;
		};
		let started = run_test(
			commands.reborrow(),
			&async_commands,
			&stalls,
			#[cfg(feature = "testing")]
			guard.as_deref(),
			suite.config,
			entity,
			test,
			move || func.run(),
		)?;
		suite.release_if(started == Started::Sync);
	}
	Ok(())
}

#[track_caller]
pub(super) fn run_non_send_tests_series(
	_: NonSendMarker,
	mut commands: Commands,
	async_commands: AsyncCommands,
	stalls: Res<RunnerStalls>,
	#[cfg(feature = "testing")] guard: Option<Res<SuiteGuard>>,
	slots: TestSlots,
	mut query: Populated<
		(Entity, &Test, &mut NonSendTestFunc, &ChildOf),
		(Without<TestRunning>, Without<TestOutcome>),
	>,
) -> Result {
	let mut free = slots.free();
	for (entity, test, mut func, parent) in query.iter_mut() {
		let Some(suite) = free.claim(parent.parent()) else {
			continue;
		};
		commands.entity(entity).remove::<NonSendTestFunc>();
		let func = core::mem::replace(
			func.as_mut(),
			// unreachable because we remove the component immediately
			NonSendTestFunc::new(|| unreachable!("test func already taken")),
		);
		let started = run_test(
			commands.reborrow(),
			&async_commands,
			&stalls,
			#[cfg(feature = "testing")]
			guard.as_deref(),
			suite.config,
			entity,
			test,
			move || func.run(),
		)?;
		suite.release_if(started == Started::Sync);
	}
	Ok(())
}

/// Each suite's free [`test_threads`](TestRunnerConfig::test_threads) slots:
/// its cap less its tests still running.
#[derive(SystemParam)]
pub(super) struct TestSlots<'w, 's> {
	suites: Query<'w, 's, (Entity, &'static TestRunnerConfig)>,
	running: Query<
		'w,
		's,
		&'static ChildOf,
		(With<TestRunning>, Without<TestOutcome>),
	>,
}

impl TestSlots<'_, '_> {
	/// Snapshot the free slots, for one system's worth of starts.
	fn free(&self) -> FreeSlots<'_> {
		FreeSlots(
			self.suites
				.iter()
				.map(|(suite, config)| {
					let running = self
						.running
						.iter()
						.filter(|parent| parent.parent() == suite)
						.count();
					(suite, SuiteSlots {
						config,
						free: config.test_threads.saturating_sub(running),
					})
				})
				.collect(),
		)
	}
}

/// The free slots of every suite, claimed as tests start.
struct FreeSlots<'a>(HashMap<Entity, SuiteSlots<'a>>);

impl<'a> FreeSlots<'a> {
	/// Claim a slot in `suite` for the next test, `None` while it is full.
	fn claim(&mut self, suite: Entity) -> Option<&mut SuiteSlots<'a>> {
		self.0
			.get_mut(&suite)
			.filter(|slots| slots.free > 0)
			.map(|slots| {
				slots.free -= 1;
				slots
			})
	}
}

/// One suite's config and free slot count.
struct SuiteSlots<'a> {
	config: &'a TestRunnerConfig,
	free: usize,
}

impl SuiteSlots<'_> {
	/// Return the claimed slot when the test held it for no time at all, ie it
	/// ran synchronously to its outcome.
	fn release_if(&mut self, release: bool) {
		if release {
			self.free += 1;
		}
	}
}

/// How a test ran once started.
#[derive(PartialEq)]
enum Started {
	/// To its outcome, before returning.
	Sync,
	/// As a task, holding its slot until its outcome lands.
	Async,
}

#[track_caller]
fn run_test(
	mut commands: Commands,
	async_commands: &AsyncCommands,
	stalls: &RunnerStalls,
	#[cfg(feature = "testing")] guard: Option<&SuiteGuard>,
	config: &TestRunnerConfig,
	entity: Entity,
	test: &Test,
	func: impl FnOnce() -> Result<(), String>,
) -> Result<Started> {
	// before the call, so a test that hangs the thread was already named
	if config.log_runs {
		log_case_runs(test, !config.no_color).xprint_display();
	}
	let should_panic = test.should_panic;
	let started = Instant::now();
	// the test's own code runs in its scope, so a fault it causes outside its
	// catch scope (a spawned task, an unhandled error) fails it
	#[cfg(all(feature = "std", feature = "testing"))]
	let scope = TestScope::new();
	#[cfg(all(feature = "std", feature = "testing"))]
	let func = move || scope.hold(func);
	#[cfg(all(feature = "std", feature = "testing"))]
	scope.set_limit(config.timeout());
	#[cfg(feature = "testing")]
	if let Some(guard) = guard {
		guard.started(scope, test);
	}
	// a sync test runs to its end here, on the thread every test shares
	let TestRunResult {
		maybe_async,
		params,
	} = stalls.time(test.name.as_slice(), || super::try_run_async(func));

	#[cfg(all(feature = "std", feature = "testing"))]
	scope.set_limit(config.timeout_of(Some(&params)));

	// Always insert test params (they're always present now)
	commands
		.entity(entity)
		.insert((params, TestRunning { started }));
	#[cfg(all(feature = "std", feature = "testing"))]
	commands.entity(entity).insert(scope);

	match maybe_async {
		MaybeAsync::Sync(panic_result) => {
			#[cfg(feature = "testing")]
			SuiteGuard::ended(scope);
			let outcome =
				TestOutcome::from_panic_result(panic_result, should_panic);
			#[cfg(all(feature = "std", feature = "testing"))]
			let outcome = outcome.with_escapes(scope).with_limit(scope);
			let elapsed = started.elapsed();
			commands
				.entity(entity)
				.insert(outcome)
				.entry::<Test>()
				.and_modify(move |mut test| test.tick(elapsed));
			Started::Sync.xok()
		}
		MaybeAsync::Async(panic_result_fut) => {
			#[cfg(all(feature = "std", feature = "testing"))]
			let panic_result_fut = scope.scope(panic_result_fut);
			let panic_result_fut =
				stalls.watch(test.name.as_slice(), panic_result_fut);
			let (stalls, name) = (stalls.clone(), test.name.to_string());
			// a world task: the test future is `!Send`, so it cannot ride a
			// queued (entity-scoped) command, and a test entity never despawns.
			async_commands.run_local(async move |world| {
				let result = panic_result_fut.await;
				#[cfg(feature = "testing")]
				SuiteGuard::ended(scope);
				let outcome =
					TestOutcome::from_panic_result(result, should_panic);
				#[cfg(all(feature = "std", feature = "testing"))]
				let outcome = outcome.with_escapes(scope).with_limit(scope);
				// Don't clobber a `TestOutcome` already set this frame (eg a
				// timeout); a test that finishes after timing out stays a timeout.
				world
					.entity(entity)
					.with(move |mut entity| {
						if !entity.contains::<TestOutcome>() {
							entity.insert(outcome);
							// the frame it ended in, whose end is too late to
							// charge it
							if let Some(mut test) = entity.get_mut::<Test>() {
								test.tick(stalls.held_this_frame(&name));
							}
						}
					})
					.await
					.ok();
			});
			Started::Async.xok()
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	async fn run_test(test: TestDescAndFn) -> TestOutcome {
		test_runner_ext::run(None, test).await
	}

	#[crate::test]
	async fn works_sync() {
		run_test(test_ext::new_auto(|| Ok(())))
			.await
			.xpect_eq(TestOutcome::Pass);
		run_test(test_ext::new_auto(|| Err("pizza".into())))
			.await
			.xpect_eq(
				TestFail::Err {
					message: "pizza".into(),
				}
				.into(),
			);
		run_test(test_ext::new_auto(|| panic!("expected")).with_should_panic())
			.await
			.xpect_eq(TestOutcome::Pass);
		run_test(test_ext::new_auto(|| Ok(())).with_should_panic())
			.await
			.xpect_eq(TestFail::ExpectedPanic { message: None }.into());
		run_test(
			test_ext::new_auto(|| panic!("boom"))
				.with_should_panic_message("boom"),
		)
		.await
		.xpect_eq(TestOutcome::Pass);
		run_test(
			test_ext::new_auto(|| Ok(())).with_should_panic_message("boom"),
		)
		.await
		.xpect_eq(
			TestFail::ExpectedPanic {
				message: Some("boom".into()),
			}
			.into(),
		);
		let line = line!() + 1;
		run_test(test_ext::new_auto(|| panic!("pizza")))
			.await
			.xpect_eq(
				TestFail::Panic(PanicBody::new(
					"pizza",
					Some(FileSpan::new_with_start(file!(), line, 39)),
				))
				.into(),
			);
	}

	/// A test stepping a world forever, never returning to its runner, fails
	/// by its limit, and the suite goes on to the next.
	///
	/// REGRESSION: a page waiting on records its build had none of was stepped
	/// without end, its limit never looked at, and a night with it.
	#[crate::test]
	async fn a_test_that_never_returns_is_ended() {
		let step_forever = || {
			let mut world = AsyncPlugin::world();
			loop {
				world.update_local();
			}
		};
		let sync = test_ext::new_auto(step_forever);
		let r#async = test_ext::new_auto(move || {
			register_test(
				TestCaseParams::new().with_timeout_ms(50),
				async move { step_forever() },
			);
			Ok(())
		});
		// in the order they landed
		let (ended, passed) =
			test_runner_ext::run_all(Some("--timeout-ms=100"), vec![
				sync,
				r#async,
				test_ext::new_auto(|| Ok(())),
			])
			.await
			.into_iter()
			.partition::<Vec<_>, _>(|outcome| {
				outcome.as_fail().is_some_and(TestFail::is_timeout)
			});
		ended.len().xpect_eq(2);
		passed.xpect_eq(vec![TestOutcome::Pass]);
	}

	/// At most `--test-threads` tests are in flight at once.
	#[crate::test]
	async fn caps_tests_in_flight() {
		use core::sync::atomic::AtomicUsize;
		use core::sync::atomic::Ordering;
		use std::sync::Arc;

		let running = Arc::new(AtomicUsize::new(0));
		let busiest = Arc::new(AtomicUsize::new(0));
		let tests = (0..6)
			.map(|_| {
				let (running, busiest) = (running.clone(), busiest.clone());
				test_ext::new_auto(move || {
					register_test(TestCaseParams::new(), async move {
						let now = running.fetch_add(1, Ordering::SeqCst) + 1;
						busiest.fetch_max(now, Ordering::SeqCst);
						for _ in 0..4 {
							async_ext::yield_now().await;
						}
						running.fetch_sub(1, Ordering::SeqCst);
						Ok::<(), String>(())
					});
					Ok(())
				})
			})
			.collect();
		test_runner_ext::run_all(Some("--test-threads=2"), tests)
			.await
			.xpect_eq(vec![TestOutcome::Pass; 6]);
		busiest.load(Ordering::SeqCst).xpect_eq(2);
	}

	#[crate::test]
	async fn works_async() {
		run_test(test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				async_ext::yield_now().await;
				Ok::<(), String>(())
			});
			Ok(())
		}))
		.await
		.xpect_eq(TestOutcome::Pass);

		run_test(test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				async_ext::yield_now().await;
				Err::<(), String>("pizza".into())
			});
			Ok(())
		}))
		.await
		.xpect_eq(
			TestFail::Err {
				message: "pizza".into(),
			}
			.into(),
		);

		run_test(
			test_ext::new_auto(|| {
				register_test(TestCaseParams::new(), async {
					async_ext::yield_now().await;
					panic!("expected");
					#[allow(unreachable_code)]
					Ok::<(), String>(())
				});
				Ok(())
			})
			.with_should_panic(),
		)
		.await
		.xpect_eq(TestOutcome::Pass);

		run_test(
			test_ext::new_auto(|| {
				register_test(TestCaseParams::new(), async {
					async_ext::yield_now().await;
					Ok::<(), String>(())
				});
				Ok(())
			})
			.with_should_panic(),
		)
		.await
		.xpect_eq(TestFail::ExpectedPanic { message: None }.into());

		run_test(
			test_ext::new_auto(|| {
				register_test(TestCaseParams::new(), async {
					async_ext::yield_now().await;
					panic!("boom");
					#[allow(unreachable_code)]
					Ok::<(), String>(())
				});
				Ok(())
			})
			.with_should_panic_message("boom"),
		)
		.await
		.xpect_eq(TestOutcome::Pass);

		run_test(
			test_ext::new_auto(|| {
				register_test(TestCaseParams::new(), async {
					async_ext::yield_now().await;
					Ok::<(), String>(())
				});
				Ok(())
			})
			.with_should_panic_message("boom"),
		)
		.await
		.xpect_eq(
			TestFail::ExpectedPanic {
				message: Some("boom".into()),
			}
			.into(),
		);

		let line = line!() + 4;
		run_test(test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				async_ext::yield_now().await;
				panic!("pizza");
				#[allow(unreachable_code)]
				Ok::<(), String>(())
			});
			Ok(())
		}))
		.await
		.xpect_eq(
			TestFail::Panic(PanicBody::new(
				"pizza",
				Some(FileSpan::new_with_start(file!(), line, 16)),
			))
			.into(),
		);
	}

	#[crate::test]
	async fn unified_registration() {
		use crate::testing::runner::register_test;

		// Test unified registration with params
		run_test(test_ext::new_auto(|| {
			register_test(TestCaseParams::new().with_timeout_ms(5000), async {
				async_ext::yield_now().await;
				Ok::<(), String>(())
			});
			Ok(())
		}))
		.await
		.xpect_eq(TestOutcome::Pass);

		// Test unified registration handles failures
		run_test(test_ext::new_auto(|| {
			register_test(TestCaseParams::new(), async {
				async_ext::yield_now().await;
				Err::<(), String>("unified error".into())
			});
			Ok(())
		}))
		.await
		.xpect_eq(
			TestFail::Err {
				message: "unified error".into(),
			}
			.into(),
		);

		// Test unified registration with should_panic
		run_test(
			test_ext::new_auto(|| {
				register_test(TestCaseParams::new(), async {
					async_ext::yield_now().await;
					panic!("expected panic");
					#[allow(unreachable_code)]
					Ok::<(), String>(())
				});
				Ok(())
			})
			.with_should_panic(),
		)
		.await
		.xpect_eq(TestOutcome::Pass);
	}
}
