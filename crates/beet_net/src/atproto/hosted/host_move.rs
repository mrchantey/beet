//! A group moved between hosts, the two ends a [`PdsHost`] serves
//! [`PersonGroups::move_group`]: the one it leaves and the one it comes to.
//!
//! ```mermaid
//! flowchart TD
//! 	prepare["migratePrepare, here: leave to pull it, signed by the group"] --> receive["migrateReceive, there: pulled by migrateExport, checked, kept closed"]
//! 	receive --> complete["migrateComplete, here: closed, its did pointed there"]
//! 	complete -->|written to meanwhile| prepare
//! 	complete --> activate["migrateActivate, there: opened once its did says so"]
//! ```
use super::pds_call::*;
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// What a group brings beside what every host reads of it
/// ([`migratePrepare`](GroupMoveMethod::PREPARE)'s snapshot).
#[derive(Debug, Serialize, Deserialize)]
struct GroupSnapshot {
	/// The handle it goes by.
	handle: SmolStr,
	/// The name it had beneath its host's domain, the same where it goes by
	/// that one.
	#[serde(default)]
	address: Option<SmolStr>,
	/// The spaces it created.
	#[serde(default)]
	spaces: Vec<SpaceRef>,
	/// The spaces of others it keeps a repo in, its invitations not yet taken
	/// up among them. A host that knows nothing of these leaves them.
	#[serde(default)]
	repos: Vec<SpaceRef>,
	/// How many people wait to join it.
	#[serde(default)]
	requests: usize,
	/// How much its moderators have been asked about or acted on.
	#[serde(default)]
	moderated: usize,
}

/// One of the files a group brings.
#[derive(Debug, Serialize, Deserialize)]
struct SnapshotFile {
	cid: Cid,
	#[serde(rename = "mimeType")]
	mime_type: MediaType,
}

/// Where a group is pulled from.
struct GroupSource<'a> {
	host: &'a PdsHost,
	/// The host it is leaving.
	pds: SmolStr,
	group: &'a Did,
	token: &'a str,
}

impl GroupSource<'_> {
	/// The most of one part, and the time it may take.
	const BOUNDS: AnswerBounds = AnswerBounds {
		max_bytes: PdsHost::MAX_ARCHIVE,
		timeout: Duration::from_mins(10),
	};

	/// The answer to `part`, of the space `of` names.
	async fn open(
		&self,
		part: &str,
		of: Option<(&str, &str)>,
	) -> Result<Response> {
		let response = self.ask(part, of).await?;
		match response.status().is_ok() {
			true => response.xok(),
			false => Err(Self::refused(part, response.status())),
		}
	}

	/// The file `cid` as it arrives, `None` where that host has lost it.
	async fn file(&self, cid: &Cid) -> Result<Option<Response>> {
		let response = self.ask("blob", Some(("cid", cid.as_str()))).await?;
		if response.status().is_ok() {
			return Some(response).xok();
		}
		let status = response.status();
		match XrpcError::read(GroupMoveMethod::EXPORT.as_str(), response)
			.await
			.is_of_lost_file()
		{
			true => Ok(None),
			false => Err(Self::refused("blob", status)),
		}
	}

	fn refused(part: &str, status: StatusCode) -> BevyError {
		Self::unreadable(format!("it answered `{part}` with {status}"))
	}

	/// What the host says to `part`, a refusal among it.
	async fn ask(
		&self,
		part: &str,
		of: Option<(&str, &str)>,
	) -> Result<Response> {
		let mut request = Request::get(format!(
			"{}{}",
			self.pds,
			Nsid::xrpc_path(GroupMoveMethod::EXPORT)
		))
		.with_param("group", self.group.as_str())
		.with_param("token", self.token)
		.with_param("part", part)
		.with_bounds(Self::BOUNDS);
		if let Some((name, value)) = of {
			request = request.with_param(name, value);
		}
		self.host
			.outbound()
			.send(request)
			.await
			.map_err(Self::unreadable)
	}

	async fn pull(
		&self,
		part: &str,
		of: Option<(&str, &str)>,
	) -> Result<bytes::Bytes> {
		self.open(part, of)
			.await?
			.bytes()
			.await
			.map_err(Self::unreadable)
	}
	/// [`pull`](Self::pull) of a part that is json.
	async fn pull_json(&self, part: &str) -> Result<Value> {
		let answer = self.pull(part, None).await?;
		core::str::from_utf8(&answer)
			.map_err(Self::unreadable)
			.map(Value::parse_json)?
			.map_err(Self::unreadable)
	}


	fn unreadable(why: impl core::fmt::Display) -> BevyError {
		PdsRefusal::new(
			"SourceUnreadable",
			format!("the host the group is leaving: {why}"),
		)
		.with_status(StatusCode::BAD_GATEWAY)
		.into()
	}
}

impl PdsHost {
	/// How long a group may be pulled for once it is prepared.
	const EXPORT_AGE: Duration = Duration::from_hours(1);

	/// The answer to `method` of a group's move, `None` for one this host
	/// does not serve.
	pub(super) async fn group_move_call(
		&self,
		method: &Nsid,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		if self.options().groups.is_none() {
			return Ok(None);
		}
		if method == &GroupMoveMethod::EXPORT {
			return self.export_group(call).await?.xsome().xok();
		}
		if ![
			GroupMoveMethod::PREPARE,
			GroupMoveMethod::RECEIVE,
			GroupMoveMethod::COMPLETE,
			GroupMoveMethod::ACTIVATE,
		]
		.contains(method)
		{
			return Ok(None);
		}
		let person = self.group_caller(call, method).await?;
		let input = call.input()?;
		if method == &GroupMoveMethod::PREPARE {
			self.prepare_group(&person, &input).await?
		} else if method == &GroupMoveMethod::RECEIVE {
			self.receive_group(&person, &input).await?
		} else if method == &GroupMoveMethod::COMPLETE {
			self.complete_group(&person, &input).await?
		} else {
			self.activate_group(&person, &input).await?
		}
		.xmap(PdsAnswer::json)
		.xsome()
		.xok()
	}

	/// The group `did` is, open or not, which `person` runs.
	async fn moving_group(&self, did: &Did, person: &Did) -> Result<HostedPds> {
		let Ok(group) = self.account(did).await else {
			return Err(Self::no_group(did));
		};
		if !Pds::new(group.clone()).is_group().await? {
			return Err(Self::no_group(did));
		}
		match group.is_run_by(person).await? {
			true => group.xok(),
			false => Err(Self::not_its_admin(did)),
		}
	}

	fn not_its_admin(group: &Did) -> BevyError {
		PdsRefusal::forbidden(
			"Forbidden",
			format!("only an admin of {group} moves it"),
		)
		.into()
	}

	/// The last operation of `group`, this host among the keys that may
	/// follow it.
	async fn controlled(&self, group: &Did) -> Result<PlcOperation> {
		let refuse = || {
			PdsRefusal::new(
				"NotController",
				format!("this host may no longer change where {group} is"),
			)
		};
		if group.method() != DidMethod::Plc {
			return Err(refuse().into());
		}
		let last = self.directory().latest(group).await?.ok_or_else(refuse)?;
		match last
			.rotation_keys
			.contains(&self.options().signer.did_key())
		{
			true => last.xok(),
			false => Err(refuse().into()),
		}
	}

	/// What `group` holds, named: another once anything that moves with it
	/// is written.
	async fn holding(group: &HostedPds) -> Result<Cid> {
		let rows = group.rows();
		let held = value!({
			"repos": (Value::from_serde(&rows.table::<HostedRepo>().get_all().await?)?),
			"spaces": (Value::from_serde(&rows.table::<HostedSpace>().get_all().await?)?),
			"writers": (Value::from_serde(&rows.table::<HostedWriter>().get_all().await?)?),
			"members": (Value::from_serde(&rows.table::<HostedMember>().get_all().await?)?),
			"requests": (Value::from_serde(&rows.table::<HostedJoinRequest>().get_all().await?)?),
			"moderation": (Value::from_serde(&group.moderation_kept().await?)?),
		});
		Cid::raw(held.to_json_string().as_bytes()).xok()
	}

	/// Leave for the host `destDid` to pull the group, which `person` runs.
	async fn prepare_group(
		&self,
		person: &Did,
		input: &PdsInput,
	) -> Result<Value> {
		let did = input.need("group", Did::parse)?;
		let host = input.need("destDid", Did::parse)?;
		let group = self.moving_group(&did, person).await?;
		self.controlled(&did).await?;

		// everything it holds as it stands, so what comes after is noticed
		let held = Self::holding(&group).await?;
		let mut spaces = Vec::new();
		let mut repos = Vec::new();
		for (path, (created, _)) in group.spaces().await? {
			let (space, _) = HostedSpace::split_path(&path)?;
			match (&space.authority == &did, created) {
				(true, Some(_)) => spaces.push(space),
				// what is left of one deleted
				(true, None) => {}
				(false, _) => repos.push(space),
			}
		}
		let (requests, _) =
			group.join_requests(HostedPds::MAX_WAITING, None).await?;
		let handle = self
			.listing(&did)
			.await?
			.handle
			.unwrap_or_else(|| did.as_str().into());
		let snapshot = GroupSnapshot {
			address: self.address_of(&handle),
			handle,
			spaces,
			repos,
			requests: requests.len(),
			moderated: group.moderation_kept().await?.subjects.len(),
		};

		let expiry = Timestamp::now() + Self::EXPORT_AGE;
		let token = Es256Key::encode(&SecureRandom::new()?.bytes::<32>());
		group
			.rows()
			.table()
			.put(HostedExport {
				mac: self.export_mac(&token),
				expiry,
				held,
			})
			.await?;
		value!({
			"serviceJwt": (self
				.service_token(
					&did,
					host.as_str(),
					GroupMoveMethod::RECEIVE,
					Some(SpaceToken::secs(expiry)),
				)
				.await?),
			"snapshot": (Value::from_serde(&snapshot)?),
			"exportToken": token,
		})
		.xok()
	}

	fn export_mac(&self, token: &str) -> SmolStr {
		Es256Key::encode(
			&self
				.options()
				.secret
				.mac(HostSecretUse::ExportToken, token.as_bytes()),
		)
		.into()
	}

	/// The name of an account beneath this host's first domain, whatever
	/// `handle` it goes by.
	fn address_of(&self, handle: &SmolStr) -> Option<SmolStr> {
		if self.label_of(handle).is_some() {
			return Some(handle.clone());
		}
		let label = handle.split('.').next()?;
		let domain = self.options().handle_domains.first()?;
		Some(format!("{label}.{domain}").into())
	}

	/// A part of a group, to whoever holds the token it was prepared with.
	async fn export_group(&self, call: &PdsCall) -> Result<Response> {
		let did = call.need("group", Did::parse)?;
		let token = call.required("token")?;
		let refused = || {
			PdsRefusal::unauthorized(
				"InvalidToken",
				"no token to take this group with",
			)
		};
		let group = self.account(&did).await.map_err(|_| refused())?;
		group
			.rows()
			.table::<HostedExport>()
			.get(HostedExport::KEY)
			.await?
			.filter(|export| {
				export.mac == self.export_mac(token)
					&& export.expiry > Timestamp::now()
			})
			.ok_or_else(refused)?;
		let scoped = || -> Result<HostedPds> {
			let space = call.need("space", SpaceRef::parse)?;
			group.with_scope(RepoScope::space(space, did.clone())).xok()
		};
		match call.required("part")? {
			"public" => PdsAnswer::bytes(
				group.export_body().await?,
				MediaType::from_content_type(RepoCar::MEDIA_TYPE),
			),
			"meta" => PdsAnswer::bytes(
				scoped()?.export_space().await?.write()?,
				MediaType::Star,
			),
			"repo" => {
				let repo = scoped()?;
				let Some((commit, records)) =
					PdsProvider::get_repo(&repo).await?
				else {
					return Err(repo.missing_repo());
				};
				PdsAnswer::bytes(
					RepoArchive::write(&commit, &records)?,
					MediaType::Star,
				)
			}
			"blobs" => {
				let files = group
					.rows()
					.table::<HostedBlob>()
					.get_all()
					.await?
					.into_iter()
					.map(|blob| SnapshotFile {
						cid: blob.cid,
						mime_type: blob.mime_type,
					})
					.collect::<Vec<_>>();
				PdsAnswer::json(
					value!({ "blobs": (Value::from_serde(&files)?) }),
				)
			}
			"blob" => {
				let cid = call.need("cid", Cid::parse)?;
				let Some((blob, source)) = group.held_file(&cid).await? else {
					return Err(PdsRefusal::new(
						"BlobNotFound",
						format!("the group has no file {cid}"),
					)
					.into());
				};
				let body = group.file_body(&cid, source).await?;
				PdsAnswer::bytes(body, blob.mime_type)
			}
			"requests" => {
				let (requests, _) =
					group.join_requests(HostedPds::MAX_WAITING, None).await?;
				PdsAnswer::json(
					value!({ "requests": (Value::from_serde(&requests)?) }),
				)
			}
			"moderation" => PdsAnswer::json(Value::from_serde(
				&group.moderation_kept().await?,
			)?),
			part => {
				return Err(PdsRefusal::invalid(format!(
					"a group has no part `{part}`"
				))
				.into());
			}
		}
		.xok()
	}

	/// Take a group in from the host it is leaving, closed until its did
	/// names this one, `person` running it by the records it brings.
	async fn receive_group(
		&self,
		person: &Did,
		input: &PdsInput,
	) -> Result<Value> {
		if !self
			.options()
			.groups
			.as_ref()
			.is_some_and(|groups| groups.may_found(person))
		{
			return Err(PdsRefusal::forbidden(
				"NotAllowed",
				format!(
					"whoever runs this host has not let {person} bring a group"
				),
			)
			.into());
		}
		let did = input.need("did", Did::parse)?;
		let snapshot = input.read("snapshot", |snapshot| {
			snapshot.clone().into_serde::<GroupSnapshot>()?.xok()
		})?;
		let _turn = self.copy_turn(&did)?;

		// the group itself says it is coming here, by the key it has now
		let document = self
			.document(&did, true)
			.await
			.map_err(GroupSource::unreadable)?;
		let pds = document.pds_endpoint().map_err(GroupSource::unreadable)?;
		if pds == self.url() {
			return Err(PdsRefusal::new(
				"AlreadyHere",
				format!("{did} is on this host already"),
			)
			.into());
		}
		let key = document.signing_key().map_err(GroupSource::unreadable)?;
		let signed = ServiceAuth::verify_with(
			input.required("serviceJwt")?,
			self.did()?.as_str(),
			&GroupMoveMethod::RECEIVE,
			|_| {
				let key = key.clone();
				async move { key.xok() }
			},
			Timestamp::now(),
		)
		.await;
		if !signed.is_ok_and(|auth| auth.iss == did) {
			return Err(PdsRefusal::new(
				"BadServiceJwt",
				format!("{did} has not said it is moving here"),
			)
			.into());
		}
		let source = GroupSource {
			host: self,
			pds: pds.into(),
			group: &did,
			token: input.required("exportToken")?,
		};
		// whole and the group's, before anything here makes room for it
		let archive = source.pull("public", None).await?;
		RepoCar::read(&archive)
			.and_then(|archive| archive.commit.verify(&key))
			.map_err(GroupSource::unreadable)?;

		let is_new = self.make_room(&did, &snapshot).await?;
		let taken = self.take_group(person, &source, &snapshot, &archive).await;
		if is_new
			&& let Err(err) = &taken
			&& PdsRefusal::of(err)
				.is_some_and(|refusal| refusal.name == "Forbidden")
		{
			// not theirs to bring, so nothing of it stays
			self.close(&did, AccountStatus::Deleted).await?;
		}
		let taken = taken?;
		value!({
			"recommendedCreds": (self.recommended(&did).await?),
			"records": (taken.records),
			"blobs": (taken.files),
			"missing": (Value::from_serde(&taken.missing)?),
			"spaces": (snapshot.spaces.len() as u64),
			"repos": (Value::from_serde(&snapshot.repos)?),
		})
		.xok()
	}

	/// The one try at taking `group` in under way, until dropped.
	fn copy_turn(&self, group: &Did) -> Result<ExclusiveKey<Did>> {
		self.memory.copying.hold(group.clone()).ok_or_else(|| {
			PdsRefusal::new(
				"Copying",
				format!("{group} is being taken in already"),
			)
			.into()
		})
	}

	/// Claim an empty account for the group `did`, closed, in place of
	/// whatever is left of it here: one whose did names another host is not
	/// here. The keys of one before stay, since its did may be about to name
	/// them, and `false` says there was one.
	async fn make_room(
		&self,
		did: &Did,
		snapshot: &GroupSnapshot,
	) -> Result<bool> {
		let handle = self.handle_here(did, snapshot).await?;
		let before = match self.listing(did).await {
			Ok(listing) if listing.status == AccountStatus::Deleted => None,
			Ok(listing) => Some(listing.status),
			Err(_) => None,
		};
		if before.is_some_and(|status| {
			matches!(
				status,
				AccountStatus::Takendown | AccountStatus::Suspended
			)
		}) {
			return Err(PdsRefusal::new(
				"RepoTakendown",
				format!("{did} was taken down on this host"),
			)
			.into());
		}
		let keys = match before.is_some() {
			true => (*self.keys(did).await?).clone(),
			false => AccountKeys::generate()?,
		};
		self.begin(
			&handle,
			HostedArrival {
				replaces: before.is_some(),
				..self.arrival(did, &keys)?
			},
			GroupLogin::person()?,
		)
		.await?;
		before.is_none().xok()
	}

	/// The handle a group arriving goes by: its own domain where that still
	/// names it, else the name it had beneath its old host's, beneath this
	/// one's.
	async fn handle_here(
		&self,
		did: &Did,
		snapshot: &GroupSnapshot,
	) -> Result<SmolStr> {
		let address = snapshot.address.as_ref().unwrap_or(&snapshot.handle);
		if address != &snapshot.handle
			&& let Ok(handle) =
				self.check_handle_of(did, &snapshot.handle).await
		{
			return handle.xok();
		}
		let label = address.split('.').next().unwrap_or_default();
		let Some(domain) = self.options().handle_domains.first() else {
			return Err(PdsRefusal::new(
				"HandleNotAvailable",
				"this host gives no handles",
			)
			.into());
		};
		self.check_handle_of(did, &format!("{label}.{domain}"))
			.await
	}

	/// Pull everything of a group into the empty account claimed for it. What
	/// a try stopped partway leaves is replaced by the next.
	async fn take_group(
		&self,
		person: &Did,
		source: &GroupSource<'_>,
		snapshot: &GroupSnapshot,
		archive: &[u8],
	) -> Result<GroupTaken> {
		let did = source.group;
		let group = self.account(did).await?;
		group.import(archive).await?;

		// what it keeps of each space of its own, then its repo in every one
		for space in &snapshot.spaces {
			if &space.authority != did {
				return Err(PdsRefusal::invalid(format!(
					"`{space}` is no space of {did}"
				))
				.into());
			}
			let meta = source
				.pull("meta", Some(("space", &space.to_string())))
				.await?;
			let meta = SpaceMetaArchive::read(&meta)
				.map_err(GroupSource::unreadable)?;
			group
				.with_scope(RepoScope::space(space.clone(), did.clone()))
				.import_space(&meta)
				.await?;
		}
		for space in snapshot.spaces.iter().chain(&snapshot.repos) {
			let repo = source
				.pull("repo", Some(("space", &space.to_string())))
				.await?;
			let (commit, records) = RepoArchive::read(&repo, did, space)
				.map_err(GroupSource::unreadable)?;
			group
				.with_scope(RepoScope::space(space.clone(), did.clone()))
				.import_repo(&commit, records)
				.await?;
		}
		// known from its own records before the slow part
		if !group.is_run_by(person).await? {
			return Err(Self::not_its_admin(did));
		}
		if snapshot.moderated > 0 {
			let kept = source.pull_json("moderation").await?.into_serde()?;
			group.import_moderation(kept).await?;
		}
		if snapshot.requests > 0 {
			let answer = source.pull_json("requests").await?;
			group
				.import_join_requests(answer["requests"].clone().into_serde()?)
				.await?;
		}
		let (files, missing) = self.take_files(&group, source).await?;

		group
			.rows()
			.table()
			.put(HostedReceipt {
				received: Timestamp::now(),
			})
			.await?;
		// its keys and records outlive this machine before a did names them
		group.rows().kept().await?;
		GroupTaken {
			records: group.rows().table::<HostedRecord>().list().await?.len()
				as u64,
			files,
			missing,
		}
		.xok()
	}

	/// Pull every file the records of `group` name, answering how many, and
	/// each the host it leaves has not.
	async fn take_files(
		&self,
		group: &HostedPds,
		source: &GroupSource<'_>,
	) -> Result<(u64, Vec<Cid>)> {
		let named = group.missing_blobs().await?;
		if named.is_empty() {
			return (0, Vec::new()).xok();
		}
		let types = source.pull_json("blobs").await?["blobs"]
			.clone()
			.into_serde::<Vec<SnapshotFile>>()?
			.into_iter()
			.map(|file| (file.cid, file.mime_type))
			.collect::<HashMap<_, _>>();
		let (mut taken, mut missing) = (0, Vec::new());
		for cid in named {
			// one it never had is as one it has lost
			let Some(mime_type) = types.get(&cid) else {
				missing.push(cid);
				continue;
			};
			let Some(file) = source.file(&cid).await? else {
				missing.push(cid);
				continue;
			};
			let file = group
				.store_file(file.into_parts().1, mime_type.clone())
				.await?;
			if file.cid != cid {
				return Err(GroupSource::unreadable(format!(
					"the file {cid} arrived as {}",
					file.cid
				)));
			}
			taken += 1;
		}
		(taken, missing).xok()
	}

	/// Point the did of a group at the host that took it in, and close it
	/// here.
	///
	/// It is closed and every sign in ended first, so nothing is written here
	/// that the other host never hears of, and opened again where the did
	/// does not change. Where nobody can say whether it did, the group stays
	/// closed until it is moved again.
	async fn complete_group(
		&self,
		person: &Did,
		input: &PdsInput,
	) -> Result<Value> {
		let did = input.need("group", Did::parse)?;
		let group = self.moving_group(&did, person).await?;
		let named = input.read("recommendedCreds", |named| {
			named.clone().into_serde::<GroupDestination>()?.xok()
		})?;
		let Some(service) = named.services.get(PlcOperation::PDS) else {
			return Err(PdsRefusal::invalid(
				"`recommendedCreds` names no host",
			)
			.into());
		};
		let endpoint = service.endpoint.clone();
		if !named
			.verification_methods
			.contains_key(PlcOperation::SIGNING)
			|| named.rotation_keys.is_empty()
		{
			return Err(PdsRefusal::invalid(
				"`recommendedCreds` names a signing key and a rotation key",
			)
			.into());
		}
		let last = self.controlled(&did).await?;
		let own = self.options().signer.did_key();
		let mut next = PlcOperation {
			// whoever could take it back before still can
			rotation_keys: last
				.rotation_keys
				.iter()
				.filter(|key| **key != own)
				.cloned()
				.chain(named.rotation_keys)
				.collect(),
			verification_methods: named.verification_methods,
			..last.clone()
		};
		if !named.also_known_as.is_empty() {
			next.also_known_as = named.also_known_as;
		}
		next.services.extend(named.services);

		self.expects(&did).await?;
		let open = self.is_open(&did).await?;
		if open {
			// news of its writes, and the end of every credential it gave,
			// while its did still names this host
			for (_, (created, _)) in group.spaces().await? {
				if let Some(space) = created {
					group.end_credentials(&space.space, None).await?;
				}
			}
			self.settle(&did).await?;
			group
				.set_status(AccountStatus::Deactivated, Vec::new())
				.await?;
		}
		self.end_sign_ins(&did, None).await?;
		let refused = match Self::check_held(&group).await {
			Ok(()) => self.point_did(&did, &last, next).await?,
			Err(err) => Some(err),
		};
		if let Some(refused) = refused {
			if open {
				group.set_status(AccountStatus::Active, Vec::new()).await?;
			}
			return Err(refused);
		}

		// from here on it is the other host's
		self.document(&did, true).await?;
		group
			.owe(RepoEvent::account(&did, AccountStatus::Deactivated)?)
			.await?;
		group
			.rows()
			.table::<HostedExport>()
			.remove(HostedExport::KEY)
			.await?;
		value!({ "movedTo": (endpoint.as_str()) }).xok()
	}

	/// Refuse a closed `group` holding other than what it was pulled with.
	async fn check_held(group: &HostedPds) -> Result {
		let Some(export) = group
			.rows()
			.table::<HostedExport>()
			.get(HostedExport::KEY)
			.await?
			.filter(|export| export.expiry > Timestamp::now())
		else {
			return Err(PdsRefusal::new(
				"InvalidToken",
				"the group was not prepared to move in the last hour",
			)
			.into());
		};
		match export.held == Self::holding(group).await? {
			true => OK,
			false => Err(PdsRefusal::new(
				GroupMoveMethod::CHANGED,
				"the group was written to as it moved: take it in again",
			)
			.into()),
		}
	}

	/// Submit `next` as the operation of `did` after `last`, answering why
	/// where the directory turned it down.
	///
	/// ## Errors
	/// Errors where the directory cannot say which it holds.
	async fn point_did(
		&self,
		did: &Did,
		last: &PlcOperation,
		next: PlcOperation,
	) -> Result<Option<BevyError>> {
		let next = next.after(last)?.sign(&self.options().signer).await?;
		let Err(err) = self.directory().submit(did, &next).await else {
			return Ok(None);
		};
		if self.directory().latest(did).await?.as_ref() != Some(last) {
			return Err(err);
		}
		PdsRefusal::new(
			"InvalidOperation",
			format!("the directory refused the move: {err}"),
		)
		.xmap(BevyError::from)
		.xsome()
		.xok()
	}

	/// Open a group taken in here, its did naming this host.
	async fn activate_group(
		&self,
		person: &Did,
		input: &PdsInput,
	) -> Result<Value> {
		let did = input.need("did", Did::parse)?;
		let _turn = self.copy_turn(&did)?;
		let group = self.moving_group(&did, person).await?;
		let receipts = group.rows().table::<HostedReceipt>();
		let open = self.is_open(&did).await?;
		if !open && !receipts.exists(HostedReceipt::KEY).await? {
			return Err(PdsRefusal::new(
				"NotYet",
				format!("{did} was not taken in whole: take it in again"),
			)
			.into());
		}
		self.check_did(&did).await.map_err(|err| {
			PdsRefusal::new("NotYet", format!("{err}: ask again shortly"))
		})?;
		self.activate(&did).await?;
		receipts.remove(HostedReceipt::KEY).await?;
		let created = group
			.spaces()
			.await?
			.into_iter()
			.filter(|(_, (created, _))| created.is_some())
			.count();
		value!({ "spaces": (created as u64) }).xok()
	}
}

/// What a group brought.
struct GroupTaken {
	records: u64,
	files: u64,
	/// The files its records name that the host it leaves has not.
	missing: Vec<Cid>,
}

/// What the did of a group moving is to name.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupDestination {
	#[serde(default)]
	rotation_keys: Vec<SmolStr>,
	#[serde(default)]
	also_known_as: Vec<SmolStr>,
	#[serde(default)]
	verification_methods: alloc::collections::BTreeMap<SmolStr, SmolStr>,
	#[serde(default)]
	services: alloc::collections::BTreeMap<SmolStr, PlcService>,
}
