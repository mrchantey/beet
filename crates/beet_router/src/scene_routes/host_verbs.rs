//! The verbs of whoever runs a runtime that keeps records for the accounts
//! asking it to ([`HostTerms`]): `accounts`, `accounts/suspend`,
//! `accounts/resume`, `accounts/plan`, `accounts/export` and `accounts/end`.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Lists the accounts that asked a package's runtime to keep records as a json
/// array, any since ended with when,
/// in the order of their dids: each with its plan, whether it is suspended, the
/// bytes it keeps and what was done for it this month and the one before, so
/// what each costs is a sum over them. A line whose account is not there is
/// said so, ie one whose ask was cut short, and one that could not be read
/// holds back no other.
///
/// ```sh
/// beet --main=main.bsx --service-access=remote accounts
/// ```
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ListAccounts(
	/// The did to begin after, ie the last a list before this one gave.
	#[param]
	after: Option<String>,
	/// The most listed, a hundred where not said.
	#[param]
	limit: Option<usize>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	AccountReport::page(&cx.caller, after.as_deref(), limit)
		.await?
		.xref()
		.xmap(Response::with_json)
}

/// Does nothing new for the account `--did` until it is resumed, telling its
/// person `--reason`: none of its changes is made, no timer of its runs and no
/// vendor is answered for it, while it can still read, move and erase what is
/// kept.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn SuspendAccount(
	/// The account.
	#[param]
	did: String,
	/// Why, as its person is told.
	#[param]
	reason: String,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let account = HostVerbs::account(&cx.caller, &did).await?;
	account
		.host
		.suspend(&account.did, &account.tables, SmolStr::from(reason).xsome())
		.await?;
	account.answer().await
}

/// Goes on with the account `--did`, once suspended.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ResumeAccount(
	/// The account.
	#[param]
	did: String,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let account = HostVerbs::account(&cx.caller, &did).await?;
	account
		.host
		.suspend(&account.did, &account.tables, None)
		.await?;
	account.answer().await
}

/// Puts the account `--did` on the plan `--plan`, one of [`HostTerms::plans`],
/// at once.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn PlanAccount(
	/// The account.
	#[param]
	did: String,
	/// The plan's label.
	#[param]
	plan: String,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let account = HostVerbs::account(&cx.caller, &did).await?;
	account
		.host
		.put_on(&account.did, &account.tables, &plan)
		.await?;
	account.answer().await
}

/// Writes every record kept for the account `--did` to one SQLite file in a blob
/// store, a table a collection, for a person asking for theirs who has no
/// device to move them by. Nothing else of its partition goes along, ie what it
/// let a vendor be answered with.
///
/// ```sh
/// beet --main=main.bsx accounts/export --did=did:web:ada.example --dest=fs:exports --path=ada.db
/// ```
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ExportAccount(
	/// The account.
	#[param]
	did: String,
	/// The blob store the file is written to, ie `fs:exports`.
	#[param]
	dest: StoreUri,
	/// The file's path in `dest`, ie `ada.db`.
	#[param]
	path: String,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let account = HostVerbs::account(&cx.caller, &did).await?;
	if account.host.line(&account.did).await?.is_none() {
		bevybail!("`{did}` never asked this runtime to keep anything");
	}
	cfg_if! {
		if #[cfg(feature = "sqlite")] {
			let collections = account.records.collections();
			TableExport::new(account.tables.clone())
				.with_tables(
					collections
						.0
						.iter()
						.map(|kept| TableSpec::new(kept.name.as_str()))
						.collect(),
				)
				.run(&BlobStore::from_uri(&dest)?, &FwdPath::new(path)?)
				.await?
				.xref()
				.xmap(Response::with_json)
		} else {
			let _ = (dest, path);
			bevybail!(
				"`accounts/export` writes a SQLite file, which this build has \
				 no backend for (enable the `sqlite` feature)"
			)
		}
	}
}

/// Keeps nothing for the account `--did` from here on, its place free for
/// another. Its account at its PDS, the copy there and what its devices have
/// are its own and untouched.
///
/// Refused without `--erase` while any record of its is here, which its person
/// may still move or read.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn EndAccount(
	/// The account.
	#[param]
	did: String,
	/// Erase the records still here.
	#[param]
	erase: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let account = HostVerbs::account(&cx.caller, &did).await?;
	if account.host.line(&account.did).await?.is_none() {
		bevybail!("`{did}` never asked this runtime to keep anything");
	}
	if !erase && account.records.holds_any().await? {
		bevybail!(
			"`{did}` has records here still, which may be on their way to \
			 another runtime: suspend it and give its person time to move them, \
			 or erase them with `--erase`"
		);
	}
	ServeRecords::end_account(
		&cx.caller,
		&account.host,
		&account.did,
		&account.id,
		&account.records,
		erase,
	)
	.await?
	.xref()
	.xmap(Response::with_json)
}

struct HostVerbs;

/// One account as a verb reaches it.
struct HostVerbAccount {
	host: AccountHost,
	did: Did,
	/// Its partition.
	id: PartitionId,
	tables: TableStore,
	records: RuntimeRecords,
}

/// What a runtime keeps and did for one account, one line of
/// [`ListAccounts`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountReport {
	/// The account.
	pub did: Did,
	/// When it first asked, since it last ended.
	pub since: Timestamp,
	/// When it ended, `None` while it is kept.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ended: Option<Timestamp>,
	/// The bytes of records it keeps, `None` where it could not be read.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub bytes: Option<u64>,
	/// The plan it is on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub plan: Option<SmolStr>,
	/// That nothing new is done for it, and why.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub suspended: Option<HostSuspension>,
	/// What was done for it this month.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub used: Option<KeptUsage>,
	/// What was in the month before, where anything was.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub before: Option<KeptUsage>,
	/// What is wrong with it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fault: Option<String>,
}

impl HostVerbs {
	async fn host(caller: &AsyncEntity) -> Result<AccountHost> {
		AccountHost::of(caller).await?.ok_or_else(|| {
			bevyhow!(
				"this package keeps its users' records for anybody: spread \
				 `HostTerms` beside its `RuntimeTableStore` to keep them for \
				 those that ask"
			)
		})
	}

	async fn account(
		caller: &AsyncEntity,
		did: &str,
	) -> Result<HostVerbAccount> {
		let host = Self::host(caller).await?;
		let did = Did::parse(did)?;
		let (id, tables, records) = Self::kept(caller, &did).await?;
		HostVerbAccount {
			host,
			did,
			id,
			tables,
			records,
		}
		.xok()
	}

	/// The partition of `did` and the records in it.
	async fn kept(
		caller: &AsyncEntity,
		did: &Did,
	) -> Result<(PartitionId, TableStore, RuntimeRecords)> {
		let package = PackageCollections::of(caller).await?;
		let id = RuntimeTableStore::partition_id(did, &package.package)?;
		let tables = RuntimeTableStore::resolve(caller)
			.await?
			.partition(id.clone())?;
		let records = RuntimeRecords::new(tables.clone(), &package.collections);
		(id, tables, records).xok()
	}
}

impl AccountReport {
	/// The most accounts one page tells of, where it does not say.
	const PAGE: usize = 100;
	/// How long one is waited for.
	const READ_WITHIN: Duration = Duration::from_secs(10);
	/// How many are read at once.
	const READ_AT_ONCE: usize = 8;

	/// Those that ever asked `caller`'s package's runtime to keep records, in
	/// the order of
	/// their dids, at most `limit` of them after the did `after`.
	///
	/// ## Errors
	/// Errors where it keeps them for anybody.
	pub async fn page(
		caller: &AsyncEntity,
		after: Option<&str>,
		limit: Option<usize>,
	) -> Result<Vec<Self>> {
		let host = HostVerbs::host(caller).await?;
		let scan = Scan::default().limit(limit.unwrap_or(Self::PAGE));
		let scan = match after {
			Some(after) => scan.after(after),
			None => scan,
		};
		let lines = host.accounts(scan).await?.rows;
		async_ext::join_all_bounded(
			Self::READ_AT_ONCE,
			lines.into_iter().map(|line| {
				let (caller, host) = (caller.clone(), host.clone());
				async move { Self::read(&caller, &host, line).await }
			}),
		)
		.await
		.xok()
	}

	/// That of `line`'s, what is wrong with it told rather than raised.
	async fn read(
		caller: &AsyncEntity,
		host: &AccountHost,
		line: KeptLine,
	) -> Self {
		let read = async {
			let (_, tables, _) = HostVerbs::kept(caller, &line.did).await?;
			host.standing(&line.did, &tables).await
		};
		// one that never answers holds back no other
		let read = async {
			async_ext::timeout(Self::READ_WITHIN, read)
				.await
				.unwrap_or_else(|_| Err(bevyhow!("it does not answer")))
		};
		let empty = Self {
			did: line.did.clone(),
			since: line.since,
			ended: line.ended,
			bytes: None,
			plan: None,
			suspended: None,
			used: None,
			before: None,
			fault: None,
		};
		match read.await {
			Err(err) => Self {
				fault: err.to_string().xsome(),
				..empty
			},
			Ok(HostStanding { account: None, .. }) if line.ended.is_none() => {
				Self {
					fault: "it asked or ended and was never heard to the end"
						.to_string()
						.xsome(),
					..empty
				}
			}
			Ok(standing) => Self {
				bytes: standing.bytes.xsome(),
				plan: standing.account.map(|account| account.plan),
				suspended: standing.suspended,
				used: standing.used.xsome(),
				before: standing.before,
				..empty
			},
		}
	}
}

impl HostVerbAccount {
	/// What its person would be told now.
	async fn answer(&self) -> Result<Response> {
		self.host
			.standing(&self.did, &self.tables)
			.await?
			.xref()
			.xmap(Response::with_json)
	}
}
