//! [`EventLog`]: what a host tells the network, numbered once and kept three
//! days.
use crate::prelude::*;
use alloc::sync::Arc;
use alloc::sync::Weak;
use beet_core::prelude::*;
use std::sync::Mutex;

/// The events of every account of a host in the order it tells them,
/// `com.atproto.sync.subscribeRepos`, over the host's own partition.
///
/// **Each event is numbered once.** An account owes its events in order
/// ([`OwedEvent`]), and numbering them moves the mark its [`HostedListing`]
/// keeps in the same batch, so one owed twice, its host having stopped
/// before settling it, is passed over.
///
/// **A reader reads the log, never memory.** What it is sent is always a row,
/// so one that lost its connection carries on from the last number it saw,
/// and one that reads slowly holds nobody up.
#[derive(Clone)]
pub struct EventLog {
	rows: TableStore,
	/// Wakes each reader of this process as events are numbered.
	readers: Arc<Mutex<Vec<Weak<LogWaker>>>>,
}

impl core::fmt::Debug for EventLog {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("EventLog")
			.field("rows", &self.rows.describe())
			.finish_non_exhaustive()
	}
}

/// One reader's wake.
struct LogWaker(async_channel::Sender<()>);

impl EventLog {
	/// How long an event is kept for a reader that was away.
	pub const KEPT: Duration = Duration::from_hours(72);
	/// The events read at once.
	const PAGE: usize = 100;
	/// How long a reader waits for its wake before it looks regardless: an
	/// event may be numbered by another process.
	const POLL: Duration = Duration::from_secs(1);
	/// How often a reader told nothing is asked whether it is still there.
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	const PING: Duration = Duration::from_secs(30);

	/// The log of the host whose own partition is `rows`.
	pub fn new(rows: TableStore) -> Self {
		Self {
			rows,
			readers: default(),
		}
	}

	/// The host's own rows, which it is some of.
	pub fn rows(&self) -> &TableStore { &self.rows }

	/// Number `owed`, `did`'s events oldest first, passing over any numbered
	/// before, and list the account as they leave it.
	pub async fn number(
		&self,
		did: &Did,
		owed: &[OwedEvent],
		now: Timestamp,
	) -> Result {
		let numbered = ConflictRetry::default()
			.run(|| async {
				let listings = self.rows.table::<HostedListing>();
				let Some((mut listing, listed)) =
					listings.get_with_cid(did.as_str()).await?
				else {
					bevybail!("{did} is no account of this host");
				};
				let sequences = self.rows.table::<HostedSequence>();
				let sequence =
					sequences.get_with_cid(HostedSequence::KEY).await?;
				let (mut seq, precondition) = match sequence {
					Some((row, cid)) => (row.seq, Precondition::Matches(cid)),
					None => (0, Precondition::Absent),
				};
				let events = self.rows.table::<HostedEvent>();
				let mut writes = Vec::new();
				for owed in owed {
					if listing.numbered.is_some_and(|last| owed.id <= last) {
						continue;
					}
					seq += 1;
					listing.hear(&owed.event)?;
					listing.numbered = Some(owed.id);
					writes.push(events.put_write(
						HostedEvent {
							seq,
							time: now,
							event: owed.event.clone(),
						},
						Precondition::Absent,
					)?);
				}
				if writes.is_empty() {
					return Ok(false);
				}
				writes.push(
					sequences
						.put_write(HostedSequence { seq }, precondition)?,
				);
				writes.push(
					listings
						.put_write(listing, Precondition::Matches(listed))?,
				);
				self.rows.apply(writes).await?;
				Ok(true)
			})
			.await?;
		if numbered {
			self.wake();
		}
		OK
	}

	/// The last number given, zero for a host that has told nothing.
	pub async fn latest(&self) -> Result<u64> {
		self.rows
			.table::<HostedSequence>()
			.get(HostedSequence::KEY)
			.await?
			.map_or(0, |row| row.seq)
			.xok()
	}

	/// Up to a page of the events after number `seq`.
	pub async fn after(&self, seq: u64) -> Result<Vec<HostedEvent>> {
		self.rows
			.table::<HostedEvent>()
			.scan_first(
				Scan::default().after(HostedEvent::key_of(seq)),
				Self::PAGE,
			)
			.await
	}

	/// Forget the events numbered before `now` less [`KEPT`](Self::KEPT),
	/// answering how many.
	pub async fn trim(&self, now: Timestamp) -> Result<usize> {
		let before = now - Self::KEPT;
		let table = self.rows.table::<HostedEvent>();
		let mut trimmed = 0;
		loop {
			let writes = table
				.scan_first(Scan::default(), Self::PAGE)
				.await?
				.into_iter()
				.take_while(|event| event.time < before)
				.map(|event| table.remove_write(event.key(), Precondition::Any))
				.collect::<Vec<_>>();
			if writes.is_empty() {
				return Ok(trimmed);
			}
			trimmed += writes.len();
			self.rows.apply(writes).await?;
		}
	}

	/// Every message a reader at `cursor` is sent, from the live end where
	/// it names none, ended by an error one it cannot be served past.
	pub fn subscribe(&self, cursor: Option<u64>) -> EventReader {
		let (sender, wakes) = async_channel::bounded(1);
		let waker = Arc::new(LogWaker(sender));
		self.readers
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.push(Arc::downgrade(&waker));
		EventReader {
			log: self.clone(),
			position: ReaderPosition::Opening(cursor),
			wakes,
			_waker: waker,
		}
	}

	fn wake(&self) {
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

impl HostedListing {
	/// The account as `event` leaves it.
	fn hear(&mut self, event: &RepoEvent) -> Result {
		let body = event.body.clone().decode();
		match event.kind.as_str() {
			RepoEvent::COMMIT => {
				self.head = Some((
					Cid::parse(body["commit"]["$link"].as_str()?)?,
					Tid::parse(body["rev"].as_str()?)?,
				));
			}
			RepoEvent::SYNC => {
				let (commit, _) =
					RepoCar::read_blocks(body["blocks"].as_bytes()?)?;
				self.head = Some((commit, Tid::parse(body["rev"].as_str()?)?));
			}
			RepoEvent::ACCOUNT => {
				self.status = AccountStatus::of(
					body["active"].as_bool()?,
					body["status"].as_str().ok(),
				)?;
			}
			_ => {}
		}
		OK
	}
}

/// One reader of an [`EventLog`].
pub struct EventReader {
	log: EventLog,
	position: ReaderPosition,
	wakes: async_channel::Receiver<()>,
	_waker: Arc<LogWaker>,
}

#[derive(Debug, Clone, Copy)]
enum ReaderPosition {
	/// The cursor it asked from, unread.
	Opening(Option<u64>),
	/// The last number it was sent.
	After(u64),
	/// It was sent its last message.
	Ended,
}

impl EventReader {
	/// The next messages, waiting for one, or `None` once it can be sent
	/// none.
	pub async fn next(&mut self) -> Result<Option<Vec<Vec<u8>>>> {
		loop {
			let seq = match self.position {
				ReaderPosition::Ended => return Ok(None),
				ReaderPosition::After(seq) => seq,
				ReaderPosition::Opening(None) => {
					let latest = self.log.latest().await?;
					self.position = ReaderPosition::After(latest);
					latest
				}
				ReaderPosition::Opening(Some(cursor)) => {
					match self.open(cursor).await? {
						Some(message) => return Ok(Some(vec![message])),
						None => continue,
					}
				}
			};
			let events = self.log.after(seq).await?;
			let Some(last) = events.last() else {
				futures_lite::future::or(
					async {
						self.wakes.recv().await.ok();
					},
					time_ext::sleep(EventLog::POLL),
				)
				.await;
				continue;
			};
			let seq = last.seq;
			// nothing is told the network that a lost machine could forget
			self.log.rows.kept().await?;
			self.position = ReaderPosition::After(seq);
			return events
				.iter()
				.map(HostedEvent::frame)
				.collect::<Result<Vec<_>>>()?
				.xmap(Some)
				.xok();
		}
	}

	/// Send everything to the reader at the other end of `socket`, each
	/// message once it took the last, until either of them is done.
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	pub async fn serve(mut self, socket: crate::sockets::Socket) -> Result {
		use crate::sockets::Message;
		use futures_lite::StreamExt;
		/// What a turn of the loop came of.
		enum Turn {
			Messages(Option<Vec<Vec<u8>>>),
			Heard,
			Left,
			Quiet,
		}
		let (mut send, mut recv) = socket.split();
		loop {
			let turn = futures_lite::future::or(
				async { self.next().await?.xmap(Turn::Messages).xok() },
				futures_lite::future::or(
					// a reader says nothing but that it is still there
					async {
						match recv.next().await {
							Some(Ok(Message::Close(_)) | Err(_)) | None => {
								Turn::Left
							}
							Some(Ok(_)) => Turn::Heard,
						}
						.xok()
					},
					async {
						time_ext::sleep(EventLog::PING).await;
						Turn::Quiet.xok::<BevyError>()
					},
				),
			)
			.await?;
			let sent = match turn {
				Turn::Messages(Some(messages)) => {
					let mut sent = OK;
					for message in messages {
						sent = send.send(Message::Binary(message.into())).await;
						if sent.is_err() {
							break;
						}
					}
					sent
				}
				Turn::Quiet => send.send(Message::Ping(default())).await,
				Turn::Heard => OK,
				Turn::Messages(None) => {
					send.close(None).await.ok();
					return OK;
				}
				Turn::Left => return OK,
			};
			// one that hung up is no failure
			if let Err(err) = sent {
				debug!("a reader of the event log left: {err}");
				return OK;
			}
		}
	}

	/// Begin after `cursor`, answering what a reader is told of it: an error
	/// where it is ahead of the log, which this host never numbered, and a
	/// notice where events since are gone.
	async fn open(&mut self, cursor: u64) -> Result<Option<Vec<u8>>> {
		let latest = self.log.latest().await?;
		if cursor > latest {
			self.position = ReaderPosition::Ended;
			return RepoEvent::error_frame(
				"FutureCursor",
				"this host has numbered no such event",
			)?
			.xmap(Some)
			.xok();
		}
		self.position = ReaderPosition::After(cursor);
		// with every event forgotten the oldest is the next
		let oldest = self
			.log
			.after(0)
			.await?
			.first()
			.map_or(latest + 1, |event| event.seq);
		// a reader asking from the start is told nothing of what is gone
		if cursor > 0 && oldest > cursor + 1 {
			return RepoEvent::info_frame(
				"OutdatedCursor",
				"events since this cursor are no longer kept",
			)?
			.xmap(Some)
			.xok();
		}
		Ok(None)
	}
}
