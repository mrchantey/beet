//! The verbs of whoever runs a runtime that keeps records for the accounts
//! asking it to ([`HostTerms`]): `accounts`, `accounts/suspend`,
//! `accounts/resume`, `accounts/plan` and `accounts/end`.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Lists the accounts a package's runtime keeps records for as a json array,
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
		.terms()
		.suspend(&account.tables, SmolStr::from(reason).xsome())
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
	account.host.terms().suspend(&account.tables, None).await?;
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
	account.host.terms().put_on(&account.tables, &plan).await?;
	account.answer().await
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
	if !erase && account.records.is_keeping_any().await? {
		bevybail!(
			"`{did}` keeps records here still: suspend it and give its person \
			 time to move them, or erase them with `--erase`"
		);
	}
	ServeRecords::end_account(
		&cx.caller,
		&account.host,
		&account.did,
		&account.id,
		&account.records,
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
	/// When it first asked.
	pub since: Timestamp,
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
	/// What was in the last month before that anything was.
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
	/// How many are read at once.
	const READ_AT_ONCE: usize = 8;

	/// Those `caller`'s package's runtime keeps records for, in the order of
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
				let (caller, terms) = (caller.clone(), host.terms().clone());
				async move { Self::read(&caller, &terms, line).await }
			}),
		)
		.await
		.xok()
	}

	/// That of `line`'s, what is wrong with it told rather than raised.
	async fn read(
		caller: &AsyncEntity,
		terms: &HostTerms,
		line: KeptLine,
	) -> Self {
		let read = async {
			let (_, tables, records) =
				HostVerbs::kept(caller, &line.did).await?;
			let standing = terms.standing(&tables).await?;
			let kept = records.manage(RuntimeVerb::Standing).await?;
			Ok::<_, BevyError>((standing, kept.bytes))
		};
		let empty = Self {
			did: line.did.clone(),
			since: line.since,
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
			Ok((HostStanding { account: None, .. }, _)) => Self {
				fault: "it asked and was never heard to the end"
					.to_string()
					.xsome(),
				..empty
			},
			Ok((standing, bytes)) => {
				let account = standing.account;
				Self {
					bytes: bytes.xsome(),
					plan: standing.plan.label.xsome(),
					suspended: account.and_then(|account| account.suspended),
					used: standing.used.xsome(),
					before: standing.before,
					..empty
				}
			}
		}
	}
}

impl HostVerbAccount {
	/// What its person would be told now.
	async fn answer(&self) -> Result<Response> {
		Response::with_json(&self.host.terms().standing(&self.tables).await?)
	}
}
