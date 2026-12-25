//! [`RuntimeStanding`]: whether a runtime is the one keeping an account's
//! records, and the verbs moving them to another.
use super::record_feed::FeedHead;
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// What one runtime is to one account's records of a package.
///
/// An account has one runtime for a package at a time, each counted by its term
/// ([`ActiveRuntimeRecord`]). Moving to another is made of steps each of which
/// a device finds done or does, so any device finishes what another began:
///
/// ```mermaid
/// flowchart TD
/// 	open[The old one is open] -->|Close, naming the next| closed[It takes no more changes]
/// 	closed --> record[The next is written in the user's home]
/// 	record -->|Read from the old, Load in the new| loaded[The new one holds every part]
/// 	loaded -->|Open| open2[The new one is open]
/// ```
///
/// Where the old one cannot be reached its last copy is loaded instead
/// ([`SnapshotRecord`]), and the new one begins a new line of places
/// ([`RecordFeed`]), so the devices tell it what the copy lacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStanding {
	/// The term it keeps or kept them under, zero before any.
	pub term: u64,
	/// What it is.
	pub state: RuntimeState,
}

/// What a runtime is to an account's records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeState {
	/// It keeps none.
	Empty,
	/// They are arriving, and have come to this place.
	Loading {
		/// The place.
		place: u64,
		/// Whether they are all there.
		is_whole: bool,
	},
	/// It is the one keeping them.
	Open,
	/// It was, and takes no change.
	Closed {
		/// The records service of the one they were to go to, `None` where
		/// it only learned that another has them.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		next: Option<SmolStr>,
	},
}

/// What a device asks of a runtime about where its account's records are kept,
/// the body of its [`RecordsClient::MANAGE_RUNTIME`] call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeVerb {
	/// Say what it is to them.
	Standing,
	/// Take no more changes under `term`, the runtime `next` to keep them. One
	/// closed already answers the next it was given first.
	Close {
		/// The term.
		term: u64,
		/// The next one's records service.
		next: SmolStr,
	},
	/// Answer the part after this place.
	Read(u64),
	/// Take a part, to keep them under `term`.
	Load {
		/// The term.
		term: u64,
		/// The part.
		part: RuntimePart,
	},
	/// Merge in what an earlier runtime changed past the copy this one began
	/// from.
	Take {
		/// The term.
		term: u64,
		/// Each record as that one last had it.
		records: Vec<RuntimeRecord>,
	},
	/// Keep them under `term`.
	Open {
		/// The term.
		term: u64,
		/// Whether what was loaded is a copy older than what devices were
		/// told.
		is_copy: bool,
	},
}

/// What a runtime answers a [`RuntimeVerb`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeVerbReply {
	/// What it is to the records now.
	pub standing: RuntimeStanding,
	/// The bytes of records it keeps.
	pub bytes: u64,
	/// The part asked for.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub part: Option<RuntimePart>,
	/// What became of each record to take.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub outcomes: Vec<ChangeOutcome>,
}

/// A runtime asked under a term it does not keep the account's records for:
/// they are elsewhere or on their way.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error(
	"the runtime asked is not the one keeping this account's records now, \
	 having {standing}"
)]
pub struct RuntimeElsewhere {
	/// What it is to them.
	pub standing: RuntimeStanding,
}

impl RuntimeElsewhere {
	/// The refusal `err` is, `None` for any other error.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref() }
}

impl core::fmt::Display for RuntimeStanding {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match &self.state {
			RuntimeState::Empty => write!(f, "none of them"),
			RuntimeState::Loading { .. } => {
				write!(f, "only begun to take them, as runtime {}", self.term)
			}
			RuntimeState::Open => {
				write!(f, "kept them since as runtime {}", self.term)
			}
			RuntimeState::Closed { next: Some(next) } => write!(
				f,
				"kept them as runtime {} until they went to `{next}`",
				self.term
			),
			RuntimeState::Closed { next: None } => write!(
				f,
				"kept them as runtime {} until another took over",
				self.term
			),
		}
	}
}

impl RuntimeStanding {
	/// Whether the records are kept there, or may be.
	pub fn is_keeping(&self) -> bool {
		matches!(self.state, RuntimeState::Empty | RuntimeState::Open)
	}
}

impl FeedHead {
	/// What the partition is to its account's records.
	pub(super) fn standing(&self) -> RuntimeStanding {
		let (term, state) = match self.seq {
			0 => (0, RuntimeState::Empty),
			_ => (ActiveRuntimeRecord::FIRST, RuntimeState::Open),
		};
		self.standing
			.clone()
			.unwrap_or(RuntimeStanding { term, state })
	}
}

impl RuntimeRecords {
	/// What this partition is to its account's records.
	pub async fn standing(&self) -> Result<RuntimeStanding> {
		self.feed().head().await?.0.standing().xok()
	}

	/// ## Errors
	/// Errors with a [`RuntimeElsewhere`] where the account's records are not
	/// kept here.
	pub async fn assert_open(&self) -> Result {
		let standing = self.standing().await?;
		match standing.is_keeping() {
			true => OK,
			false => Err(RuntimeElsewhere { standing }.into()),
		}
	}

	/// Do `verb`.
	///
	/// ## Errors
	/// Errors where a step before it was not done, and where what is loaded
	/// is more than an account may keep here.
	pub async fn manage(&self, verb: RuntimeVerb) -> Result<RuntimeVerbReply> {
		let (mut part, mut outcomes) = (None, Vec::new());
		match verb {
			RuntimeVerb::Standing => {}
			RuntimeVerb::Close { term, next } => {
				self.close(term, next.xsome()).await?;
			}
			RuntimeVerb::Read(after) => {
				part = self.part(after).await?.xsome();
			}
			RuntimeVerb::Load { term, part } => {
				self.load(term, part).await?;
			}
			RuntimeVerb::Take { term, records } => {
				if let Some(standing) = self.admit(term).await? {
					return Err(RuntimeElsewhere { standing }.into());
				}
				outcomes = self.take_back(&records).await?;
			}
			RuntimeVerb::Open { term, is_copy } => {
				self.open(term, is_copy).await?;
			}
		}
		let (head, _) = self.feed().head().await?;
		RuntimeVerbReply {
			standing: head.standing(),
			bytes: head.bytes,
			part,
			outcomes,
		}
		.xok()
	}

	/// `None` where this partition keeps the records under `term`, else what
	/// it is to them: one hearing of a later term closes.
	pub(super) async fn admit(
		&self,
		term: u64,
	) -> Result<Option<RuntimeStanding>> {
		let standing = self.standing().await?;
		match standing.state {
			RuntimeState::Empty if term == ActiveRuntimeRecord::FIRST => {
				Ok(None)
			}
			RuntimeState::Open if term == standing.term => Ok(None),
			RuntimeState::Open if term > standing.term => {
				self.close(standing.term, None).await.map(Some)
			}
			_ => Ok(Some(standing)),
		}
	}

	/// Take no more changes where the records are kept here under `term`, for
	/// them to go to `next` where it is known. What waits to be woken waits
	/// for the next.
	pub async fn close(
		&self,
		term: u64,
		next: Option<SmolStr>,
	) -> Result<RuntimeStanding> {
		let wakes = self.feed().tables().table::<Wake>();
		self.change_head(|mut head, waiting| {
			let standing = head.standing();
			let is_kept = match standing.state {
				RuntimeState::Empty => term == ActiveRuntimeRecord::FIRST,
				RuntimeState::Open => term == standing.term,
				_ => false,
			};
			if !is_kept {
				return Ok(None);
			}
			head.wakes = waiting;
			head.standing = Some(RuntimeStanding {
				term,
				state: RuntimeState::Closed { next: next.clone() },
			});
			let gone = head
				.wakes
				.iter()
				.map(|wake| wakes.remove_write(wake.key(), Precondition::Any))
				.collect();
			(head, gone).xsome().xok()
		})
		.await
	}

	/// Take `part`, to keep the records under `term`: the first replaces
	/// whatever an earlier term left here. Answers how far they have come,
	/// which another device's loading may have taken further.
	///
	/// ## Errors
	/// Errors where the part before it is not here, and where it holds more
	/// than an account may keep.
	pub async fn load(
		&self,
		term: u64,
		part: RuntimePart,
	) -> Result<RuntimeStanding> {
		match self.load_part(term, &part).await {
			// another device took it further, or began again
			Err(err) if TableError::is_conflict(&err) => self.standing().await,
			loaded => loaded,
		}
	}

	async fn load_part(
		&self,
		term: u64,
		part: &RuntimePart,
	) -> Result<RuntimeStanding> {
		let heads = self.feed().tables().table::<FeedHead>();
		let mut held = self.feed().head().await?;
		let standing = held.0.standing();
		let place = match standing.state {
			RuntimeState::Loading { place, .. } if standing.term == term => {
				place
			}
			RuntimeState::Open if term == standing.term => {
				return standing.xok();
			}
			_ if term <= standing.term => bevybail!(
				"this runtime has {standing}, so takes these records only as a \
				 later one than {term}"
			),
			RuntimeState::Open => bevybail!(
				"this runtime has {standing}, and is to be closed before \
				 others are loaded"
			),
			_ => 0,
		};
		if part.after() == 0 && place == 0 {
			// begun, or begun again after one cut short
			let begun = FeedHead {
				standing: Some(RuntimeStanding {
					term,
					state: RuntimeState::Loading {
						place: 0,
						is_whole: false,
					},
				}),
				loads: held.0.loads + 1,
				..default()
			};
			heads.put_if(begun, held.1).await?;
			held = self.feed().head().await?;
			self.erase(&held).await?;
		} else if part.place() <= place {
			// one that came already, its answer never heard
			return standing.xok();
		} else if part.after() != place {
			bevybail!(
				"these records have come to place {place}, and the part loaded \
				 follows {}",
				part.after()
			);
		}
		// a record in two parts is counted twice until the last says how many
		// there are
		let limit = self.feed().limit();
		let (bytes, most) = match part.whole() {
			Some(whole) => (whole.head.bytes, limit),
			None => (held.0.bytes + part.bytes()?, limit.saturating_mul(2)),
		};
		if bytes > most {
			bevybail!(
				"these records take {bytes} bytes, and an account may keep \
				 {limit} here"
			);
		}
		self.land_part(part, &held).await?;
		let (head, precondition) = held;
		let standing = RuntimeStanding {
			term,
			state: RuntimeState::Loading {
				place: part.place(),
				is_whole: part.is_whole(),
			},
		};
		let (lines, wakes) = match part.whole() {
			Some(whole) => (whole.head.lines.clone(), whole.wakes.clone()),
			None => default(),
		};
		heads
			.put_if(
				FeedHead {
					seq: part.place(),
					bytes,
					lines,
					standing: Some(standing.clone()),
					wakes,
					loads: head.loads,
				},
				precondition,
			)
			.await?;
		standing.xok()
	}

	/// Keep the records under `term`: those loaded, none where none were, or
	/// those a move away left here, come back. `is_copy` where what was loaded
	/// may be older than what devices were told, which they are then asked for.
	///
	/// ## Errors
	/// Errors where only some of them are here.
	pub async fn open(
		&self,
		term: u64,
		is_copy: bool,
	) -> Result<RuntimeStanding> {
		let wakes = self.feed().tables().table::<Wake>();
		self.change_head(|mut head, _| {
			let standing = head.standing();
			match standing.state {
				RuntimeState::Loading { is_whole, .. }
					if !is_whole || term != standing.term =>
				{
					bevybail!("only some of these records are here")
				}
				RuntimeState::Open => return Ok(None),
				RuntimeState::Closed { .. } if term <= standing.term => {
					return Ok(None);
				}
				_ => {}
			}
			if is_copy {
				head.begin_line();
			}
			head.standing = Some(RuntimeStanding {
				term,
				state: RuntimeState::Open,
			});
			let woken = core::mem::take(&mut head.wakes)
				.into_iter()
				.map(|wake| wakes.put_write(wake, Precondition::Any))
				.collect::<Result<Vec<_>>>()?;
			(head, woken).xsome().xok()
		})
		.await
	}

	/// Keep what `change` makes of the head and what waits to be woken, and the
	/// writes beside it, `None` to leave it as it is.
	async fn change_head(
		&self,
		change: impl Send
		+ Sync
		+ Fn(
			FeedHead,
			Vec<Wake>,
		) -> Result<Option<(FeedHead, Vec<TableWrite>)>>,
	) -> Result<RuntimeStanding> {
		let tables = self.feed().tables();
		ConflictRetry::default()
			.run(|| async {
				let (held, precondition) = self.feed().head().await?;
				let standing = held.standing();
				let waiting =
					tables.table::<Wake>().scan_all(default()).await?;
				let Some((next, mut writes)) = change(held, waiting)? else {
					return standing.xok();
				};
				let standing = next.standing();
				writes.push(tables.table().put_write(next, precondition)?);
				tables.apply(writes).await?;
				standing.xok()
			})
			.await
	}

	/// Remove everything this partition holds but its `head`, stopping where
	/// that changes.
	async fn erase(
		&self,
		(head, precondition): &(FeedHead, Precondition),
	) -> Result {
		let tables = self.feed().tables();
		let heads = tables.table::<FeedHead>();
		for name in tables.tables().await? {
			if name == FeedHead::table_name() {
				continue;
			}
			loop {
				let page = tables
					.scan(name.as_str(), Scan::default().limit(Self::ERASED))
					.await?;
				if page.rows.is_empty() {
					break;
				}
				let mut writes = page
					.rows
					.iter()
					.map(|row| TableWrite::Remove {
						table: name.clone().into(),
						key: row.key().clone(),
						precondition: Precondition::Any,
					})
					.collect::<Vec<_>>();
				writes.push(
					heads.put_write(head.clone(), precondition.clone())?,
				);
				tables.apply(writes).await?;
			}
		}
		OK
	}

	/// How many rows are removed at once.
	const ERASED: usize = 90;
}
