//! Async utilities and future helpers.
//!
//! Most helpers here are runtime drivers (`block_on`, `spawn`, the shared
//! `tokio` runtime) and are std-only. The no_std-capable pieces, the
//! boxed-future aliases and the combinators ([`try_join_all`], [`join3`],
//! [`select`], [`timeout`], ..), are ungated.

use crate::prelude::*;
use core::pin::Pin;
use core::task::Poll;

/// A future that never completes, parking the task forever.
///
/// Used by a long-running action that hands the process lifetime to a spawned
/// server: it triggers the start, then yields here so the action future never
/// resolves and the server decides when to exit. no_std.
pub async fn yield_forever<T>() -> T { core::future::pending().await }

/// Polls a collection of fallible futures concurrently, resolving to their
/// outputs in iteration order once all succeed, or short-circuiting on the
/// first [`Err`].
///
/// Backed only by `alloc` + `core`, so no_std.
pub async fn try_join_all<Fut, T, E>(
	futures: impl IntoIterator<Item = Fut>,
) -> Result<Vec<T>, E>
where
	Fut: Future<Output = Result<T, E>>,
{
	let mut futures: Vec<Option<Pin<Box<Fut>>>> =
		futures.into_iter().map(|fut| Some(Box::pin(fut))).collect();
	let mut results: Vec<Option<T>> = core::iter::repeat_with(|| None)
		.take(futures.len())
		.collect();

	core::future::poll_fn(move |cx| {
		let mut all_done = true;
		for (idx, slot) in futures.iter_mut().enumerate() {
			let Some(fut) = slot else { continue };
			match fut.as_mut().poll(cx) {
				Poll::Ready(Ok(value)) => {
					results[idx] = Some(value);
					*slot = None;
				}
				Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
				Poll::Pending => all_done = false,
			}
		}
		if all_done {
			Poll::Ready(Ok(results
				.iter_mut()
				.map(|r| r.take().unwrap())
				.collect()))
		} else {
			Poll::Pending
		}
	})
	.await
}

/// Polls three futures concurrently, resolving to all three outputs once each
/// completes. For two, [`futures_lite::future::zip`]. no_std.
pub async fn join3<A: Future, B: Future, C: Future>(
	first: A,
	second: B,
	third: C,
) -> (A::Output, B::Output, C::Output) {
	use futures_lite::future::zip;
	let ((first, second), third) = zip(zip(first, second), third).await;
	(first, second, third)
}

/// Polls two futures concurrently, resolving with the output of whichever
/// completes first alongside the unfinished other, so a caller may keep
/// polling it. Ties go to `left`. no_std.
pub async fn select<A, B>(
	left: A,
	right: B,
) -> Either<(A::Output, B), (B::Output, A)>
where
	A: Future + Unpin,
	B: Future + Unpin,
{
	let mut pair = Some((left, right));
	core::future::poll_fn(move |cx| {
		let (left, right) = pair.as_mut().expect("polled after completion");
		if let Poll::Ready(out) = Pin::new(left).poll(cx) {
			let (_, right) = pair.take().unwrap();
			Poll::Ready(Either::Left((out, right)))
		} else if let Poll::Ready(out) = Pin::new(right).poll(cx) {
			let (left, _) = pair.take().unwrap();
			Poll::Ready(Either::Right((out, left)))
		} else {
			Poll::Pending
		}
	})
	.await
}

/// Run `fut`, turning a panic inside it into an [`Err`] naming the payload.
///
/// For the caller that OWNS a process's lifetime and so cannot let an unwind
/// merely end its task: whatever was waiting on that task would wait forever.
/// Everywhere else a panic should keep travelling.
///
/// Where the profile or the target aborts instead of unwinding (`panic="abort"`,
/// which is every `wasm32-unknown-unknown` build) there is nothing to catch and
/// nothing a caller could have done: the future's own output is the answer, and
/// a panic ends the module.
pub async fn catch_panic<Out>(
	fut: impl Future<Output = Result<Out>>,
) -> Result<Out> {
	crate::cfg_if! {
		if #[cfg(all(feature = "std", panic = "unwind"))] {
			use futures_lite::FutureExt;
			match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
				Ok(output) => output,
				Err(payload) => Err(bevyhow!(
					"panicked: {}",
					display_ext::try_downcast_str(payload.as_ref())
						.unwrap_or_else(|| "unknown panic".to_string())
				)),
			}
		} else {
			fut.await
		}
	}
}

/// Polls every unfinished future concurrently, resolving when one fails or all
/// have completed.
///
/// Unlike [`try_join_all`] nothing is dropped mid-flight: a completed future's
/// slot is emptied and the unfinished ones are left in place, so on a failure
/// the caller can react (signal a shutdown, record the error) and call this
/// again to drive the remainder to completion. Repeat until it yields [`None`]
/// to collect every error. no_std.
pub async fn join_all_until_err<Fut, T, E>(
	futures: &mut [Option<Fut>],
) -> Option<E>
where
	Fut: Future<Output = Result<T, E>> + Unpin,
{
	core::future::poll_fn(move |cx| {
		for slot in futures.iter_mut() {
			let Some(fut) = slot else { continue };
			match Pin::new(fut).poll(cx) {
				Poll::Ready(Ok(_)) => *slot = None,
				Poll::Ready(Err(err)) => {
					*slot = None;
					return Poll::Ready(Some(err));
				}
				Poll::Pending => {}
			}
		}
		match futures.iter().all(Option::is_none) {
			true => Poll::Ready(None),
			false => Poll::Pending,
		}
	})
	.await
}

/// Polls a collection of futures concurrently, resolving to their outputs in
/// iteration order once all complete.
///
/// Backed only by `alloc` + `core`, so no_std.
pub async fn join_all<Fut, T>(futures: impl IntoIterator<Item = Fut>) -> Vec<T>
where
	Fut: Future<Output = T>,
{
	let mut futures: Vec<Option<Pin<Box<Fut>>>> =
		futures.into_iter().map(|fut| Some(Box::pin(fut))).collect();
	let mut results: Vec<Option<T>> = core::iter::repeat_with(|| None)
		.take(futures.len())
		.collect();

	core::future::poll_fn(move |cx| {
		let mut all_done = true;
		for (idx, slot) in futures.iter_mut().enumerate() {
			let Some(fut) = slot else { continue };
			match fut.as_mut().poll(cx) {
				Poll::Ready(value) => {
					results[idx] = Some(value);
					*slot = None;
				}
				Poll::Pending => all_done = false,
			}
		}
		if all_done {
			Poll::Ready(results.iter_mut().map(|r| r.take().unwrap()).collect())
		} else {
			Poll::Pending
		}
	})
	.await
}

/// Polls a collection of futures concurrently, resolving with the output of
/// the first to complete and dropping the rest unfinished, or [`None`] when
/// given none. Ties go to the earliest in iteration order. no_std.
pub async fn race_all<Fut, T>(
	futures: impl IntoIterator<Item = Fut>,
) -> Option<T>
where
	Fut: Future<Output = T>,
{
	let mut futures: Vec<Pin<Box<Fut>>> =
		futures.into_iter().map(Box::pin).collect();
	if futures.is_empty() {
		return None;
	}
	core::future::poll_fn(move |cx| {
		futures
			.iter_mut()
			.find_map(|fut| match fut.as_mut().poll(cx) {
				Poll::Ready(value) => Some(value),
				Poll::Pending => None,
			})
			.map_or(Poll::Pending, Poll::Ready)
	})
	.await
	.xsome()
}

/// Like [`join_all`], but with at most `limit` futures in flight at once.
///
/// A future does no work until it is first polled, so this admits a new future
/// only as an earlier one completes. Prefer it for any fan-out over a remote
/// store: an unbounded [`join_all`] over thousands of keys opens thousands of
/// concurrent connections at once, and every one of them times out.
///
/// A `limit` of `0` is treated as `1`. no_std.
pub async fn join_all_bounded<Fut, T>(
	limit: usize,
	futures: impl IntoIterator<Item = Fut>,
) -> Vec<T>
where
	Fut: Future<Output = T>,
{
	let limit = limit.max(1);
	let mut futures: Vec<Option<Pin<Box<Fut>>>> =
		futures.into_iter().map(|fut| Some(Box::pin(fut))).collect();
	let mut results: Vec<Option<T>> = core::iter::repeat_with(|| None)
		.take(futures.len())
		.collect();
	// exclusive high-water mark of futures admitted, and how many of those are
	// still pending
	let mut admitted = 0;
	let mut in_flight = 0;

	core::future::poll_fn(move |cx| {
		loop {
			// fill the free slots from the tail of the queue
			while in_flight < limit && admitted < futures.len() {
				admitted += 1;
				in_flight += 1;
			}
			let mut completed = false;
			for idx in 0..admitted {
				let Some(fut) = futures[idx].as_mut() else {
					continue;
				};
				if let Poll::Ready(value) = fut.as_mut().poll(cx) {
					results[idx] = Some(value);
					futures[idx] = None;
					in_flight -= 1;
					completed = true;
				}
			}
			if in_flight == 0 && admitted == futures.len() {
				return Poll::Ready(
					results
						.iter_mut()
						.map(|slot| slot.take().unwrap())
						.collect(),
				);
			}
			// a completion freed a slot, so loop round to admit its replacement
			if !completed {
				return Poll::Pending;
			}
		}
	})
	.await
}

/// Like [`try_join_all`], but with at most `limit` futures in flight at once.
///
/// Unlike [`try_join_all`] this does NOT short-circuit: every admitted future
/// runs to completion and the first [`Err`] in iteration order is returned. no_std.
pub async fn try_join_all_bounded<Fut, T, E>(
	limit: usize,
	futures: impl IntoIterator<Item = Fut>,
) -> Result<Vec<T>, E>
where
	Fut: Future<Output = Result<T, E>>,
{
	join_all_bounded(limit, futures).await.into_iter().collect()
}

/// A 'static + Send, making it suitable for spawning on async runtimes
pub type SendBoxedFuture<T> = Pin<Box<dyn 'static + Send + Future<Output = T>>>;
/// A 'static + Send boxed [`Stream`](futures_lite::Stream), a provider's
/// answer where it goes on answering.
pub type SendBoxedStream<T> =
	Pin<Box<dyn 'static + Send + futures_lite::Stream<Item = T>>>;
/// A 'static + Send + Sync boxed [`Future`], required where the future is held
/// across an await inside a `Send + Sync` value (eg a body stream awaiting
/// [`time_ext::sleep`](crate::prelude::time_ext::sleep)).
pub type SendSyncBoxedFuture<T> =
	Pin<Box<dyn 'static + Send + Sync + Future<Output = T>>>;
/// A 'static + Send, making it suitable for spawning on async runtimes
pub type LifetimeSendBoxedFuture<'a, T> =
	Pin<Box<dyn 'a + Send + Future<Output = T>>>;
/// A boxed [`Future`] that is never `Send`, for hooks always polled on the
/// thread they were created on (eg the thread-local server/runtime layer).
pub type LocalBoxedFuture<'a, T> = Pin<Box<dyn 'a + Future<Output = T>>>;

cfg_if! {
	// `Send` only in multi-threaded native builds, matching [`MaybeSend`].
	if #[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))] {
		/// A boxed [`Future`], `Send` only in multi-threaded native builds (matching [`MaybeSend`]).
		pub type MaybeSendBoxedFuture<'a, T> =
			Pin<Box<dyn 'a + Send + Future<Output = T>>>;
	} else {
		/// A boxed [`Future`], `Send` only in multi-threaded native builds (matching [`MaybeSend`]).
		pub type MaybeSendBoxedFuture<'a, T> = Pin<Box<dyn 'a + Future<Output = T>>>;
	}
}

/// `future` as the `Send` one a contract asks for: itself where
/// [`MaybeSendBoxedFuture`] is `Send`, else wrapped to panic if it is ever
/// polled off the thread that made it, which a single-threaded build never
/// does. Decided here, by the flag the alias is, since a dependent crate's own
/// copy of that flag may be off while this crate's is on.
#[cfg(feature = "std")]
pub fn assume_send<'a, T: 'a>(
	future: MaybeSendBoxedFuture<'a, T>,
) -> LifetimeSendBoxedFuture<'a, T> {
	cfg_if! {
		if #[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))] {
			future
		} else {
			Box::pin(send_wrapper::SendWrapper::new(future))
		}
	}
}

/// Yields execution back to the async runtime.
pub fn yield_now() -> futures_lite::future::YieldNow {
	futures_lite::future::yield_now()
}

/// Blocks the current thread on a future until it completes.
///
/// std-only and infallible: it owns a real executor, so it drives a future that
/// pends to completion. no_std has no executor; reach for [`try_block_on`] there.
#[cfg(feature = "std")]
pub fn block_on<F: Future>(fut: F) -> F::Output {
	futures_lite::future::block_on(fut)
}

/// Drives an *immediately-ready* future to completion by polling once with a
/// no-op waker, returning [`Err`] if it pends.
///
/// The no_std-capable counterpart to [`block_on`]: with no executor it cannot
/// park a pending future, so a future that pends is an error rather than a hang.
/// Suits a future that is `async` only for a seam yet resolves in one poll (eg
/// in-memory schema validation, whose async is reserved for the remote-fetch
/// path).
pub fn try_block_on<F: Future>(fut: F) -> Result<F::Output> {
	use core::task::Context;
	use core::task::Poll;
	let waker = core::task::Waker::noop();
	let mut cx = Context::from_waker(waker);
	let mut fut = fut;
	// SAFETY: `fut` is owned and never moved after pinning.
	let mut fut = unsafe { core::pin::Pin::new_unchecked(&mut fut) };
	match fut.as_mut().poll(&mut cx) {
		Poll::Ready(output) => Ok(output),
		Poll::Pending => {
			bevybail!("try_block_on requires an immediately-ready future")
		}
	}
}

/// Runs `func` on the blocking thread pool and awaits its result: a blocking
/// or CPU-bound call taken off the executor, which beet drives on the world's
/// thread, so the world keeps updating for the call's duration. One hop
/// there and back, so a bulk operation (a directory walk, a large parse, a
/// set of images) goes as one call rather than one per item.
///
/// A target with no threads to take it to (wasm, bare metal) runs `func`
/// inline, so a caller needs no `cfg` of its own.
pub async fn unblock<T: 'static + Send>(
	func: impl 'static + Send + FnOnce() -> T,
) -> T {
	cfg_if! {
		if #[cfg(all(feature = "std", not(target_arch = "wasm32")))] {
			blocking::unblock(func).await
		} else {
			func()
		}
	}
}

/// Blocks the current thread on a future, running it on a [`LocalExecutor`].
///
/// This is the underlying driver for [`#[beet::main]`](beet_core_macros::beet_main).
///
/// [`LocalExecutor`]: async_executor::LocalExecutor
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub fn block_on_local_executor<F: Future>(fut: F) -> F::Output {
	let ex = async_executor::LocalExecutor::new();
	futures_lite::future::block_on(ex.run(fut))
}

/// Cross platform spawn_local function
#[cfg(feature = "std")]
pub fn spawn_local<F>(fut: F) -> bevy::tasks::Task<F::Output>
where
	F: Future + 'static,
	F::Output: 'static + MaybeSend + MaybeSync,
{
	bevy::tasks::IoTaskPool::get().spawn_local(fut)
}

/// Cross platform spawn function. The future need only be [`MaybeSend`],
/// since a task pool moves a future between threads but never shares one.
#[cfg(feature = "std")]
pub fn spawn<F>(fut: F) -> bevy::tasks::Task<F::Output>
where
	F: Future + 'static + MaybeSend,
	F::Output: 'static + MaybeSend + MaybeSync,
{
	cfg_if! {
		// `IoTaskPool::spawn` requires `Send` whenever bevy's `multi_threaded`
		// feature is active; only here is the future guaranteed `Send` (matching
		// [`MaybeSend`]). Otherwise spawn locally, which never requires it.
		if #[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))] {
			bevy::tasks::IoTaskPool::get().spawn(fut)
		} else {
			bevy::tasks::IoTaskPool::get().spawn_local(fut)
		}
	}
}

/// Error returned when an async operation times out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutError;

impl core::fmt::Display for TimeoutError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "operation timed out")
	}
}

impl core::error::Error for TimeoutError {}

/// Await `fut`, or [`TimeoutError`] once `duration` passes. `fut` is polled
/// first, so an output ready as the time runs out still wins. no_std, its
/// timer [`time_ext::sleep`].
pub async fn timeout<F: Future>(
	duration: Duration,
	fut: F,
) -> Result<F::Output, TimeoutError> {
	futures_lite::future::or(async move { Ok(fut.await) }, async move {
		time_ext::sleep(duration).await;
		Err(TimeoutError)
	})
	.await
}

/// Shared multi-threaded tokio runtime, lazily initialized.
///
/// Several dependencies like `reqwest` and `russh` require a tokio
/// runtime. This provides a single cached runtime so we can bridge
/// their futures into beet's async-executor based runtime.
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub fn tokio() -> &'static tokio::runtime::Runtime {
	static TOKIO: std::sync::LazyLock<tokio::runtime::Runtime> =
		std::sync::LazyLock::new(|| {
			tokio::runtime::Builder::new_multi_thread()
				.enable_all()
				.build()
				.expect("failed to build tokio runtime")
		});
	&TOKIO
}

/// Spawn a future on the shared tokio runtime and await its completion.
///
/// Use this to bridge tokio-dependent code (reqwest, russh) into non-tokio
/// async contexts.
#[cfg(all(feature = "tokio", not(target_arch = "wasm32")))]
pub async fn on_tokio<F, T>(future: F) -> Result<T, BevyError>
where
	F: 'static + Send + Future<Output = Result<T, BevyError>>,
	T: 'static + Send,
{
	tokio()
		.spawn(future)
		.await
		.map_err(|err| bevyhow!("tokio task panicked: {err}"))?
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	async fn timeout_completes_before_timeout() {
		// generous timeout vs tiny work: stays green even when the wasm event loop
		// is starved under heavy parallel test load.
		async_ext::timeout(Duration::from_secs(5), async {
			time_ext::sleep(Duration::from_millis(10)).await;
			42
		})
		.await
		.unwrap()
		.xpect_eq(42);
	}

	/// A task moves between threads in a multithreaded build, so what it
	/// awaits does too, begun on one and finished on another.
	#[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))]
	#[crate::test]
	fn assume_send_crosses_threads() {
		let mut future = async_ext::assume_send(Box::pin(async {
			async_ext::yield_now().await;
			42
		}));
		async_ext::block_on(futures_lite::future::poll_once(&mut future))
			.xpect_none();
		std::thread::spawn(move || async_ext::block_on(future))
			.join()
			.unwrap()
			.xpect_eq(42);
	}

	/// What was said in the panic is what the error says.
	#[cfg(all(feature = "std", panic = "unwind"))]
	#[crate::test]
	async fn catch_panic_names_the_payload() {
		for said in [
			async_ext::catch_panic(async { panic!("as a str") }).await,
			async_ext::catch_panic(async { panic!("as a {}", "str") }).await,
		] {
			let said: Result<()> = said;
			said.unwrap_err()
				.to_string()
				.xpect_contains("panicked: as a str");
		}
	}

	/// The bounded join runs every future and keeps iteration order, while never
	/// exceeding `limit` in flight. Regression guard: an unbounded fan-out over a
	/// remote store starts thousands of requests at once, and every one past the
	/// connection pool fails its connect timeout.
	#[crate::test]
	async fn join_all_bounded_caps_in_flight() {
		use std::sync::Arc;
		use std::sync::atomic::AtomicUsize;
		use std::sync::atomic::Ordering;

		let in_flight = Arc::new(AtomicUsize::new(0));
		let peak = Arc::new(AtomicUsize::new(0));
		let total = 20;
		let futures = (0..total).map(|idx| {
			let in_flight = in_flight.clone();
			let peak = peak.clone();
			async move {
				let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
				peak.fetch_max(now, Ordering::SeqCst);
				// yield long enough that an unbounded join would overlap all of them
				for _ in 0..4 {
					async_ext::yield_now().await;
				}
				in_flight.fetch_sub(1, Ordering::SeqCst);
				idx
			}
		});
		async_ext::join_all_bounded(4, futures)
			.await
			.xpect_eq((0..total).collect::<Vec<_>>());
		peak.load(Ordering::SeqCst).xpect_eq(4);
	}

	/// The graceful join: the first failure surfaces without dropping the
	/// unfinished futures, so a second call drives them to completion and
	/// collects what they broke on too.
	#[crate::test]
	async fn join_all_until_err_resumes_the_survivors() {
		let (sender, receiver) = OnceValue::<()>::oneshot();
		let mut futures = [
			Some(Box::pin(async { bevybail!("first failed") })
				as LocalBoxedFuture<Result>),
			Some(Box::pin(async move {
				receiver.wait().await;
				bevybail!("second failed")
			})),
			Some(Box::pin(async { Ok(()) })),
		];
		async_ext::join_all_until_err(&mut futures)
			.await
			.unwrap()
			.to_string()
			.xpect_starts_with("first failed");
		// the survivor was left in place, so signalling it resumes rather than
		// resolving a dropped future
		sender.signal(());
		async_ext::join_all_until_err(&mut futures)
			.await
			.unwrap()
			.to_string()
			.xpect_starts_with("second failed");
		async_ext::join_all_until_err(&mut futures)
			.await
			.xpect_none();
	}

	/// The winner's output comes back with the loser still unfinished, so it
	/// can be polled on to completion.
	#[crate::test]
	async fn select_returns_the_loser() {
		let (sender, receiver) = OnceValue::<u32>::oneshot();
		let Either::Right((winner, loser)) =
			async_ext::select(Box::pin(receiver.wait()), Box::pin(async { 1 }))
				.await
		else {
			panic!("the ready future wins");
		};
		winner.xpect_eq(1);
		sender.signal(2);
		loser.await.xpect_eq(2);
	}

	/// A future that never finishes, so the timer is the only one ready: a
	/// finite sleep races the timer whenever the runner's thread is held past
	/// both, and `race` picks between ready futures at random.
	#[crate::test]
	async fn timeout_exceeds_timeout() {
		async_ext::timeout(
			Duration::from_millis(10),
			futures_lite::future::pending::<u32>(),
		)
		.await
		.unwrap_err()
		.xpect_eq(async_ext::TimeoutError);
	}
}
