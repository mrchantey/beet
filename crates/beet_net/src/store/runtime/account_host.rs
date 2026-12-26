//! [`HostTerms`]: on what terms a package's runtime keeps records for an
//! account, which asked it to, and how much is done for each.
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
/// 		says: "Free while this is tried out. Backups are gone after 30 days."
/// 		backup_days: 30
/// 		plans: [{label: "trial", records_bytes: 50000000, calls: 50000}]
/// 	},
/// )}/>
/// ```
///
/// What an account has is all in its own partition, one row saying that it
/// asked, on which plan ([`KeptAccount`]) and how much was done for it this
/// month ([`KeptUsage`]). So nobody waits on another's count, and whatever
/// goes wrong in one is wrong in no other. The package's own tables hold a line
/// for each ([`KeptLine`]), to count them and to find them by
/// ([`AccountHost`]).
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let host = AccountHost::new(TableStore::temp(), HostTerms {
/// 	says: "Free while this is tried out.".into(),
/// 	plans: vec![HostPlan {
/// 		label: "trial".into(),
/// 		calls: 1,
/// 		..default()
/// 	}],
/// 	..default()
/// })?;
/// let ada = Did::parse("did:web:ada.example")?;
/// let tables = TableStore::temp();
/// let turn = async || host.terms().turn(&tables, KeptWork::Call).await;
/// turn().await?.refusal().xpect_some();
/// host.begin(&ada, &tables, "Free while this is tried out.").await?;
/// let call = turn().await?;
/// call.refusal().xpect_none();
/// call.count(100, 20).await?;
/// // that was all its plan allows in a month
/// turn().await?.refusal().xpect_some();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, Component, Serialize, Deserialize, Reflect,
)]
#[reflect(Component, Default)]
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
/// is written before the account is, so an ask cut short between the two leaves
/// a place taken and nothing kept, which the next finishes.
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
	/// Why the runtime does nothing new for it, where it does not.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub suspended: Option<HostSuspension>,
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
struct KeptBook {
	/// `None` once it ended, the counts staying.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	account: Option<KeptAccount>,
	/// The last month anything was done in.
	used: KeptUsage,
	/// The one before it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	before: Option<KeptUsage>,
}

/// One account a host keeps records for, a row of the package's own tables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct KeptLine {
	/// The account.
	pub did: Did,
	/// When it first asked.
	pub since: Timestamp,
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
	},
	/// Keep nothing for it any more, what it had having moved elsewhere or been
	/// erased.
	End,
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
	/// What was done for it this month.
	pub used: KeptUsage,
	/// What was in the last month before it that anything was.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<KeptUsage>,
	/// Why it does nothing new for it, `None` where it does.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub refusal: Option<SmolStr>,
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

/// One thing about to be done for an account ([`HostTerms::turn`]).
#[derive(Debug, Clone)]
pub struct KeptTurn {
	tables: TableStore,
	work: KeptWork,
	refusal: Option<HostRefusal>,
	records_bytes: u64,
	book: KeptBook,
	/// Of the row it was read from.
	cid: Option<Cid>,
	/// The month it is done in.
	month: SmolStr,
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
	fn table_name() -> SmolStr { "kept-account".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl KeptBook {
	const KEY: &'static str = "self";

	async fn read(tables: &TableStore) -> Result<(Self, Option<Cid>)> {
		tables
			.table::<Self>()
			.get_with_cid(Self::KEY)
			.await?
			.map(|(book, cid)| (book, Some(cid)))
			.unwrap_or_default()
			.xok()
	}

	/// This one with its count of `month` begun.
	fn in_month(mut self, month: &SmolStr) -> Self {
		if self.used.month != *month {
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
	fn table_name() -> SmolStr { "kept-accounts".into() }
	fn key(&self) -> TableKey { self.did.as_str().into() }
}

impl TableStoreRow for KeptCount {
	fn table_name() -> SmolStr { "kept-count".into() }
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

	/// Whether `plan` has no room for another of `work`.
	fn spent(&self, plan: &HostPlan, work: KeptWork) -> Option<HostRefusal> {
		let of_work = match work {
			KeptWork::Call => (self.calls, plan.calls, "calls"),
			KeptWork::Run => (self.runs, plan.runs, "timed runs"),
			KeptWork::Message => (self.messages, plan.messages, "messages"),
		};
		let of_bytes = (
			self.transfer_bytes(),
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

	/// Whether `work` may be done now for the account whose partition is
	/// `tables`.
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
		let month = KeptUsage::month(now);
		let (book, cid) = KeptBook::read(tables).await?;
		let book = book.in_month(&month);
		let plan = self.plan(book.account.as_ref());
		let refusal = match &book.account {
			None => HostRefusal::Unasked.xsome(),
			Some(KeptAccount {
				suspended: Some(suspended),
				..
			}) => HostRefusal::Suspended(suspended.clone()).xsome(),
			Some(_) => book.used.spent(plan, work),
		};
		KeptTurn {
			tables: tables.clone(),
			records_bytes: plan.records_bytes,
			work,
			refusal,
			book,
			cid,
			month,
		}
		.xok()
	}

	/// What this says to the account whose partition is `tables`.
	pub async fn standing(&self, tables: &TableStore) -> Result<HostStanding> {
		let turn = self.turn(tables, KeptWork::Call).await?;
		HostStanding {
			terms: self.clone(),
			plan: self.plan(turn.book.account.as_ref()).clone(),
			refusal: turn.refusal.map(|refusal| refusal.said()),
			account: turn.book.account,
			used: turn.book.used,
			before: turn.book.before,
		}
		.xok()
	}

	/// Do nothing new for the account whose partition is `tables`, for
	/// `reason`, which its person is told, or go on where that is `None`.
	///
	/// ## Errors
	/// Errors where it has no such account.
	pub async fn suspend(
		&self,
		tables: &TableStore,
		reason: Option<SmolStr>,
	) -> Result {
		let since = Timestamp::now();
		Self::change(tables, |account| {
			account.suspended = reason
				.clone()
				.map(|reason| HostSuspension { since, reason });
		})
		.await
	}

	/// Put the account whose partition is `tables` on the plan `label`.
	///
	/// ## Errors
	/// Errors where it has no such account or no such plan.
	pub async fn put_on(&self, tables: &TableStore, label: &str) -> Result {
		if !self.plans.iter().any(|plan| plan.label == label) {
			bevybail!(
				"no plan is named `{label}`, and these are: {}",
				self.plans
					.iter()
					.map(|plan| plan.label.as_str())
					.collect::<Vec<_>>()
					.join(", ")
			);
		}
		Self::change(tables, |account| account.plan = label.into()).await
	}

	async fn change(
		tables: &TableStore,
		change: impl Fn(&mut KeptAccount),
	) -> Result {
		KeptBook::change(tables, |book| match &mut book.account {
			Some(account) => {
				change(account);
				OK
			}
			None => bevybail!("this runtime keeps nothing for that account"),
		})
		.await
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
			.await?;
		tables.kept().await
	}
}

impl KeptTurn {
	/// Why it is not to be done, `None` where it is.
	pub fn refusal(&self) -> Option<&HostRefusal> { self.refusal.as_ref() }

	/// The most bytes of records the account may keep.
	pub fn records_bytes(&self) -> u64 { self.records_bytes }

	/// Count it done, the bytes that came and those answered: also where it was
	/// refused and something was answered all the same, though never for an
	/// account that did not ask, of which nothing is written.
	pub async fn count(self, received: usize, sent: usize) -> Result {
		if self.book.account.is_none() {
			return OK;
		}
		let table = self.tables.table::<KeptBook>();
		let mut book = self.book;
		book.used.add(self.work, received, sent);
		match table
			.put_if(book, Precondition::over(self.cid.as_ref()))
			.await
		{
			Ok(_) => OK,
			// another was counted meanwhile
			Err(err) if TableError::is_conflict(&err) => {
				ConflictRetry::default()
					.run(|| async {
						let (book, cid) = KeptBook::read(&self.tables).await?;
						let mut book = book.in_month(&self.month);
						book.used.add(self.work, received, sent);
						table
							.put_if(book, Precondition::over(cid.as_ref()))
							.await
							.map(|_| ())
					})
					.await
			}
			Err(err) => Err(err),
		}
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

	/// Keep records for the account `did`, whose partition is `tables`, from
	/// here on, its person having `agreed` to the terms they were shown. One
	/// kept already is answered as it is.
	///
	/// ## Errors
	/// Errors where the terms are others by now, or with a
	/// [`HostRefusal::Closed`] where it takes nobody new.
	pub async fn begin(
		&self,
		did: &Did,
		tables: &TableStore,
		agreed: &str,
	) -> Result<HostStanding> {
		let (book, _) = KeptBook::read(tables).await?;
		if book.account.is_none() {
			if agreed != self.terms.says {
				return Err(HttpError::new(
					StatusCode::CONFLICT,
					"what this site asks people to agree to has changed since \
					 it was shown, so read it again",
				)
				.into());
			}
			self.enlist(did).await?;
			let account = KeptAccount {
				since: Timestamp::now(),
				plan: self.terms.plans[0].label.clone(),
				agreed: agreed.into(),
				suspended: None,
			};
			KeptBook::change(tables, |book| {
				// one asked for from two devices at once stays as it was begun
				book.account.get_or_insert_with(|| account.clone());
				OK
			})
			.await?;
		}
		self.terms.standing(tables).await
	}

	/// Write the line of `did`, one place taken, unless it has one.
	async fn enlist(&self, did: &Did) -> Result {
		let lines = self.tables.table::<KeptLine>();
		let counts = self.tables.table::<KeptCount>();
		ConflictRetry::default()
			.run(|| async {
				if lines.get(did.as_str()).await?.is_some() {
					return OK;
				}
				let held = counts.get_with_cid(KeptCount::KEY).await?;
				let accounts =
					held.as_ref().map_or(0, |(count, _)| count.accounts);
				if !self.terms.is_open || accounts >= self.terms.most {
					return Err(HostRefusal::Closed.into());
				}
				let line = KeptLine {
					did: did.clone(),
					since: Timestamp::now(),
				};
				self.tables
					.apply(vec![
						lines.put_write(line, Precondition::Absent)?,
						counts.put_write(
							KeptCount {
								accounts: accounts + 1,
							},
							Precondition::over(
								held.as_ref().map(|(_, cid)| cid),
							),
						)?,
					])
					.await
			})
			.await
	}

	/// Keep nothing for `did` any more, whose partition is `tables` and holds
	/// no record of theirs, freeing its place. This month's count stays, so
	/// ending and asking again begins no plan afresh.
	pub async fn end(&self, did: &Did, tables: &TableStore) -> Result {
		KeptBook::change(tables, |book| {
			book.account = None;
			OK
		})
		.await?;
		let lines = self.tables.table::<KeptLine>();
		let counts = self.tables.table::<KeptCount>();
		ConflictRetry::default()
			.run(|| async {
				let Some((_, line)) = lines.get_with_cid(did.as_str()).await?
				else {
					return OK;
				};
				let held = counts.get_with_cid(KeptCount::KEY).await?;
				let accounts =
					held.as_ref().map_or(0, |(count, _)| count.accounts);
				self.tables
					.apply(vec![
						lines.remove_write(
							did.as_str(),
							Precondition::Matches(line),
						),
						counts.put_write(
							KeptCount {
								accounts: accounts.saturating_sub(1),
							},
							Precondition::over(
								held.as_ref().map(|(_, cid)| cid),
							),
						)?,
					])
					.await
			})
			.await
	}

	/// Each account kept, in the order of their dids, a page of them.
	pub async fn accounts(&self, scan: Scan) -> Result<TablePage<KeptLine>> {
		self.tables.table::<KeptLine>().scan(scan).await
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const SAYS: &str = "Free while this is tried out.";

	fn host(most: u64) -> AccountHost {
		AccountHost::new(TableStore::temp(), HostTerms {
			says: SAYS.into(),
			most,
			plans: vec![
				HostPlan {
					label: "trial".into(),
					calls: 2,
					transfer_bytes: 1_000,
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

	fn did(name: &str) -> Did {
		Did::parse(format!("did:web:{name}.example")).unwrap()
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
		let refusal = turn.refusal().cloned();
		if refusal.is_none() {
			turn.count(10, 10).await.unwrap();
		}
		refusal
	}

	const DECEMBER: &str = "2026-12-26T10:00:00.000Z";
	const JANUARY: &str = "2027-01-01T00:00:00.000Z";

	#[beet_core::test]
	async fn asking_twice_takes_one_place() {
		let host = host(1);
		let (ada, bea) = (TableStore::temp(), TableStore::temp());
		let asks = (0..4).map(|_| {
			let (host, ada) = (host.clone(), ada.clone());
			async move { host.begin(&did("ada"), &ada, SAYS).await }
		});
		for standing in async_ext::join_all(asks).await {
			standing.unwrap().account.xpect_some();
		}
		let refused = host.begin(&did("bea"), &bea, SAYS).await.unwrap_err();
		HostRefusal::of(&refused)
			.unwrap()
			.clone()
			.xpect_eq(HostRefusal::Closed);
		bea.tables().await.unwrap().xpect_empty();
		// a place given back is taken again, however often it is given
		host.end(&did("ada"), &ada).await.unwrap();
		host.end(&did("ada"), &ada).await.unwrap();
		host.begin(&did("bea"), &bea, SAYS).await.unwrap();
		host.accounts(default())
			.await
			.unwrap()
			.rows
			.into_iter()
			.map(|line| line.did)
			.collect::<Vec<_>>()
			.xpect_eq(vec![did("bea")]);
	}

	/// One account's ask failing at every write in turn, in its own partition
	/// or the package's tables, keeps nobody else from being taken, and is
	/// finished by the next with one place taken.
	#[beet_core::test]
	async fn one_that_fails_stops_no_other() {
		for writes in 0..2 {
			let host = host(2);
			let broken = FaultyTableStore::new(InMemoryTableStore::new());
			let ada = TableStore::new(broken.clone());
			let own = FaultyTableStore::new(InMemoryTableStore::new());
			let failing = AccountHost {
				tables: match writes {
					0 => TableStore::new(own.clone()),
					_ => host.tables.clone(),
				},
				..host.clone()
			};
			own.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
			broken.set_fault(TableOp::Put, Some(TableFault::Unavailable));
			failing.begin(&did("ada"), &ada, SAYS).await.unwrap_err();
			work(&host, &ada, KeptWork::Call, DECEMBER)
				.await
				.xpect_eq(Some(HostRefusal::Unasked));

			let bea = TableStore::temp();
			host.begin(&did("bea"), &bea, SAYS).await.unwrap();
			work(&host, &bea, KeptWork::Call, DECEMBER)
				.await
				.xpect_none();

			broken.set_fault(TableOp::Put, None);
			host.begin(&did("ada"), &ada, SAYS)
				.await
				.unwrap()
				.refusal
				.xpect_none();
			host.accounts(default())
				.await
				.unwrap()
				.rows
				.len()
				.xpect_eq(2);
			host.begin(&did("cy"), &TableStore::temp(), SAYS)
				.await
				.unwrap_err();
		}
	}

	#[beet_core::test]
	async fn nobody_agrees_to_what_they_were_not_shown() {
		let host = host(9);
		host.begin(&did("ada"), &TableStore::temp(), "Free for good.")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has changed since");
		host.accounts(default()).await.unwrap().rows.xpect_empty();
	}

	#[beet_core::test]
	async fn a_plan_holds_its_month() {
		let host = host(9);
		let ada = TableStore::temp();
		// nothing is counted, nor written, for one that never asked
		let turn = host.terms().turn(&ada, KeptWork::Run).await.unwrap();
		turn.count(10, 10).await.unwrap();
		ada.tables().await.unwrap().xpect_empty();

		let call = async |time| work(&host, &ada, KeptWork::Call, time).await;
		host.begin(&did("ada"), &ada, SAYS).await.unwrap();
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
		host.end(&did("ada"), &ada).await.unwrap();
		host.begin(&did("ada"), &ada, SAYS).await.unwrap();
		call(DECEMBER).await.xpect_some();
		// another plan has room at once, and the next month either
		host.terms().put_on(&ada, "more").await.unwrap();
		call(DECEMBER).await.xpect_none();
		host.terms().put_on(&ada, "trial").await.unwrap();
		host.terms().put_on(&ada, "none").await.unwrap_err();
		call(DECEMBER).await.xpect_some();
		call(JANUARY).await.xpect_none();
		let (book, _) = KeptBook::read(&ada).await.unwrap();
		(book.used.calls, book.before.unwrap().calls).xpect_eq((1, 3));
	}

	#[beet_core::test]
	async fn the_bytes_of_every_kind_of_work_are_one_count() {
		let host = host(9);
		let ada = TableStore::temp();
		host.begin(&did("ada"), &ada, SAYS).await.unwrap();
		let turn = host.terms().turn(&ada, KeptWork::Run).await.unwrap();
		// another counted meanwhile loses neither
		let other = host.terms().turn(&ada, KeptWork::Message).await.unwrap();
		turn.count(0, 400).await.unwrap();
		other.count(500, 100).await.unwrap();
		let standing = host.terms().standing(&ada).await.unwrap();
		(
			standing.used.runs,
			standing.used.messages,
			standing.used.calls,
		)
			.xpect_eq((1, 1, 0));
		standing
			.refusal
			.unwrap()
			.xpect_contains("bytes sent and received");
	}

	#[beet_core::test]
	async fn a_suspended_account_goes_on_when_let() {
		let host = host(9);
		let ada = TableStore::temp();
		let pause = async |reason: Option<&str>| {
			host.terms().suspend(&ada, reason.map(SmolStr::from)).await
		};
		pause("a test".xsome()).await.unwrap_err();
		host.begin(&did("ada"), &ada, SAYS).await.unwrap();
		pause("a test".xsome()).await.unwrap();
		// asking again lifts nothing
		host.begin(&did("ada"), &ada, SAYS)
			.await
			.unwrap()
			.refusal
			.unwrap()
			.xpect_contains("paused your account: a test.");
		pause(None).await.unwrap();
		work(&host, &ada, KeptWork::Call, DECEMBER)
			.await
			.xpect_none();
	}
}
