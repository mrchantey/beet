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
/// 	open[The old one is open] -->|the next is named in the user's space| named[A move was asked for]
/// 	named -->|Close| closed[The old one takes no more changes]
/// 	closed --> record[The space says the next one keeps them]
/// 	record -->|Read from the old, Load in the next| loaded[The next holds every part]
/// 	loaded -->|Open| open2[The next is open]
/// ```
///
/// Only what the space names is followed, never a runtime's word for where the
/// records went. Where the old one cannot be reached its last copy is loaded
/// instead ([`SnapshotRecord`]), and the new one begins a new line of places
/// ([`FeedLines`]), so the devices tell it what the copy lacks.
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
	/// They are arriving.
	Loading {
		/// What they come from, ie the copy or the runtime read.
		source: SmolStr,
		/// How many parts of it have come.
		parts: u32,
		/// The place those come to.
		place: u64,
		/// Whether they are everything there was at one moment.
		is_whole: bool,
	},
	/// It is the one keeping them.
	Open,
	/// It takes no change under its term.
	Closed {
		/// Whether it holds them all as they were when it last kept them, so
		/// another takes them from here, or it does again under a later term.
		is_whole: bool,
	},
}

/// What a device asks of a runtime about where its account's records are kept,
/// the body of its [`RecordsClient::MANAGE_RUNTIME`] call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeVerb {
	/// Say what it is to them.
	Standing,
	/// Take no more changes under this term.
	Close(u64),
	/// Never keep them under this term where it does not yet, whatever of them
	/// has come.
	Forgo(u64),
	/// Answer the part after this place.
	Read(u64),
	/// Take a part, to keep them under `term`.
	Load {
		/// The term.
		term: u64,
		/// What the parts come from.
		source: SmolStr,
		/// Which part of it this is, from zero.
		index: u32,
		/// The part.
		part: RuntimePart,
	},
	/// Merge in what an earlier runtime changed past the copy this one began
	/// from.
	Take {
		/// The term.
		term: u64,
		/// The lines the records came through.
		lines: FeedLines,
		/// Each record as that one last had it.
		records: Vec<RuntimeRecord>,
	},
	/// Forget them all and never take one of them again, whatever this is to
	/// them ([`RuntimeRecords::erase`]).
	Erase,
	/// Say or change what it may do for the account while its devices are off,
	/// which its package's site answers and never the records.
	Background(BackgroundAsk),
	/// Say or change whether it keeps records for the account at all, which
	/// its package's site answers and never the records.
	Host(HostAsk),
	/// Keep them under `term`.
	Open {
		/// The term.
		term: u64,
		/// Whether what was loaded may be older than what devices were told.
		is_copy: bool,
		/// Whether what has come of them is all there will be, what they came
		/// from being gone.
		#[serde(default, skip_serializing_if = "core::ops::Not::not")]
		is_partial: bool,
	},
}

/// What an account asks of what a runtime does for it while its devices are
/// off ([`Background`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundAsk {
	/// What it would do, and whether the account lets it.
	Standing,
	/// Let it: where the person consents, going back to the page `back` of
	/// its site, or to one saying they are done.
	Begin {
		/// The page's path.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		back: Option<SmolStr>,
	},
	/// Do nothing more, and drop everything it did that by.
	Stop,
	/// Answer what a vendor posts for whatever `token` acts for there, kept
	/// sealed for as long as it does.
	Connect {
		/// The vendor, as its callback's gate names it.
		vendor: SmolStr,
		/// The account's token for it.
		token: VendorToken,
	},
	/// Answer nothing more of a vendor's, and drop its token.
	Disconnect {
		/// The vendor.
		vendor: SmolStr,
	},
}

/// An account's token for a vendor on its way to the runtime that will act by
/// it, shown to nobody.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VendorToken(SmolStr);

impl core::fmt::Debug for VendorToken {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str("VendorToken(<redacted>)")
	}
}

impl VendorToken {
	/// The token `text` is.
	pub fn new(text: impl Into<SmolStr>) -> Self { Self(text.into()) }

	/// The token itself.
	pub fn secret(&self) -> SecretValue { SecretValue::new(self.0.clone()) }
}

/// What a runtime does for an account while its devices are off.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundStanding {
	/// What it would do, in its package's words, `None` where it does nothing.
	pub reason: Option<SmolStr>,
	/// What the account agreed to, `None` where it did not.
	pub agreed: Option<BackgroundAgreed>,
	/// Each vendor it answers for the account.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub vendors: Vec<SmolStr>,
	/// Where the person consents, where that was asked for.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub consent: Option<String>,
}

/// What an account agreed to a runtime doing while its devices are off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundAgreed {
	/// What it was shown.
	pub reason: SmolStr,
	/// When it agreed.
	pub since: Timestamp,
	/// Whether its PDS is to be asked again, the account having gone to
	/// another or what stands there being unknown.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_unconfirmed: bool,
}

/// What a runtime answers a [`RuntimeVerb`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeVerbReply {
	/// What it is to the records now.
	pub standing: RuntimeStanding,
	/// The bytes of records it keeps.
	pub bytes: u64,
	/// The most it would.
	pub limit: u64,
	/// The place of the last change there.
	pub place: u64,
	/// The lines its places are of.
	#[serde(default)]
	pub lines: FeedLines,
	/// The lines of the records the account erased.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub erased: Vec<Tid>,
	/// The part asked for.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub part: Option<RuntimePart>,
	/// What became of each record to take.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub outcomes: Vec<ChangeOutcome>,
	/// What it does while the account's devices are off, where that was asked.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub background: Option<BackgroundStanding>,
	/// Whether it keeps records for the account and on what terms, `None` for
	/// one keeping them for anybody.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub host: Option<HostStanding>,
}

impl RuntimeVerb {
	/// Whether it brings the runtime anything new to keep or to do, which one
	/// keeping nothing for the account does not take. Reading, leaving and
	/// erasing are never held back.
	pub fn is_new(&self) -> bool {
		match self {
			Self::Standing
			| Self::Close(_)
			| Self::Forgo(_)
			| Self::Read(_)
			| Self::Erase
			| Self::Host(_) => false,
			Self::Background(ask) => matches!(
				ask,
				BackgroundAsk::Begin { .. } | BackgroundAsk::Connect { .. }
			),
			Self::Load { .. } | Self::Take { .. } | Self::Open { .. } => true,
		}
	}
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
			RuntimeState::Closed { .. } => {
				write!(f, "stopped keeping them as runtime {}", self.term)
			}
		}
	}
}

impl RuntimeStanding {
	/// Whether it holds everything there was of them under `term`.
	pub fn holds(&self, term: u64) -> bool {
		match self.state {
			RuntimeState::Empty => term == ActiveRuntimeRecord::FIRST,
			RuntimeState::Open => term == self.term,
			RuntimeState::Closed { is_whole } => is_whole && term == self.term,
			RuntimeState::Loading { .. } => false,
		}
	}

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
		let held = self.feed().head().await?;
		if held.0.is_erasing {
			// one stopped as it erased them
			self.remove_erased(held).await?;
			return self.feed().head().await?.0.standing().xok();
		}
		held.0.standing().xok()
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
		let reply = self.do_verb(verb).await?;
		// a step another rests on is never taken back by a machine that dies
		self.feed().tables().kept().await?;
		reply.xok()
	}

	/// These records as the runtime at the records service `service` answers for
	/// them, asked here rather than over any network.
	pub fn in_process(&self, service: &str) -> RecordsClient {
		let records = self.clone();
		RecordsClient::new(service, move |request| {
			let records = records.clone();
			Box::pin(async move {
				let method = request.path().last().cloned();
				if method.as_deref()
					!= Some(RecordsClient::MANAGE_RUNTIME.as_str())
				{
					bevybail!(
						"a runtime asks itself `{}` alone",
						RecordsClient::MANAGE_RUNTIME
					);
				}
				let (_, body) = request.into_parts();
				let body =
					body.into_bytes_within(RuntimePart::MAX_BODY).await?;
				let verb = MediaType::Json.deserialize(&body)?;
				Response::with_json(&records.manage(verb).await?)
			})
		})
	}

	/// Wait until every change made so far outlives this machine.
	pub async fn kept(&self) -> Result { self.feed().tables().kept().await }

	async fn do_verb(&self, verb: RuntimeVerb) -> Result<RuntimeVerbReply> {
		let (mut part, mut outcomes) = (None, Vec::new());
		self.standing().await?;
		match verb {
			RuntimeVerb::Standing => {}
			RuntimeVerb::Erase => {
				self.erase().await?;
			}
			RuntimeVerb::Background(_) | RuntimeVerb::Host(_) => bevybail!(
				"what is done for an account, and whether it is kept at all, \
				 is asked of its package's site"
			),
			RuntimeVerb::Close(term) => {
				self.close(term).await?;
			}
			RuntimeVerb::Forgo(term) => {
				self.forgo(term).await?;
			}
			RuntimeVerb::Read(after) => {
				part = self.part(after).await?.xsome();
			}
			RuntimeVerb::Load {
				term,
				source,
				index,
				part,
			} => {
				self.load(term, source, index, part).await?;
			}
			RuntimeVerb::Take {
				term,
				lines,
				records,
			} => {
				if let Some(standing) = self.admit(term).await? {
					return Err(RuntimeElsewhere { standing }.into());
				}
				outcomes = self.take_back(&records, &lines).await?;
			}
			RuntimeVerb::Open {
				term,
				is_copy,
				is_partial: false,
			} => {
				self.open(term, is_copy).await?;
			}
			RuntimeVerb::Open {
				term,
				is_partial: true,
				..
			} => {
				self.open_partial(term).await?;
			}
		}
		let (head, _) = self.feed().head().await?;
		RuntimeVerbReply {
			standing: head.standing(),
			bytes: head.bytes,
			limit: self.feed().limit(),
			place: head.seq,
			lines: head.lines,
			erased: head.erased,
			part,
			outcomes,
			background: None,
			host: None,
		}
		.xok()
	}

	/// Whether this is where the account's records are and there is one.
	pub async fn is_keeping_any(&self) -> Result<bool> {
		if !self.standing().await?.is_keeping() {
			return false.xok();
		}
		for collection in &self.collections().0 {
			let table = collection.name.as_str();
			let page = self
				.feed()
				.tables()
				.scan(table, Scan::default().limit(1))
				.await?;
			if !page.rows.is_empty() {
				return true.xok();
			}
		}
		false.xok()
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
				self.close(standing.term).await.map(Some)
			}
			_ => Ok(Some(standing)),
		}
	}

	/// Take no more changes where the records are kept here under `term`. What
	/// waits to be woken waits for the next.
	pub async fn close(&self, term: u64) -> Result<RuntimeStanding> {
		let wakes = self.feed().tables().table::<Wake>();
		self.change_head(|mut head, waiting| {
			let standing = head.standing();
			if !standing.is_keeping() || !standing.holds(term) {
				return Ok(None);
			}
			head.wakes = waiting;
			head.standing = Some(RuntimeStanding {
				term,
				state: RuntimeState::Closed { is_whole: true },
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

	/// Never keep the records under `term` or one before, unless this does
	/// already: a move there was given up for another.
	pub async fn forgo(&self, term: u64) -> Result<RuntimeStanding> {
		self.change_head(|mut head, _| {
			let standing = head.standing();
			let is_whole = match standing.state {
				_ if standing.term > term => return Ok(None),
				RuntimeState::Open => return Ok(None),
				RuntimeState::Empty if term == ActiveRuntimeRecord::FIRST => {
					return Ok(None);
				}
				RuntimeState::Closed { is_whole } => is_whole,
				RuntimeState::Empty | RuntimeState::Loading { .. } => false,
			};
			head.standing = Some(RuntimeStanding {
				term,
				state: RuntimeState::Closed { is_whole },
			});
			(head, Vec::new()).xsome().xok()
		})
		.await
	}

	/// Take `part`, the one at `index` of those of `source`, to keep the
	/// records under `term`: the first replaces whatever an earlier term, or
	/// another source, left here. Answers how far they have come, which another
	/// device's loading may have taken further.
	///
	/// ## Errors
	/// Errors where the part before it is not here, and where it holds more
	/// than an account may keep.
	pub async fn load(
		&self,
		term: u64,
		source: impl Into<SmolStr>,
		index: u32,
		part: RuntimePart,
	) -> Result<RuntimeStanding> {
		match self.load_part(term, source.into(), index, &part).await {
			// another device took it further, or began again
			Err(err) if TableError::is_conflict(&err) => self.standing().await,
			loaded => loaded,
		}
	}

	async fn load_part(
		&self,
		term: u64,
		source: SmolStr,
		index: u32,
		part: &RuntimePart,
	) -> Result<RuntimeStanding> {
		let heads = self.feed().tables().table::<FeedHead>();
		let mut held = self.feed().head().await?;
		let standing = held.0.standing();
		let parts = match &standing.state {
			RuntimeState::Loading {
				source: begun,
				parts,
				..
			} if standing.term == term && *begun == source => *parts,
			// another source, which its first part begins
			RuntimeState::Loading { .. } if standing.term == term => 0,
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
		if index < parts {
			// one that came already, its answer never heard
			return standing.xok();
		} else if index > parts {
			bevybail!(
				"{parts} parts of these records have come, and this is the one \
				 after {index}"
			);
		}
		let loading = |parts, place, is_whole| RuntimeStanding {
			term,
			state: RuntimeState::Loading {
				source: source.clone(),
				parts,
				place,
				is_whole,
			},
		};
		let place = match (&standing.state, index) {
			(RuntimeState::Loading { place, .. }, 1..) => *place,
			_ => 0,
		};
		if part.after() != place || part.place() < place {
			bevybail!(
				"these records came to {place}, and this part of them is from \
				 {} to {}",
				part.after(),
				part.place()
			);
		}
		if part.place() > FeedLines::LAST
			|| part.records().any(|record| record.place.seq > part.place())
		{
			bevybail!("a part of these records comes past where it ends");
		}
		if index == 0 {
			let begun = FeedHead {
				standing: Some(loading(0, 0, false)),
				loads: held.0.loads + 1,
				..default()
			};
			heads.put_if(begun, held.1).await?;
			held = self.feed().head().await?;
			self.remove_all(&held).await?;
		}
		// between two moments it may hold what neither did
		let limit = self.feed().limit();
		let most = match part.is_whole() {
			true => limit,
			false => limit.saturating_mul(2),
		};
		let (head, precondition) = self.land_part(part, held, most).await?;
		let standing = loading(index + 1, part.place(), part.is_whole());
		let whole = part.whole();
		if whole
			.is_some_and(|whole| whole.wakes.len() > RuntimePart::MOST_WAKES)
		{
			bevybail!(
				"these records ask to be woken more than {} times",
				RuntimePart::MOST_WAKES
			);
		}
		let next = FeedHead {
			seq: part.place(),
			bytes: head.bytes,
			lines: part.lines().clone(),
			branches: whole
				.map(|whole| whole.head.branches_kept())
				.unwrap_or_default(),
			standing: Some(standing.clone()),
			wakes: whole.map(|whole| whole.wakes.clone()).unwrap_or_default(),
			loads: head.loads,
			erased: whole
				.map(|whole| whole.head.erased.clone())
				.unwrap_or_default(),
			is_erasing: false,
		};
		heads.put_if(next, precondition).await?;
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
		self.open_with(term, is_copy, false).await
	}

	/// [`open`](Self::open) with what has come of them, what the rest was to
	/// come from being gone: the devices are asked for it.
	pub async fn open_partial(&self, term: u64) -> Result<RuntimeStanding> {
		self.open_with(term, true, true).await
	}

	async fn open_with(
		&self,
		term: u64,
		is_copy: bool,
		is_partial: bool,
	) -> Result<RuntimeStanding> {
		let wakes = self.feed().tables().table::<Wake>();
		self.change_head(|mut head, _| {
			let standing = head.standing();
			match standing.state {
				RuntimeState::Loading { is_whole, .. }
					if !(is_whole || is_partial) || term != standing.term =>
				{
					bevybail!("only some of these records are here")
				}
				RuntimeState::Open => return Ok(None),
				RuntimeState::Closed { .. } if term <= standing.term => {
					return Ok(None);
				}
				RuntimeState::Closed { is_whole: false } if !is_partial => {
					bevybail!("only some of these records are here")
				}
				_ => {}
			}
			if is_copy {
				head.begin_line()?;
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

	/// Forget every record of the account's here and everything kept beside
	/// them, a runtime keeping them going on with none.
	///
	/// What stays is a mark of each line they were of, which goes along with a
	/// move and is in every copy: a device that knew any of them is told so and
	/// removes its own ([`RuntimeSyncReply::is_erased`]), and one sent back is
	/// not taken. What a device never told anyone of is a new record as ever.
	pub async fn erase(&self) -> Result<RuntimeStanding> {
		self.clear(true).await
	}

	/// Forget every record of the account's here, as [`erase`](Self::erase)
	/// does, and mark none of it: the account goes on with them elsewhere, so
	/// no device removes its own and one sent back is taken.
	pub async fn forget(&self) -> Result<RuntimeStanding> {
		self.clear(false).await
	}

	async fn clear(&self, is_marked: bool) -> Result<RuntimeStanding> {
		let standing = self
			.change_head(|head, _| {
				let standing = head.standing();
				let state = match standing.state {
					RuntimeState::Empty => return Ok(None),
					RuntimeState::Open => RuntimeState::Open,
					_ => RuntimeState::Closed { is_whole: false },
				};
				let mut erased = head.erased.clone();
				let lines = head
					.branches
					.iter()
					.chain([&head.lines])
					.filter(|_| is_marked);
				for line in lines.flat_map(FeedLines::iter) {
					if !erased.contains(&line.id) {
						erased.push(line.id);
					}
				}
				let forgotten = erased.len().saturating_sub(Self::MOST_ERASED);
				erased.drain(..forgotten);
				let next = FeedHead {
					standing: Some(RuntimeStanding { state, ..standing }),
					loads: head.loads + 1,
					erased,
					is_erasing: true,
					..default()
				};
				(next, Vec::new()).xsome().xok()
			})
			.await?;
		// what they held goes as the standing is next asked
		self.standing().await?;
		self.feed().tables().kept().await?;
		standing.xok()
	}

	/// How many lines erased are remembered, the oldest forgotten first.
	const MOST_ERASED: usize = 1024;

	/// Remove what `held` says was erased, from wherever the tables are kept
	/// too: a bucket they are shipped to holds every row there was until it is
	/// folded.
	async fn remove_erased(&self, held: (FeedHead, Precondition)) -> Result {
		self.remove_all(&held).await?;
		self.feed().tables().compact().await?;
		let heads = self.feed().tables().table::<FeedHead>();
		let next = FeedHead {
			is_erasing: false,
			..held.0
		};
		match heads.put_if(next, held.1).await {
			// another call did as much
			Err(err) if TableError::is_conflict(&err) => OK,
			written => written.map(|_| ()),
		}
	}

	/// Remove everything this partition holds but its `head`, stopping where
	/// that changes.
	async fn remove_all(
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
				writes
					.push(heads.put_write(head.clone(), precondition.clone())?);
				tables.apply(writes).await?;
			}
		}
		OK
	}

	/// How many rows are removed at once.
	const ERASED: usize = 90;
}
