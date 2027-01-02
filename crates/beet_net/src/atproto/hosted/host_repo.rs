//! A [`PdsHost`]'s public repos, as their owners write them and the network
//! reads them.
use super::host_auth::*;
use super::pds_call::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// What a call asks to write.
pub(super) struct AskedWrites {
	pub writes: Vec<(RecordWrite, Option<Precondition>)>,
	/// The commit it must follow.
	pub swap: Option<Cid>,
}

impl AskedWrites {
	/// The most writes one call may ask for.
	const MOST: usize = 200;

	/// Read what the call `method`, ie `putRecord`, asks.
	pub fn read(method: &str, input: &PdsInput) -> Result<Self> {
		if input.0["validate"].as_bool().ok() == Some(true) {
			return Err(PdsRefusal::invalid(
				"this host reads no lexicon to validate a record by",
			)
			.into());
		}
		let cid = |name: &str| input.need(name, Cid::parse);
		let collection = || input.need("collection", Nsid::parse);
		let rkey = || input.need("rkey", Rkey::parse);
		let value = || {
			input.read("record", |value| AtprotoValue::from_wire(value.clone()))
		};
		let swap = match &input.0["swapCommit"] {
			Value::Null => None,
			_ => Some(cid("swapCommit")?),
		};
		// a swap naming no record means there is to be none
		let swap_record = || -> Result<Precondition> {
			match input.0.get("swapRecord") {
				None => Ok(Precondition::Any),
				Some(Value::Null) => Ok(Precondition::Absent),
				Some(_) => cid("swapRecord")?.xmap(Precondition::Matches).xok(),
			}
		};
		let writes = match method {
			"createRecord" => vec![(
				RecordWrite::Create {
					collection: collection()?,
					record: Rkeyed::new(
						match input.text("rkey") {
							Some(_) => rkey()?,
							None => Self::next_rkey(0)?,
						},
						value()?,
					),
				},
				None,
			)],
			"putRecord" => vec![(
				RecordWrite::Update {
					collection: collection()?,
					record: Rkeyed::new(rkey()?, value()?),
				},
				Some(swap_record()?),
			)],
			"deleteRecord" => vec![(
				RecordWrite::Delete {
					collection: collection()?,
					rkey: rkey()?,
				},
				Some(match swap_record()? {
					// there being nothing to delete is no reason not to
					Precondition::Absent => Precondition::Any,
					other => other,
				}),
			)],
			_ => input
				.list("writes")?
				.iter()
				.enumerate()
				.map(|(index, write)| Self::one(index, write))
				.collect::<Result<_>>()?,
		};
		if writes.len() > Self::MOST {
			return Err(PdsRefusal::invalid(format!(
				"a call writes at most {} records",
				Self::MOST
			))
			.into());
		}
		Self { writes, swap }.xok()
	}

	fn one(
		index: usize,
		write: &Value,
	) -> Result<(RecordWrite, Option<Precondition>)> {
		let write = PdsInput(write.clone());
		let collection = write.need("collection", Nsid::parse)?;
		let value = || {
			write.read("value", |value| AtprotoValue::from_wire(value.clone()))
		};
		let rkey = || write.need("rkey", Rkey::parse);
		let kind = write.required("$type")?;
		match kind.rsplit('#').next().unwrap_or_default() {
			"create" => RecordWrite::Create {
				collection,
				record: Rkeyed::new(
					match write.text("rkey") {
						Some(_) => rkey()?,
						None => Self::next_rkey(index)?,
					},
					value()?,
				),
			},
			"update" => RecordWrite::Update {
				collection,
				record: Rkeyed::new(rkey()?, value()?),
			},
			"delete" => RecordWrite::Delete {
				collection,
				rkey: rkey()?,
			},
			_ => {
				return Err(PdsRefusal::invalid(format!(
					"`{kind}` is no kind of write"
				))
				.into());
			}
		}
		.xmap(|write| (write, None))
		.xok()
	}

	/// A key for the `index`th record a call creates without one, each later
	/// than the last.
	fn next_rkey(index: usize) -> Result<Rkey> {
		let tid = (0..index).fold(Tid::now(), |tid, _| Tid::after(tid));
		Rkey::parse(&tid.to_string())
	}

	/// The verb of `write` as a scope grants it.
	pub fn action(write: &RecordWrite) -> &'static str {
		match write {
			RecordWrite::Create { .. } => "create",
			RecordWrite::Update { .. } => "update",
			RecordWrite::Delete { .. } => "delete",
		}
	}

	/// The answer to a call that asked for them and got `written`.
	pub fn answer(method: &str, written: &HostedWrite) -> Response {
		let one = |record: &Option<StrongRef>| match record {
			Some(record) => value!({
				"uri": (record.uri.to_string()),
				"cid": (record.cid.as_str()),
				"validationStatus": "unknown",
			}),
			None => value!({}),
		};
		let mut answer = match (method, written.records.as_slice()) {
			("applyWrites", records) => value!({
				"results": (Value::List(
					records
						.iter()
						.map(one)
						.collect()
				)),
			}),
			(_, [record]) => one(record),
			_ => value!({}),
		};
		if let (Value::Map(answer), Some((cid, rev))) =
			(&mut answer, &written.commit)
		{
			answer.insert(
				"commit",
				value!({ "cid": (cid.as_str()), "rev": (rev.to_string()) }),
			);
		}
		PdsAnswer::json(answer)
	}
}

/// Who asks for an account's public repo.
pub(super) struct RepoReader {
	pub pds: HostedPds,
	/// Whether it is their own, which they read whatever its standing.
	owner: bool,
}

impl RepoReader {
	/// Wait until what was read would outlive this machine, before anyone
	/// but its owner is told of it.
	pub async fn kept(&self) -> Result {
		match self.owner {
			true => OK,
			false => self.pds.rows().kept().await,
		}
	}
}

impl PdsHost {
	/// The media type of a repo's archive.
	const CAR: &'static str = RepoCar::MEDIA_TYPE;

	/// The public repo of `did` as `call` may read it: anyone's where the
	/// account is open, else its owner's.
	pub(super) async fn repo_reader(
		&self,
		call: &PdsCall,
		did: &Did,
	) -> Result<RepoReader> {
		let refusal = match self.open_account(did).await {
			Ok(pds) => return RepoReader { pds, owner: false }.xok(),
			Err(err) => err,
		};
		if call.header("authorization").is_some()
			&& self.any_caller(call).await?.did == *did
		{
			return RepoReader {
				pds: self.account(did).await?,
				owner: true,
			}
			.xok();
		}
		Err(refusal)
	}

	/// The answer to `method` of `com.atproto.repo`, `None` for one this
	/// host does not have.
	pub(super) async fn repo_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		match method {
			"createRecord" | "putRecord" | "deleteRecord" | "applyWrites" => {
				self.write_records(method, call).await?
			}
			"uploadBlob" => self.upload_blob(call).await?,
			"getRecord" => self.get_record(call).await?,
			"listRecords" => self.list_records(call).await?,
			"describeRepo" => self.describe_repo(call).await?,
			"importRepo" => self.import_repo(call).await?,
			"listMissingBlobs" => self.list_missing_blobs(call).await?,
			_ => return Ok(None),
		}
		.xmap(Some)
		.xok()
	}

	async fn write_records(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Response> {
		let caller = self.caller(call).await?;
		let input = call.input()?;
		self.check_own(&caller, input.required("repo")?).await?;
		let asked = AskedWrites::read(method, &input)?;
		for (write, _) in &asked.writes {
			// a put may do either
			let actions: &[&str] = match write {
				RecordWrite::Update { .. } if method == "putRecord" => {
					&["create", "update"]
				}
				write => &[AskedWrites::action(write)],
			};
			for action in actions {
				caller.repo(action, write.collection())?;
			}
		}
		let written = self
			.account(&caller.did)
			.await?
			.write(&asked.writes, asked.swap.as_ref())
			.await?;
		AskedWrites::answer(method, &written).xok()
	}

	/// Refuse a call naming a repo other than its caller's.
	pub(super) async fn check_own(
		&self,
		caller: &PdsCaller,
		repo: &str,
	) -> Result {
		let own = match repo.starts_with("did:") {
			true => repo == caller.did.as_str(),
			false => self.find(repo).await? == caller.did,
		};
		match own {
			true => OK,
			false => Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!("{} writes no repo but its own", caller.did),
			)
			.into()),
		}
	}

	async fn upload_blob(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		let media = call
			.header("content-type")
			.map(MediaType::from_content_type)
			.unwrap_or_default();
		caller.blob(&media)?;
		let account = self.account(&caller.did).await?;
		let max = account.limits_now().await?.file_bytes;
		let blob = call
			.upload(max, |body| account.store_file(body, media))
			.await?;
		PdsAnswer::json(value!({ "blob": (Value::from_serde(&blob)?) })).xok()
	}

	async fn get_record(&self, call: &PdsCall) -> Result<Response> {
		let did = self.find(call.required("repo")?).await?;
		let collection = call.need("collection", Nsid::parse)?;
		let rkey = call.need("rkey", Rkey::parse)?;
		let cid = call.parsed("cid", Cid::parse)?;
		let reader = self.repo_reader(call, &did).await?;
		let entry = PdsProvider::get_record(
			&reader.pds,
			collection.clone(),
			rkey.clone(),
		)
		.await?
		.filter(|entry| cid.is_none_or(|cid| cid == entry.cid));
		reader.kept().await?;
		match entry {
			Some(entry) => PdsAnswer::json(Value::from_serde(&entry)?).xok(),
			None => Err(Self::no_record(&reader.pds.uri(&collection, &rkey))),
		}
	}

	pub(super) fn no_record(uri: &AtUri) -> BevyError {
		PdsRefusal::new("RecordNotFound", format!("no record is at {uri}"))
			.into()
	}

	async fn list_records(&self, call: &PdsCall) -> Result<Response> {
		let did = self.find(call.required("repo")?).await?;
		let collection = call.need("collection", Nsid::parse)?;
		let limit = call.limit(50, 100)?;
		let cursor = call.parsed("cursor", Rkey::parse)?;
		let reader = self.repo_reader(call, &did).await?;
		let beneath = format!("{}/{collection}", HostedRepo::PUBLIC);
		let mut scan = HostedPds::beneath(&beneath);
		// the newest first, unless turned round
		let ascending = call.is_set("reverse");
		if let Some(cursor) = cursor {
			let last = format!("{beneath}/{cursor}");
			scan = match ascending {
				true => scan.after(last),
				false => scan.before(last),
			};
		}
		if !ascending {
			scan = scan.reverse();
		}
		let rows = reader
			.pds
			.rows()
			.table::<HostedRecord>()
			.scan_first(scan, limit)
			.await?;
		reader.kept().await?;
		let mut last = None;
		let records = rows
			.into_iter()
			.map(|row| {
				let rkey = Rkey::parse(&row.path[beneath.len() + 1..])?;
				let uri = reader.pds.uri(&collection, &rkey);
				last = Some(rkey);
				value!({
					"uri": (uri.to_string()),
					"cid": (row.value.cid().as_str()),
					"value": (row.value.into_wire()),
				})
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		Self::page("records", records, limit, last.map(|rkey| rkey.to_string()))
			.xok()
	}

	/// A page of `items` named `name`, `last` where the next begins, given
	/// where there may be more.
	pub(super) fn page(
		name: &str,
		items: Vec<Value>,
		limit: usize,
		last: Option<String>,
	) -> Response {
		let mut page = Map::default();
		if items.len() >= limit
			&& let Some(last) = last
		{
			page.insert("cursor", Value::from(last));
		}
		page.insert(name, Value::List(items));
		PdsAnswer::json(Value::Map(page))
	}

	async fn describe_repo(&self, call: &PdsCall) -> Result<Response> {
		let did = self.find(call.required("repo")?).await?;
		let reader = self.repo_reader(call, &did).await?;
		let handle = self.listing(&did).await?.handle;
		let document = self.document(&did, false).await?;
		let correct =
			handle.is_some() && document.handle().map(SmolStr::new) == handle;
		let mut collections = Vec::<SmolStr>::new();
		let table = reader.pds.rows().table::<HostedRecord>();
		// a collection at a time, stepping over its records
		let mut scan = HostedPds::beneath(HostedRepo::PUBLIC);
		while let Some(row) =
			table.scan_first(scan, 1).await?.into_iter().next()
		{
			let (collection, _) = HostedPds::split_path(
				&row.path[HostedRepo::PUBLIC.len() + 1..],
			)?;
			scan = Scan::default()
				.from(HostedPds::past(&format!(
					"{}/{collection}",
					HostedRepo::PUBLIC
				)))
				.before(HostedPds::past(HostedRepo::PUBLIC));
			collections.push(collection.as_str().into());
		}
		reader.kept().await?;
		PdsAnswer::json(value!({
			"handle": (handle.as_deref().unwrap_or("handle.invalid")),
			"did": (did.as_str()),
			"didDoc": (Value::from_serde(&document)?),
			"collections": (Value::from_serde(&collections)?),
			"handleIsCorrect": correct,
		}))
		.xok()
	}

	async fn import_repo(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		caller.trusted("one let bring a repo", |grants| {
			grants.account("repo", true)
		})?;
		self.account(&caller.did)
			.await?
			.with_approver(caller.approver().cloned())
			.import(&call.archive(Self::MAX_ARCHIVE).await?)
			.await?;
		PdsAnswer::done().xok()
	}

	async fn list_missing_blobs(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		caller.trusted("one let bring a repo", |grants| {
			grants.account("repo", true)
		})?;
		let limit = call.limit(500, 1000)?;
		let cursor = call.param("cursor");
		let account = self.account(&caller.did).await?;
		let uses = account.rows().table::<HostedBlobUse>();
		let mut listed = Vec::new();
		let mut last = None;
		for cid in account.missing_blobs().await? {
			if cursor.is_some_and(|last| cid.as_str() <= last) {
				continue;
			}
			if listed.len() == limit {
				break;
			}
			// a space's are its own to list
			let beneath = format!("{}/{cid}", HostedRepo::PUBLIC);
			let Some(used) = uses
				.scan_first(HostedPds::beneath(&beneath), 1)
				.await?
				.into_iter()
				.next()
			else {
				continue;
			};
			let (collection, rkey) =
				HostedPds::split_path(&used.path[beneath.len() + 1..])?;
			listed.push(value!({
				"cid": (cid.as_str()),
				"recordUri": (account.uri(&collection, &rkey).to_string()),
			}));
			last = Some(cid.to_string());
		}
		Self::page("blobs", listed, limit, last).xok()
	}

	/// The answer to `method` of `com.atproto.sync`, `None` for one this
	/// host does not have.
	pub(super) async fn sync_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		if method == "listRepos" {
			return self.list_repos(call).await?.xmap(Some).xok();
		}
		if ![
			"getRepo",
			"getRecord",
			"getBlocks",
			"getBlob",
			"listBlobs",
			"getLatestCommit",
			"getRepoStatus",
		]
		.contains(&method)
		{
			return Ok(None);
		}
		let did = call.need("did", Did::parse)?;
		if method == "getRepoStatus" {
			return self.repo_status(&did).await?.xmap(Some).xok();
		}
		let reader = self.repo_reader(call, &did).await?;
		let response = self.read_repo(method, call, &reader).await;
		reader.kept().await?;
		response?.xmap(Some).xok()
	}

	async fn read_repo(
		&self,
		method: &str,
		call: &PdsCall,
		reader: &RepoReader,
	) -> Result<Response> {
		let pds = &reader.pds;
		let car = |bytes: Vec<u8>| {
			Response::ok_body(bytes, MediaType::from_content_type(Self::CAR))
		};
		match method {
			// `since` may be answered with more than asked, and is
			"getRepo" => PdsAnswer::bytes(
				pds.export_body().await?,
				MediaType::from_content_type(Self::CAR),
			),
			"getRecord" => car(pds
				.prove_record(
					&call.need("collection", Nsid::parse)?,
					&call.need("rkey", Rkey::parse)?,
				)
				.await?),
			"getBlocks" => {
				let cids = call
					.parts
					.get_params("cids")
					.into_iter()
					.map(Cid::parse)
					.collect::<Result<Vec<_>>>()?;
				car(self.read_blocks(pds, cids).await?)
			}
			"getBlob" => {
				let cid = call.need("cid", Cid::parse)?;
				Self::file_answer(pds, &cid).await?
			}
			"listBlobs" => self.list_blobs(call, pds, 1000).await?,
			_ => {
				let Some(commit) = pds.commit().await? else {
					return Err(pds.missing_repo());
				};
				PdsAnswer::json(value!({
					"cid": (commit.block()?.0.as_str()),
					"rev": (commit.rev.to_string()),
				}))
			}
		}
		.xok()
	}

	/// The file `cid` of the repo `pds` is scoped to, to whoever may read it.
	pub(super) async fn file_answer(
		pds: &HostedPds,
		cid: &Cid,
	) -> Result<Response> {
		match pds.file(cid).await? {
			Some((blob, source)) => {
				let body = pds.file_body(cid, source).await?;
				PdsAnswer::bytes(body, blob.mime_type)
					.with_header("content-length", &blob.size.to_string())
					.xok()
			}
			None => Err(PdsRefusal::new(
				"BlobNotFound",
				format!("no record of the repo references {cid}"),
			)
			.into()),
		}
	}

	pub(super) async fn list_blobs(
		&self,
		call: &PdsCall,
		pds: &HostedPds,
		max: usize,
	) -> Result<Response> {
		let limit = call.limit(500, max)?;
		let cursor = call.param("cursor");
		let cids = PdsProvider::list_blobs(pds)
			.await?
			.into_iter()
			.filter(|cid| cursor.is_none_or(|last| cid.as_str() > last))
			.take(limit)
			.collect::<Vec<_>>();
		let last = cids.last().map(|cid| cid.to_string());
		Self::page(
			"cids",
			cids.iter().map(|cid| Value::from(cid.as_str())).collect(),
			limit,
			last,
		)
		.xok()
	}

	async fn read_blocks(
		&self,
		pds: &HostedPds,
		cids: Vec<Cid>,
	) -> Result<Vec<u8>> {
		let Some(commit) = pds.commit().await? else {
			return Err(pds.missing_repo());
		};
		if cids.len() > AskedWrites::MOST {
			return Err(PdsRefusal::invalid(format!(
				"a call reads at most {} blocks",
				AskedWrites::MOST
			))
			.into());
		}
		let mut blocks = Vec::<(Cid, Bytes)>::with_capacity(cids.len());
		for cid in cids {
			let Some(block) =
				pds.rows().table::<HostedBlock>().get(cid.as_str()).await?
			else {
				return Err(PdsRefusal::new(
					"BlockNotFound",
					format!("the repo's tree has no block {cid}"),
				)
				.into());
			};
			blocks.push((cid, Bytes::copy_from_slice(block.bytes.as_bytes()?)));
		}
		RepoCar::write(&commit.block()?.0, blocks)
	}

	async fn repo_status(&self, did: &Did) -> Result<Response> {
		let listing = self.listing(did).await?;
		let mut answer = value!({
			"did": (did.as_str()),
			"active": (listing.status.is_active()),
		});
		if let Some(reason) = listing.status.reason() {
			answer.insert("status", reason)?;
		}
		if let (true, Some((_, rev))) =
			(listing.status.is_active(), &listing.head)
		{
			answer.insert("rev", rev.to_string())?;
		}
		PdsAnswer::json(answer).xok()
	}

	async fn list_repos(&self, call: &PdsCall) -> Result<Response> {
		let limit = call.limit(500, 1000)?;
		let mut scan = Scan::default();
		if let Some(cursor) = call.param("cursor") {
			scan = scan.after(cursor);
		}
		let listings = self
			.rows()
			.table::<HostedListing>()
			.scan_first(scan, limit)
			.await?;
		self.rows().kept().await?;
		let last = listings.last().map(|listing| listing.did.to_string());
		let full = listings.len() >= limit;
		let repos = listings
			.into_iter()
			// one the network was never told of is nobody's to know of
			.filter_map(|listing| {
				let (head, rev) = listing.head?;
				let mut repo = value!({
					"did": (listing.did.as_str()),
					"head": (head.as_str()),
					"rev": (rev.to_string()),
					"active": (listing.status.is_active()),
				});
				if let Some(reason) = listing.status.reason() {
					repo.insert("status", reason).ok()?;
				}
				Some(repo)
			})
			.collect::<Vec<_>>();
		// a page is as long as the listings it read, whatever it left out
		let mut page = value!({ "repos": (Value::List(repos)) });
		if let (true, Some(last)) = (full, last) {
			page.insert("cursor", last)?;
		}
		PdsAnswer::json(page).xok()
	}
}
