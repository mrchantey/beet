use crate::prelude::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use bytes::Bytes;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Everything a [`PtySession`] printed and each size it was given, numbered
/// in one order: a [`CursorLog`] over the newest of it.
///
/// A reader that falls behind is dropped and holds nobody up. The session's
/// own terminal is no such reader: a program waits for it, as for any
/// terminal, and nothing is let go before it has read it
/// ([`take`](Self::take)).
#[derive(Clone, Deref, Component)]
pub struct PtyLog(CursorLog<PtyHistory>);

/// Reads a [`PtyLog`].
pub type PtyLogReader = LogReader<PtyHistory>;

/// The newest entries of a [`PtyLog`], held in memory up to a bound.
#[derive(Clone)]
pub struct PtyHistory {
	held: Arc<Mutex<HeldEntries>>,
	/// The most bytes held, passed only by what the session's own terminal has
	/// yet to take.
	bound: usize,
	/// Wakes the program's reader as that terminal takes what it had not.
	resume: (Sender<()>, Receiver<()>),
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
	/// The last entry the session's own terminal took, `None` where it has
	/// none.
	taken: Option<u64>,
	/// What the entries since take together.
	untaken_bytes: usize,
}

impl HeldEntries {
	/// The entries numbered after `seq`, oldest first.
	fn after(&self, seq: u64) -> impl Iterator<Item = &PtyEntry> {
		// numbered with none passed over, so a number is a place
		let start = self
			.entries
			.front()
			.map_or(0, |oldest| (seq + 1).saturating_sub(oldest.seq));
		self.entries
			.range((start as usize).min(self.entries.len())..)
	}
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
			Err(err) => Self::failed(&err),
		}
	}

	/// The end of a program whose exit `error` kept from being known, told
	/// without where it was raised, as whoever is at its terminal reads it.
	pub fn failed(error: &BevyError) -> Self {
		Self {
			code: None,
			failure: Some(
				BevyhowError::unlocated(&error.to_string()).trim().into(),
			),
		}
	}
}

impl PtyLog {
	/// What is held where nothing says another bound, 1 MiB.
	pub const DEFAULT_BOUND: usize = 1024 * 1024;
	/// The least bound worth declaring, 64 KiB: several of the largest
	/// entries a program's output makes, where one holding less may keep
	/// nothing but its newest.
	pub const MIN_BOUND: usize = 64 * 1024;

	/// An empty log holding at most `bound` bytes, or its newest entry and all
	/// the session's own terminal has yet to take where those are more.
	pub fn new(bound: usize) -> Self {
		Self(CursorLog::new(PtyHistory {
			held: default(),
			bound,
			resume: async_channel::bounded(1),
		}))
	}

	/// What was told since this was last asked, for the one terminal that is
	/// the session's own, ie an emulator answering its program. From the first
	/// call on, a program printing faster than its terminal reads is paused.
	pub fn take(&self) -> Vec<PtyEntry> { self.0.entries().take() }

	/// The number of the last entry the session's own terminal took, zero where
	/// it took none.
	pub fn taken(&self) -> u64 {
		self.0.entries().held().taken.unwrap_or_default()
	}

	/// Take `entries` of another process's log of this session, each keeping
	/// its number, one this holds already passed over. Where some between are
	/// missing, what this held before them is let go, so a reader of it is told
	/// of the gap as of any other.
	pub fn mirror(&self, entries: impl IntoIterator<Item = PtyEntry>) {
		self.0.entries().mirror(entries);
		self.0.wake();
	}

	/// Count every entry up to `seq` as taken by the session's own terminal,
	/// which holds what they left it by other means. The next entry follows
	/// `seq` where this had yet to reach it.
	pub fn take_through(&self, seq: u64) {
		self.0.entries().take_through(seq);
		self.0.wake();
	}

	/// Resolves once the session's own terminal, where it has one, has read
	/// enough for the program to print more.
	pub async fn paced(&self) {
		while self.0.entries().outpaces_terminal() {
			self.0.entries().resume.1.recv().await.ok();
		}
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

	/// The most bytes this keeps.
	pub fn bound(&self) -> usize { self.bound }

	/// The most bytes read at once.
	const PAGE: usize = 64 * 1024;

	fn held(&self) -> MutexGuard<'_, HeldEntries> {
		self.held.lock().unwrap_or_else(|err| err.into_inner())
	}

	fn take(&self) -> Vec<PtyEntry> {
		let mut held = self.held();
		let last = held.taken.unwrap_or_default();
		held.taken = Some(last.max(held.latest));
		held.untaken_bytes = 0;
		// a full channel has a wake waiting already
		self.resume.0.try_send(()).ok();
		held.after(last).cloned().collect()
	}

	fn take_through(&self, seq: u64) {
		let mut held = self.held();
		held.taken = Some(seq);
		if held.latest < seq {
			held.entries.clear();
			held.bytes = 0;
			held.latest = seq;
		}
		held.untaken_bytes = held.after(seq).map(PtyEntry::bytes).sum();
		self.resume.0.try_send(()).ok();
	}

	/// What the session's own terminal has yet to read.
	#[cfg(test)]
	pub(super) fn untaken_bytes(&self) -> usize { self.held().untaken_bytes }

	/// Whether the session's own terminal has half the bound to read yet.
	pub(super) fn outpaces_terminal(&self) -> bool {
		self.held().untaken_bytes > self.bound / 2
	}

	fn push(&self, event: PtyEvent) {
		let mut held = self.held();
		let seq = held.latest + 1;
		self.hold(&mut held, PtyEntry { seq, event });
	}

	fn mirror(&self, entries: impl IntoIterator<Item = PtyEntry>) {
		let mut held = self.held();
		for entry in entries {
			if entry.seq <= held.latest {
				continue;
			}
			if entry.seq > held.latest + 1 {
				held.entries.clear();
				held.bytes = 0;
			}
			self.hold(&mut held, entry);
		}
	}

	/// Holds the next entry, nothing following a session's end.
	fn hold(&self, held: &mut HeldEntries, entry: PtyEntry) {
		if held.ended {
			return;
		}
		held.ended = matches!(entry.event, PtyEvent::Ended(_));
		held.latest = entry.seq;
		held.bytes += entry.bytes();
		if held.taken.is_some_and(|taken| entry.seq > taken) {
			held.untaken_bytes += entry.bytes();
		}
		held.entries.push_back(entry);
		// the newest is kept whatever it takes, and what the session's own
		// terminal has yet to read
		while held.bytes > self.bound
			&& held.entries.len() > 1
			&& held.entries.front().is_some_and(|oldest| {
				held.taken.is_none_or(|taken| oldest.seq <= taken)
			}) {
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
		let mut bytes = 0;
		self.held()
			.after(seq)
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

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn tells_a_failure_without_its_source() {
		PtyExit::of(Err(bevyhow!("killed at its memory ceiling"))).xpect_eq(
			PtyExit {
				code: None,
				failure: Some("killed at its memory ceiling".into()),
			},
		);
	}
}
