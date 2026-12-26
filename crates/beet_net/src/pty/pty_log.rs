use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Everything a [`PtySession`] printed and each size it was given, numbered
/// in one order: a [`CursorLog`] over the newest of it.
#[derive(Clone, Deref, Component)]
pub struct PtyLog(CursorLog<PtyHistory>);

/// Reads a [`PtyLog`].
pub type PtyLogReader = LogReader<PtyHistory>;

/// The newest entries of a [`PtyLog`], held in memory up to a bound.
#[derive(Clone)]
pub struct PtyHistory {
	held: Arc<Mutex<HeldEntries>>,
	/// The most bytes held.
	bound: usize,
}

#[derive(Default)]
struct HeldEntries {
	entries: VecDeque<PtyEntry>,
	/// What the entries take together.
	bytes: usize,
	/// The last number given.
	latest: u64,
	/// Whether the session's end is told, after which nothing is.
	ended: bool,
}

/// One entry of a [`PtyLog`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtyEntry {
	/// Its number, one more than the last.
	pub seq: u64,
	/// What it tells.
	pub event: PtyEvent,
}

/// What happened on a [`PtySession`]'s terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PtyEvent {
	/// The program printed these bytes.
	Output(Bytes),
	/// The terminal was given this size, the first entry being the one it
	/// began with.
	Resized(PtySize),
	/// The session ended, always the last entry.
	Ended(PtyExit),
}

/// How a [`PtySession`]'s program ended.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub struct PtyExit {
	/// Its exit code, 128 and the signal's number where one killed it, `None`
	/// where it is not known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code: Option<i32>,
	/// Why its exit is not known, or was no doing of its own, ie its
	/// environment out of memory.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub failure: Option<SmolStr>,
}

impl PtyExit {
	/// The exit `answer` is.
	pub(super) fn of(answer: Result<i32>) -> Self {
		match answer {
			Ok(code) => Self {
				code: Some(code),
				failure: None,
			},
			Err(err) => Self {
				code: None,
				failure: Some(err.to_string().trim().into()),
			},
		}
	}
}

impl PtyLog {
	/// What is held where nothing says another bound, 1 MiB.
	pub const DEFAULT_BOUND: usize = 1024 * 1024;

	/// An empty log holding at most `bound` bytes.
	pub fn new(bound: usize) -> Self {
		Self(CursorLog::new(PtyHistory {
			held: default(),
			bound,
		}))
	}

	/// Number `event` next, letting go of the oldest past the bound. A log
	/// told its session's end takes nothing more.
	pub(super) fn push(&self, event: PtyEvent) {
		self.0.entries().push(event);
		self.0.wake();
	}
}

impl PtyEntry {
	/// What an entry takes beside its output.
	const OVERHEAD: usize = 64;

	fn bytes(&self) -> usize {
		Self::OVERHEAD
			+ match &self.event {
				PtyEvent::Output(bytes) => bytes.len(),
				_ => 0,
			}
	}
}

impl PtyHistory {
	/// The last number given.
	pub fn last_seq(&self) -> u64 { self.held().latest }

	/// The most bytes read at once.
	const PAGE: usize = 64 * 1024;

	fn held(&self) -> MutexGuard<'_, HeldEntries> {
		self.held.lock().unwrap_or_else(|err| err.into_inner())
	}

	fn push(&self, event: PtyEvent) {
		let mut held = self.held();
		if held.ended {
			return;
		}
		held.ended = matches!(event, PtyEvent::Ended(_));
		held.latest += 1;
		let entry = PtyEntry {
			seq: held.latest,
			event,
		};
		held.bytes += entry.bytes();
		held.entries.push_back(entry);
		// the newest is kept whatever it takes
		while held.bytes > self.bound && held.entries.len() > 1 {
			let oldest = held.entries.pop_front().map(|entry| entry.bytes());
			held.bytes -= oldest.unwrap_or_default();
		}
	}
}

impl LogEntries for PtyHistory {
	type Entry = PtyEntry;

	async fn latest(&self) -> Result<u64> { self.held().latest.xok() }

	fn latest_held(&self) -> Option<u64> { self.last_seq().xsome() }

	async fn oldest(&self) -> Result<Option<u64>> {
		self.held().entries.front().map(|entry| entry.seq).xok()
	}

	async fn after(&self, seq: u64) -> Result<Vec<PtyEntry>> {
		let held = self.held();
		// numbered with none passed over, so a number is a place
		let start = held
			.entries
			.front()
			.map_or(0, |oldest| (seq + 1).saturating_sub(oldest.seq));
		let mut bytes = 0;
		held.entries
			.iter()
			.skip(start as usize)
			.take_while(|entry| {
				let is_first = bytes == 0;
				bytes += entry.bytes();
				is_first || bytes <= Self::PAGE
			})
			.cloned()
			.collect::<Vec<_>>()
			.xok()
	}

	fn seq(entry: &PtyEntry) -> u64 { entry.seq }

	fn is_over(&self) -> bool { self.held().ended }
}
