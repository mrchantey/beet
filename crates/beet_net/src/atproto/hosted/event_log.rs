//! [`EventLog`]: what a host tells the network, numbered once and kept three
//! days.
use crate::prelude::*;
use beet_core::prelude::*;

/// The events of every account of a host in the order it tells them,
/// `com.atproto.sync.subscribeRepos`, over the host's own partition.
///
/// **Each event is numbered once.** An account owes its events in order
/// ([`OwedEvent`]), and numbering them moves the mark its [`HostedListing`]
/// keeps in the same batch, so one owed twice, its host having stopped
/// before settling it, is passed over.
///
/// **A reader reads the log, never memory**, as a [`CursorLog`] is read, its
/// entries the host's rows.
#[derive(Clone)]
pub struct EventLog {
	log: CursorLog<HostedEvents>,
}

/// The events of an [`EventLog`], a row each.
#[derive(Clone)]
struct HostedEvents {
	rows: TableStore,
}

impl core::fmt::Debug for EventLog {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("EventLog")
			.field("rows", &self.rows().describe())
			.finish_non_exhaustive()
	}
}

impl HostedEvents {
	/// The events read at once.
	const PAGE: usize = 100;
}

impl LogEntries for HostedEvents {
	type Entry = HostedEvent;

	/// An event may be numbered by another process.
	const POLL: Option<Duration> = Some(Duration::from_secs(1));

	async fn latest(&self) -> Result<u64> {
		self.rows
			.table::<HostedSequence>()
			.get(HostedSequence::KEY)
			.await?
			.map_or(0, |row| row.seq)
			.xok()
	}

	async fn oldest(&self) -> Result<Option<u64>> {
		self.rows
			.table::<HostedEvent>()
			.scan_first(Scan::default(), 1)
			.await?
			.first()
			.map(Self::seq)
			.xok()
	}

	async fn after(&self, seq: u64) -> Result<Vec<HostedEvent>> {
		let events = self
			.rows
			.table::<HostedEvent>()
			.scan_first(
				Scan::default().after(HostedEvent::key_of(seq)),
				Self::PAGE,
			)
			.await?;
		if !events.is_empty() {
			// nothing is told the network that a lost machine could forget
			self.rows.kept().await?;
		}
		events.xok()
	}

	fn seq(event: &HostedEvent) -> u64 { event.seq }
}

impl EventLog {
	/// How long an event is kept for a reader that was away.
	pub const KEPT: Duration = Duration::from_hours(72);
	/// How often a reader told nothing is asked whether it is still there.
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	const PING: Duration = Duration::from_secs(30);

	/// The log of the host whose own partition is `rows`.
	pub fn new(rows: TableStore) -> Self {
		Self {
			log: CursorLog::new(HostedEvents { rows }),
		}
	}

	/// The host's own rows, which it is some of.
	pub fn rows(&self) -> &TableStore { &self.log.entries().rows }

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
				let listings = self.rows().table::<HostedListing>();
				let Some((mut listing, listed)) =
					listings.get_with_cid(did.as_str()).await?
				else {
					bevybail!("{did} is no account of this host");
				};
				let sequences = self.rows().table::<HostedSequence>();
				let sequence =
					sequences.get_with_cid(HostedSequence::KEY).await?;
				let (mut seq, precondition) = match sequence {
					Some((row, cid)) => (row.seq, Precondition::Matches(cid)),
					None => (0, Precondition::Absent),
				};
				let events = self.rows().table::<HostedEvent>();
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
				self.rows().apply(writes).await?;
				Ok(true)
			})
			.await?;
		if numbered {
			self.log.wake();
		}
		OK
	}

	/// The last number given, zero for a host that has told nothing.
	pub async fn latest(&self) -> Result<u64> {
		self.log.entries().latest().await
	}

	/// Up to a page of the events after number `seq`.
	pub async fn after(&self, seq: u64) -> Result<Vec<HostedEvent>> {
		self.log.entries().after(seq).await
	}

	/// Forget the events numbered before `now` less [`KEPT`](Self::KEPT),
	/// answering how many.
	pub async fn trim(&self, now: Timestamp) -> Result<usize> {
		let before = now - Self::KEPT;
		let table = self.rows().table::<HostedEvent>();
		let mut trimmed = 0;
		loop {
			let writes = table
				.scan_first(Scan::default(), HostedEvents::PAGE)
				.await?
				.into_iter()
				.take_while(|event| event.time < before)
				.map(|event| table.remove_write(event.key(), Precondition::Any))
				.collect::<Vec<_>>();
			if writes.is_empty() {
				return Ok(trimmed);
			}
			trimmed += writes.len();
			self.rows().apply(writes).await?;
		}
	}

	/// Every message a reader at `cursor` is sent, from the live end where
	/// it names none, ended by an error one it cannot be served past.
	pub fn subscribe(&self, cursor: Option<u64>) -> EventReader {
		EventReader(self.log.subscribe(cursor))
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
pub struct EventReader(LogReader<HostedEvents>);

impl EventReader {
	/// The next messages, waiting for one, or `None` once it can be sent
	/// none.
	pub async fn next(&mut self) -> Result<Option<Vec<Vec<u8>>>> {
		let Some(read) = self.0.next().await? else {
			return Ok(None);
		};
		match read {
			LogRead::Entries(events) => events
				.iter()
				.map(HostedEvent::frame)
				.collect::<Result<Vec<_>>>()?,
			LogRead::Outdated { .. } => vec![RepoEvent::info_frame(
				"OutdatedCursor",
				"events since this cursor are no longer kept",
			)?],
			LogRead::Ahead { .. } => vec![RepoEvent::error_frame(
				"FutureCursor",
				"this host has numbered no such event",
			)?],
			LogRead::TooSlow { .. } => vec![RepoEvent::error_frame(
				"ConsumerTooSlow",
				"the next event for this reader is no longer kept",
			)?],
		}
		.xmap(Some)
		.xok()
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
}
