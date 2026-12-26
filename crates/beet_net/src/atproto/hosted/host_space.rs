//! A [`PdsHost`]'s spaces: the repos its accounts keep in any, and the
//! spaces they created.
use super::host_auth::*;
use super::host_repo::*;
use super::pds_call::*;
use crate::prelude::*;
use beet_core::prelude::*;

impl PdsHost {
	/// How far ahead of this clock another host's revision may be.
	const REV_SKEW: Duration = Duration::from_mins(5);

	/// The answer to `method` of `com.atproto.space`, `None` for one this
	/// host does not have.
	pub(super) async fn space_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		match method {
			"createRecord" | "putRecord" | "deleteRecord" | "applyWrites" => {
				self.write_space(method, call).await?
			}
			"clearRecords" => self.clear_space(call).await?,
			"getRecord" | "listRecords" | "getBlob" | "listBlobs"
			| "getLatestCommit" | "listRepoOps" | "getRepo" => {
				self.read_space(method, call).await?
			}
			"createSpace" => self.create_space(call).await?,
			"getSpace" | "updateSpace" | "deleteSpace" | "exportSpaceMeta"
			| "removeWriter" => self.manage_space(method, call).await?,
			"listSpaces" => self.list_spaces(call).await?,
			"importRepo" => self.import_space_repo(call).await?,
			"importSpaceMeta" => self.import_space_meta(call).await?,
			"getDelegationToken" => self.delegation_token(call).await?,
			"authorizeSpaceSync" => self.authorize_sync(call).await?,
			"listWriters" => self.list_writers(call).await?,
			"notifyRepoUpdate" => self.hear_repo_update(call).await?,
			"notifyCredentialsRevoked" => self.hear_revoked(call).await?,
			_ => return Ok(None),
		}
		.xmap(Some)
		.xok()
	}

	/// The answer to `method` of `com.atproto.memberspace`, `None` for one
	/// this host does not have.
	pub(super) async fn member_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		let act = match method {
			"listMembers" => "read",
			"putMembers" | "removeMembers" => "update",
			_ => return Ok(None),
		};
		let caller = self.caller(call).await?;
		let input = call.input()?;
		let space = match method {
			"listMembers" => call.need("space", SpaceRef::parse)?,
			_ => input.need("space", SpaceRef::parse)?,
		};
		let pds = self.own_space(&caller, &space, act).await?;
		match method {
			"putMembers" => {
				let members = input
					.list("members")?
					.iter()
					.map(|member| {
						member.clone().into_serde::<SpaceMember>().map_err(
							|err| {
								PdsRefusal::invalid(format!(
									"`members` is malformed: {err}"
								))
								.into()
							},
						)
					})
					.collect::<Result<Vec<_>>>()?;
				PdsProvider::put_members(&pds, members).await?;
				PdsAnswer::done()
			}
			"removeMembers" => {
				let members = input
					.list("dids")?
					.iter()
					.map(|did| Did::parse(did.as_str()?))
					.collect::<Result<Vec<_>>>()?;
				PdsProvider::remove_members(&pds, members).await?;
				PdsAnswer::done()
			}
			_ => {
				let limit = call.limit(100, 1000)?;
				let cursor = call.param("cursor");
				let mut members = PdsProvider::list_members(&pds).await?;
				members.sort();
				let members = members
					.into_iter()
					.filter(|member| {
						cursor.is_none_or(|last| member.did.as_str() > last)
					})
					.take(limit)
					.collect::<Vec<_>>();
				let last = members.last().map(|member| member.did.to_string());
				Self::page(
					"members",
					members
						.iter()
						.map(Value::from_serde)
						.collect::<Result<_, _>>()?,
					limit,
					last,
				)
			}
		}
		.xmap(Some)
		.xok()
	}

	/// `caller`'s repo in `space`, each write held to what a member acting as
	/// a group may do.
	async fn callers_repo(
		&self,
		caller: &PdsCaller,
		space: &SpaceRef,
	) -> Result<HostedPds> {
		self.space_repo(&caller.did, space)
			.await?
			.with_approver(caller.approver().cloned())
			.xok()
	}

	/// The account's repo in `space`.
	async fn space_repo(
		&self,
		did: &Did,
		space: &SpaceRef,
	) -> Result<HostedPds> {
		self.account(did)
			.await?
			.with_scope(RepoScope::space(space.clone(), did.clone()))
			.xok()
	}

	/// `space` as its creator, who `caller` must be, may do `act` to it.
	async fn own_space(
		&self,
		caller: &PdsCaller,
		space: &SpaceRef,
		act: &'static str,
	) -> Result<HostedPds> {
		match act {
			"read" => {
				caller.space(space, SpaceAct::ReadSelf)?;
				Self::check_authority(caller, space)?;
			}
			act => {
				caller.space(space, SpaceAct::Manage(act))?;
				Self::check_authority(caller, space)?;
			}
		}
		self.callers_repo(caller, space).await
	}

	fn check_authority(caller: &PdsCaller, space: &SpaceRef) -> Result {
		match space.authority == caller.did {
			true => OK,
			false => Err(PdsRefusal::new(
				"NotAuthorized",
				format!("{} did not create `{space}`", caller.did),
			)
			.into()),
		}
	}

	/// The account that created `space`, one of this host's and open.
	async fn space_authority(&self, space: &SpaceRef) -> Result<HostedPds> {
		match self.open_account(&space.authority).await {
			Err(err) if PdsRefusal::is(&err, "RepoNotFound") => {
				Err(RepoDuties::space_not_found(space))
			}
			other => other,
		}
	}

	async fn write_space(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Response> {
		let caller = self.caller(call).await?;
		let input = call.input()?;
		let space = input.need("space", SpaceRef::parse)?;
		if let Some(repo) = input.text("repo") {
			self.check_own(&caller, repo).await?;
		}
		let asked = AskedWrites::read(method, &input)?;
		for (write, _) in &asked.writes {
			let actions: &[&str] = match write {
				RecordWrite::Update { .. } if method == "putRecord" => {
					&["create", "update"]
				}
				write => &[AskedWrites::action(write)],
			};
			for action in actions {
				caller.space(
					&space,
					SpaceAct::Write(action, write.collection().as_str()),
				)?;
			}
		}
		// whoever may no longer write still takes back what they wrote
		if !asked
			.writes
			.iter()
			.all(|(write, _)| matches!(write, RecordWrite::Delete { .. }))
		{
			self.check_writer(&space, &caller.did).await?;
		}
		let written = self
			.callers_repo(&caller, &space)
			.await?
			.write(&asked.writes, None)
			.await
			.map_err(|err| match RecordConflict::of(&err) {
				// a space's name for it, where the public repo's is a swap's
				Some(RecordConflict {
					expected: Precondition::Absent,
					..
				}) => PdsRefusal::new("RecordAlreadyExists", err.to_string())
					.into(),
				_ => err,
			})?;
		self.tell_neighbors(&caller.did).await?;
		AskedWrites::answer(method, &written).xok()
	}

	/// Refuse a write by `writer` to a space of another of this host's
	/// accounts whose policy does not let them. Anywhere else, the space's
	/// own host leaves their repo out of it.
	async fn check_writer(&self, space: &SpaceRef, writer: &Did) -> Result {
		if &space.authority == writer || !self.is_open(&space.authority).await?
		{
			return OK;
		}
		match self
			.account(&space.authority)
			.await?
			.rights(space, Some(writer))
			.await?
			.write
		{
			true => OK,
			false => Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!("the policy of `{space}` does not let {writer} write"),
			)
			.into()),
		}
	}

	async fn clear_space(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		let input = call.input()?;
		let space = input.need("space", SpaceRef::parse)?;
		if let Some(repo) = input.text("repo") {
			self.check_own(&caller, repo).await?;
		}
		caller.space(&space, SpaceAct::Write("delete", "*"))?;
		PdsProvider::clear_records(&self.callers_repo(&caller, &space).await?)
			.await?;
		self.tell_neighbors(&caller.did).await?;
		PdsAnswer::done().xok()
	}

	async fn read_space(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Response> {
		let space = call.need("space", SpaceRef::parse)?;
		let repo = call.need("repo", Did::parse)?;
		let reader = self.space_reader(call, &space, &repo).await?;
		let pds = self.space_repo(&repo, &space).await?;
		let never_written = || -> BevyError {
			PdsRefusal::new(
				"RepoNotFound",
				format!("no repo of {repo} in `{space}`"),
			)
			.into()
		};
		let sealed =
			async |profile, response: Response, header: Result<String>| {
				self.sealed(call, &reader, &repo, profile, response, header)
					.await
			};
		let response = match method {
			"getRecord" => {
				let collection = call.need("collection", Nsid::parse)?;
				let rkey = call.need("rkey", Rkey::parse)?;
				let Some(entry) = PdsProvider::get_record(
					&pds,
					collection.clone(),
					rkey.clone(),
				)
				.await?
				else {
					return Err(Self::no_record(&pds.uri(&collection, &rkey)));
				};
				sealed(
					MacProfile::Record,
					PdsAnswer::json(Value::from_serde(&entry)?),
					SpaceMac::record_header(&entry.uri, &entry.cid),
				)
				.await?
			}
			"listRecords" => self.list_space_records(call, &pds).await?,
			"getBlob" => {
				Self::file_answer(&pds, &call.need("cid", Cid::parse)?).await?
			}
			"listBlobs" => self.list_blobs(call, &pds, 1000).await?,
			"getLatestCommit" => {
				let commit = PdsProvider::latest_commit(&pds)
					.await?
					.ok_or_else(never_written)?;
				sealed(
					MacProfile::Commit,
					PdsAnswer::json(
						value!({ "commit": (commit.to_value().into_wire()) }),
					),
					SpaceMac::commit_header(&commit),
				)
				.await?
			}
			"getRepo" => {
				let (commit, records) = PdsProvider::get_repo(&pds)
					.await?
					.ok_or_else(never_written)?;
				sealed(
					MacProfile::Commit,
					Response::ok_body(
						RepoArchive::write(&commit, &records)?,
						MediaType::Star,
					),
					SpaceMac::commit_header(&commit),
				)
				.await?
			}
			_ => {
				let (body, commit) = self.list_ops(call, &pds).await?;
				sealed(
					MacProfile::Commit,
					body,
					SpaceMac::commit_header(&commit),
				)
				.await?
			}
		};
		if matches!(reader, SpaceReader::Credential) {
			pds.rows().kept().await?;
		}
		response.xok()
	}

	/// `response` carrying the MAC its reader asked for, which only they can
	/// check: required of a credential, so what it reads proves nothing to
	/// anyone else.
	async fn sealed(
		&self,
		call: &PdsCall,
		reader: &SpaceReader,
		repo: &Did,
		profile: MacProfile,
		response: Response,
		header: Result<String>,
	) -> Result<Response> {
		let request = match call.header("accept-signature") {
			Some(field) => SpaceMac::parse_request(field, profile)?,
			None => None,
		};
		let Some(request) = request else {
			return match reader {
				SpaceReader::Owner => response.xok(),
				SpaceReader::Credential => Err(PdsRefusal::new(
					InvalidSpaceMac::NAME,
					format!(
						"a credential's read asks for a MAC tagged `{}`",
						profile.tag()
					),
				)
				.into()),
			};
		};
		let secret = SpaceKem::decapsulate(
			&self.keys(repo).await?.kem,
			&request.key_share,
		);
		PdsAnswer::with_headers(
			response,
			SpaceMac::respond(profile, header?, &request, &secret)?,
		)
		.xok()
	}

	async fn list_space_records(
		&self,
		call: &PdsCall,
		pds: &HostedPds,
	) -> Result<Response> {
		let limit = call.limit(50, 1000)?;
		let bare = call.is_set("excludeValues");
		let repo = HostedRepo::path_of(PdsProvider::scope(pds));
		let beneath = match call.parsed("collection", Nsid::parse)? {
			Some(collection) => format!("{repo}/{collection}"),
			None => repo.to_string(),
		};
		// the newest first
		let mut scan = HostedPds::beneath(&beneath).reverse();
		if let Some(cursor) = call.param("cursor") {
			HostedPds::split_path(cursor).map_err(|_| {
				PdsRefusal::new(
					"InvalidCursor",
					"the cursor is none this host gave",
				)
			})?;
			scan = scan.before(format!("{repo}/{cursor}"));
		}
		let mut last = None;
		let records = pds
			.rows()
			.table::<HostedRecord>()
			.scan_first(scan, limit)
			.await?
			.into_iter()
			.map(|row| {
				let path = row.path[repo.len() + 1..].to_string();
				let (collection, rkey) = HostedPds::split_path(&path)?;
				let mut record = value!({
					"collection": (collection.as_str()),
					"rkey": (rkey.as_str()),
					"cid": (row.value.cid().as_str()),
				});
				if !bare {
					record.insert("value", row.value.into_wire())?;
				}
				last = Some(path);
				record.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		Self::page("records", records, limit, last).xok()
	}

	async fn list_ops(
		&self,
		call: &PdsCall,
		pds: &HostedPds,
	) -> Result<(Response, SpaceCommit)> {
		let limit = call.limit(100, 1000)?;
		let bare = call.is_set("excludeValues");
		let since = call.parsed("since", Tid::parse)?;
		let skipped = call
			.parsed("cursor", |cursor| cursor.parse::<usize>()?.xok())
			.map_err(|_| {
				PdsRefusal::new(
					"InvalidCursor",
					"the cursor is none this host gave",
				)
			})?
			.unwrap_or_default();
		let RepoOps { ops, commit } =
			PdsProvider::list_repo_ops(pds, since).await?;
		let total = ops.len();
		let ops = ops
			.into_iter()
			.skip(skipped)
			.take(limit)
			.map(|mut op| {
				if bare {
					op.value = None;
				}
				Value::from_serde(&op)
			})
			.collect::<Result<Vec<_>, _>>()?;
		let next = skipped + ops.len();
		let mut answer = value!({
			"ops": (Value::List(ops)),
			"commit": (commit.to_value().into_wire()),
		});
		if next < total {
			answer.insert("cursor", next.to_string())?;
		}
		(PdsAnswer::json(answer), commit).xok()
	}

	async fn create_space(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		let input = call.input()?;
		let kind = input.need("spaceType", Nsid::parse)?;
		let key = match input.text("skey") {
			Some(key) => SmolStr::new(key),
			None => Tid::now().to_string().into(),
		};
		let policy = Self::policy(&input)?;
		let space = SpaceRef::keyed(caller.did.clone(), kind, &key)?;
		let pds = self.own_space(&caller, &space, "create").await?;
		match PdsProvider::create_space(&pds, policy).await? {
			true => {
				PdsAnswer::json(value!({ "space": (space.to_string()) })).xok()
			}
			false => Err(PdsRefusal::new(
				"SpaceAlreadyExists",
				format!("`{space}` exists already"),
			)
			.into()),
		}
	}

	fn policy(input: &PdsInput) -> Result<SpacePolicy> {
		input.read("policy", |policy| {
			SpacePolicy::new(AtprotoValue::from_wire(policy.clone())?)
		})
	}

	async fn manage_space(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Response> {
		let caller = match method {
			// one taken down may still leave with what is theirs
			"exportSpaceMeta" => self.any_caller(call).await?,
			_ => self.caller(call).await?,
		};
		let input = call.input()?;
		let (space, act) = match method {
			"getSpace" | "exportSpaceMeta" => {
				(call.need("space", SpaceRef::parse)?, "read")
			}
			"deleteSpace" => (input.need("space", SpaceRef::parse)?, "delete"),
			_ => (input.need("space", SpaceRef::parse)?, "update"),
		};
		let pds = self.own_space(&caller, &space, act).await?;
		match method {
			"getSpace" => {
				let Some(policy) = PdsProvider::get_space(&pds).await? else {
					return Err(RepoDuties::space_not_found(&space));
				};
				PdsAnswer::json(value!({
					"space": (space.to_string()),
					"policy": (policy.value().clone().into_wire()),
				}))
			}
			"exportSpaceMeta" => Response::ok_body(
				pds.export_space().await?.write()?,
				MediaType::Star,
			),
			"updateSpace" => {
				PdsProvider::update_space(&pds, Self::policy(&input)?).await?;
				PdsAnswer::done()
			}
			"removeWriter" => {
				pds.remove_writer(&input.need("repo", Did::parse)?).await?;
				PdsAnswer::done()
			}
			_ => {
				PdsProvider::delete_space(&pds).await?;
				PdsAnswer::done()
			}
		}
		.xok()
	}

	async fn list_spaces(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.any_caller(call).await?;
		let limit = call.limit(50, 100)?;
		let authority = call.parsed("spaceDid", Did::parse)?;
		let kind = call.parsed("spaceType", Nsid::parse)?;
		caller.trusted("one granted every space it asks for", |grants| {
			grants.lists_spaces(
				kind.as_ref().map(Nsid::as_str),
				authority.as_ref(),
			)
		})?;
		let cursor = match call.parsed("cursor", SpaceRef::parse) {
			Ok(cursor) => cursor.map(|space| HostedSpace::path_of(&space)),
			Err(_) => {
				return Err(PdsRefusal::new(
					"InvalidCursor",
					"the cursor is none this host gave",
				)
				.into());
			}
		};
		let mut last = None;
		let mut listed = Vec::new();
		for (path, (created, repo)) in
			self.account(&caller.did).await?.spaces().await?
		{
			if cursor.as_ref().is_some_and(|cursor| &path <= cursor) {
				continue;
			}
			let (space, _) = HostedSpace::split_path(&path)?;
			if authority
				.as_ref()
				.is_some_and(|did| did != &space.authority)
				|| kind.as_ref().is_some_and(|kind| kind != &space.r#type)
			{
				continue;
			}
			if listed.len() == limit {
				break;
			}
			let mut view = value!({ "space": (space.to_string()) });
			if let Some(repo) = repo {
				let (rev, hash) = repo.hash()?;
				view.insert("repoRev", rev.to_string())?;
				view.insert(
					"data",
					AtprotoValue::from_serde(&Value::Bytes(
						hash.digest().to_vec(),
					))?
					.into_wire(),
				)?;
			}
			if let Some(rev) = created.and_then(|row| row.rev) {
				view.insert("spaceRev", rev.to_string())?;
			}
			last = Some(space.to_string());
			listed.push(view);
		}
		Self::page("spaces", listed, limit, last).xok()
	}

	async fn import_space_repo(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		let malformed = |err: BevyError| match PdsRefusal::of(&err) {
			Some(_) => err,
			None => PdsRefusal::new("InvalidRepoFile", err.to_string()).into(),
		};
		// whose space it is of is said within, so only that this caller may
		// write in some is known before it is read
		caller.trusted("one granted a space", ScopeGrants::has_space)?;
		let archive = call.archive(Self::MAX_ARCHIVE).await?;
		let commit = RepoArchive::commit_of(&archive).map_err(malformed)?;
		if commit.repo != caller.did {
			return Err(PdsRefusal::new(
				"RepoMismatch",
				format!(
					"the archive is of {}, never {}",
					commit.repo, caller.did
				),
			)
			.into());
		}
		caller.space(&commit.space, SpaceAct::Read)?;
		for action in ["create", "update", "delete"] {
			caller.space(&commit.space, SpaceAct::Write(action, "*"))?;
		}
		let (commit, records) =
			RepoArchive::read(&archive, &caller.did, &commit.space)
				.map_err(malformed)?;
		self.callers_repo(&caller, &commit.space)
			.await?
			.import_repo(&commit, records)
			.await?;
		self.tell_neighbors(&caller.did).await?;
		PdsAnswer::done().xok()
	}

	async fn import_space_meta(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		caller.trusted("one granted a space", ScopeGrants::has_space)?;
		let archive =
			SpaceMetaArchive::read(&call.archive(Self::MAX_ARCHIVE).await?)
				.map_err(|err| {
					PdsRefusal::new("InvalidSpaceMeta", err.to_string())
				})?;
		self.own_space(&caller, &archive.space, "create").await?;
		self.own_space(&caller, &archive.space, "update")
			.await?
			.import_space(&archive)
			.await?;
		PdsAnswer::done().xok()
	}

	async fn delegation_token(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		let space = call.need("space", SpaceRef::parse)?;
		caller.space(&space, SpaceAct::Read)?;
		let token = SpaceToken::delegation(
			&caller.did,
			&space,
			&Self::space_audience(&space.authority),
			&self.keys(&caller.did).await?.signing,
			Timestamp::now(),
		)?;
		if space.authority == caller.did {
			self.partition(&caller.did)?
				.table()
				.put(HostedDelegation {
					id: token.jti().into(),
					approver: caller.approver().cloned(),
					expiry: Timestamp::from_secs(token.exp()? as i64)
						+ Duration::from_secs(SpaceToken::CLOCK_SKEW),
				})
				.await?;
		}
		PdsAnswer::json(value!({ "token": (token.jwt.as_str()) })).xok()
	}

	/// Whom a call about the spaces of `authority` is addressed to.
	pub(super) fn space_audience(authority: &Did) -> SmolStr {
		format!("{authority}#atproto_pds").into()
	}

	/// Answer whoever may read a space with a credential for every repo in
	/// it, and keep telling them of its writes where they asked.
	async fn authorize_sync(&self, call: &PdsCall) -> Result<Response> {
		let input = call.input()?;
		let space = input.need("space", SpaceRef::parse)?;
		let bound = input.need("credentialKey", DidKey::parse)?;
		let authority = self.space_authority(&space).await?;
		let rows = authority.rows();
		// told to anyone: whoever missed the notice learns of it here
		if authority
			.any_space_row(&space)
			.await?
			.is_some_and(|row| row.deleted)
		{
			return Err(PdsRefusal::new(
				"SpaceDeleted",
				format!("`{space}` was deleted"),
			)
			.into());
		}
		let (reader, approver) = match input.text("delegationToken") {
			Some(jwt) => {
				let (reader, approver) =
					self.spend_delegation(jwt, &space, &authority).await?;
				(Some(reader), approver)
			}
			None => (None, None),
		};
		let notify = &input.0["notify"];
		let registration = match notify {
			Value::Map(_) => {
				let notify = PdsInput(notify.clone());
				Some(SyncRegistration::new(
					notify.required("endpoint")?,
					notify.required("token")?,
				))
			}
			_ => None,
		};
		let registered = rows.table::<HostedRegistration>();
		let path = registration
			.as_ref()
			.map(|asked| HostedRegistration::path_of(&space, asked));
		let reads = async || {
			authority
				.may_read(&space, reader.as_ref(), approver.as_ref())
				.await
		};
		if !reads().await? {
			// whoever may no longer read is no longer told
			if let Some(path) = &path {
				registered.remove(path.as_str()).await?;
			}
			// as if it were not there, so no stranger learns that it is
			return Err(RepoDuties::space_not_found(&space));
		}
		if let (Some(asked), Some(path)) = (&registration, &path)
			&& !registered.exists(path.as_str()).await?
		{
			self.confirm_registration(&space, asked).await?;
		}
		let now = Timestamp::now();
		let credential = SpaceToken::credential(
			&space.authority,
			&space,
			&bound,
			&self.keys(&space.authority).await?.signing,
			now,
			SpaceTokenKind::Credential.lifetime(),
		)?;
		let expiry =
			now + Duration::from_secs(SpaceTokenKind::Credential.lifetime());
		let mut row = HostedCredential {
			id: credential.jti().into(),
			space: space.clone(),
			reader: reader.clone(),
			approver: approver.clone(),
			expiry,
			revoked: false,
		};
		rows.table().put(row.clone()).await?;
		// asked again once it is there to be ended: a write that shut them
		// out meanwhile looked for it too soon
		if !reads().await? {
			row.revoked = true;
			rows.table().put(row).await?;
			return Err(RepoDuties::space_not_found(&space));
		}
		if let Some(asked) = &registration {
			registered
				.put(HostedRegistration::new(&space, asked, expiry))
				.await?;
		}
		let mut answer = value!({ "credential": (credential.jwt.as_str()) });
		// read once they are registered, so every later one is told
		if let Some(rev) =
			authority.space_row(&space).await?.and_then(|row| row.rev)
		{
			answer.insert("spaceRev", rev.to_string())?;
		}
		rows.kept().await?;
		PdsAnswer::json(answer).xok()
	}

	/// Whom the delegation `jwt` lets read `space`, and the member who asked
	/// where they are a group here, taken once.
	async fn spend_delegation(
		&self,
		jwt: &str,
		space: &SpaceRef,
		authority: &HostedPds,
	) -> Result<(Did, Option<Did>)> {
		let refuse = |message: String| -> BevyError {
			PdsRefusal::new("InvalidDelegationToken", message).into()
		};
		let token = SpaceToken::parse(SpaceTokenKind::Delegation, jwt)
			.map_err(|err| refuse(err.to_string()))?;
		let iss = token.iss()?;
		let audience = Self::space_audience(&space.authority);
		let verify = async |fresh| {
			token.verify(
				&self.signing_key(&iss, fresh).await?,
				space,
				Some(&audience),
				Timestamp::now(),
			)
		};
		if verify(false).await.is_err() {
			verify(true).await.map_err(|err| refuse(err.to_string()))?;
		}
		let spent = SpentToken {
			id: format!("{iss} {}", token.jti()).into(),
			expiry: Timestamp::from_secs(token.exp()? as i64)
				+ Duration::from_secs(SpaceToken::CLOCK_SKEW),
		};
		match authority
			.rows()
			.table()
			.put_if(spent, Precondition::Absent)
			.await
		{
			Err(err) if TableError::is_conflict(&err) => {
				Err(refuse("the delegation was used before".into()))
			}
			other => {
				other?;
				let approver = match iss == space.authority {
					// given out here, so one this host does not know of is
					// never taken for the account's own
					true => {
						authority
							.rows()
							.table::<HostedDelegation>()
							.get(token.jti())
							.await?
							.ok_or_else(|| {
								refuse(
									"this host gave no such delegation".into(),
								)
							})?
							.approver
					}
					false => None,
				};
				(iss, approver).xok()
			}
		}
	}

	/// Ask the endpoint of `asked` whether it asked to be told, so no one
	/// has another told.
	async fn confirm_registration(
		&self,
		space: &SpaceRef,
		asked: &SyncRegistration,
	) -> Result {
		let challenge = SyncRegistration::mint_token()?;
		let echoed = async {
			self.outbound()
				.json(
					Request::post(format!(
						"{}{}",
						asked.endpoint,
						Nsid::xrpc_path(SpaceSyncer::CONFIRM_REGISTRATION)
					))
					.with_json_body(&value!({
						"space": (space.to_string()),
						"token": (asked.token.as_str()),
						"challenge": (challenge.as_str()),
					}))?,
				)
				.await
		}
		.await;
		match echoed {
			Ok(echoed)
				if echoed["challenge"].as_str().ok()
					== Some(challenge.as_str()) =>
			{
				OK
			}
			_ => Err(PdsRefusal::new(
				"RegistrationNotConfirmed",
				format!("`{}` did not confirm it asked", asked.endpoint),
			)
			.into()),
		}
	}

	async fn list_writers(&self, call: &PdsCall) -> Result<Response> {
		let space = call.need("space", SpaceRef::parse)?;
		let authority =
			match self.space_reader(call, &space, &space.authority).await? {
				SpaceReader::Owner => self.account(&space.authority).await?,
				SpaceReader::Credential => self.space_authority(&space).await?,
			};
		if authority.space_row(&space).await?.is_none() {
			return Err(RepoDuties::space_not_found(&space));
		}
		let limit = call.limit(100, 1000)?;
		let cursor = call.param("cursor");
		let writers = authority
			.with_scope(RepoScope::space(
				space.clone(),
				space.authority.clone(),
			))
			.told_writers()
			.await?
			.into_iter()
			.filter(|writer| {
				cursor.is_none_or(|last| writer.repo.as_str() > last)
			})
			.take(limit)
			.collect::<Vec<_>>();
		let last = writers.last().map(|writer| writer.repo.to_string());
		let repos = writers
			.into_iter()
			.map(|writer| {
				let mut value = writer.to_value();
				value.insert("$type", SpaceNotice::REPO_WRITE)?;
				value.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		authority.rows().kept().await?;
		Self::page("repos", repos, limit, last).xok()
	}

	/// Another host's word that a repo it keeps moved in a space created
	/// here.
	async fn hear_repo_update(&self, call: &PdsCall) -> Result<Response> {
		let input = call.input()?;
		let space = input.need("space", SpaceRef::parse)?;
		let repo = input.need("repo", Did::parse)?;
		let rev = input.need("repoRev", Tid::parse)?;
		let data = input.read("data", |data| {
			let data = AtprotoValue::from_wire(data.clone())?.decode();
			let data: [u8; 32] = data.as_bytes()?.try_into()?;
			data.xok()
		})?;
		let authority = space.authority.clone();
		let audience = Self::space_audience(&authority);
		let (iss, _) = self
			.service_caller(
				call,
				nsid!("com.atproto.space.notifyRepoUpdate"),
				|aud| aud == authority.as_str() || aud == audience,
			)
			.await?;
		if iss != repo {
			return Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!("{iss} speaks for no repo but its own"),
			)
			.into());
		}
		if rev.timestamp() > Timestamp::now() + Self::REV_SKEW {
			return Err(PdsRefusal::new(
				"FutureRev",
				format!("{rev} is in the future"),
			)
			.into());
		}
		// heard while the account is closed too, so its set is current when
		// it opens
		let account = match self.account(&authority).await {
			Err(err) if PdsRefusal::is(&err, "RepoNotFound") => {
				return Err(RepoDuties::space_not_found(&space));
			}
			other => other?,
		};
		self.expects(&authority).await?;
		account
			.record_writer(&space, WriterState {
				repo,
				repo_rev: rev,
				data,
				space_rev: None,
			})
			.await?;
		// they say it once
		account.rows().kept().await?;
		PdsAnswer::done().xok()
	}

	/// The credentials one call may end, and the length of an id.
	const MOST_ENDED: usize = 1000;
	const MAX_ID: usize = 128;

	/// Another host's word that credentials it issued no longer read a repo
	/// kept here.
	async fn hear_revoked(&self, call: &PdsCall) -> Result<Response> {
		let input = call.input()?;
		let space = input.need("space", SpaceRef::parse)?;
		let (iss, aud) = self
			.service_caller(
				call,
				nsid!("com.atproto.space.notifyCredentialsRevoked"),
				|aud| Did::parse(aud).is_ok(),
			)
			.await?;
		if iss != space.authority {
			return Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!("{iss} did not create `{space}`"),
			)
			.into());
		}
		// a space the account keeps nothing in has nothing here to read
		let account = self.space_repo(&Did::parse(&aud)?, &space).await?;
		let repo = HostedRepo::path_of(&RepoScope::space(
			space.clone(),
			Did::parse(&aud)?,
		));
		if account.repo_row(&repo).await?.is_none() {
			return Err(RepoDuties::space_not_found(&space));
		}
		let ids = input
			.list("credentials")?
			.iter()
			.map(|id| id.as_str()?.xok())
			.collect::<Result<Vec<_>>>()?;
		if ids.len() > Self::MOST_ENDED
			|| ids.iter().any(|id| id.len() > Self::MAX_ID)
		{
			return Err(PdsRefusal::invalid(format!(
				"a call ends at most {} credentials, each id at most {} long",
				Self::MOST_ENDED,
				Self::MAX_ID
			))
			.into());
		}
		self.expects(account.did()).await?;
		let expiry = Timestamp::now()
			+ Duration::from_secs(SpaceToken::MAX_AGE + SpaceToken::CLOCK_SKEW);
		let table = account.rows().table::<SpentToken>();
		for id in ids {
			table
				.put(SpentToken {
					id: Self::ended_id(&iss, id),
					expiry,
				})
				.await?;
		}
		// they say it until answered, so only what is kept is
		account.rows().kept().await?;
		PdsAnswer::done().xok()
	}

	/// The id a credential of `authority`'s is held as ended under, so no
	/// host ends another's.
	pub(super) fn ended_id(authority: &Did, id: &str) -> SmolStr {
		format!("{authority} {id}").into()
	}

	/// End every credential given to read `space`, one created here, `reader`'s
	/// alone where one is named: here at once, and at the host of each repo
	/// in the space as soon as it is told.
	pub async fn end_credentials(
		&self,
		space: &SpaceRef,
		reader: Option<&Did>,
	) -> Result<usize> {
		self.expects(&space.authority).await?;
		self.account(&space.authority)
			.await?
			.end_credentials(space, reader)
			.await
	}
}
