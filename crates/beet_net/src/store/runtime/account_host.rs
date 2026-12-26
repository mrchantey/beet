//! [`HostTerms`]: on what terms a package's runtime keeps records for an
//! account, which asked it to, and how much is done for each.
use super::record_feed::FeedHead;
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// On what terms a package's runtime keeps its users' records, spread beside
/// the [`RuntimeTableStore`] it keeps them in, which then keeps them for those
/// alone that asked it to:
///
/// ```bsx
/// <DurableObjectStore binding="TABLES" {(
/// 	PackageTableStore,
/// 	RuntimeTableStore,
/// 	HostTerms{
/// 		says: "Free while this is tried out. Backups are gone after 30 days.",
/// 		backup_days: 30,
/// 		plans: [{label: "trial", records_bytes: 50000000, calls: 50000}]
/// 	},
/// )}/>
/// ```
///
/// The package's own tables hold a line for each account that ever asked
/// ([`KeptLine`]), read before its partition is, so nobody who never did has
/// one made by looking ([`AccountHost::turn`]). All else is in the partition,
/// one row saying on which plan it is ([`KeptAccount`]) and how much was done
/// for it this month ([`KeptUsage`]): nobody waits on another's count, and what
/// goes wrong in one is wrong in no other.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let tables = || TableStore::new(InMemoryTableStore::new());
/// let host = AccountHost::new(tables(), HostTerms {
/// 	says: "Free while this is tried out.".into(),
/// 	plans: vec![HostPlan {
/// 		label: "trial".into(),
/// 		calls: 1,
/// 		..default()
/// 	}],
/// 	..default()
/// })?;
/// let ada = Did::parse("did:web:ada.example")?;
/// let place = tables();
/// // nobody has a turn before they ask
/// host.turn(&ada, &place, KeptWork::Call).await?.xpect_none();
/// let agreed = "Free while this is tried out.";
/// host.begin(&ada, &place, agreed, None).await?;
/// let call = host.turn(&ada, &place, KeptWork::Call).await?.unwrap();
/// call.count(100).await?.refusal().xpect_none();
/// // that was all its plan allows in a month
/// let next = host.turn(&ada, &place, KeptWork::Call).await?.unwrap();
/// next.refusal().xpect_some();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Component, Serialize, Deserialize, Reflect,
)]
#[reflect(Component, Default)]
// spread anywhere else it would hold nobody to anything
#[require(RuntimeTableStore)]
pub struct HostTerms {
	/// What a person is told as they ask, and agrees to by it.
	pub says: SmolStr,
	/// Whether it takes accounts it does not have.
	#[reflect(default = "HostTerms::yes")]
	pub is_open: bool,
	/// The most accounts it takes.
	#[reflect(default = "HostPlan::unbounded")]
	pub most: u64,
	/// For how many days what an account removes is still in the runtime's
	/// backups.
	pub backup_days: u32,
	/// What it does for each account, the first what one begins on.
	pub plans: Vec<HostPlan>,
}

/// The accounts a package's runtime keeps records for.
///
/// Asking again changes nothing, so a press made twice, one from two devices
/// at once and one whose answer was lost all come to the one account. The line
/// is written, and kept for good, before the account is, so an ask cut short
/// between the two leaves a place taken and nothing kept, which the next
/// finishes. An end says on the line that it began, and nobody is kept again
/// before it is done, so one cut short is finished by the next end or ask and
/// no record is here with no line saying so.
///
/// Terms are for a package that has yet to keep anything. One that kept
/// records for anybody has no line for those, who are answered as anyone who
/// never asked is.
#[derive(Debug, Clone)]
pub struct AccountHost {
	/// The package's own tables.
	tables: TableStore,
	terms: HostTerms,
}

/// What a runtime does for one account in a month, and keeps for it.
///
/// Every limit holds the account's changes and what is done for it by itself.
/// None ever holds back reading, moving elsewhere, removing or erasing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(Default)]
pub struct HostPlan {
	/// The name it is kept by.
	pub label: SmolStr,
	/// The most bytes of records kept.
	#[reflect(default = "HostPlan::default_records_bytes")]
	pub records_bytes: u64,
	/// The most calls its devices make.
	#[reflect(default = "HostPlan::unbounded")]
	pub calls: u64,
	/// The most actions run by the clock.
	#[reflect(default = "HostPlan::unbounded")]
	pub runs: u64,
	/// The most a vendor's messages answered.
	#[reflect(default = "HostPlan::unbounded")]
	pub messages: u64,
	/// The most bytes its devices and vendors send, and are sent back.
	#[reflect(default = "HostPlan::unbounded")]
	pub transfer_bytes: u64,
}

/// That an account asked to be kept, held in its partition while it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptAccount {
	/// When it asked.
	pub since: Timestamp,
	/// The [plan](HostPlan::label) it is on.
	pub plan: SmolStr,
	/// What it agreed to ([`HostTerms::says`]).
	pub agreed: SmolStr,
	/// Which of the account's moves its records were at as it asked, `None`
	/// where it did not say, so a device telling of an earlier one ends
	/// nothing ([`HostAsk::End`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub term: Option<u64>,
}

/// That a host does nothing new for an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSuspension {
	/// Since when.
	pub since: Timestamp,
	/// Why, as the person is told.
	pub reason: SmolStr,
}

/// What was done for an account in one month.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptUsage {
	/// The month, `2026-12`, in UTC.
	pub month: SmolStr,
	/// The calls its devices made.
	pub calls: u64,
	/// The actions run by the clock.
	pub runs: u64,
	/// The messages of its vendors.
	pub messages: u64,
	/// The bytes sent to it.
	pub received_bytes: u64,
	/// The bytes it answered.
	pub sent_bytes: u64,
}

/// All a partition holds of its account's being kept, one row, so asking whether
/// a thing may be done and counting it are a read and a write.
#[derive(
	Debug, Default, Clone, PartialEq, Serialize, Deserialize, TypePath,
)]
pub(super) struct KeptBook {
	/// `None` once it ended, everything beside it staying.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	account: Option<KeptAccount>,
	/// The plan it was last on, which it goes on with if it asks again.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	plan: Option<SmolStr>,
	/// That nothing new is done for it, which ending and asking again lifts
	/// not.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	suspended: Option<HostSuspension>,
	/// The last month anything was done in.
	used: KeptUsage,
	/// The one before it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	before: Option<KeptUsage>,
}

/// One account that asked a host to keep records for it, a row of the package's
/// own tables. It stays once that ended, so a device asleep until then is told
/// where the records went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct KeptLine {
	/// The account.
	pub did: Did,
	/// When it first asked, since it last ended.
	pub since: Timestamp,
	/// When it ended, `None` while it is kept.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ended: Option<Timestamp>,
	/// Since when it is being ended, its place yet to be free.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ending: Option<Timestamp>,
}

/// How many accounts a host has, one row beside their lines and written with
/// each.
#[derive(
	Debug, Default, Clone, PartialEq, Serialize, Deserialize, TypePath,
)]
struct KeptCount {
	accounts: u64,
}

/// What an account asks of whether a runtime keeps records for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HostAsk {
	/// Whether it does, on what terms and how much of its plan is used.
	Standing,
	/// Keep them from here on, on the terms shown, said back so that nobody
	/// agrees to what they were not told.
	Begin {
		/// See [`HostTerms::says`].
		agreed: SmolStr,
		/// Which of the account's moves its records are at now
		/// ([`RuntimeStanding::term`]).
		#[serde(default, skip_serializing_if = "Option::is_none")]
		term: Option<u64>,
	},
	/// Keep nothing for it any more.
	End {
		/// Which of the account's moves took what it had elsewhere, so that
		/// what is left of it here may go, and nothing is ended where it asked
		/// to be kept since. `None` where none did, refused while there is
		/// any.
		moved: Option<u64>,
	},
}

/// What a runtime says of keeping records for an account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStanding {
	/// On what terms.
	pub terms: HostTerms,
	/// That it does, `None` where the account has yet to ask.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub account: Option<KeptAccount>,
	/// The plan it is on, or would begin on.
	pub plan: HostPlan,
	/// The bytes of records it keeps.
	#[serde(default)]
	pub bytes: u64,
	/// What was done for it this month.
	pub used: KeptUsage,
	/// What was in the month before this, where anything was.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<KeptUsage>,
	/// Why it does nothing new for it, `None` where it does.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub refusal: Option<SmolStr>,
	/// That it was suspended.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub suspended: Option<HostSuspension>,
}

impl HostStanding {
	/// That the runtime at `service`, whose standing this is, would take the
	/// account's records now.
	///
	/// ## Errors
	/// Errors with a [`HostUnasked`] saying the terms where the account has yet
	/// to agree to them, and with why where agreeing would not have them taken.
	pub fn takes(&self, service: &str) -> Result {
		let host =
			RecordsClient::host_of(service).unwrap_or_else(|| service.into());
		match (&self.account, &self.refusal) {
			(Some(_), None) => OK,
			(Some(_), Some(refusal)) => {
				bevybail!("{host} takes none of these now: {refusal}")
			}
			(None, _) if !self.terms.is_open => {
				bevybail!("{host}: {}", HostRefusal::Closed)
			}
			(None, _) => Err(HostUnasked {
				host,
				says: self.terms.says.clone(),
			}
			.into()),
		}
	}
}

/// One thing to be done for an account, counted against its plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptWork {
	/// A call of one of its devices.
	Call,
	/// An action run by the clock.
	Run,
	/// A message of a vendor's.
	Message,
}

/// One thing about to be done for an account ([`AccountHost::turn`]): counted
/// ([`count`](Self::count)) before it is, so no number of them at once are more
/// than its plan has, and what it answered after ([`answered`](Self::answered)).
#[derive(Debug, Clone)]
pub struct KeptTurn {
	tables: TableStore,
	terms: HostTerms,
	work: KeptWork,
	refusal: Option<HostRefusal>,
	book: KeptBook,
	/// Of the row it was read from.
	cid: Option<Cid>,
	/// When it is done.
	now: Timestamp,
}

/// A move to a host that keeps records for those alone that ask it to, which
/// this account has yet to do, for its person to read the terms and agree.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{host} keeps records for those that ask it to, on its terms: {says}")]
pub struct HostUnasked {
	/// The host.
	pub host: SmolStr,
	/// See [`HostTerms::says`].
	pub says: SmolStr,
}

/// Why a host does nothing new for an account.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostRefusal {
	/// It never asked, or ended it since.
	#[error(
		"this site keeps nothing for your account until you ask it to, so \
		 what you change stays on this device"
	)]
	Unasked,
	/// The host suspended it.
	#[error(
		"this site has paused your account: {}. You can still read, move and \
		 erase what it keeps",
		.0.reason.trim_end_matches('.')
	)]
	Suspended(HostSuspension),
	/// All its plan allows in a month was done.
	#[error(
		"this site did all it does for one account in a month ({most} {what}), \
		 and goes on from {again}. You can still read, move and erase what it \
		 keeps"
	)]
	Spent {
		/// Of what.
		what: SmolStr,
		/// How much that is.
		most: u64,
		/// The first day of the next month.
		again: SmolStr,
	},
	/// It takes no account it does not have.
	#[error("this site is taking no more accounts for now")]
	Closed,
}

impl HostAsk {
	/// To be kept from here on, the terms `agreed` to, its account's moves told
	/// as it is sent ([`RuntimeSync::host`]).
	pub fn begin(agreed: impl Into<SmolStr>) -> Self {
		Self::Begin {
			agreed: agreed.into(),
			term: None,
		}
	}
}

impl HostRefusal {
	/// The refusal `err` is, `None` for any other error.
	pub fn of(err: &BevyError) -> Option<&Self> {
		CloneError::find::<Self>(err)
	}

	/// This one as its person reads it.
	pub fn said(&self) -> SmolStr { self.to_string().into() }

	/// The status an http caller is answered with.
	pub fn status(&self) -> StatusCode {
		match self {
			Self::Unasked | Self::Suspended(_) => StatusCode::FORBIDDEN,
			Self::Spent { .. } => StatusCode::TOO_MANY_REQUESTS,
			Self::Closed => StatusCode::SERVICE_UNAVAILABLE,
		}
	}

	/// Whether it holds back `verb`, which reading, leaving, erasing and giving
	/// back what the runtime lost never are, nor anything finishing a move
	/// begun. All a runtime keeping nothing for the account would keep or do is.
	pub fn holds_back(&self, verb: &RuntimeVerb) -> bool {
		let is_unasked = matches!(self, Self::Unasked | Self::Closed);
		match verb {
			RuntimeVerb::Background(ask) => matches!(
				ask,
				BackgroundAsk::Begin { .. } | BackgroundAsk::Connect { .. }
			),
			RuntimeVerb::Load { index, .. } => {
				is_unasked
					|| (*index == 0 && matches!(self, Self::Suspended(_)))
			}
			RuntimeVerb::Take { .. } | RuntimeVerb::Open { .. } => is_unasked,
			RuntimeVerb::Standing
			| RuntimeVerb::Close(_)
			| RuntimeVerb::Forgo(_)
			| RuntimeVerb::Read(_)
			| RuntimeVerb::Erase
			| RuntimeVerb::Host(_) => false,
		}
	}
}

impl Default for HostTerms {
	fn default() -> Self {
		Self {
			says: default(),
			is_open: Self::yes(),
			most: HostPlan::unbounded(),
			backup_days: 0,
			plans: default(),
		}
	}
}

impl Default for HostPlan {
	fn default() -> Self {
		Self {
			label: default(),
			records_bytes: Self::default_records_bytes(),
			calls: Self::unbounded(),
			runs: Self::unbounded(),
			messages: Self::unbounded(),
			transfer_bytes: Self::unbounded(),
		}
	}
}

impl HostPlan {
	fn default_records_bytes() -> u64 { RuntimeTableStore::ACCOUNT_BYTES }
	/// No limit, the most a number read from any document may be.
	pub const UNBOUNDED: u64 = i64::MAX as u64;

	fn unbounded() -> u64 { Self::UNBOUNDED }
}

impl TableStoreRow for KeptBook {
	fn table_name() -> SmolStr { "kept_account".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl KeptLine {
	/// Whether it is kept, and nothing is ending it.
	pub fn is_kept(&self) -> bool {
		self.ended.is_none() && self.ending.is_none()
	}

	/// Whether an end of it was begun and never done.
	fn is_cut_short(&self) -> bool {
		self.ending
			.is_some_and(|since| since + Self::END_WITHIN <= Timestamp::now())
	}

	/// How long an end may take, past which whatever did it is gone.
	const END_WITHIN: Duration = Duration::from_secs(60);
}

impl KeptBook {
	const KEY: &'static str = "self";

	/// Its account no longer kept, everything beside it staying.
	fn close(&mut self) {
		if let Some(account) = self.account.take() {
			self.plan = Some(account.plan);
		}
	}

	async fn read(tables: &TableStore) -> Result<(Self, Option<Cid>)> {
		tables
			.table::<Self>()
			.get_with_cid(Self::KEY)
			.await?
			.map(|(book, cid)| (book, Some(cid)))
			.unwrap_or_default()
			.xok()
	}

	/// This one with its count of `month` begun. One before the month already
	/// begun, ie by a clock behind another's, is counted in that.
	fn in_month(mut self, month: &SmolStr) -> Self {
		if self.used.month < *month {
			let used = KeptUsage {
				month: month.clone(),
				..default()
			};
			let before = core::mem::replace(&mut self.used, used);
			self.before = (!before.month.is_empty()).then_some(before);
		}
		self
	}
}

impl TableStoreRow for KeptLine {
	fn table_name() -> SmolStr { "kept_accounts".into() }
	fn key(&self) -> TableKey { self.did.as_str().into() }
}

impl TableStoreRow for KeptCount {
	fn table_name() -> SmolStr { "kept_count".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl KeptCount {
	const KEY: &'static str = "accounts";
}

impl KeptUsage {
	/// The month `time` is in.
	fn month(time: Timestamp) -> SmolStr {
		time.format_iso8601()
			.chars()
			.take("2026-12".len())
			.collect()
	}

	/// The first day of the month after this one.
	fn again(&self) -> SmolStr {
		let (year, month) = self.month.split_once('-').unwrap_or_default();
		let year = year.parse::<u32>().unwrap_or_default();
		match month.parse::<u32>().unwrap_or_default() {
			12 => format!("{}-01-01", year + 1),
			month => format!("{year}-{:02}-01", month + 1),
		}
		.into()
	}

	/// The bytes sent either way.
	pub fn transfer_bytes(&self) -> u64 {
		self.received_bytes.saturating_add(self.sent_bytes)
	}

	/// Whether this is of the month before `month`.
	fn is_before(&self, month: &str) -> bool {
		self.again().strip_suffix("-01") == Some(month)
	}

	fn add(&mut self, work: KeptWork, received: usize, sent: usize) {
		let count = match work {
			KeptWork::Call => &mut self.calls,
			KeptWork::Run => &mut self.runs,
			KeptWork::Message => &mut self.messages,
		};
		*count = count.saturating_add(1);
		self.received_bytes =
			self.received_bytes.saturating_add(received as u64);
		self.sent_bytes = self.sent_bytes.saturating_add(sent as u64);
	}

	/// Whether `plan` has no room for another of `work`, of `received` bytes.
	fn spent(
		&self,
		plan: &HostPlan,
		work: KeptWork,
		received: usize,
	) -> Option<HostRefusal> {
		let of_work = match work {
			KeptWork::Call => (self.calls, plan.calls, "calls"),
			KeptWork::Run => (self.runs, plan.runs, "timed runs"),
			KeptWork::Message => (self.messages, plan.messages, "messages"),
		};
		let of_bytes = (
			// the last of them is not to be the largest
			self.transfer_bytes()
				.saturating_add((received as u64).saturating_sub(1)),
			plan.transfer_bytes,
			"bytes sent and received",
		);
		[of_work, of_bytes]
			.into_iter()
			.find(|(used, most, _)| used >= most)
			.map(|(_, most, what)| HostRefusal::Spent {
				what: what.into(),
				most,
				again: self.again(),
			})
	}
}

impl HostTerms {
	fn yes() -> bool { true }

	/// The terms `entity`'s package keeps its users' records on, `None` where
	/// it keeps them for anybody. An action running inside the tables may ask.
	///
	/// ## Errors
	/// Errors as [`check`](Self::check) does, and where the package designates
	/// no [`RuntimeTableStore`] or several.
	pub async fn of(entity: &AsyncEntity) -> Result<Option<Self>> {
		let terms = entity
			.with_state::<(RuntimeTableStoreQuery, Query<&Self>), _>(
				|entity, (tables, terms)| {
					let terms = terms.get(tables.marked(entity)?).ok().cloned();
					Ok::<_, BevyError>(terms)
				},
			)
			.await??;
		if let Some(terms) = &terms {
			terms.check()?;
		}
		terms.xok()
	}

	/// ## Errors
	/// Errors where there is no plan, or two of one label.
	fn check(&self) -> Result {
		if self.plans.is_empty() {
			bevybail!(
				"a runtime keeping records for whoever asks says how much of \
				 it: `HostTerms{{plans: [{{label: \"trial\"}}]}}`"
			);
		}
		let mut labels = HashSet::<SmolStr>::default();
		match self
			.plans
			.iter()
			.find(|plan| !labels.insert(plan.label.clone()))
		{
			Some(plan) => bevybail!("two plans are named `{}`", plan.label),
			None => OK,
		}
	}

	/// The plan `account` is on, that anyone begins on where it has none or
	/// one no longer offered.
	fn plan(&self, account: Option<&KeptAccount>) -> &HostPlan {
		account
			.and_then(|account| {
				self.plans.iter().find(|plan| plan.label == account.plan)
			})
			.unwrap_or(&self.plans[0])
	}

	/// The most bytes of records kept for an account beginning now.
	pub fn records_bytes(&self) -> u64 { self.plans[0].records_bytes }

	/// Why nothing of `work` bringing `received` bytes is done for the account
	/// of `book`.
	fn judge(
		&self,
		book: &KeptBook,
		work: KeptWork,
		received: usize,
	) -> Option<HostRefusal> {
		match (&book.account, &book.suspended) {
			(None, _) => HostRefusal::Unasked.xsome(),
			(_, Some(suspended)) => {
				HostRefusal::Suspended(suspended.clone()).xsome()
			}
			(Some(account), None) => {
				book.used.spent(self.plan(Some(account)), work, received)
			}
		}
	}

	/// Whether `work` may be done now for the account whose partition is
	/// `tables`, asked from inside it, where nobody who never asked has any.
	/// Anywhere else [`AccountHost::turn`] is asked.
	pub async fn turn(
		&self,
		tables: &TableStore,
		work: KeptWork,
	) -> Result<KeptTurn> {
		self.turn_at(tables, work, Timestamp::now()).await
	}

	async fn turn_at(
		&self,
		tables: &TableStore,
		work: KeptWork,
		now: Timestamp,
	) -> Result<KeptTurn> {
		let (book, cid) = KeptBook::read(tables).await?;
		let book = book.in_month(&KeptUsage::month(now));
		KeptTurn {
			refusal: self.judge(&book, work, 0),
			tables: tables.clone(),
			terms: self.clone(),
			work,
			book,
			cid,
			now,
		}
		.xok()
	}

	/// What this says to an account of which `book` says it is kept and `bytes`
	/// of whose records are.
	fn standing(&self, book: KeptBook, bytes: u64) -> HostStanding {
		HostStanding {
			terms: self.clone(),
			plan: self.plan(book.account.as_ref()).clone(),
			refusal: self
				.judge(&book, KeptWork::Call, 0)
				.map(|refusal| refusal.said()),
			before: book
				.before
				.filter(|before| before.is_before(&book.used.month)),
			account: book.account,
			bytes,
			used: book.used,
			suspended: book.suspended,
		}
	}
}

impl KeptBook {
	/// Change what `tables` holds by `change`, kept once it is answered.
	async fn change(
		tables: &TableStore,
		change: impl Fn(&mut Self) -> Result,
	) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let (before, cid) = Self::read(tables).await?;
				let mut next = before.clone();
				change(&mut next)?;
				if next != before {
					tables
						.table::<Self>()
						.put_if(next, Precondition::over(cid.as_ref()))
						.await?;
				}
				OK
			})
			.await
	}
}

impl KeptTurn {
	/// The bytes every answer is counted as before it is known, so one no
	/// longer than that is counted once.
	const ANSWER: usize = 1024;

	/// Why it is not to be done, `None` where it is.
	pub fn refusal(&self) -> Option<&HostRefusal> { self.refusal.as_ref() }

	/// The most bytes of records the account may keep.
	pub fn records_bytes(&self) -> u64 {
		self.terms.plan(self.book.account.as_ref()).records_bytes
	}

	/// Count it, bringing `received` bytes, before it is done: what this then
	/// says is whether there was room for it. One refused is counted all the
	/// same, being answered, though never for an account not kept.
	pub async fn count(self, received: usize) -> Result<Self> {
		let (terms, tables) = (self.terms.clone(), self.tables.clone());
		let (work, now) = (self.work, self.now);
		match self.write(received).await {
			// another was counted meanwhile
			Err(err) if TableError::is_conflict(&err) => {
				ConflictRetry::default()
					.run(|| async {
						terms
							.turn_at(&tables, work, now)
							.await?
							.write(received)
							.await
					})
					.await
			}
			counted => counted,
		}
	}

	async fn write(mut self, received: usize) -> Result<Self> {
		self.refusal = self.terms.judge(&self.book, self.work, received);
		if self.book.account.is_none() {
			return self.xok();
		}
		self.book.used.add(self.work, received, Self::ANSWER);
		self.tables
			.table::<KeptBook>()
			.put_if(self.book.clone(), Precondition::over(self.cid.as_ref()))
			.await?;
		self.xok()
	}

	/// Count the `sent` bytes it was answered with, past those every answer is
	/// counted as.
	pub async fn answered(&self, sent: usize) -> Result {
		let more = sent.saturating_sub(Self::ANSWER) as u64;
		if more == 0 || self.book.account.is_none() {
			return OK;
		}
		let month = KeptUsage::month(self.now);
		KeptBook::change(&self.tables, |book| {
			*book = core::mem::take(book).in_month(&month);
			book.used.sent_bytes = book.used.sent_bytes.saturating_add(more);
			OK
		})
		.await
	}

	/// Whether the account ended while this was done for it, so that nothing it
	/// left there may stay.
	pub async fn is_ended(&self) -> Result<bool> {
		(self.book.account.is_some()
			&& KeptBook::read(&self.tables).await?.0.account.is_none())
		.xok()
	}
}

impl AccountHost {
	/// The host of a package whose own tables are `tables`, taking accounts on
	/// `terms`.
	///
	/// ## Errors
	/// Errors where the terms offer no plan, or two of one label.
	pub fn new(tables: TableStore, terms: HostTerms) -> Result<Self> {
		terms.check()?;
		Self { tables, terms }.xok()
	}

	/// The host `entity`'s package runs on, `None` where it keeps its users'
	/// records for anybody.
	///
	/// ## Errors
	/// Errors as [`HostTerms::of`] does, and where the package has no tables of
	/// its own to hold a line for each account in.
	pub async fn of(entity: &AsyncEntity) -> Result<Option<Self>> {
		match HostTerms::of(entity).await? {
			Some(terms) => {
				Self::new(PackageTableStore::resolve(entity).await?, terms)
					.map(Some)
			}
			None => None.xok(),
		}
	}

	/// On what terms.
	pub fn terms(&self) -> &HostTerms { &self.terms }

	/// The line of `did`, `None` where it never asked.
	pub async fn line(&self, did: &Did) -> Result<Option<KeptLine>> {
		self.tables.table::<KeptLine>().get(did.as_str()).await
	}

	/// Whether `work` may be done now for the account `did`, whose partition is
	/// `tables`. `None` where it never asked, its partition then untouched: it
	/// has none, and is to have none made by being looked at.
	pub async fn turn(
		&self,
		did: &Did,
		tables: &TableStore,
		work: KeptWork,
	) -> Result<Option<KeptTurn>> {
		let Some(line) = self.line(did).await? else {
			return None.xok();
		};
		let mut turn = self.terms.turn(tables, work).await?;
		if !line.is_kept() {
			turn.book.account = None;
			turn.refusal = Some(HostRefusal::Unasked);
		}
		Some(turn).xok()
	}

	/// What this says to the account `did`, whose partition is `tables`.
	pub async fn standing(
		&self,
		did: &Did,
		tables: &TableStore,
	) -> Result<HostStanding> {
		let Some(turn) = self.turn(did, tables, KeptWork::Call).await? else {
			return self.terms.standing(default(), 0).xok();
		};
		let bytes = tables
			.table::<FeedHead>()
			.get(FeedHead::default().key())
			.await?
			.map_or(0, |head| head.bytes);
		self.terms.standing(turn.book, bytes).xok()
	}

	/// Keep records for the account `did`, whose partition is `tables`, from
	/// here on, its person having `agreed` to the terms they were shown. One
	/// kept already is answered as it is. `term` is which of its moves its
	/// records are at ([`HostAsk::Begin`]).
	///
	/// ## Errors
	/// Errors where the terms are others by now, with a [`HostRefusal`] where
	/// it takes nobody new or suspended this one before it ended, and where one
	/// is being ended, to be asked again.
	pub async fn begin(
		&self,
		did: &Did,
		tables: &TableStore,
		agreed: &str,
		term: Option<u64>,
	) -> Result<HostStanding> {
		let turn = self.turn(did, tables, KeptWork::Call).await?;
		if let Some(turn) = &turn {
			if turn.book.account.is_some() {
				return self.standing(did, tables).await;
			}
			if let Some(suspended) = &turn.book.suspended {
				return Err(HostRefusal::Suspended(suspended.clone()).into());
			}
		}
		if agreed != self.terms.says {
			return Err(HttpError::new(
				StatusCode::CONFLICT,
				"what this site asks people to agree to has changed since it \
				 was shown, so read it again",
			)
			.into());
		}
		self.enlist(did).await?;
		self.tables.kept().await?;
		let account = KeptAccount {
			since: Timestamp::now(),
			plan: self.terms.plans[0].label.clone(),
			agreed: agreed.into(),
			term,
		};
		KeptBook::change(tables, |book| {
			// one asked for from two devices at once stays as it was begun
			let plan = book.plan.clone();
			book.account.get_or_insert_with(|| KeptAccount {
				plan: plan.unwrap_or_else(|| account.plan.clone()),
				..account.clone()
			});
			OK
		})
		.await?;
		tables.kept().await?;
		// another device may have ended it between the two
		if !self.line(did).await?.is_some_and(|line| line.is_kept()) {
			self.close(tables).await?;
			return Err(Self::ending());
		}
		self.standing(did, tables).await
	}

	/// Write the line of `did`, one place taken, unless it has one.
	async fn enlist(&self, did: &Did) -> Result {
		self.change_line(did, |held, accounts| {
			match &held {
				Some(line) if line.is_kept() => return Ok(None),
				Some(line) if line.ending.is_some() => {
					return Err(Self::ending());
				}
				_ => {}
			}
			if !self.terms.is_open || accounts >= self.terms.most {
				return Err(HostRefusal::Closed.into());
			}
			let line = KeptLine {
				did: did.clone(),
				since: Timestamp::now(),
				ended: None,
				ending: None,
			};
			Ok(Some((line, accounts + 1)))
		})
		.await
		.map(|_| ())
	}

	/// Write what `change` makes of the line of `did` and of how many accounts
	/// are kept, together, `None` to leave both, answering whether it wrote.
	async fn change_line(
		&self,
		did: &Did,
		change: impl Fn(Option<KeptLine>, u64) -> Result<Option<(KeptLine, u64)>>,
	) -> Result<bool> {
		let lines = self.tables.table::<KeptLine>();
		let counts = self.tables.table::<KeptCount>();
		ConflictRetry::default()
			.run(|| async {
				// before the line, so a count another ask of the same account
				// has raised is never read beside its line of before
				let held = counts.get_with_cid(KeptCount::KEY).await?;
				let accounts =
					held.as_ref().map_or(0, |(count, _)| count.accounts);
				let (line, of_line) =
					match lines.get_with_cid(did.as_str()).await? {
						Some((line, cid)) => (Some(line), Some(cid)),
						None => (None, None),
					};
				let Some((line, accounts)) = change(line, accounts)? else {
					return false.xok();
				};
				let of_count =
					Precondition::over(held.as_ref().map(|(_, cid)| cid));
				self.tables
					.apply(vec![
						lines.put_write(
							line,
							Precondition::over(of_line.as_ref()),
						)?,
						counts.put_write(KeptCount { accounts }, of_count)?,
					])
					.await
					.map(|_| true)
			})
			.await
	}

	/// What an ask is answered as the account is being ended.
	fn ending() -> BevyError {
		HttpError::new(
			StatusCode::CONFLICT,
			"this site is still removing what it kept for you, so ask again in \
			 a moment",
		)
		.into()
	}

	/// Whether an end of `did` was begun and never done, which
	/// [`end`](Self::end) finishes.
	pub async fn is_end_cut_short(&self, did: &Did) -> Result<bool> {
		let line = self.line(did).await?;
		line.is_some_and(|line| line.is_cut_short()).xok()
	}

	/// Keep nothing for `did` any more, whose partition is `tables`, `clear`
	/// what of theirs is still there, then free its place. What was counted for
	/// it stays, with the plan it was on and that it was suspended, so ending
	/// and asking again begins none of it afresh.
	///
	/// `clear` answers whether it did, and where it says not, having found what
	/// is to stay, the account goes on as it was. Answers as it does.
	///
	/// ## Errors
	/// Errors where `clear` does, its place then taken until another end is
	/// done, and where another is under way.
	pub async fn end(
		&self,
		did: &Did,
		tables: &TableStore,
		clear: impl Future<Output = Result<bool>>,
	) -> Result<bool> {
		// first, so nobody is kept again before it is done, nor ended twice
		let is_begun = self
			.change_line(did, |held, accounts| {
				let Some(line) = held.filter(|line| line.ended.is_none())
				else {
					return Ok(None);
				};
				if line.ending.is_some() && !line.is_cut_short() {
					return Err(Self::ending());
				}
				let ending = Some(Timestamp::now());
				Ok(Some((KeptLine { ending, ..line }, accounts)))
			})
			.await?;
		if !is_begun {
			return true.xok();
		}
		let cleared = self.clear(tables, clear).await;
		self.change_line(did, |held, accounts| {
			let line = held.filter(|line| line.ending.is_some());
			Ok(line.map(|line| match &cleared {
				Ok(true) => {
					let ended = Some(Timestamp::now());
					let ending = None;
					let line = KeptLine {
						ended,
						ending,
						..line
					};
					(line, accounts.saturating_sub(1))
				}
				Ok(false) => (
					KeptLine {
						ending: None,
						..line
					},
					accounts,
				),
				// for the next to finish at once
				Err(_) => {
					let ending = Some(Timestamp::from_secs(0));
					(KeptLine { ending, ..line }, accounts)
				}
			}))
		})
		.await?;
		self.tables.kept().await?;
		cleared
	}

	/// Say in `tables` that its account is no longer kept, `clear` it, and say
	/// so again, or that it goes on where that says it is to stay.
	async fn clear(
		&self,
		tables: &TableStore,
		clear: impl Future<Output = Result<bool>>,
	) -> Result<bool> {
		self.tables.kept().await?;
		let (before, _) = KeptBook::read(tables).await?;
		// so whatever is being done for it finds it ended
		self.close(tables).await?;
		let is_cleared = clear.await?;
		match is_cleared {
			// an ask that read the line before this wrote it said it is kept
			true => self.close(tables).await?,
			false => {
				KeptBook::change(tables, |book| {
					book.account = before.account.clone();
					OK
				})
				.await?;
				tables.kept().await?;
			}
		}
		is_cleared.xok()
	}

	async fn close(&self, tables: &TableStore) -> Result {
		KeptBook::change(tables, |book| {
			book.close();
			OK
		})
		.await?;
		tables.kept().await
	}

	/// Do nothing new for the account `did`, whose partition is `tables`, for
	/// `reason`, which its person is told, or go on where that is `None`. One
	/// that ended is not taken again meanwhile.
	///
	/// ## Errors
	/// Errors where it never asked.
	pub async fn suspend(
		&self,
		did: &Did,
		tables: &TableStore,
		reason: Option<SmolStr>,
	) -> Result {
		let since = Timestamp::now();
		self.change(did, tables, |book| {
			book.suspended = reason
				.clone()
				.map(|reason| HostSuspension { since, reason });
			OK
		})
		.await
	}

	/// Put the account `did`, whose partition is `tables`, on the plan `label`.
	///
	/// ## Errors
	/// Errors where it is not kept or there is no such plan.
	pub async fn put_on(
		&self,
		did: &Did,
		tables: &TableStore,
		label: &str,
	) -> Result {
		if !self.terms.plans.iter().any(|plan| plan.label == label) {
			bevybail!(
				"no plan is named `{label}`, and these are: {}",
				self.terms
					.plans
					.iter()
					.map(|plan| plan.label.as_str())
					.collect::<Vec<_>>()
					.join(", ")
			);
		}
		self.change(did, tables, |book| match &mut book.account {
			Some(account) => {
				account.plan = label.into();
				OK
			}
			None => bevybail!("this runtime keeps nothing for `{did}` now"),
		})
		.await
	}

	async fn change(
		&self,
		did: &Did,
		tables: &TableStore,
		change: impl Fn(&mut KeptBook) -> Result,
	) -> Result {
		if self.line(did).await?.is_none() {
			bevybail!("`{did}` never asked this runtime to keep anything");
		}
		KeptBook::change(tables, change).await?;
		tables.kept().await
	}

	/// Each account that ever asked, in the order of their dids, a page of them.
	pub async fn accounts(&self, scan: Scan) -> Result<TablePage<KeptLine>> {
		self.tables.table::<KeptLine>().scan(scan).await
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const SAYS: &str = "Free while this is tried out.";

	fn host(most: u64) -> AccountHost {
		AccountHost::new(tables(), HostTerms {
			says: SAYS.into(),
			most,
			plans: vec![
				HostPlan {
					label: "trial".into(),
					calls: 2,
					transfer_bytes: 10_000,
					..default()
				},
				HostPlan {
					label: "more".into(),
					..default()
				},
			],
			..default()
		})
		.unwrap()
	}

	/// Of the store a machine keeps them in, whose names a table must bear.
	#[cfg(feature = "sqlite")]
	fn tables() -> TableStore {
		TableStore::new(SqliteStore::memory(uuid_ext::now_v7().to_string()))
	}
	#[cfg(not(feature = "sqlite"))]
	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn did(name: &str) -> Did {
		Did::parse(&format!("did:web:{name}.example")).unwrap()
	}

	/// Do `work` for the account of `tables` at `time`, or why not.
	async fn work(
		host: &AccountHost,
		tables: &TableStore,
		work: KeptWork,
		time: &str,
	) -> Option<HostRefusal> {
		let now = Timestamp::parse_iso8601(time).unwrap();
		let turn = host.terms().turn_at(tables, work, now).await.unwrap();
		turn.count(10).await.unwrap().refusal().cloned()
	}

	/// End the account `did` with nothing of its to clear.
	async fn end(host: &AccountHost, did: &Did, tables: &TableStore) {
		host.end(did, tables, async { true.xok() }).await.unwrap();
	}

	/// The dids of those kept.
	async fn kept(host: &AccountHost) -> Vec<Did> {
		host.accounts(default())
			.await
			.unwrap()
			.rows
			.into_iter()
			.filter(|line| line.ended.is_none())
			.map(|line| line.did)
			.collect()
	}

	const DECEMBER: &str = "2026-12-26T10:00:00.000Z";
	const JANUARY: &str = "2027-01-01T00:00:00.000Z";

	#[beet_core::test]
	async fn asking_twice_takes_one_place() {
		let host = host(1);
		let (ada, bea) = (tables(), tables());
		let asks = (0..4).map(|_| {
			let (host, ada) = (host.clone(), ada.clone());
			async move { host.begin(&did("ada"), &ada, SAYS, None).await }
		});
		for standing in async_ext::join_all(asks).await {
			standing.unwrap().account.xpect_some();
		}
		let refused =
			host.begin(&did("bea"), &bea, SAYS, None).await.unwrap_err();
		HostRefusal::of(&refused)
			.unwrap()
			.clone()
			.xpect_eq(HostRefusal::Closed);
		bea.tables().await.unwrap().xpect_empty();
		// a place given back is taken again, however often it is given
		end(&host, &did("ada"), &ada).await;
		end(&host, &did("ada"), &ada).await;
		host.begin(&did("bea"), &bea, SAYS, None).await.unwrap();
		kept(&host).await.xpect_eq(vec![did("bea")]);
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap_err();
	}

	/// One account's ask failing in its own partition or the package's tables
	/// keeps nobody else from being taken, and is finished by the next with one
	/// place taken.
	#[beet_core::test]
	async fn one_that_fails_stops_no_other() {
		for is_own in [true, false] {
			let broken = FaultyTableStore::new(InMemoryTableStore::new());
			let (package, ada) = match is_own {
				true => (tables(), TableStore::new(broken.clone())),
				false => (TableStore::new(broken.clone()), tables()),
			};
			let host = AccountHost {
				tables: package,
				..host(2)
			};
			let op = match is_own {
				true => TableOp::Put,
				false => TableOp::Apply,
			};
			broken.set_fault(op, Some(TableFault::Unavailable));
			host.begin(&did("ada"), &ada, SAYS, None).await.unwrap_err();
			work(&host, &ada, KeptWork::Call, DECEMBER)
				.await
				.xpect_eq(Some(HostRefusal::Unasked));
			if is_own {
				let bea = tables();
				host.begin(&did("bea"), &bea, SAYS, None).await.unwrap();
				work(&host, &bea, KeptWork::Call, DECEMBER)
					.await
					.xpect_none();
			}

			broken.set_fault(op, None);
			host.begin(&did("ada"), &ada, SAYS, None)
				.await
				.unwrap()
				.refusal
				.xpect_none();
			host.begin(&did("bea"), &tables(), SAYS, None)
				.await
				.unwrap();
			kept(&host).await.len().xpect_eq(2);
			host.begin(&did("cy"), &tables(), SAYS, None)
				.await
				.unwrap_err();
		}
	}

	#[beet_core::test]
	async fn nobody_agrees_to_what_they_were_not_shown() {
		let host = host(9);
		host.begin(&did("ada"), &tables(), "Free for good.", None)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has changed since");
		host.accounts(default()).await.unwrap().rows.xpect_empty();
	}

	/// Nobody who never asked is written of, whatever is asked for them.
	#[beet_core::test]
	async fn one_that_never_asked_has_no_place() {
		let host = host(9);
		// a partition that cannot be read tells whoever looks at it
		let broken = FaultyTableStore::new(InMemoryTableStore::new());
		broken.set_fault(TableOp::Get, Some(TableFault::Unavailable));
		let ada = TableStore::new(broken);
		host.turn(&did("ada"), &ada, KeptWork::Call)
			.await
			.unwrap()
			.xpect_none();
		host.standing(&did("ada"), &ada)
			.await
			.unwrap()
			.account
			.xpect_none();
		end(&host, &did("ada"), &ada).await;
		host.suspend(&did("ada"), &ada, SmolStr::from("a test").xsome())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never asked");
	}

	/// An account is ended before anything of its is cleared, and its place is
	/// free only once all was, an ask or another end meanwhile told to come
	/// again.
	#[beet_core::test]
	async fn an_end_cut_short_is_finished() {
		let host = host(1);
		let (ada, name) = (tables(), did("ada"));
		host.begin(&name, &ada, SAYS, None).await.unwrap();
		let during = host.turn(&name, &ada, KeptWork::Call).await;
		host.end(&name, &ada, async { bevybail!("it stopped") })
			.await
			.unwrap_err();
		during
			.unwrap()
			.unwrap()
			.is_ended()
			.await
			.unwrap()
			.xpect_true();
		host.is_end_cut_short(&name).await.unwrap().xpect_true();
		host.begin(&did("bea"), &tables(), SAYS, None)
			.await
			.unwrap_err();
		host.end(&name, &ada, async {
			for refused in [
				host.begin(&name, &ada, SAYS, None).await.unwrap_err(),
				host.end(&name, &ada, async { true.xok() })
					.await
					.unwrap_err(),
			] {
				refused.to_string().xpect_contains("ask again in a moment");
			}
			host.is_end_cut_short(&name).await.unwrap().xpect_false();
			true.xok()
		})
		.await
		.unwrap()
		.xpect_true();
		host.standing(&name, &ada)
			.await
			.unwrap()
			.account
			.xpect_none();
		kept(&host).await.xpect_empty();
		// asked for once it is done, it is kept whatever ended before
		host.begin(&name, &ada, SAYS, None).await.unwrap();
		work(&host, &ada, KeptWork::Call, DECEMBER)
			.await
			.xpect_none();
	}

	/// One found to have what is to stay goes on as it was, on its own plan,
	/// which outlives an end too.
	#[beet_core::test]
	async fn one_with_what_is_to_stay_goes_on() {
		let host = host(1);
		let (ada, name) = (tables(), did("ada"));
		host.begin(&name, &ada, SAYS, Some(3)).await.unwrap();
		host.put_on(&name, &ada, "more").await.unwrap();
		let before = host.standing(&name, &ada).await.unwrap().account;
		host.end(&name, &ada, async { false.xok() })
			.await
			.unwrap()
			.xpect_false();
		host.standing(&name, &ada)
			.await
			.unwrap()
			.account
			.xpect_eq(before);
		kept(&host).await.len().xpect_eq(1);
		end(&host, &name, &ada).await;
		host.begin(&name, &ada, SAYS, None)
			.await
			.unwrap()
			.plan
			.label
			.xpect_eq("more");
	}

	/// However many come at once, no more are done than the plan has.
	#[beet_core::test]
	async fn no_number_at_once_is_more_than_a_plan() {
		let host = host(9);
		let ada = tables();
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap();
		let calls = (0..6)
			.map(|_| work(&host, &ada, KeptWork::Call, DECEMBER))
			.collect::<Vec<_>>();
		async_ext::join_all(calls)
			.await
			.into_iter()
			.filter(Option::is_none)
			.count()
			.xpect_eq(2);
	}

	#[beet_core::test]
	async fn a_plan_holds_its_month() {
		let host = host(9);
		let ada = tables();
		// nothing is counted, nor written, for one that never asked
		let turn = host.terms().turn(&ada, KeptWork::Run).await.unwrap();
		turn.count(10).await.unwrap();
		ada.tables().await.unwrap().xpect_empty();

		let call = async |time| work(&host, &ada, KeptWork::Call, time).await;
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap();
		call(DECEMBER).await.xpect_none();
		call(DECEMBER).await.xpect_none();
		call(DECEMBER).await.xpect_eq(Some(HostRefusal::Spent {
			what: "calls".into(),
			most: 2,
			again: "2027-01-01".into(),
		}));
		// of another kind there is room
		work(&host, &ada, KeptWork::Message, DECEMBER)
			.await
			.xpect_none();
		// ending and asking again begins no month afresh
		end(&host, &did("ada"), &ada).await;
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap();
		call(DECEMBER).await.xpect_some();
		// another plan has room at once, and the next month either
		host.put_on(&did("ada"), &ada, "more").await.unwrap();
		call(DECEMBER).await.xpect_none();
		host.put_on(&did("ada"), &ada, "trial").await.unwrap();
		host.put_on(&did("ada"), &ada, "none").await.unwrap_err();
		call(DECEMBER).await.xpect_some();
		call(JANUARY).await.xpect_none();
		// one that a slower clock says is of the month before begins it not
		// again
		call(DECEMBER).await.xpect_none();
		let (book, _) = KeptBook::read(&ada).await.unwrap();
		(book.used.calls, book.before.unwrap().calls).xpect_eq((2, 6));
	}

	#[beet_core::test]
	async fn the_bytes_of_every_kind_of_work_are_one_count() {
		let host = host(9);
		let ada = tables();
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap();
		let turn = host.terms().turn(&ada, KeptWork::Run).await.unwrap();
		// another counted meanwhile loses neither
		let other = host.terms().turn(&ada, KeptWork::Message).await.unwrap();
		let turn = turn.count(0).await.unwrap();
		other.count(500).await.unwrap().refusal().xpect_none();
		turn.answered(10).await.unwrap();
		turn.answered(8_000).await.unwrap();
		let standing = host.standing(&did("ada"), &ada).await.unwrap();
		(
			standing.used.runs,
			standing.used.messages,
			standing.used.calls,
		)
			.xpect_eq((1, 1, 0));
		// each answer at least what every one is counted as
		(standing.used.received_bytes, standing.used.sent_bytes)
			.xpect_eq((500, 1024 + 8_000));
		// there is room for a small one yet, and none for a large
		let turn = async || {
			host.turn(&did("ada"), &ada, KeptWork::Call)
				.await
				.unwrap()
				.unwrap()
		};
		turn()
			.await
			.count(5_000)
			.await
			.unwrap()
			.refusal()
			.unwrap()
			.to_string()
			.xpect_contains("bytes sent and received");
	}

	#[beet_core::test]
	async fn a_suspended_account_goes_on_when_let() {
		let host = host(9);
		let ada = tables();
		let pause = async |reason: Option<&str>| {
			host.suspend(&did("ada"), &ada, reason.map(SmolStr::from))
				.await
		};
		pause("a test".xsome()).await.unwrap_err();
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap();
		pause("a test".xsome()).await.unwrap();
		// asking again lifts nothing
		host.begin(&did("ada"), &ada, SAYS, None)
			.await
			.unwrap()
			.refusal
			.unwrap()
			.xpect_contains("paused your account: a test.");
		// nor does ending it first
		end(&host, &did("ada"), &ada).await;
		let refused =
			host.begin(&did("ada"), &ada, SAYS, None).await.unwrap_err();
		matches!(HostRefusal::of(&refused), Some(HostRefusal::Suspended(_)))
			.xpect_true();
		pause(None).await.unwrap();
		host.begin(&did("ada"), &ada, SAYS, None).await.unwrap();
		work(&host, &ada, KeptWork::Call, DECEMBER)
			.await
			.xpect_none();
	}
}
