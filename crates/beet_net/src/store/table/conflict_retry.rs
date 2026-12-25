//! [`ConflictRetry`]: the one retry policy of a table read-modify-write.
use crate::prelude::*;
use beet_core::prelude::*;

/// How a read-modify-write over a table retries a definite conflict: its
/// attempt reruns only when it failed with [`TableError::Conflict`], a
/// bounded number of times, sleeping a jittered backoff between attempts.
///
/// Any other error answers at once, so a write whose outcome is unknown (a
/// timeout, a dropped connection) is never replayed blindly: a conflict
/// proves the write did not land, a transport failure proves nothing. An
/// attempt may run more than once, so it must read what it modifies afresh
/// and keep its side effects to the store.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let table = Table::<TableItem<u32>>::new(InMemoryTableStore::new());
/// let item = TableItem::new(0);
/// let key = item.key();
/// table.push(item).await?;
/// ConflictRetry::default()
/// 	.run(|| async {
/// 		let (mut row, cid) = table.get_with_cid(key.clone()).await?.unwrap();
/// 		row.data += 1;
/// 		table.put_if(row, Precondition::Matches(cid)).await
/// 	})
/// 	.await?;
/// table.get(key).await?.unwrap().data.xpect_eq(1);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct ConflictRetry {
	backoff: Backoff,
}

impl Default for ConflictRetry {
	/// Eight attempts, from 5ms up to half a second apart.
	fn default() -> Self {
		Self::new(
			Backoff::default()
				.with_max_attempts(8)
				.with_min(Duration::from_millis(5))
				.with_max(Duration::from_millis(500)),
		)
	}
}

impl ConflictRetry {
	/// Retry on the schedule of `backoff`, its attempts the bound.
	pub fn new(backoff: Backoff) -> Self { Self { backoff } }

	/// The most attempts a run makes.
	pub fn attempts(&self) -> u32 { self.backoff.max_attempts() }

	/// Run `attempt` until it succeeds, fails with anything but a conflict,
	/// or conflicts on every attempt, which is an error naming the attempts
	/// and the last conflict.
	///
	/// `attempt` answers a future rather than being an `AsyncFnMut`, whose
	/// borrowed future a caller needing a `Send` future (an action) cannot
	/// name.
	pub async fn run<O, Fut: Future<Output = Result<O>>>(
		&self,
		mut attempt: impl FnMut() -> Fut,
	) -> Result<O> {
		#[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
		let mut backoff = self.backoff.stream();
		// a browser's timer never leaves its one thread, so a provider's
		// `Send` future may hold it
		#[cfg(target_arch = "wasm32")]
		let mut backoff = send_wrapper::SendWrapper::new(backoff);
		let mut last = None;
		while backoff.next().await.is_some() {
			match attempt().await {
				Ok(out) => return Ok(out),
				Err(err) if TableError::is_conflict(&err) => last = Some(err),
				Err(err) => return Err(err),
			}
		}
		bevybail!(
			"still conflicting after {} attempts, the last {}",
			self.attempts(),
			last.map_or_else(|| "never ran".to_string(), |err| err.to_string())
		)
	}
}
