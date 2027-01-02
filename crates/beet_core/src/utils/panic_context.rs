use crate::prelude::*;
#[cfg(any(
	feature = "testing",
	feature = "testing_embedded",
	all(feature = "std", not(target_arch = "wasm32"))
))]
use core::future::Future;
#[cfg(feature = "std")]
use std::cell::Cell;
#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
use std::pin::Pin;
#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
use std::task;
#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
use std::task::Poll;

#[cfg(feature = "std")]
thread_local! {
	/// Whether [`PanicContext::init`] has been called yet.
	/// Whether we are currently in a panic catch scope
	static IN_SCOPE: Cell<bool> = Cell::new(false);
	/// The panic the hook captured in the current catch scope.
	static CONTEXT: Cell<Option<PanicBody>> = Cell::new(None);
	/// Whether the most recent panic hook invocation on this thread buffered
	/// the panic as escaped (fired outside any catch scope). Lets swallow
	/// sites like [`PanicContext::record_swallowed`] avoid double-recording.
	static ESCAPE_RECORDED: Cell<bool> = Cell::new(false);
}

#[cfg(feature = "std")]
static INITIALIZED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Panics that escaped every catch scope (or were swallowed by a task runner
/// before reaching one) and unhandled errors, each stamped with the instant it
/// fired and the [`TestScope`] it fired in, so the runner fails the test that
/// caused it. The buffer is never drained: concurrent suites each read the
/// window they observed.
#[cfg(all(
	feature = "std",
	any(feature = "testing", feature = "testing_embedded")
))]
static ESCAPED: std::sync::Mutex<Vec<Escape>> =
	std::sync::Mutex::new(Vec::new());

/// One entry of the escape buffer, kept only where the runner reads it.
#[cfg(all(
	feature = "std",
	any(feature = "testing", feature = "testing_embedded")
))]
struct Escape {
	/// When it fired.
	fired: Instant,
	/// What faulted.
	fault: FaultBody,
	/// The test whose code it fired in, `None` outside every test.
	#[cfg(feature = "testing")]
	scope: Option<TestScope>,
	/// Fired inside a [`TestScope::expect_escapes`] scope, or since
	/// [excused](TestScope::excuse_escapes).
	#[cfg(feature = "testing")]
	expected: bool,
}

/// Cross-platform method for capturing panic info, including in
/// non-unwind contexts like wasm. See [`Self::catch`]
#[cfg(feature = "std")]
pub(crate) struct PanicContext;

/// no_std (bare-metal) [`PanicContext`]: there is no unwinding under
/// `panic = abort`, so it cannot catch. [`Self::catch`] runs the test directly;
/// a failing assertion panics and the device panic handler logs it then
/// semihosting-exits (the abort-on-first-failure model).
#[cfg(not(feature = "std"))]
pub(crate) struct PanicContext;

#[cfg(not(feature = "std"))]
impl PanicContext {
	/// Runs `func`, mapping its result into a [`PanicResult`]. A panic is not
	/// caught here; it aborts via the panic handler.
	pub fn catch(func: impl FnOnce() -> Result<(), String>) -> PanicResult {
		match func() {
			Ok(()) => PanicResult::Ok,
			Err(err) => PanicResult::Err(err),
		}
	}

	/// Awaits `fut`, mapping its result into a [`PanicResult`]. As with
	/// [`Self::catch`], a panic aborts rather than being caught.
	#[cfg(any(feature = "testing", feature = "testing_embedded"))]
	pub fn catch_async<Fut>(fut: Fut) -> impl Future<Output = PanicResult>
	where
		Fut: Future<Output = Result<(), String>>,
	{
		async move {
			match fut.await {
				Ok(()) => PanicResult::Ok,
				Err(err) => PanicResult::Err(err),
			}
		}
	}

	/// No escape buffer under `panic = abort`: the first panic ends the run.
	#[cfg(any(feature = "testing", feature = "testing_embedded"))]
	pub fn escaped_since(_start: Instant) -> Vec<FaultBody> { Vec::new() }
}

/// A wasm runtime catches nothing: a panic there ends it.
#[cfg(all(
	feature = "std",
	target_arch = "wasm32",
	not(any(feature = "testing", feature = "testing_embedded"))
))]
impl PanicContext {
	/// Whether a panic on this thread now would be caught.
	pub fn is_caught() -> bool { false }
}

/// The catch path: the test runner's, and native `time_ext::timeout_sync`'s.
#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
impl PanicContext {
	/// Cross-platform method for capturing panic info, including in
	/// non-unwind contexts like wasm.
	///
	/// ## Note
	/// This method uses [`panic::set_hook`], calling the prev hook if
	/// a panic occurs outside of this scope. If another hook has overridden
	/// ours the report degrades to the unwind payload with no location.
	#[cfg(any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	))]
	pub fn catch(func: impl FnOnce() -> Result<(), String>) -> PanicResult {
		match Self::catch_poll(|| Poll::Ready(func())) {
			Poll::Ready(result) => result.into(),
			Poll::Pending => {
				unreachable!("catch should not return pending")
			}
		}
	}

	/// `fut` with a panic in any of its polls reported and ending it, for a
	/// task nothing awaits: recorded as an escape of the test it runs for,
	/// logged as an error where it runs for none.
	///
	/// `async-executor` catches a task's panic to hand to whoever awaits it, so
	/// a detached task's is dropped, a world's error handler panicking on what
	/// the task raised included. Where the task is polled beneath a test's
	/// catch scope, as a world polls its own, the hook leaves the panic to that
	/// scope, which it never reaches. On wasm, where nothing unwinds, the task
	/// would never end, and whatever waits for it would wait forever.
	pub(crate) fn report_panics<Fut: Future<Output = ()>>(
		fut: Fut,
	) -> impl Future<Output = ()> + use<Fut> {
		let fut = Self::catch_future(fut);
		async move {
			let Err(panic) = fut.await else {
				return;
			};
			#[cfg(feature = "testing")]
			if TestScope::current().is_some() {
				return Self::record_escaped(FaultBody::Panic(panic));
			}
			error!("a task panicked: {panic}");
			Self::buffer_escaped(FaultBody::Panic(panic));
		}
	}

	/// Awaits `fut`, catching a panic in any of its polls as the
	/// [`PanicBody`] the hook captured, ie a task the runtime spawned.
	pub fn catch_future<F: Future>(
		fut: F,
	) -> impl Future<Output = Result<F::Output, PanicBody>> {
		PanicContextFuture::new(fut)
	}

	/// Whether a panic on this thread now would be caught, so end only the
	/// task it is in and never the process.
	pub fn is_caught() -> bool {
		#[cfg(feature = "bevy_async")]
		if beet_async::AsyncWorld::is_catching() {
			return true;
		}
		IN_SCOPE.with(|in_scope| in_scope.get())
	}

	/// Runs `func`, catching a panic as the [`PanicBody`] the hook captured.
	fn catch_poll<T>(
		func: impl FnOnce() -> Poll<T>,
	) -> Poll<Result<T, PanicBody>> {
		// 1. init scope
		if INITIALIZED.get().is_none() {
			Self::init();
		}
		// keep previous, incase nested context
		let prev_cx = CONTEXT.with(|cx| cx.take());
		let prev_scope = IN_SCOPE.with(|in_scope| in_scope.get());
		IN_SCOPE.with(|in_scope| in_scope.set(true));
		// 2. run function, normalizing the error to a fallback payload: the js
		// catch yields none, the native unwind carries the panic payload itself.
		// the wasm branch is interim until wasm can unwind; see the sunset note
		// on `js_runtime::catch_no_abort`
		#[cfg(target_arch = "wasm32")]
		let result = {
			let mut poll_result = None;
			let catch_result = js_runtime::catch_no_abort(|| {
				poll_result = Some(func());
				Ok(())
			});
			match catch_result {
				Ok(_) => Ok(poll_result.expect("func not called")),
				Err(()) => Err(None),
			}
		};
		#[cfg(not(target_arch = "wasm32"))]
		let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(func))
			.map_err(|payload| display_ext::try_downcast_str(payload.as_ref()));

		// 3. map the result
		let result = match result {
			Ok(Poll::Ready(output)) => Poll::Ready(Ok(output)),
			Ok(Poll::Pending) => Poll::Pending,
			// prefer the hook-captured context for its location; a bypassed
			// hook (eg a dependency overrode it) degrades to the unwind payload
			// rather than panicking the runner into a second, uncatchable
			// panic that reports as the test's timeout
			Err(fallback_payload) => Poll::Ready(Err(CONTEXT
				.with(|cx| cx.take())
				.unwrap_or(PanicBody {
					payload: fallback_payload,
					location: None,
				}))),
		};
		// 5. restore previous globals
		IN_SCOPE.with(|in_scope| in_scope.set(prev_scope));
		CONTEXT.with(|cx| cx.set(prev_cx));
		result
	}

	#[cfg(any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	))]
	fn init() {
		INITIALIZED.get_or_init(|| true);
		let default_hook = std::panic::take_hook();

		std::panic::set_hook(Box::new(move |info| {
			let panic = PanicBody {
				payload: display_ext::try_downcast_str(info.payload()),
				location: info.location().map(FileSpan::new_from_location),
			};
			if IN_SCOPE.with(|in_scope| in_scope.get()) {
				// in a catch scope, capture context
				ESCAPE_RECORDED.with(|cell| cell.set(false));
				CONTEXT.with(|cx| cx.set(Some(panic)));
			} else {
				// not in a catch scope: report via the default hook and buffer
				// the escape so a timeout report can carry it
				default_hook(info);
				Self::buffer_escaped(FaultBody::Panic(panic));
				ESCAPE_RECORDED.with(|cell| cell.set(true));
			}
		}));
	}
}

#[cfg(feature = "std")]
impl PanicContext {
	/// Cross-platform method for capturing panic info, including in
	/// non-unwind contexts like wasm.
	///
	/// ## Note
	/// This method uses [`panic::set_hook`], calling the prev hook if
	/// a panic occurs outside of this scope. If another hook has overridden
	/// ours the report degrades to the unwind payload with no location.
	#[cfg(any(feature = "testing", feature = "testing_embedded"))]
	pub fn catch_async<Fut>(fut: Fut) -> impl Future<Output = PanicResult>
	where
		Fut: Future<Output = Result<(), String>>,
	{
		let fut = Self::catch_future(fut);
		async move { fut.await.into() }
	}

	/// The panic the hook captured inside the current catch scope, consumed so
	/// a stale context cannot be misread later; `None` when none fired.
	///
	/// For a site that swallows a panic and re-raises in its place (the wasm
	/// bridge, where a trap escapes no closure), so the re-raise names the
	/// original.
	#[cfg(target_arch = "wasm32")]
	pub(crate) fn take_captured() -> Option<String> {
		CONTEXT.with(|cx| cx.take()).map(|panic| panic.to_string())
	}

	/// Appends an escaped fault to the suite-wide buffer.
	///
	/// No-op until [`Self::init`] has installed the test hook, so a production
	/// runtime with panicking tasks never grows the buffer, and outside a test
	/// build, which has no runner to read it.
	fn buffer_escaped(fault: FaultBody) {
		if INITIALIZED.get().is_none() {
			return;
		}
		cfg_if! {
			if #[cfg(any(feature = "testing", feature = "testing_embedded"))] {
				// stamped before the lock: a panic inside the guard's scope
				// would re-enter this hook and deadlock (panic, on a single
				// threaded target) on the lock it is still holding
				let entry = Escape {
					fired: Instant::now(),
					fault,
					#[cfg(feature = "testing")]
					scope: TestScope::current(),
					#[cfg(feature = "testing")]
					expected: TestScope::expecting(),
				};
				ESCAPED
					.lock()
					.unwrap_or_else(std::sync::PoisonError::into_inner)
					.push(entry);
			} else {
				let _ = fault;
			}
		}
	}

	/// Records a panic a task runner caught after it escaped every test catch
	/// scope, ie the wasm executor tick's.
	///
	/// Prefers the hook-captured context for its location, consuming it so the
	/// stale context cannot be misread later; skips entirely when the hook
	/// already buffered this panic as escaped. `fallback_payload` covers a
	/// bypassed hook (a dependency overrode it), where only the unwind payload
	/// survives.
	#[cfg(any(target_arch = "wasm32", test))]
	pub fn record_swallowed(fallback_payload: Option<String>) {
		if ESCAPE_RECORDED.with(|cell| cell.replace(false)) {
			return;
		}
		CONTEXT
			.with(|cx| cx.take())
			.unwrap_or(PanicBody {
				payload: fallback_payload,
				location: None,
			})
			.xmap(FaultBody::Panic)
			.xmap(Self::buffer_escaped);
	}

	/// Every escape recorded at or after `start`, expected or not, ie a
	/// timeout report's window.
	#[cfg(any(feature = "testing", feature = "testing_embedded"))]
	pub fn escaped_since(start: Instant) -> Vec<FaultBody> {
		Self::escapes(|escape| escape.fired >= start)
	}

	/// The unexpected escapes fired in `scope`, which fail its test.
	#[cfg(feature = "testing")]
	pub fn escaped_in(scope: TestScope) -> Vec<FaultBody> {
		Self::escapes(|escape| !escape.expected && escape.scope == Some(scope))
	}

	/// Mark expected each escape fired in `scope` whose fault says `needle`.
	#[cfg(feature = "testing")]
	pub fn excuse_escaped(scope: Option<TestScope>, needle: &str) {
		for escape in ESCAPED
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.iter_mut()
			.filter(|escape| {
				escape.scope == scope
					&& escape.fault.to_string().contains(needle)
			}) {
			escape.expected = true;
		}
	}

	/// The unexpected escapes fired outside every test at or after `start`,
	/// which fail the suite.
	#[cfg(feature = "testing")]
	pub fn unattributed_since(start: Instant) -> Vec<FaultBody> {
		Self::escapes(|escape| {
			!escape.expected && escape.scope.is_none() && escape.fired >= start
		})
	}

	/// Every buffered fault whose escape matches `filter`.
	#[cfg(any(feature = "testing", feature = "testing_embedded"))]
	fn escapes(filter: impl Fn(&Escape) -> bool) -> Vec<FaultBody> {
		ESCAPED
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.iter()
			.filter(|escape| filter(escape))
			.map(|escape| escape.fault.clone())
			.collect()
	}

	/// Records a fault no catch scope or handler took, ie an error a world's
	/// default handler only logs or a task's caught panic, so the test whose
	/// code raised it fails.
	#[cfg(feature = "testing")]
	pub fn record_escaped(fault: FaultBody) { Self::buffer_escaped(fault); }
}

/// Result of running code that may panic.
#[cfg(any(
	feature = "testing",
	feature = "testing_embedded",
	not(target_arch = "wasm32")
))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanicResult {
	/// The operation completed successfully.
	Ok,
	/// The operation returned an error.
	Err(String),
	/// The operation panicked.
	Panic(PanicBody),
}

#[cfg(any(
	feature = "testing",
	feature = "testing_embedded",
	not(target_arch = "wasm32")
))]
impl From<Result<Result<(), String>, PanicBody>> for PanicResult {
	fn from(result: Result<Result<(), String>, PanicBody>) -> Self {
		match result {
			Ok(Ok(())) => Self::Ok,
			Ok(Err(err)) => Self::Err(err),
			Err(panic) => Self::Panic(panic),
		}
	}
}
/// A future that wraps each poll in [`PanicContext::catch_poll`], to ensure
/// panics are properly handled in a cross-platform way.
///
/// On wasm a panic is a trap, which leaves `inner` as it was before the poll,
/// still holding what that poll has dropped. So it is never dropped after one,
/// but leaked, in a box of its own since it is pinned.
#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
struct PanicContextFuture<F> {
	#[cfg(not(target_arch = "wasm32"))]
	inner: F,
	/// `None` once a poll panicked.
	#[cfg(target_arch = "wasm32")]
	inner: Option<Pin<Box<F>>>,
}

#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
impl<F> PanicContextFuture<F> {
	fn new(inner: F) -> Self {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Self { inner: Some(Box::pin(inner)) }
			} else {
				Self { inner }
			}
		}
	}
}

#[cfg(all(
	feature = "std",
	any(
		feature = "testing",
		feature = "testing_embedded",
		not(target_arch = "wasm32")
	)
))]
impl<F: Future> Future for PanicContextFuture<F> {
	type Output = Result<F::Output, PanicBody>;

	#[cfg(not(target_arch = "wasm32"))]
	fn poll(
		self: Pin<&mut Self>,
		cx: &mut task::Context,
	) -> Poll<Self::Output> {
		// SAFETY: we never move out of the pinned field
		let inner = unsafe { self.map_unchecked_mut(|s| &mut s.inner) };

		PanicContext::catch_poll(|| inner.poll(cx))
	}

	#[cfg(target_arch = "wasm32")]
	fn poll(
		mut self: Pin<&mut Self>,
		cx: &mut task::Context,
	) -> Poll<Self::Output> {
		let mut inner = self.inner.take().expect("polled after a panic");
		let result = PanicContext::catch_poll(|| inner.as_mut().poll(cx));
		match &result {
			Poll::Ready(Err(_)) => core::mem::forget(inner),
			_ => self.inner = Some(inner),
		}
		result
	}
}

#[cfg(test)]
// wasm test runner uses PanicContext so cant test properly
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use crate::prelude::*;

	#[crate::test]
	fn works() {
		PanicContext::catch(|| Ok(())).xpect_eq(PanicResult::Ok);
		PanicContext::catch(|| Err("foobar".into()))
			.xpect_eq(PanicResult::Err("foobar".into()));
		PanicContext::catch(|| panic!("foobar")).xpect_eq(PanicResult::Panic(
			PanicBody::new(
				"foobar",
				Some(FileSpan::new_with_start(file!(), line!() - 3, 31)),
			),
		));
	}

	/// REGRESSION: a bypassed hook (a dependency overrode it) must degrade to
	/// the unwind payload, not re-panic the runner into a timeout report.
	#[crate::test]
	fn survives_bypassed_hook() {
		// ensure our hook is installed before swapping it out
		PanicContext::catch(|| Ok(())).xpect_eq(PanicResult::Ok);
		let beet_hook = std::panic::take_hook();
		std::panic::set_hook(Box::new(|_| {}));
		let result = PanicContext::catch(|| panic!("foobar"));
		std::panic::set_hook(beet_hook);
		result.xpect_eq(PanicResult::Panic(PanicBody::new("foobar", None)));
	}

	/// A panic swallowed by a nested catch (eg a task runner's `catch_unwind`)
	/// inside a catch scope must land in the escape buffer with its location,
	/// not vanish or attribute to the enclosing test.
	#[crate::test]
	fn buffers_swallowed_panics() {
		let start = Instant::now();
		let line = line!() + 3;
		TestScope::expect_escapes(|| {
			PanicContext::catch(|| {
				std::panic::catch_unwind(|| panic!("swallowed pizza")).ok();
				PanicContext::record_swallowed(None);
				Ok(())
			})
		})
		.xpect_eq(PanicResult::Ok);
		PanicContext::escaped_since(start)
			.iter()
			.any(|fault| {
				fault.to_string().contains("swallowed pizza")
					&& fault
						.location()
						.is_some_and(|location| location.start().line() == line)
			})
			.xpect_true();
	}

	/// Whether a panic ends its task alone is known where it happens, on a
	/// thread of its own as well, since a terminal is handed back only by one
	/// that ends the process.
	#[crate::test]
	fn knows_whether_it_is_caught() {
		std::thread::spawn(|| {
			let before = PanicContext::is_caught();
			let mut within = false;
			PanicContext::catch(|| {
				within = PanicContext::is_caught();
				Ok(())
			});
			(before, within, PanicContext::is_caught())
		})
		.join()
		.unwrap()
		.xpect_eq((false, true, false));
	}

	/// A panic outside any catch scope (here a spawned thread) must be buffered
	/// by the hook itself, exactly once.
	#[crate::test]
	fn buffers_out_of_scope_panics() {
		// ensure the hook is installed
		PanicContext::catch(|| Ok(())).xpect_eq(PanicResult::Ok);
		let start = Instant::now();
		TestScope::expect_escapes(|| {
			std::thread::spawn(|| panic!("thread pizza")).join()
		})
		.unwrap_err()
		.xmap(|payload| display_ext::try_downcast_str(payload.as_ref()))
		.xpect_eq(Some("thread pizza".to_string()));
		PanicContext::escaped_since(start)
			.iter()
			.filter(|fault| fault.to_string().contains("thread pizza"))
			.count()
			.xpect_eq(1);
	}

	/// An escape in a test's scope fails that test, one outside every scope
	/// fails the suite, and an expected one fails neither.
	#[crate::test]
	fn attributes_escapes_to_their_scope() {
		let start = Instant::now();
		let scope = TestScope::new();
		let fault = |message: &str| ErrorBody {
			name: "test".into(),
			message: message.into(),
			location: None,
		};
		let escape = |message: &str| {
			PanicContext::record_escaped(FaultBody::Error(fault(message)));
		};
		TestScope::expect_escapes(|| escape("excused"));
		TestScope::enter(Some(scope), || {
			escape("scoped");
			TestScope::expect_escapes(|| escape("scoped but excused"));
		});
		PanicContext::escaped_in(scope)
			.xpect_eq(vec![FaultBody::Error(fault("scoped"))]);
		PanicContext::unattributed_since(start)
			.iter()
			.any(|escape| escape.to_string().contains("excused"))
			.xpect_false();
	}

	#[crate::test]
	async fn works_async() {
		PanicContext::catch_async(async { Ok(()) })
			.await
			.xpect_eq(PanicResult::Ok);
		PanicContext::catch_async(async { Err("foobar".into()) })
			.await
			.xpect_eq(PanicResult::Err("foobar".into()));
		PanicContext::catch_async(async {
			async_ext::yield_now().await;
			async_ext::yield_now().await;
			async_ext::yield_now().await;
			panic!("foobar")
		})
		.await
		.xpect_eq(PanicResult::Panic(PanicBody::new(
			"foobar",
			Some(FileSpan::new_with_start(file!(), line!() - 5, 12)),
		)));
	}
}

#[cfg(test)]
mod every_target_test {
	use crate::prelude::*;
	use core::sync::atomic::AtomicUsize;
	use core::sync::atomic::Ordering;

	/// REGRESSION: a wasm trap leaves a future as it was before the poll it
	/// ended, so dropping it dropped again what that poll already had, and the
	/// allocator failed in whatever ran next.
	#[crate::test]
	async fn drops_once_what_a_panicked_poll_dropped() {
		static DROPPED: AtomicUsize = AtomicUsize::new(0);
		struct Held;
		impl Drop for Held {
			fn drop(&mut self) { DROPPED.fetch_add(1, Ordering::SeqCst); }
		}
		let held = Held;
		let PanicResult::Panic(panic) = PanicContext::catch_async(async move {
			drop(held);
			panic!("dropped pizza")
		})
		.await
		else {
			panic!("expected a panic");
		};
		panic.to_string().xpect_contains("dropped pizza");
		DROPPED.load(Ordering::SeqCst).xpect_eq(1);
	}
}
