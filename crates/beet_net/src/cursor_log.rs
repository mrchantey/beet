//! [`CursorLog`]: entries numbered once in one order, read from a cursor by
//! readers that come and go.
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Weak;

/// Entries numbered once, in the order they were told, and read from a
/// cursor, whatever holds them ([`LogEntries`]): a table's rows, or a bounded
/// piece of memory.
///
/// **A reader reads the log, never what it was handed.** It is woken as an
/// entry is numbered and reads what the log holds, so one that lost its
/// connection carries on from the last number it saw with nothing told twice
/// or passed over, and one that reads slowly holds nobody up.
///
/// **A log forgets, and says so.** A reader is told where its cursor is
/// older than what is kept, or was never numbered ([`LogRead`]).
///
/// ```mermaid
/// flowchart TD
///     writer["whoever numbers an entry"] --> entries["LogEntries, what holds them"]
///     writer --> wake["CursorLog::wake"]
///     wake --> reader["LogReader, at its own cursor"]
///     entries --> reader
/// ```
#[derive(Clone)]
pub struct CursorLog<E> {
	entries: E,
	/// Wakes each reader of this process as entries are numbered.
	readers: Arc<Mutex<Vec<Weak<LogWaker>>>>,
}

/// What holds a [`CursorLog`]'s entries, each numbered from one with none
/// passed over.
pub trait LogEntries: 'static + Send + Sync + Clone {
	/// One entry, holding its number.
	type Entry: 'static + Send;

	/// How long a reader waits for its wake before it looks regardless,
	/// `None` where nothing numbers an entry but what wakes it.
	const POLL: Option<Duration> = None;

	/// The last number given, zero where there is none.
	fn latest(&self) -> impl MaybeSend + Future<Output = Result<u64>>;

	/// [`latest`](Self::latest) where it is known without a read, so a reader
	/// opened at the live end misses nothing numbered before it first reads.
	fn latest_held(&self) -> Option<u64> { None }

	/// The number of the oldest entry kept, `None` where none is.
	fn oldest(&self) -> impl MaybeSend + Future<Output = Result<Option<u64>>>;

	/// Some of the entries after number `seq` in order, as many as are read
	/// at once, none where there are none.
	fn after(
		&self,
		seq: u64,
	) -> impl MaybeSend + Future<Output = Result<Vec<Self::Entry>>>;

	/// The number of `entry`.
	fn seq(entry: &Self::Entry) -> u64;

	/// Whether nothing will be numbered any more, so a reader given all there
	/// is is done.
	fn is_over(&self) -> bool { false }
}

/// One reader's wake.
struct LogWaker(async_channel::Sender<()>);

impl<E: LogEntries> CursorLog<E> {
	/// A log over `entries`.
	pub fn new(entries: E) -> Self {
		Self {
			entries,
			readers: default(),
		}
	}

	/// What holds the entries.
	pub fn entries(&self) -> &E { &self.entries }

	/// A reader of every entry after `cursor`, the last number it was given,
	/// from the live end where it names none, and from the oldest kept where
	/// it is zero, told nothing of what is gone.
	///
	/// The live end is where it is now, or as the reader first reads where
	/// only a read tells it ([`LogEntries::latest_held`]).
	pub fn subscribe(&self, cursor: Option<u64>) -> LogReader<E> {
		let (sender, wakes) = async_channel::bounded(1);
		let waker = Arc::new(LogWaker(sender));
		self.readers
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.push(Arc::downgrade(&waker));
		LogReader {
			log: self.clone(),
			position: ReaderPosition::Opening(
				cursor.or_else(|| self.entries.latest_held()),
			),
			wakes,
			_waker: waker,
		}
	}

	/// Tell every reader of this process that an entry was numbered.
	pub fn wake(&self) {
		self.readers
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.retain(|reader| match reader.upgrade() {
				Some(reader) => {
					// a full channel has a wake waiting already
					reader.0.try_send(()).ok();
					true
				}
				None => false,
			});
	}
}

/// One reader of a [`CursorLog`], dropped to leave it.
pub struct LogReader<E> {
	log: CursorLog<E>,
	position: ReaderPosition,
	wakes: async_channel::Receiver<()>,
	_waker: Arc<LogWaker>,
}

/// What a [`LogReader`] is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogRead<Entry> {
	/// The next entries, never none.
	Entries(Vec<Entry>),
	/// The cursor it opened at is older than what is kept: what follows
	/// begins at `oldest`.
	Outdated {
		/// The oldest number kept, or the next to be given where none is.
		oldest: u64,
	},
	/// The cursor it opened at was never numbered. Its last.
	Ahead {
		/// The last number given.
		latest: u64,
	},
	/// It read too slowly, what it was to be given next being kept no
	/// longer. Its last: a reader carries on by opening again.
	TooSlow {
		/// The oldest number kept.
		oldest: u64,
	},
}

#[derive(Debug, Clone, Copy)]
enum ReaderPosition {
	/// The cursor it asked from, unread.
	Opening(Option<u64>),
	/// The last number it was given.
	After(u64),
	/// It was given its last.
	Ended,
}

impl<E: LogEntries> LogReader<E> {
	/// What comes next, waiting for it, or `None` once nothing can.
	pub async fn next(&mut self) -> Result<Option<LogRead<E::Entry>>> {
		loop {
			let seq = match self.position {
				ReaderPosition::Ended => return Ok(None),
				ReaderPosition::After(seq) => seq,
				ReaderPosition::Opening(cursor) => {
					match self.open(cursor).await? {
						Some(told) => return Ok(Some(told)),
						None => continue,
					}
				}
			};
			// asked before the read, which then holds all there will be
			let is_over = self.log.entries.is_over();
			let entries = self.log.entries.after(seq).await?;
			let (Some(first), Some(last)) = (entries.first(), entries.last())
			else {
				match is_over {
					true => self.position = ReaderPosition::Ended,
					false => self.wait().await,
				}
				continue;
			};
			if E::seq(first) > seq + 1 {
				let oldest = self.oldest().await?;
				if oldest > seq + 1 {
					self.position = ReaderPosition::Ended;
					return Ok(Some(LogRead::TooSlow { oldest }));
				}
			}
			self.position = ReaderPosition::After(E::seq(last));
			return Ok(Some(LogRead::Entries(entries)));
		}
	}

	/// Resolves once there may be more to read.
	async fn wait(&self) {
		let woken = async {
			self.wakes.recv().await.ok();
		};
		match E::POLL {
			Some(poll) => {
				futures_lite::future::or(woken, time_ext::sleep(poll)).await
			}
			None => woken.await,
		}
	}

	/// The oldest number kept, the next to be given where none is.
	async fn oldest(&self) -> Result<u64> {
		match self.log.entries.oldest().await? {
			Some(oldest) => oldest,
			None => self.log.entries.latest().await? + 1,
		}
		.xok()
	}

	/// Begin after `cursor`, answering what the reader is told of it.
	async fn open(
		&mut self,
		cursor: Option<u64>,
	) -> Result<Option<LogRead<E::Entry>>> {
		let latest = self.log.entries.latest().await?;
		let cursor = cursor.unwrap_or(latest);
		if cursor > latest {
			self.position = ReaderPosition::Ended;
			return Ok(Some(LogRead::Ahead { latest }));
		}
		let oldest = self.oldest().await?;
		// what is gone already is no gap to be told of again
		self.position = ReaderPosition::After(cursor.max(oldest - 1));
		(cursor > 0 && oldest > cursor + 1)
			.then_some(LogRead::Outdated { oldest })
			.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::collections::VecDeque;

	/// Numbers in memory, the newest `kept` of them.
	#[derive(Clone)]
	struct Numbers {
		kept: usize,
		held: Arc<Mutex<(u64, VecDeque<u64>)>>,
	}

	impl Numbers {
		fn log(kept: usize) -> CursorLog<Self> {
			CursorLog::new(Self {
				kept,
				held: default(),
			})
		}
	}

	impl CursorLog<Numbers> {
		fn push(&self, count: usize) {
			for _ in 0..count {
				let mut held = self.entries.held.lock().unwrap();
				held.0 += 1;
				let seq = held.0;
				held.1.push_back(seq);
				if held.1.len() > self.entries.kept {
					held.1.pop_front();
				}
			}
			self.wake();
		}
	}

	impl LogEntries for Numbers {
		type Entry = u64;
		async fn latest(&self) -> Result<u64> {
			self.held.lock().unwrap().0.xok()
		}
		fn latest_held(&self) -> Option<u64> {
			self.held.lock().unwrap().0.xsome()
		}
		async fn oldest(&self) -> Result<Option<u64>> {
			self.held.lock().unwrap().1.front().copied().xok()
		}
		async fn after(&self, seq: u64) -> Result<Vec<u64>> {
			self.held
				.lock()
				.unwrap()
				.1
				.iter()
				.copied()
				.filter(|held| *held > seq)
				.take(2)
				.collect::<Vec<_>>()
				.xok()
		}
		fn seq(entry: &u64) -> u64 { *entry }
		fn is_over(&self) -> bool { self.held.lock().unwrap().0 == 9 }
	}

	async fn next(reader: &mut LogReader<Numbers>) -> Option<LogRead<u64>> {
		async_ext::timeout(Duration::from_secs(5), reader.next())
			.await
			.unwrap()
			.unwrap()
	}

	/// A reader passes from what was kept to what comes, each once, and is
	/// done once nothing more will, as one opened after is.
	#[beet_core::test]
	async fn passes_from_replay_to_live() {
		let log = Numbers::log(10);
		log.push(3);
		let mut reader = log.subscribe(Some(0));
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::Entries(vec![1, 2])));
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::Entries(vec![3])));
		let mut live = log.subscribe(None);
		// nothing yet, so each waits for its wake
		let (heard, watched, _) =
			async_ext::join3(next(&mut reader), next(&mut live), async {
				log.push(1)
			})
			.await;
		heard.xpect_eq(Some(LogRead::Entries(vec![4])));
		watched.xpect_eq(Some(LogRead::Entries(vec![4])));
		log.push(5);
		let mut reader = log.subscribe(Some(7));
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::Entries(vec![8, 9])));
		next(&mut reader).await.xpect_none();
		next(&mut log.subscribe(None)).await.xpect_none();
	}

	/// REGRESSION: a reader of the live end was given nothing numbered
	/// between its opening and its first read, and waited for the next.
	#[beet_core::test]
	async fn reads_from_where_it_opened() {
		let log = Numbers::log(10);
		log.push(3);
		let mut live = log.subscribe(None);
		log.push(1);
		next(&mut live)
			.await
			.xpect_eq(Some(LogRead::Entries(vec![4])));
	}

	/// A cursor nothing follows any more is told so and carries on from
	/// what is kept, as one asking from the start does untold; a cursor
	/// ahead of the log is refused.
	#[beet_core::test]
	async fn tells_an_outdated_cursor() {
		let log = Numbers::log(2);
		log.push(6);
		let mut reader = log.subscribe(Some(1));
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::Outdated { oldest: 5 }));
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::Entries(vec![5, 6])));
		next(&mut log.subscribe(Some(0)))
			.await
			.xpect_eq(Some(LogRead::Entries(vec![5, 6])));
		// the one before the oldest missed nothing
		next(&mut log.subscribe(Some(4)))
			.await
			.xpect_eq(Some(LogRead::Entries(vec![5, 6])));
		let mut ahead = log.subscribe(Some(7));
		next(&mut ahead)
			.await
			.xpect_eq(Some(LogRead::Ahead { latest: 6 }));
		next(&mut ahead).await.xpect_none();
	}

	/// A reader passed by while it read is told so and let go, and nothing
	/// waited on it.
	#[beet_core::test]
	async fn lets_a_slow_reader_go() {
		let log = Numbers::log(2);
		log.push(1);
		let mut reader = log.subscribe(Some(0));
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::Entries(vec![1])));
		log.push(4);
		next(&mut reader)
			.await
			.xpect_eq(Some(LogRead::TooSlow { oldest: 4 }));
		next(&mut reader).await.xpect_none();
	}
}
