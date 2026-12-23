use beet_core::prelude::*;
use std::collections::VecDeque;
use std::sync::Arc;

/// How fast a product lets itself be called, a zero being no such limit.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Pace {
	/// How many requests may be waiting on an answer together.
	pub at_once: u32,
	/// How many requests may start in any one second.
	pub per_second: u32,
	/// How many requests may start in any one minute.
	pub per_minute: u32,
}

impl Pace {
	/// No limit at all, what a constant leaves its other fields to.
	pub const UNLIMITED: Self = Self {
		at_once: 0,
		per_second: 0,
		per_minute: 0,
	};
}

/// A [`Pace`] every clone of one client keeps together.
#[derive(Clone)]
pub(super) struct PaceKeeper {
	pace: Pace,
	places: Arc<async_lock::Semaphore>,
	/// When each request of the last minute started, the oldest first.
	started: Arc<async_lock::Mutex<VecDeque<Instant>>>,
}

/// One request's turn, its place kept until it drops.
pub(super) struct PaceTurn {
	_place: Option<async_lock::SemaphoreGuardArc>,
}

impl PaceKeeper {
	const SECOND: Duration = Duration::from_secs(1);
	const MINUTE: Duration = Duration::from_secs(60);

	pub fn new(pace: Pace) -> Self {
		Self {
			pace,
			places: Arc::new(async_lock::Semaphore::new(pace.at_once as usize)),
			started: default(),
		}
	}

	/// Wait for a turn, answering how long is left where the
	/// allowance frees up only past `patience`.
	pub async fn turn(&self, patience: Duration) -> Result<PaceTurn, Duration> {
		let place = match self.pace.at_once {
			0 => None,
			_ => Some(self.places.acquire_arc().await),
		};
		let mut waited = Duration::ZERO;
		while let Some(wait) = self.start().await {
			waited += wait;
			if waited > patience {
				return Err(wait);
			}
			super::ApiClient::sleep(wait).await;
		}
		Ok(PaceTurn { _place: place })
	}

	/// Count a request as started now, else the wait until one may.
	async fn start(&self) -> Option<Duration> {
		let allowances = [
			(self.pace.per_second, Self::SECOND),
			(self.pace.per_minute, Self::MINUTE),
		];
		if allowances.iter().all(|(allowed, _)| *allowed == 0) {
			return None;
		}
		let mut started = self.started.lock().await;
		let now = Instant::now();
		while started
			.front()
			.is_some_and(|start| now.duration_since(*start) >= Self::MINUTE)
		{
			started.pop_front();
		}
		// the last that must leave each span before another may start
		let wait = allowances
			.into_iter()
			.filter(|(allowed, _)| *allowed != 0)
			.filter_map(|(allowed, span)| {
				let last = started.len().checked_sub(allowed as usize)?;
				span.checked_sub(now.duration_since(started[last]))
					.filter(|wait| !wait.is_zero())
			})
			.max();
		if wait.is_none() {
			started.push_back(now);
		}
		wait
	}
}
