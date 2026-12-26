//! What a [`PdsHost`]'s accounts owe others, handed on.
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// How handing something to another host went.
enum Handed {
	/// They have it, or never will want it.
	Done,
	/// They could not be reached, or asked for later.
	Later,
}

impl PdsHost {
	/// How often a relay is told there is something here to read.
	const CRAWL_EVERY: Duration = Duration::from_mins(20);

	/// How long after it was noted an account is looked at, whatever became
	/// of the call that noted it.
	const NOTED: Duration = Duration::from_mins(1);
	/// How long one note stands for an account's later writes, each with the
	/// rest of [`NOTED`](Self::NOTED) to land before it is looked at.
	const STANDS: Duration = Duration::from_secs(30);
	/// How long after its last write an account owing nothing is looked at
	/// once more, for the files no record took up, and forgotten.
	const FORGET: Duration =
		HostedPds::UNREFERENCED.saturating_add(Duration::from_hours(1));

	/// Note that `did` is about to owe someone something, before it does:
	/// [`settle_owed`](Self::settle_owed) hands it on once the caller is
	/// answered, and [`tend`](Self::tend) where this host stops first.
	pub(super) async fn expects(&self, did: &Did) -> Result {
		let now = Timestamp::now();
		let stands = lock(&self.memory.noted)
			.get(did)
			.is_some_and(|noted| now < *noted + Self::STANDS);
		if !stands {
			self.rows()
				.table()
				.put(HostedDue {
					did: did.clone(),
					noted: now,
					due: now + Self::NOTED,
				})
				.await?;
			// the note outlives this machine wherever the write does
			self.rows().kept().await?;
			let mut noted = lock(&self.memory.noted);
			if noted.len() >= HostMemory::MOST {
				noted.clear();
			}
			noted.insert(did.clone(), now);
		}
		lock(&self.memory.unsettled).insert(did.clone());
		OK
	}

	/// Settle each account written to since this was last called, what the
	/// server does once it has answered.
	pub async fn settle_owed(&self) -> Result {
		let owing = core::mem::take(&mut *lock(&self.memory.unsettled));
		let settled = self.settle_all(owing).await;
		self.send_resets().await;
		settled
	}

	/// What a host does each minute, whatever it is asked: settle every
	/// account whose time has come, among them any this host or the one
	/// before it was stopped amid, and remove what has lapsed.
	pub async fn tend(&self) -> Result { self.tend_by(Timestamp::now()).await }

	/// [`tend`](Self::tend) every account due by `now`.
	pub(super) async fn tend_by(&self, now: Timestamp) -> Result {
		let table = self.rows().table::<HostedDue>();
		let mut cursor = None;
		let mut due = Vec::new();
		loop {
			let page = table
				.scan_index(
					HostedDue::DUE,
					IndexScan::default()
						.through([Value::from_serde(&now)?])
						.with_cursor(cursor),
				)
				.await?;
			due.extend(page.rows.into_iter().map(|row| row.did));
			cursor = page.cursor;
			if cursor.is_none() {
				break;
			}
		}
		let settled = self.settle_all(due).await;
		self.sweep(None).await?;
		settled
	}

	async fn settle_all(&self, dids: impl IntoIterator<Item = Did>) -> Result {
		let mut told = false;
		let mut first = OK;
		for did in dids {
			match self.settle_noted(&did).await {
				Ok(settled) => told |= settled,
				// one that fails is tried again when it is next due, and
				// holds up no other
				Err(err) => {
					warn!("settling {did}: {err}");
					if first.is_ok() {
						first = Err(err);
					}
				}
			}
		}
		if told {
			self.request_crawl().await;
		}
		first
	}

	/// Settle `did` and note when it is next looked at, answering whether
	/// the network was told anything.
	async fn settle_noted(&self, did: &Did) -> Result<bool> {
		let table = self.rows().table::<HostedDue>();
		// read first: a note made since is of a write this may miss
		let noted = table.get_with_cid(did.as_str()).await?;
		if !self
			.rows()
			.table::<HostedListing>()
			.exists(did.as_str())
			.await?
		{
			// noted by a call that was refused or stopped before it claimed
			// anything, or has yet to
			if let Some((row, cid)) = noted
				&& row.due <= Timestamp::now()
			{
				table
					.remove_if(did.as_str(), Precondition::Matches(cid))
					.await?;
			}
			return Ok(false);
		}
		let settled = self.settle(did).await;
		let Some((mut row, cid)) = noted else {
			return settled.map(|settled| settled.told);
		};
		let now = Timestamp::now();
		let forget = row.noted + Self::FORGET;
		let write = match &settled {
			Err(_) => {
				row.due = now + Self::NOTED;
				table.put_write(row, Precondition::Matches(cid))?
			}
			Ok(Settled { next: None, .. }) if forget <= now => {
				self.sweep(Some(did)).await?;
				// what it removed leaves the bucket it is kept in too
				self.partition(did)?.compact().await?;
				table.remove_write(did.as_str(), Precondition::Matches(cid))
			}
			Ok(Settled { next, .. }) => {
				// a later write may stand by the same note
				let look = row.noted + Self::NOTED;
				let quiet = if now < look { look } else { forget };
				row.due = next.map_or(quiet, |next| next.min(quiet));
				table.put_write(row, Precondition::Matches(cid))?
			}
		};
		match self.rows().apply(vec![write]).await {
			Err(err) if TableError::is_conflict(&err) => {}
			other => other?,
		}
		settled.map(|settled| settled.told)
	}

	/// Hand on what the account `did` owes: its events numbered and told to
	/// the network, and news of its spaces to whoever is waiting on it.
	pub async fn settle(&self, did: &Did) -> Result<Settled> {
		self.finish(did).await?;
		let rows = self.partition(did)?;
		let owed = rows.table::<OwedEvent>().get_all().await?;
		let told = !owed.is_empty();
		if told {
			// nothing is told that a lost machine could take back
			rows.kept().await?;
			self.log().number(did, &owed, Timestamp::now()).await?;
			self.rows().kept().await?;
			let table = rows.table::<OwedEvent>();
			rows.apply(
				owed.iter()
					.map(|event| {
						table.remove_write(event.key(), Precondition::Any)
					})
					.collect(),
			)
			.await?;
		}
		if self.listing(did).await?.status == AccountStatus::Deleted
			&& rows.table::<HostedKeys>().exists(HostedKeys::KEY).await?
		{
			self.account(did).await?.finish_deletion().await?;
			self.forget_keys(did);
		}
		let next = [
			self.settle_updates(&rows, false).await?,
			self.settle_notices(&rows).await?,
			self.settle_revocations(did, &rows).await?,
		]
		.into_iter()
		.flatten()
		.min();
		Settled { told, next }.xok()
	}

	/// Tell each space created here by another account of `did`'s repo in
	/// it, before `did`'s write is answered: a reader told of the write
	/// finds it listed.
	pub(super) async fn tell_neighbors(&self, did: &Did) -> Result {
		self.settle_updates(&self.partition(did)?, true).await?;
		OK
	}

	/// Tell the host of each space the account's repo moved in, answering
	/// when to try again. `near` tells only spaces created here.
	async fn settle_updates(
		&self,
		rows: &TableStore,
		near: bool,
	) -> Result<Option<Timestamp>> {
		let table = rows.table::<OwedUpdate>();
		let owed = table.get_all().await?;
		if owed.is_empty() {
			return Ok(None);
		}
		let now = Timestamp::now();
		let mut next = None;
		for owed in owed {
			let authority = &owed.space.authority;
			let here = self.is_open(authority).await?;
			// one not open here is not yet this host's to speak for
			if !here && (near || !self.is_open(&owed.repo).await?) {
				continue;
			}
			if owed.delivery.due > now {
				Self::sooner(&mut next, owed.delivery.due);
				continue;
			}
			rows.kept().await?;
			let handed = match here {
				true => {
					self.expects(authority).await?;
					match self
						.account(authority)
						.await?
						.record_writer(&owed.space, owed.writer()?)
						.await
					{
						// the space is gone, or no longer theirs to write
						Err(err) if PdsRefusal::of(&err).is_some() => {
							Handed::Done
						}
						other => {
							other?;
							// struck off only once whoever holds this next
							// knows it too
							self.account(authority)
								.await?
								.rows()
								.kept()
								.await?;
							Handed::Done
						}
					}
				}
				false => {
					self.tell_authority(&owed).await.unwrap_or_else(|err| {
						debug!("telling the host of `{}`: {err}", owed.space);
						Handed::Later
					})
				}
			};
			let retry =
				Self::handed(&table, &owed, handed, |delivery| OwedUpdate {
					delivery,
					..owed.clone()
				})
				.await?;
			if let Some(due) = retry {
				Self::sooner(&mut next, due);
			}
		}
		next.xok()
	}

	async fn tell_authority(&self, owed: &OwedUpdate) -> Result<Handed> {
		let service = Self::space_audience(&owed.space.authority);
		self.call_service(
			&owed.repo,
			&service,
			nsid!("com.atproto.space.notifyRepoUpdate"),
			value!({
				"space": (owed.space.to_string()),
				"repo": (owed.repo.as_str()),
				"repoRev": (owed.rev.to_string()),
				"data": (AtprotoValue::from_serde(&owed.data)?.into_wire()),
			}),
		)
		.await
	}

	/// Tell each syncer the news of a space owed it.
	async fn settle_notices(
		&self,
		rows: &TableStore,
	) -> Result<Option<Timestamp>> {
		let table = rows.table::<OwedNotice>();
		let now = Timestamp::now();
		let mut next = None;
		for owed in table.get_all().await? {
			if owed.delivery.due > now {
				Self::sooner(&mut next, owed.delivery.due);
				continue;
			}
			rows.kept().await?;
			let request = Request::post(format!(
				"{}{}",
				owed.endpoint,
				Nsid::xrpc_path(SpaceSyncer::NOTIFY_SPACE_UPDATE)
			))
			.with_json_body(&owed.body)?;
			let handed = self.hand(request).await;
			let retry =
				Self::handed(&table, &owed, handed, |delivery| OwedNotice {
					delivery,
					..owed.clone()
				})
				.await?;
			if let Some(due) = retry {
				Self::sooner(&mut next, due);
			}
		}
		next.xok()
	}

	/// Tell the host of each repo in a space which credentials were ended.
	async fn settle_revocations(
		&self,
		did: &Did,
		rows: &TableStore,
	) -> Result<Option<Timestamp>> {
		let table = rows.table::<OwedRevocation>();
		let now = Timestamp::now();
		let mut next = None;
		for owed in table.get_all().await? {
			if owed.delivery.due > now {
				Self::sooner(&mut next, owed.delivery.due);
				continue;
			}
			let handed = match self.is_open(&owed.repo).await? {
				// the row that ended them is asked of each read here
				true => Handed::Done,
				false => {
					self.tell_revoked(did, &owed).await.unwrap_or(Handed::Later)
				}
			};
			let retry = Self::handed(&table, &owed, handed, |delivery| {
				OwedRevocation {
					delivery,
					..owed.clone()
				}
			})
			.await?;
			if let Some(due) = retry {
				Self::sooner(&mut next, due);
			}
		}
		next.xok()
	}

	async fn tell_revoked(
		&self,
		did: &Did,
		owed: &OwedRevocation,
	) -> Result<Handed> {
		let endpoint =
			self.document(&owed.repo, false).await?.pds_endpoint()?;
		let lxm = nsid!("com.atproto.space.notifyCredentialsRevoked");
		let request =
			Request::post(format!("{endpoint}{}", Nsid::xrpc_path(&lxm)))
				.with_header_raw(
					"authorization",
					&self.service_auth(did, owed.repo.as_str(), lxm).await?,
				)
				.with_json_body(&value!({
					"space": (owed.space.to_string()),
					"credentials": (Value::from_serde(&owed.credentials)?),
				}))?;
		self.hand(request).await.xok()
	}

	/// Call `lxm` of `service` as `did`.
	async fn call_service(
		&self,
		did: &Did,
		service: &str,
		lxm: Nsid,
		body: Value,
	) -> Result<Handed> {
		let endpoint = self.service_endpoint(service).await?;
		let request =
			Request::post(format!("{endpoint}{}", Nsid::xrpc_path(&lxm)))
				.with_header_raw(
					"authorization",
					&self.service_auth(did, service, lxm).await?,
				)
				.with_json_body(&body)?;
		self.hand(request).await.xok()
	}

	/// The header `did` calls `lxm` at `aud` with, good for a minute.
	pub(super) async fn service_auth(
		&self,
		did: &Did,
		aud: &str,
		lxm: Nsid,
	) -> Result<String> {
		format!(
			"{} {}",
			ServiceAuth::SCHEME,
			self.service_token(did, aud, lxm, None).await?
		)
		.xok()
	}

	/// The token `did` calls `lxm` at `aud` with, good until `exp` or a
	/// minute.
	pub(super) async fn service_token(
		&self,
		did: &Did,
		aud: &str,
		lxm: Nsid,
		exp: Option<u64>,
	) -> Result<String> {
		let mut auth =
			ServiceAuth::new(did.clone(), aud, lxm, Timestamp::now());
		if let Some(exp) = exp {
			auth.exp = exp;
		}
		auth.sign(&self.keys(did).await?.signing)
	}

	async fn hand(&self, request: Request) -> Handed {
		match self.outbound().send(request).await {
			Ok(response) if response.status().is_ok() => Handed::Done,
			Ok(response)
				if response.status().is_server_error()
					|| matches!(
						response.status(),
						StatusCode::TOO_MANY_REQUESTS
							| StatusCode::REQUEST_TIMEOUT
					) =>
			{
				Handed::Later
			}
			// they said no, and will again
			Ok(_) => Handed::Done,
			Err(err) if PdsRefusal::of(&err).is_some() => Handed::Done,
			Err(_) => Handed::Later,
		}
	}

	/// Strike `owed` off, or put it off with `later`, unless something newer
	/// took its place meanwhile; answers when it is next tried.
	async fn handed<T: TableStoreRow + Clone + PartialEq>(
		table: &Table<T>,
		owed: &T,
		handed: Handed,
		later: impl Fn(Delivery) -> T,
	) -> Result<Option<Timestamp>>
	where
		T: Delivered,
	{
		let Some((held, cid)) = table.get_with_cid(owed.key()).await? else {
			return Ok(None);
		};
		if &held != owed {
			return Some(held.delivery().due).xok();
		}
		let next = match handed {
			Handed::Done => None,
			Handed::Later => owed.delivery().again(Timestamp::now()),
		};
		let precondition = Precondition::Matches(cid);
		let due = next.as_ref().map(|delivery| delivery.due);
		let written = match next {
			Some(delivery) => table
				.put_if(later(delivery), precondition)
				.await
				.map(|_| ()),
			None => table.remove_if(owed.key(), precondition).await,
		};
		match written {
			// whatever replaced it is due in its own time
			Err(err) if TableError::is_conflict(&err) => {
				Some(Timestamp::now()).xok()
			}
			other => {
				other?;
				due.xok()
			}
		}
	}

	fn sooner(next: &mut Option<Timestamp>, due: Timestamp) {
		*next = Some(next.map_or(due, |next| next.min(due)));
	}

	/// Tell each relay there is something here to read, now and then.
	async fn request_crawl(&self) {
		let now = Timestamp::now();
		{
			let mut crawled = lock(&self.memory.crawled);
			if crawled.is_some_and(|last| now < last + Self::CRAWL_EVERY) {
				return;
			}
			*crawled = Some(now);
		}
		let Some(hostname) = Url::parse(self.url())
			.ok()
			.and_then(|url| url.authority().map(str::to_string))
		else {
			return;
		};
		for relay in &self.options().relays {
			let asked = async {
				self.outbound()
					.send(
						Request::post(format!(
							"{}/xrpc/com.atproto.sync.requestCrawl",
							relay.trim_end_matches('/')
						))
						.with_json_body(
							&value!({ "hostname": (hostname.as_str()) }),
						)?,
					)
					.await?
					.into_result()
					.await
			};
			if let Err(err) = asked.await {
				warn!("asking {relay} to read this host: {err}");
			}
		}
	}

	/// Remove what has lapsed: from the host's rows, and from `did`'s its
	/// files no record took up besides.
	pub async fn sweep(&self, did: Option<&Did>) -> Result {
		let now = Timestamp::now();
		let Some(did) = did else {
			self.log().trim(now).await?;
			let rows = self.rows();
			Self::sweep_table::<AppRequest>(rows, |row| row.expiry <= now)
				.await?;
			Self::sweep_table::<HostedCode>(rows, |row| row.expiry <= now)
				.await?;
			Self::sweep_table::<HostedTries>(rows, |row| row.expiry <= now)
				.await?;
			return Self::sweep_table::<AppCode>(rows, |row| row.expiry <= now)
				.await;
		};
		let account = self.account(did).await?;
		let rows = account.rows();
		Self::sweep_table::<HostedSignIn>(rows, |row| row.expiry <= now)
			.await?;
		Self::sweep_table::<HostedCode>(rows, |row| row.expiry <= now).await?;
		Self::sweep_table::<HostedCredential>(rows, |row| row.expiry <= now)
			.await?;
		Self::sweep_table::<HostedDelegation>(rows, |row| row.expiry <= now)
			.await?;
		Self::sweep_table::<SpentToken>(rows, |row| row.expiry <= now).await?;
		Self::sweep_table::<HostedExport>(rows, |row| row.expiry <= now)
			.await?;
		// kept until a space's next write would have said it lapsed
		let lapsed = now - Duration::from_hours(72);
		Self::sweep_table::<HostedRegistration>(rows, |row| {
			row.expiry <= lapsed
		})
		.await?;
		account.sweep(now).await?;
		OK
	}

	async fn sweep_table<T: TableStoreRow>(
		rows: &TableStore,
		lapsed: impl Fn(&T) -> bool,
	) -> Result {
		let table = rows.table::<T>();
		for row in table.get_all().await? {
			if lapsed(&row) {
				table.remove(row.key()).await?;
			}
		}
		OK
	}
}

/// What settling an account did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settled {
	/// Whether the network was told anything.
	pub told: bool,
	/// When something it still owes is next tried.
	pub next: Option<Timestamp>,
}

/// Something owed to another host.
trait Delivered {
	fn delivery(&self) -> &Delivery;
}
impl Delivered for OwedUpdate {
	fn delivery(&self) -> &Delivery { &self.delivery }
}
impl Delivered for OwedNotice {
	fn delivery(&self) -> &Delivery { &self.delivery }
}
impl Delivered for OwedRevocation {
	fn delivery(&self) -> &Delivery { &self.delivery }
}
