//! [`HostedPds`]: an account this process is the PDS of.
use super::hosted_batch::*;
use super::pds_host::lock;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;
use std::sync::Mutex;

/// The [`PdsProvider`] of an account hosted here: its public repo a signed
/// merkle tree any relay verifies, its spaces and their logs, all of it rows
/// of one [`TableStore`] partition and its files in a [`BlobStore`].
///
/// **A write is one atomic batch.** The records, the tree's changed blocks,
/// the signed commit and the event owed to the network land together or not
/// at all, conditional on the account's one [`HostedAccount`] row, so a crash
/// leaves a whole repo and two writers never interleave. A lost race is
/// retried from its reads. So it runs as well inside a partition action as
/// outside one, over any store whose batches are atomic.
///
/// **A file lands before the record naming it, and leaves after.** Bytes are
/// stored first and named by a row, a record may reference only a named file,
/// and [`sweep`](Self::sweep) takes the row of an unreferenced one before its
/// bytes. A crash leaves stray bytes and never a missing file.
///
/// **A file is served by what references it.** One pool holds the account's
/// files, and each repo answers those its own records reference, so a file of
/// a space is no public file unless a public record names it too.
///
/// The refusals and the log are [`EmulatorPds`]'s, one suite run over both,
/// but for the public repo's commit, which only a host keeps.
#[derive(Clone)]
pub struct HostedPds {
	pub(super) did: Did,
	pub(super) scope: RepoScope,
	pub(super) rows: TableStore,
	files: BlobStore,
	/// The `#atproto` key commits are signed with.
	pub(super) key: Arc<Es256Key>,
	/// The member acting as the group the account is, `None` for the account
	/// itself.
	pub(super) approver: Option<Did>,
	policies: SpacePolicies,
	/// What an account not given limits of its own may use.
	limits: PdsLimits,
	/// What its public repo never takes.
	private: PrivateCollections,
}

/// What a write to a hosted repo did.
#[derive(Debug, Clone, PartialEq)]
pub struct HostedWrite {
	/// Each record's version, `None` for one deleted.
	pub records: Vec<Option<StrongRef>>,
	/// The public repo's commit of it and the revision, `None` where nothing
	/// changed or the repo is a space's.
	pub commit: Option<(Cid, Tid)>,
}

impl core::fmt::Debug for HostedPds {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("HostedPds")
			.field("did", &self.did)
			.field("scope", &self.scope)
			.field("rows", &self.rows.describe())
			.finish_non_exhaustive()
	}
}

impl HostedPds {
	/// The provider id.
	pub const ID: &'static str = "hosted";
	/// How long a file no record references is kept, the time its uploader
	/// has to write the record.
	pub const UNREFERENCED: Duration = Duration::from_hours(6);

	/// The public repo of `did`, whose partition is `rows` and whose files
	/// are beneath `<did>/` in `files`, its commits signed with `key`.
	pub fn new(
		did: Did,
		rows: TableStore,
		files: BlobStore,
		key: Es256Key,
	) -> Self {
		Self {
			files: files.with_subfolder(
				FwdPath::default().join_segment(&PathSegment::of(&did)),
			),
			did,
			scope: RepoScope::Public,
			rows,
			key: Arc::new(key),
			approver: None,
			policies: default(),
			limits: PdsLimits::NONE,
			private: default(),
		}
	}

	/// An active account in memory, answering for
	/// [`EmulatorPds::TEST_DID`].
	pub async fn temp() -> Result<Self> {
		let pds = Self::new(
			Did::parse(EmulatorPds::TEST_DID)?,
			TableStore::new(InMemoryTableStore::new()),
			BlobStore::temp(),
			Es256Key::generate()?,
		);
		pds.create_account(AccountStatus::Active, Vec::new())
			.await?;
		pds.xok()
	}

	/// Keep spaces under `policies`, the baseline ones otherwise.
	pub fn with_policies(mut self, policies: SpacePolicies) -> Self {
		self.policies = policies;
		self
	}

	/// Hold the account to `limits` where it was given none of its own, no
	/// limit otherwise.
	pub fn with_limits(mut self, limits: PdsLimits) -> Self {
		self.limits = limits;
		self
	}

	/// Keep `private` out of its public repo.
	pub fn with_private(mut self, private: PrivateCollections) -> Self {
		self.private = private;
		self
	}

	/// Hold each write to what `approver`, a member of the group the account
	/// is, may do as it, `None` being the account itself.
	pub fn with_approver(mut self, approver: Option<Did>) -> Self {
		self.approver = approver;
		self
	}

	/// This account's repo `scope`.
	pub fn with_scope(&self, scope: RepoScope) -> Self {
		Self {
			scope,
			..self.clone()
		}
	}

	/// The account's rows.
	pub fn rows(&self) -> &TableStore { &self.rows }

	/// The key commits are signed with.
	pub fn key(&self) -> &Es256Key { &self.key }

	/// The kinds of space kept.
	pub fn policies(&self) -> &SpacePolicies { &self.policies }

	/// Begin the account with an empty repo, answering `false` for one
	/// already here. `events` are owed to the network ahead of its first
	/// commit.
	pub async fn create_account(
		&self,
		status: AccountStatus,
		events: Vec<RepoEvent>,
	) -> Result<bool> {
		if self.account().await?.is_some() {
			return Ok(false);
		}
		let write = RepoTree::new(None)?.write(&[], |_| async { Ok(vec![]) });
		let commit = RepoCommit::sign(
			self.did.clone(),
			Tid::now(),
			write.await?.root,
			&self.key,
		)?;
		let mut batch = HostedBatch::new(self);
		batch.account = Some((
			HostedAccount::new(self.did.clone(), status),
			Precondition::Absent,
		));
		for event in events {
			batch.owe(event)?;
		}
		batch.commit_empty(&commit)?;
		batch.land().await?;
		Ok(true)
	}

	/// The account's row, `None` before it is created here.
	pub async fn account(&self) -> Result<Option<HostedAccount>> {
		self.rows.table().get(HostedAccount::KEY).await
	}

	/// Move the account to `status`, owing the network `events` for it.
	pub async fn set_status(
		&self,
		status: AccountStatus,
		events: Vec<RepoEvent>,
	) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				batch.account_mut()?.status = status;
				for event in events.clone() {
					batch.owe(event)?;
				}
				batch.land().await
			})
			.await
	}

	/// What an account not given limits of its own may use.
	pub(super) fn limits(&self) -> &PdsLimits { &self.limits }

	/// What the account may use as it is.
	pub(super) async fn limits_now(&self) -> Result<PdsLimits> {
		self.account()
			.await?
			.and_then(|account| account.limits)
			.unwrap_or_else(|| self.limits.clone())
			.xok()
	}

	/// Hold the account to `limits` of its own, `None` being its host's.
	pub async fn set_limits(&self, limits: Option<PdsLimits>) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				batch.account_mut()?.limits = limits.clone();
				batch.land().await
			})
			.await
	}

	/// The events owed to the network, oldest first.
	pub async fn owed(&self) -> Result<Vec<OwedEvent>> {
		self.rows.table::<OwedEvent>().get_all().await
	}

	/// Take `repo` out of the writer set of this scope's space, one the
	/// account created, `false` where it was not in it.
	pub async fn remove_writer(&self, repo: &Did) -> Result<bool> {
		let space = self.scoped_space("remove a writer")?;
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_writable().await?;
				let removed = batch.drop_writer(space, repo).await?;
				if removed {
					batch.land().await?;
				}
				removed.xok()
			})
			.await
	}

	/// Record `writer`'s repo, kept elsewhere, in `space`, one the account
	/// created, its policy letting them write.
	pub async fn record_writer(
		&self,
		space: &SpaceRef,
		writer: WriterState,
	) -> Result {
		if !self.rights(space, Some(&writer.repo)).await?.write {
			return Err(RepoDuties::not_a_writer(space, &writer.repo));
		}
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				if batch.note_writer(space, writer.clone()).await? {
					batch.land().await?;
				}
				OK
			})
			.await
	}

	/// Forget `events`, their host having numbered them.
	pub async fn settle(&self, events: &[OwedEvent]) -> Result {
		let table = self.rows.table::<OwedEvent>();
		self.rows
			.apply(
				events
					.iter()
					.map(|event| {
						table.remove_write(event.key(), Precondition::Any)
					})
					.collect(),
			)
			.await
	}

	/// Make the account active, owing the network who it is, that it is here
	/// and where its repo stands, in that order; `false` for one already so.
	pub async fn activate(&self, handle: Option<&str>) -> Result<bool> {
		self.activate_from(handle, |_| true).await
	}

	/// [`activate`](Self::activate) an account whose status `may` be left,
	/// `false` for any other.
	pub(super) async fn activate_from(
		&self,
		handle: Option<&str>,
		may: impl Fn(AccountStatus) -> bool,
	) -> Result<bool> {
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				let account = batch.account_mut()?;
				if account.status.is_active() || !may(account.status) {
					return Ok(false);
				}
				account.status = AccountStatus::Active;
				let Some(commit) = self.commit().await? else {
					return Err(self.missing_repo());
				};
				batch.owe(RepoEvent::identity(&self.did, handle)?)?;
				batch.owe(RepoEvent::account(
					&self.did,
					AccountStatus::Active,
				)?)?;
				batch.owe(RepoEvent::sync(&commit)?)?;
				batch.land().await?;
				Ok(true)
			})
			.await
	}

	/// Owe the network `event`, whatever the account's status.
	pub async fn owe(&self, event: RepoEvent) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				batch.owe(event.clone())?;
				batch.land().await
			})
			.await
	}

	/// The public repo's latest signed commit.
	pub async fn commit(&self) -> Result<Option<RepoCommit>> {
		self.whole(|| self.commit_now()).await
	}

	async fn commit_now(&self) -> Result<Option<RepoCommit>> {
		let Some(HostedRepo {
			head: RepoHead::Tree { commit, .. },
			..
		}) = self.repo_row(HostedRepo::PUBLIC).await?
		else {
			return Ok(None);
		};
		self.blocks(vec![commit])
			.await?
			.first()
			.map(|block| RepoCommit::parse(block))
			.transpose()
	}

	/// Remove every file no record has referenced for
	/// [`UNREFERENCED`](Self::UNREFERENCED), answering their cids.
	pub async fn sweep(&self, now: Timestamp) -> Result<Vec<Cid>> {
		let used = self
			.rows
			.table::<HostedBlobUse>()
			.get_all()
			.await?
			.into_iter()
			.map(|used| used.cid)
			.collect::<HashSet<_>>();
		let before = now - Self::UNREFERENCED;
		let mut swept = Vec::new();
		for blob in self.rows.table::<HostedBlob>().get_all().await? {
			if used.contains(&blob.cid) || blob.uploaded > before {
				continue;
			}
			// asked again with the account held: a record may have taken it
			// up, or an upload renewed it, since
			let taken = ConflictRetry::default()
				.run(|| async {
					let mut batch = self.open().await?;
					let Some((row, cid)) = self
						.rows
						.table::<HostedBlob>()
						.get_with_cid(blob.cid.as_str())
						.await?
					else {
						return Ok(false);
					};
					if row != blob || self.is_used(&blob.cid).await? {
						return Ok(false);
					}
					batch.account_mut()?.spent.release(row.size);
					batch.remove_if::<HostedBlob>(
						blob.key(),
						Precondition::Matches(cid),
					);
					batch.land().await?;
					Ok(true)
				})
				.await?;
			if taken {
				// whoever restores the rows must not find one without its file
				self.rows.kept().await?;
				self.remove_file(&blob.path).await?;
				swept.push(blob.cid);
			}
		}
		swept.sort();
		swept.xok()
	}

	/// Remove every row and file of the account but the [`HostedAccount`]
	/// left saying so and the events owed for it.
	pub async fn delete_account(&self, events: Vec<RepoEvent>) -> Result {
		self.set_status(AccountStatus::Deleted, events).await?;
		self.finish_deletion().await
	}

	/// Remove whatever an account deleted still has, its host having stopped
	/// amid [`delete_account`](Self::delete_account).
	pub(super) async fn finish_deletion(&self) -> Result {
		self.remove_all(&[HostedAccount::table_name(), OwedEvent::table_name()])
			.await
	}

	/// Remove every row and file of the account, the row saying it was here
	/// among them, so it can begin again.
	pub async fn forget(&self) -> Result { self.remove_all(&[]).await }

	/// Its keys go last, so one stopped amid this is opened and finished.
	async fn remove_all(&self, kept: &[SmolStr]) -> Result {
		// an account restored from its copy is one deleted, or has its files
		self.rows.kept().await?;
		for path in self.files.list().await? {
			self.files.remove(&path).await?;
		}
		let mut tables = self.rows.tables().await?;
		tables.retain(|table| !kept.contains(table));
		tables.sort_by_key(|table| *table == HostedKeys::table_name());
		for table in tables {
			let spec = TableSpec::new(table);
			loop {
				let page = self
					.rows
					.scan(&spec, Scan::default().limit(Self::PAGE))
					.await?;
				if page.rows.is_empty() {
					break;
				}
				let writes = page
					.rows
					.into_iter()
					.map(|row| TableWrite::Remove {
						table: spec.clone(),
						key: row.key().clone(),
						precondition: Precondition::Any,
					})
					.collect();
				self.rows.apply(writes).await?;
			}
		}
		OK
	}

	/// The rows removed at once by [`delete_account`](Self::delete_account).
	const PAGE: usize = 500;

	/// A batch holding the account as it is, to run within a
	/// [`ConflictRetry`]: it lands only where no other write did since.
	pub(super) async fn open(&self) -> Result<HostedBatch<'_>> {
		let table = self.rows.table::<HostedAccount>();
		let Some((account, cid)) =
			table.get_with_cid(HostedAccount::KEY).await?
		else {
			return Err(PdsRefusal::new(
				"RepoNotFound",
				format!("{} is no account of this host", self.did),
			)
			.into());
		};
		let mut batch = HostedBatch::new(self);
		batch.account = Some((account, Precondition::Matches(cid)));
		batch.xok()
	}

	/// [`open`](Self::open), refusing an account that takes no write.
	pub(super) async fn open_writable(&self) -> Result<HostedBatch<'_>> {
		let mut batch = self.open().await?;
		let status = batch.account_mut()?.status;
		if !status.takes_writes() {
			return Err(PdsRefusal::unauthorized(
				status.refusal().unwrap_or("AccountInactive"),
				format!(
					"{} is {} and takes no write",
					self.did,
					status.reason().unwrap_or("active")
				),
			)
			.into());
		}
		batch.xok()
	}

	/// [`open_writable`](Self::open_writable), refusing an account closed as
	/// well: one moved away would lose what its old host still took.
	pub(super) async fn open_active(&self) -> Result<HostedBatch<'_>> {
		let mut batch = self.open_writable().await?;
		match batch.account_mut()?.status.is_active() {
			true => batch.xok(),
			false => Err(PdsRefusal::new(
				"AccountDeactivated",
				format!("{} is closed here and takes no write", self.did),
			)
			.into()),
		}
	}

	/// Write `writes` to this scope's repo, each under the precondition
	/// given or else its verb's own, all or none, and only where the public
	/// repo's latest commit is `swap` where one is given.
	pub async fn write(
		&self,
		writes: &[(RecordWrite, Option<Precondition>)],
		swap: Option<&Cid>,
	) -> Result<HostedWrite> {
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_active().await?;
				if let Some(swap) = swap {
					self.check_commit(swap).await?;
				}
				let mut points = 0;
				let mut deltas = Vec::<RecordDelta>::new();
				let mut written = Vec::with_capacity(writes.len());
				for (write, precondition) in writes {
					let (collection, rkey) = (write.collection(), write.rkey());
					if collection == &SpacePolicyRecord::COLLECTION
						&& self.hosts_authority().await?
					{
						return Err(RepoDuties::written_by_host());
					}
					let uri = self.uri(collection, rkey);
					// a batch may write one record twice, the second over the
					// first
					let at = match deltas.iter().position(|delta| {
						&delta.collection == collection && &delta.rkey == rkey
					}) {
						Some(at) => at,
						None => {
							let previous = self.value(collection, rkey).await?;
							deltas.push(RecordDelta {
								collection: collection.clone(),
								rkey: rkey.clone(),
								value: previous.clone(),
								previous,
							});
							deltas.len() - 1
						}
					};
					let delta = &mut deltas[at];
					let found = delta.value.as_ref().map(AtprotoValue::cid);
					match precondition {
						Some(precondition) => RecordConflict::check(
							precondition,
							&uri,
							found.as_ref(),
						)?,
						None => write.check(&uri, found.as_ref())?,
					}
					points += PdsSpending::points(write, found.is_some());
					let value = match write {
						RecordWrite::Create { record, .. }
						| RecordWrite::Update { record, .. } => {
							if self.scope == RepoScope::Public {
								self.private.check(collection)?;
							}
							let value =
								(**record).clone().into_record(collection)?;
							let blobs = RepoDuties::check_record(
								&uri,
								&value,
								delta.previous.as_ref(),
							)?;
							for blob in value
								.blob_refs()
								.into_iter()
								.filter(|blob| blobs.contains(&blob.cid))
							{
								self.check_file(&uri, &blob).await?;
							}
							written
								.push(Some(StrongRef::new(uri, value.cid())));
							Some(value)
						}
						RecordWrite::Delete { .. } => {
							written.push(None);
							None
						}
					};
					delta.value = value;
				}
				deltas.retain(|delta| {
					let (previous, value) = delta.cids();
					previous != value
				});
				self.check_policy(&deltas).await?;
				if deltas.is_empty() {
					return Ok(HostedWrite {
						records: written,
						commit: None,
					});
				}
				batch.spend(points)?;
				let commit = match &self.scope {
					RepoScope::Public => {
						batch.records(HostedRepo::PUBLIC, &deltas)?;
						batch
							.commit_public(&deltas, Announce::Changes)
							.await?
							.xsome()
					}
					RepoScope::Space { .. } => {
						batch.settle_group_records(self, &deltas).await?;
						batch.settle_moderation(self, &deltas).await?;
						batch.change_space(self, deltas);
						None
					}
				};
				batch.land().await?;
				HostedWrite {
					records: written,
					commit,
				}
				.xok()
			})
			.await
	}

	/// Refuse a write where the public repo's latest commit is not `swap`.
	async fn check_commit(&self, swap: &Cid) -> Result {
		match self.repo_row(HostedRepo::PUBLIC).await? {
			Some(HostedRepo {
				head: RepoHead::Tree { commit, .. },
				..
			}) if &commit == swap => OK,
			_ => Err(PdsRefusal::new(
				"InvalidSwap",
				format!("the repo's latest commit is not {swap}"),
			)
			.into()),
		}
	}

	/// The archive proving what the public repo holds at one record's place,
	/// or that it holds nothing: its commit, the path down its tree and the
	/// record.
	pub async fn prove_record(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Vec<u8>> {
		self.whole(|| self.prove_now(collection, rkey)).await
	}

	/// What `read` reads of the account's rows as they were at one moment:
	/// asked again where a write landed meanwhile.
	pub(super) async fn whole<T, Fut>(
		&self,
		read: impl Fn() -> Fut,
	) -> Result<T>
	where
		Fut: Future<Output = Result<T>>,
	{
		let writes = async || -> Result<Option<u64>> {
			self.account().await?.map(|account| account.writes).xok()
		};
		let mut before = writes().await?;
		for _ in 0..Self::MAX_READS {
			let answer = read().await;
			let after = writes().await?;
			if after == before {
				return answer;
			}
			before = after;
		}
		bevybail!(
			"{} was written each of the {} times it was read",
			self.describe(),
			Self::MAX_READS
		)
	}

	const MAX_READS: usize = 16;

	async fn prove_now(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Vec<u8>> {
		let Some(commit) = self.commit_now().await? else {
			return Err(self.missing_repo());
		};
		let (root, block) = commit.block()?;
		let mut blocks = vec![(root.clone(), Bytes::from(block))];
		blocks.extend(
			RepoTree::new(Some(&commit.data))?
				.prove(&RepoTree::path(collection, rkey), |cids| {
					self.blocks(cids)
				})
				.await?,
		);
		if let Some(value) = self.value(collection, rkey).await? {
			blocks.push((
				value.cid(),
				MediaType::DagCbor.serialize(&value)?.into(),
			));
		}
		RepoCar::write(&root, blocks)
	}

	/// Whether this scope is the authority's repo of a space the account
	/// created, where the space's policy is published.
	pub(super) async fn hosts_authority(&self) -> Result<bool> {
		match &self.scope {
			RepoScope::Space { space, author }
				if author == &space.authority =>
			{
				self.space_row(space).await?.is_some().xok()
			}
			_ => Ok(false),
		}
	}

	/// This account's handle to the authority's repo of `space`.
	fn authority_repo(&self, space: &SpaceRef) -> Self {
		self.with_scope(RepoScope::space(
			space.clone(),
			space.authority.clone(),
		))
	}

	/// Remove every record of this space's repo but the policy published
	/// there, its files released with them.
	async fn clear(&self) -> Result {
		self.scoped_space("clear records")?;
		let repo = HostedRepo::path_of(&self.scope);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_writable().await?;
				let published = self.hosts_authority().await?;
				let deltas = self
					.records(&repo)
					.await?
					.into_iter()
					.filter(|record| {
						!published
							|| record.collection
								!= SpacePolicyRecord::COLLECTION
					})
					.map(|record| RecordDelta {
						collection: record.collection,
						rkey: record.rkey,
						previous: Some(record.value),
						value: None,
					})
					.collect::<Vec<_>>();
				self.check_policy(&deltas).await?;
				batch.settle_group_records(self, &deltas).await?;
				batch.settle_moderation(self, &deltas).await?;
				batch.change_space(self, deltas);
				batch.land().await
			})
			.await
	}

	/// Create this scope's space, answering `false` for one already here.
	async fn create(&self, policy: SpacePolicy) -> Result<bool> {
		let space = self.scoped_space("create a space")?;
		self.policies.of(&policy)?;
		let authority = self.authority_repo(space);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = authority.open_active().await?;
				let held = self.any_space_row(space).await?;
				if held.as_ref().is_some_and(|held| !held.deleted) {
					return Ok(false);
				}
				batch.spend(3)?;
				self.check_group_space(space, None, Some(&policy)).await?;
				batch
					.put_space(&authority, HostedSpace {
						// one made again carries on from the one deleted
						rev: held.and_then(|held| held.rev),
						..HostedSpace::new(space.clone(), policy.clone())
					})
					.await?;
				batch.settle_group_space(self, space, Some(&policy)).await?;
				batch.land().await?;
				Ok(true)
			})
			.await
	}

	/// Keep this scope's space under `policy` from now, a member list going
	/// with the policy it was kept under.
	async fn set_policy(&self, policy: SpacePolicy) -> Result {
		let space = self.scoped_space("update a space")?;
		let lists_members = self.policies.of(&policy)?.lists_members();
		let authority = self.authority_repo(space);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = authority.open_active().await?;
				let Some(held) = self.space_row(space).await? else {
					return Err(RepoDuties::space_not_found(space));
				};
				self.check_group_space(
					space,
					Some(&held.policy),
					Some(&policy),
				)
				.await?;
				if !lists_members {
					for member in self.members(space).await? {
						batch.weigh(Some(&member), None)?;
						batch.remove::<HostedMember>(format!(
							"{}/{}",
							HostedSpace::path_of(space),
							member.did
						));
					}
				}
				batch
					.put_space(&authority, HostedSpace {
						policy: policy.clone(),
						..held
					})
					.await?;
				batch.settle_group_space(self, space, Some(&policy)).await?;
				batch.land().await
			})
			.await
	}

	/// Remove this scope's space, its members and every repo within it; for
	/// another account's space, the repos kept here of it.
	async fn remove_space(&self) -> Result {
		let space = self.scoped_space("delete a space")?;
		let path = HostedSpace::path_of(space);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_writable().await?;
				match self.space_row(space).await? {
					Some(held) => {
						self.check_group_space(space, Some(&held.policy), None)
							.await?;
						batch.settle_group_space(self, space, None).await?;
						batch.put(HostedSpace {
							deleted: true,
							..held
						})?;
					}
					None if space.authority == self.did => {
						return Err(RepoDuties::space_not_found(space));
					}
					None => {}
				}
				for registration in self.registrations(space).await? {
					batch.owe_notice(
						&registration,
						&SpaceNotice::SpaceDeleted,
					)?;
					batch.remove::<HostedRegistration>(registration.key());
				}
				for key in self.keys::<HostedWriter>(&path).await? {
					batch.remove::<HostedWriter>(key);
				}
				for member in self.members(space).await? {
					batch.weigh(Some(&member), None)?;
				}
				for key in self.keys::<HostedMember>(&path).await? {
					batch.remove::<HostedMember>(key);
				}
				for key in self.keys::<HostedRepo>(&path).await? {
					batch.remove::<HostedRepo>(key);
				}
				for row in self
					.rows
					.table::<HostedRecord>()
					.scan_all(Self::beneath(&path))
					.await?
				{
					batch.weigh(Some(&row.value), None)?;
					batch.remove::<HostedRecord>(row.key());
				}
				for key in self.keys::<HostedOp>(&path).await? {
					batch.remove::<HostedOp>(key);
				}
				for key in self.keys::<HostedBlobUse>(&path).await? {
					batch.remove::<HostedBlobUse>(key);
				}
				batch.land().await
			})
			.await
	}

	/// List `put` on this scope's space, each in place of any entry of
	/// theirs, and drop `removed`.
	async fn write_members(
		&self,
		put: Vec<SpaceMember>,
		removed: Vec<Did>,
	) -> Result {
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_active().await?;
				let space = self.memberspace().await?;
				let path = HostedSpace::path_of(space);
				batch.spend(3 * (put.len() + removed.len()) as u64)?;
				let held = self
					.members(space)
					.await?
					.into_iter()
					.map(|member| (member.did.clone(), member))
					.collect::<HashMap<_, _>>();
				for did in &removed {
					batch.weigh(held.get(did), None)?;
					batch.remove::<HostedMember>(format!("{path}/{did}"));
				}
				for member in &put {
					batch.weigh(held.get(&member.did), Some(member))?;
					batch.put(HostedMember {
						space: space.clone(),
						member: member.clone(),
					})?;
				}
				batch.land().await
			})
			.await
	}

	/// Refuse a write the space's policy does: to the account's own space
	/// before it is created, or by an author it does not let. Another
	/// account's space is its own host's to refuse.
	async fn check_policy(&self, deltas: &[RecordDelta]) -> Result {
		let RepoScope::Space { space, author } = &self.scope else {
			return OK;
		};
		let Some(row) = self.space_row(space).await? else {
			return match space.authority == self.did {
				true if author == &self.did => {
					Err(RepoDuties::space_not_created(space))
				}
				true => Err(RepoDuties::space_not_found(space)),
				false => OK,
			};
		};
		if !self.rights_under(&row, Some(author)).await?.write {
			return Err(RepoDuties::not_a_writer(space, author));
		}
		self.check_group_records(deltas).await?;
		self.check_labels(deltas).await?;
		self.policies
			.of(&row.policy)?
			.check_write(SpaceWrite {
				space: space.clone(),
				policy: row.policy,
				author: author.clone(),
				changes: deltas
					.iter()
					.map(|delta| {
						(
							delta.collection.clone(),
							delta.rkey.clone(),
							delta.value.clone(),
						)
					})
					.collect(),
				rows: self.rows.clone(),
			})
			.await
	}

	/// What `who` may do in `space`, one the account created, `None` being
	/// someone who does not say.
	pub(super) async fn rights(
		&self,
		space: &SpaceRef,
		who: Option<&Did>,
	) -> Result<SpaceAccessRights> {
		match self.space_row(space).await? {
			Some(row) => self.rights_under(&row, who).await,
			None => Err(RepoDuties::space_not_found(space)),
		}
	}

	/// What `did` is in the space of `row` by its list or its group's roles,
	/// `None` for one in neither.
	async fn member_of(
		&self,
		row: &HostedSpace,
		did: &Did,
	) -> Result<Option<MemberAccess>> {
		if row.policy.group()?.is_some() {
			return Pds::new(self.authority_repo(&row.space))
				.member_access_under(&row.policy, did)
				.await?
				.xsome()
				.xok();
		}
		self.rows
			.table::<HostedMember>()
			.get(format!("{}/{did}", HostedSpace::path_of(&row.space)))
			.await?
			.map(|HostedMember { member, .. }| {
				MemberAccess::listed(member.did, member.read, member.write)
			})
			.xok()
	}

	async fn rights_under(
		&self,
		row: &HostedSpace,
		who: Option<&Did>,
	) -> Result<SpaceAccessRights> {
		if who == Some(&row.space.authority) {
			return Ok(SpaceAccessRights {
				read: true,
				write: true,
			});
		}
		let member = match who {
			Some(did) => self.member_of(row, did).await?,
			None => None,
		};
		let mut rights = self
			.policies
			.of(&row.policy)?
			.access(&row.policy, member.as_ref());
		// a repo is someone's
		rights.write &= who.is_some();
		rights.xok()
	}

	/// Store `body` as a file of the account as it arrives, a repo free to
	/// reference it from now.
	pub(super) async fn store_file(
		&self,
		body: Body,
		mime_type: MediaType,
	) -> Result<BlobRef> {
		let name = SecureRandom::new()?.bytes::<16>();
		let path = SmolStr::from(digest_ext::to_hex(&name));
		let file = FwdPath::new(&path)?;
		let blob = match self.write_file(&file, body).await {
			Ok(written) => written.blob_ref(mime_type),
			Err(err) => {
				self.leave_file(&path).await;
				return Err(err);
			}
		};
		match self.keep_file(&path, &blob).await {
			Ok((kept, unkept)) => {
				if let Some(unkept) = unkept {
					self.leave_file(&unkept).await;
				}
				kept.xok()
			}
			Err(err) => {
				// a row may have landed though its answer never came
				let named = self
					.rows
					.table::<HostedBlob>()
					.get(blob.cid.as_str())
					.await;
				if named
					.is_ok_and(|held| held.is_none_or(|held| held.path != path))
				{
					self.leave_file(&path).await;
				}
				Err(err)
			}
		}
	}

	/// Remove the bytes at `path`, which no row names, saying so where they
	/// stay.
	async fn leave_file(&self, path: &str) {
		if let Err(err) = self.remove_file(path).await {
			debug!("a file not kept was left at {path}: {err}");
		}
	}

	/// Remove the bytes at `path`, none being there as good as removed.
	async fn remove_file(&self, path: &str) -> Result {
		let path = FwdPath::new(path)?;
		match self.files.remove(&path).await {
			Err(_) if !self.files.exists(&path).await? => OK,
			removed => removed,
		}
	}

	/// Write `body` at `path`, answering what it came to.
	async fn write_file(
		&self,
		path: &FwdPath,
		body: Body,
	) -> Result<BlobHasher> {
		let body = match body {
			Body::Bytes(bytes) => {
				let hasher = BlobHasher::default().with(&bytes);
				self.files.insert(path, bytes).await?;
				return hasher.xok();
			}
			body => body,
		};
		let hasher = Arc::new(Mutex::new(BlobHasher::default()));
		let passing = hasher.clone();
		let body = Body::stream(body.map(move |chunk| {
			chunk.inspect(|chunk| lock(&passing).update(chunk))
		}));
		self.files.insert_body(path, body).await?;
		lock(&hasher).clone().xok()
	}

	/// Count `blob` as a file of the account's, written at `path`, answering
	/// what it is kept as and the path of any other copy, which is not kept:
	/// one held already stays where it is, unless its bytes are gone or cut
	/// short, when this one is kept in its place.
	async fn keep_file(
		&self,
		path: &SmolStr,
		blob: &BlobRef,
	) -> Result<(BlobRef, Option<SmolStr>)> {
		let table = self.rows.table::<HostedBlob>();
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open_writable().await?;
				let held = table.get(blob.cid.as_str()).await?;
				let used = self.is_used(&blob.cid).await?;
				let new = match held {
					Some(_) => NewFile::Held,
					// an account arriving brings its every file at once
					None if used => NewFile::Owed,
					None => NewFile::Added,
				};
				// what a record says of its file stays true of it
				let mime_type = held
					.as_ref()
					.filter(|_| used)
					.map_or(&blob.mime_type, |held| &held.mime_type)
					.clone();
				let account = batch.account_mut()?;
				account.spent.upload(
					account.limits.as_ref().unwrap_or(&self.limits),
					blob.size,
					new,
					Timestamp::now(),
				)?;
				let held = held.map(|held| held.path);
				let kept_path = match &held {
					Some(held)
						if self
							.files
							.holds_blob(&FwdPath::new(held)?, blob)
							.await? =>
					{
						held
					}
					_ => path,
				};
				let unkept = held
					.iter()
					.chain([path])
					.find(|path| *path != kept_path)
					.cloned();
				batch.put(HostedBlob {
					cid: blob.cid.clone(),
					mime_type: mime_type.clone(),
					size: blob.size,
					path: kept_path.clone(),
					// its time to be referenced renewed
					uploaded: Timestamp::now(),
				})?;
				batch.land().await?;
				let kept = BlobRef {
					mime_type,
					..blob.clone()
				};
				(kept, unkept).xok()
			})
			.await
	}

	/// The file at `cid` and what it was uploaded as, where a record of this
	/// scope's repo references it.
	pub async fn file(
		&self,
		cid: &Cid,
	) -> Result<Option<(HostedBlob, BlobSource)>> {
		let repo = HostedRepo::path_of(&self.scope);
		let used = self
			.rows
			.table::<HostedBlobUse>()
			.scan_first(Self::beneath(&format!("{repo}/{cid}")), 1)
			.await?;
		match used.is_empty() {
			true => Ok(None),
			false => self.held_file(cid).await,
		}
	}

	/// The file at `cid` and what it was uploaded as, whichever repo of the
	/// account's references it.
	pub(super) async fn held_file(
		&self,
		cid: &Cid,
	) -> Result<Option<(HostedBlob, BlobSource)>> {
		let Some(blob) =
			self.rows.table::<HostedBlob>().get(cid.as_str()).await?
		else {
			return Ok(None);
		};
		let stat = BlobStat {
			size: blob.size,
			md5: None,
		};
		let path = FwdPath::new(&blob.path)?;
		let source = BlobSource::new(self.files.clone(), path, stat);
		Some((blob, source)).xok()
	}

	/// The bytes of `source`, the file `cid`, its last part read before they
	/// are answered: one the store has lost is refused as never here, so
	/// whoever asked sends it again or goes on without it.
	///
	/// ## Errors
	/// Errors as the host's own failure where its store cannot say.
	pub(super) async fn file_body(
		&self,
		cid: &Cid,
		source: BlobSource,
	) -> Result<Body> {
		let path = source.path().clone();
		let opened = match source.open_body().await {
			// with the account's folder gone too the store itself is out of
			// reach, ie a disk not mounted, which says nothing of one file
			Ok(None) if !self.files.store_exists().await.unwrap_or(false) => {
				Err(bevyhow!("{} is not there", self.files.describe()))
			}
			opened => opened,
		};
		match opened {
			Ok(Some(body)) => body.xok(),
			Ok(None) => {
				warn!(
					"{} has lost `{path}`, the file {cid} of {}",
					self.files.describe(),
					self.did
				);
				Err(PdsRefusal::new(
					"BlobNotFound",
					format!("this host has lost the file {cid}"),
				)
				.into())
			}
			Err(err) => {
				error!("`{path}` was not read: {err}");
				Err(PdsRefusal::new(
					"InternalServerError",
					format!("the file {cid} cannot be read now"),
				)
				.with_status(StatusCode::INTERNAL_SERVER_ERROR)
				.into())
			}
		}
	}

	/// Refuse a reference to a file never uploaded, or uploaded as another
	/// type than `blob` says.
	async fn check_file(&self, uri: &AtUri, blob: &BlobRef) -> Result {
		match self
			.rows
			.table::<HostedBlob>()
			.get(blob.cid.as_str())
			.await?
		{
			None => Err(RepoDuties::missing_blob(uri, &blob.cid)),
			Some(held) if held.mime_type != blob.mime_type => {
				Err(PdsRefusal::new(
					"InvalidMimeType",
					format!(
						"{uri} references blob {} as {} and it was uploaded \
						 as {}",
						blob.cid, blob.mime_type, held.mime_type
					),
				)
				.into())
			}
			Some(_) => OK,
		}
	}

	/// Whether any record of any repo references `cid`.
	async fn is_used(&self, cid: &Cid) -> Result<bool> {
		let page = self
			.rows
			.table::<HostedBlobUse>()
			.scan_index(
				HostedBlobUse::CID,
				IndexScan::default().eq([cid.as_str()]).limit(1),
			)
			.await?;
		(!page.rows.is_empty()).xok()
	}

	pub(super) async fn value(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Option<AtprotoValue>> {
		let repo = HostedRepo::path_of(&self.scope);
		self.rows
			.table::<HostedRecord>()
			.get(format!("{repo}/{collection}/{rkey}"))
			.await?
			.map(|row| row.value)
			.xok()
	}

	pub(super) fn uri(&self, collection: &Nsid, rkey: &Rkey) -> AtUri {
		AtUri::scoped(
			self.did.clone(),
			self.scope.clone(),
			collection.clone(),
			rkey.clone(),
		)
	}

	/// Every record of `repo`, in path order.
	pub(super) async fn records(
		&self,
		repo: &str,
	) -> Result<Vec<ArchiveRecord>> {
		self.rows
			.table::<HostedRecord>()
			.scan_all(Self::beneath(repo))
			.await?
			.into_iter()
			.map(|row| {
				let (collection, rkey) =
					Self::split_path(&row.path[repo.len() + 1..])?;
				ArchiveRecord::new(collection, rkey, row.value).xok()
			})
			.collect()
	}

	pub(super) fn split_path(path: &str) -> Result<(Nsid, Rkey)> {
		let Some((collection, rkey)) = path.split_once('/') else {
			bevybail!("`{path}` is no record's path");
		};
		(Nsid::parse(collection)?, Rkey::parse(rkey)?).xok()
	}

	/// The bytes of each public block, in order.
	pub(super) async fn blocks(&self, cids: Vec<Cid>) -> Result<Vec<Bytes>> {
		let table = self.rows.table::<HostedBlock>();
		let mut blocks = Vec::with_capacity(cids.len());
		for cid in cids {
			let Some(block) = table.get(cid.as_str()).await? else {
				bevybail!("{} lacks its block {cid}", self.describe());
			};
			blocks.push(Bytes::copy_from_slice(block.bytes.as_bytes()?));
		}
		blocks.xok()
	}

	pub(super) async fn repo_row(
		&self,
		repo: &str,
	) -> Result<Option<HostedRepo>> {
		self.rows.table().get(repo).await
	}

	pub(super) async fn space_row(
		&self,
		space: &SpaceRef,
	) -> Result<Option<HostedSpace>> {
		self.any_space_row(space)
			.await?
			.filter(|row| !row.deleted)
			.xok()
	}

	/// The row of `space`, one deleted among them.
	pub(super) async fn any_space_row(
		&self,
		space: &SpaceRef,
	) -> Result<Option<HostedSpace>> {
		self.rows
			.table()
			.get(HostedSpace::path_of(space).as_str())
			.await
	}

	/// The syncers registered for `space`.
	pub(super) async fn registrations(
		&self,
		space: &SpaceRef,
	) -> Result<Vec<HostedRegistration>> {
		self.rows
			.table::<HostedRegistration>()
			.scan_all(Self::beneath(&HostedSpace::path_of(space)))
			.await
	}

	/// The members `space` lists.
	pub(super) async fn members(
		&self,
		space: &SpaceRef,
	) -> Result<Vec<SpaceMember>> {
		self.rows
			.table::<HostedMember>()
			.scan_all(Self::beneath(&HostedSpace::path_of(space)))
			.await?
			.into_iter()
			.map(|row| row.member)
			.collect::<Vec<_>>()
			.xok()
	}

	/// This scope's space where its policy lists members, else the refusal.
	async fn memberspace(&self) -> Result<&SpaceRef> {
		let space = self.scoped_space("list members")?;
		let Some(row) = self.space_row(space).await? else {
			return Err(RepoDuties::space_not_found(space));
		};
		match self.policies.of(&row.policy)?.lists_members() {
			true => space.xok(),
			false => Err(RepoDuties::not_a_memberspace(space)),
		}
	}

	/// Every space the account created or keeps a repo in, by path, each with
	/// its row where it created it and its repo where it keeps one.
	pub(super) async fn spaces(
		&self,
	) -> Result<BTreeMap<SmolStr, (Option<HostedSpace>, Option<HostedRepo>)>> {
		let mut spaces = BTreeMap::<
			SmolStr,
			(Option<HostedSpace>, Option<HostedRepo>),
		>::new();
		for row in self.rows.table::<HostedSpace>().get_all().await? {
			if !row.deleted {
				let path = HostedSpace::path_of(&row.space);
				spaces.entry(path).or_default().0 = Some(row);
			}
		}
		for row in self.rows.table::<HostedRepo>().get_all().await? {
			if row.repo == HostedRepo::PUBLIC {
				continue;
			}
			let (space, author) = HostedSpace::split_path(&row.repo)?;
			if author == self.did.as_str() {
				spaces.entry(HostedSpace::path_of(&space)).or_default().1 =
					Some(row);
			}
		}
		spaces.xok()
	}

	/// The writer set of this scope's space, one the account created: every
	/// repo in it as last heard of, who is taken down among them, as
	/// [`told_writers`](Self::told_writers) are not.
	pub(super) async fn writers(&self) -> Result<Vec<WriterState>> {
		let space = self.scoped_space("list writers")?;
		self.rows
			.table::<HostedWriter>()
			.scan_all(Self::beneath(&HostedSpace::path_of(space)))
			.await?
			.into_iter()
			.map(|row| row.state())
			.collect()
	}

	/// This space repo's commit, `None` before its first write.
	async fn space_commit(&self) -> Result<Option<SpaceCommit>> {
		let RepoScope::Space { space, author } = &self.scope else {
			bevybail!(
				"{} keeps no space commit of the public repo",
				self.describe()
			);
		};
		self.repo_row(&HostedRepo::path_of(&self.scope))
			.await?
			.map(|row| {
				let (rev, hash) = row.hash()?;
				SpaceCommit::new(author.clone(), space.clone(), rev, &hash)
					.xok()
			})
			.transpose()
	}

	/// The ops logged after `since`, oldest first, each inlining the record's
	/// current value where it is still the record's version.
	async fn ops(&self, since: Option<Tid>) -> Result<RepoOps> {
		self.whole(|| self.ops_now(since)).await
	}

	async fn ops_now(&self, since: Option<Tid>) -> Result<RepoOps> {
		let Some(commit) = self.space_commit().await? else {
			return Err(self.missing_repo());
		};
		let repo = HostedRepo::path_of(&self.scope);
		let mut scan = Self::beneath(&repo);
		if let Some(since) = since {
			// past every op of that revision
			scan = scan.from(Self::past(&format!("{repo}/{since}")));
		}
		let mut ops = Vec::new();
		for row in self.rows.table::<HostedOp>().scan_all(scan).await? {
			let mut op = row.op;
			if let Some(cid) = &op.cid
				&& let Some(current) =
					self.value(&op.collection, &op.rkey).await?
				&& &current.cid() == cid
			{
				op.value = Some(current);
			}
			ops.push(op);
		}
		RepoOps { ops, commit }.xok()
	}

	pub(super) fn missing_repo(&self) -> BevyError {
		PdsRefusal::new(
			"RepoNotFound",
			format!("{} has never been written", self.describe()),
		)
		.into()
	}

	/// This scope's space, else the error that `act` needs one.
	pub(super) fn scoped_space(&self, act: &str) -> Result<&SpaceRef> {
		self.scope.space_ref().ok_or_else(|| {
			bevyhow!("{} cannot {act} in the public repo", self.describe())
		})
	}

	/// The keys of `T` beneath `path`, a page of rows held at a time.
	pub(super) async fn keys<T: TableStoreRow>(
		&self,
		path: &str,
	) -> Result<Vec<TableKey>> {
		let spec = TableSpec::new(T::table_name());
		let mut keys = Vec::new();
		let mut scan = Self::beneath(path).limit(Self::PAGE);
		loop {
			let page = self.rows.scan(&spec, scan.clone()).await?;
			keys.extend(page.rows.iter().map(|row| row.key().clone()));
			match page.cursor {
				Some(cursor) => scan = scan.with_cursor(Some(cursor)),
				None => return Ok(keys),
			}
		}
	}

	/// The keys `<path>/..`.
	pub(super) fn beneath(path: &str) -> Scan {
		Scan::default()
			.from(format!("{path}/"))
			.before(Self::past(path))
	}

	/// The first key past every `<path>/..`, `0` being the byte after `/`.
	pub(super) fn past(path: &str) -> String { format!("{path}0") }
}

impl PdsProvider for HostedPds {
	fn box_clone(&self) -> Box<dyn PdsProvider> { Box::new(self.clone()) }

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		format!("{} {} in {}", Self::ID, self.did, self.rows.describe())
	}

	fn did(&self) -> &Did { &self.did }

	fn did_change(&self, event: &BlobEvent) -> bool {
		self.files.did_change(event)
	}

	fn scope(&self) -> &RepoScope { &self.scope }

	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>> {
		let scoped: Box<dyn PdsProvider> = Box::new(self.with_scope(scope));
		scoped.xok()
	}

	fn get_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result<Option<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move {
			this.value(&collection, &rkey)
				.await?
				.map(|value| RecordEntry {
					uri: this.uri(&collection, &rkey),
					cid: value.cid(),
					value,
				})
				.xok()
		})
	}

	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>> {
		let this = self.clone();
		Box::pin(async move {
			this.write(
				&[(
					RecordWrite::Update { collection, record },
					Some(precondition),
				)],
				None,
			)
			.await?
			.records
			.pop()
			.flatten()
			.ok_or_else(|| bevyhow!("a record put answers its version"))
		})
	}

	fn delete_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.write(
				&[(
					RecordWrite::Delete { collection, rkey },
					Some(precondition),
				)],
				None,
			)
			.await?;
			OK
		})
	}

	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move {
			let path =
				format!("{}/{collection}", HostedRepo::path_of(&this.scope));
			this.rows
				.table::<HostedRecord>()
				.scan_all(Self::beneath(&path))
				.await?
				.into_iter()
				.map(|row| {
					let rkey = Rkey::parse(&row.path[path.len() + 1..])?;
					RecordEntry {
						uri: this.uri(&collection, &rkey),
						cid: row.value.cid(),
						value: row.value,
					}
					.xok()
				})
				.collect()
		})
	}

	fn upload_blob(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> SendBoxedFuture<Result<BlobRef>> {
		let this = self.clone();
		Box::pin(async move {
			// refused as it ends where it is any other blob
			let body = origin.open(&blob.cid).await?.into_body();
			this.store_file(body, blob.mime_type).await
		})
	}

	fn open_blob(
		&self,
		cid: Cid,
	) -> SendBoxedFuture<Result<Option<BlobContent>>> {
		let this = self.clone();
		Box::pin(async move {
			this.file(&cid)
				.await?
				.map(|(_, source)| BlobContent::File(source))
				.xok()
		})
	}

	fn has_blob(&self, blob: BlobRef) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			match this.file(&blob.cid).await? {
				Some((_, source)) => {
					this.files.holds_blob(source.path(), &blob).await
				}
				None => Ok(false),
			}
		})
	}

	fn blob_limit(&self) -> SendBoxedFuture<Result<Option<u64>>> {
		let this = self.clone();
		Box::pin(
			async move { this.limits_now().await?.file_bytes.xsome().xok() },
		)
	}

	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>> {
		let this = self.clone();
		Box::pin(async move {
			let mut cids = this
				.rows
				.table::<HostedBlobUse>()
				.scan_all(Self::beneath(&HostedRepo::path_of(&this.scope)))
				.await?
				.into_iter()
				.map(|used| used.cid)
				.collect::<Vec<_>>();
			cids.sort();
			cids.dedup();
			cids.xok()
		})
	}

	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>> {
		let this = self.clone();
		Box::pin(async move {
			this.write(
				&writes
					.into_iter()
					.map(|write| (write, None))
					.collect::<Vec<_>>(),
				None,
			)
			.await?
			.records
			.xok()
		})
	}

	fn clear_records(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.clear().await })
	}

	fn get_space(&self) -> SendBoxedFuture<Result<Option<SpacePolicy>>> {
		let this = self.clone();
		Box::pin(async move {
			this.space_row(this.scoped_space("read a space")?)
				.await?
				.map(|row| row.policy)
				.xok()
		})
	}

	fn create_space(
		&self,
		policy: SpacePolicy,
	) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move { this.create(policy).await })
	}

	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.set_policy(policy).await })
	}

	fn delete_space(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.remove_space().await })
	}

	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.rows
				.table::<HostedSpace>()
				.scan_all(Self::beneath(&format!("{}/{type}", this.did)))
				.await?
				.into_iter()
				.filter(|row| !row.deleted)
				.map(|row| row.space)
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn written_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.spaces()
				.await?
				.into_iter()
				.filter(|(_, (_, repo))| repo.is_some())
				.map(|(path, _)| Ok(HostedSpace::split_path(&path)?.0))
				.filter(|space| {
					space.as_ref().is_ok_and(|space| {
						space.r#type == r#type && space.authority != this.did
					})
				})
				.collect()
		})
	}

	fn latest_commit(&self) -> SendBoxedFuture<Result<Option<SpaceCommit>>> {
		let this = self.clone();
		Box::pin(async move { this.space_commit().await })
	}

	fn list_repo_ops(
		&self,
		since: Option<Tid>,
	) -> SendBoxedFuture<Result<RepoOps>> {
		let this = self.clone();
		Box::pin(async move { this.ops(since).await })
	}

	fn get_repo(
		&self,
	) -> SendBoxedFuture<Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>>> {
		let this = self.clone();
		Box::pin(async move {
			let repo = HostedRepo::path_of(&this.scope);
			let Some((commit, records)) = this
				.whole(|| async {
					let Some(commit) = this.space_commit().await? else {
						return Ok(None);
					};
					Some((commit, this.records(&repo).await?)).xok()
				})
				.await?
			else {
				return Ok(None);
			};
			RepoDuties::check_archive(this.describe(), &commit, &records)?;
			Some((commit, records)).xok()
		})
	}

	fn list_refs(&self) -> SendBoxedFuture<Result<Vec<StrongRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.records(&HostedRepo::path_of(&this.scope))
				.await?
				.into_iter()
				.map(|record| {
					StrongRef::new(
						this.uri(&record.collection, &record.rkey),
						record.cid,
					)
				})
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn list_writers(&self) -> SendBoxedFuture<Result<Vec<WriterState>>> {
		let this = self.clone();
		Box::pin(async move { this.told_writers().await })
	}

	fn put_members(
		&self,
		members: Vec<SpaceMember>,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.write_members(members, Vec::new()).await })
	}

	fn remove_members(&self, members: Vec<Did>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.write_members(Vec::new(), members).await })
	}

	fn remove_writer(&self, repo: Did) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			HostedPds::remove_writer(&this, &repo).await?;
			OK
		})
	}

	fn list_members(&self) -> SendBoxedFuture<Result<Vec<SpaceMember>>> {
		let this = self.clone();
		Box::pin(async move { this.members(this.memberspace().await?).await })
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bytes::Bytes;

	fn collection() -> Nsid { nsid!("com.example.note") }
	fn rkey(key: &str) -> Rkey { Rkey::parse(key).unwrap() }
	fn note(key: &str, value: Value) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(rkey(key), value.try_into().unwrap())
	}
	/// A note at `key` holding `blob`.
	fn picture(key: &str, blob: &BlobRef) -> Rkeyed<AtprotoValue> {
		note(key, value!({ "image": (Value::from_serde(blob).unwrap()) }))
	}
	fn public(hosted: &HostedPds) -> Pds { Pds::new(hosted.clone()) }

	/// An account over `rows`.
	async fn over(rows: impl TableProvider) -> HostedPds {
		let hosted = HostedPds::new(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			TableStore::new(rows),
			BlobStore::temp(),
			Es256Key::generate().unwrap(),
		);
		hosted
			.create_account(AccountStatus::Active, Vec::new())
			.await
			.unwrap();
		hosted
	}

	/// The archive exported, checked as a reader of the network would: signed
	/// by the account, its tree whole and canonical.
	async fn verified(hosted: &HostedPds) -> RepoCar {
		let archive = RepoCar::read(&hosted.export().await.unwrap()).unwrap();
		archive
			.commit
			.verify(&AccountKey::P256(hosted.key().public_key()))
			.unwrap();
		archive
	}

	#[beet_core::test(timeout_ms = 60_000)]
	async fn conforms() {
		let hosted = HostedPds::temp().await.unwrap();
		pds_test::run(&public(&hosted)).await;
		pds_test::run_groups(&public(&hosted)).await;
	}

	#[cfg(all(feature = "sqlite", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn conforms_over_sqlite() {
		let hosted = over(SqliteStore::memory("hosted-conforms")).await;
		pds_test::run(&public(&hosted)).await;
		pds_test::run_groups(&public(&hosted)).await;
	}

	#[beet_core::test]
	async fn every_commit_is_signed_and_owed() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		pds.put_record(&collection(), note("a", value!({ "n": 1 })))
			.await
			.unwrap();
		pds.put_record(&collection(), note("a", value!({ "n": 2 })))
			.await
			.unwrap();
		// the same body again changes nothing, so commits nothing
		pds.put_record(&collection(), note("a", value!({ "n": 2 })))
			.await
			.unwrap();
		pds.delete_record(&collection(), &rkey("a")).await.unwrap();
		verified(&hosted).await.records.xpect_empty();

		let owed = hosted.owed().await.unwrap();
		owed.len().xpect_eq(4);
		let bodies = owed
			.iter()
			.map(|owed| {
				owed.event.did().unwrap().xpect_eq(hosted.did().clone());
				owed.event.body.clone().decode()
			})
			.collect::<Vec<_>>();
		// each names the one before it, which a relay follows a repo by
		bodies[0]["since"].clone().xpect_eq(Value::Null);
		for pair in bodies.windows(2) {
			pair[1]["since"].clone().xpect_eq(pair[0]["rev"].clone());
			let (_, blocks) =
				RepoCar::read_blocks(pair[0]["blocks"].as_bytes().unwrap())
					.unwrap();
			let commit =
				Cid::parse(pair[0]["commit"]["$link"].as_str().unwrap())
					.unwrap();
			RepoCommit::parse(&blocks[&commit])
				.unwrap()
				.data
				.as_str()
				.xpect_eq(pair[1]["prevData"]["$link"].as_str().unwrap());
		}
		bodies[1..]
			.iter()
			.map(|body| body["ops"][0]["action"].as_str().unwrap().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["create", "update", "delete"]);
		// settled, an event is forgotten
		hosted.settle(&owed[..1]).await.unwrap();
		hosted.owed().await.unwrap().len().xpect_eq(3);
	}

	/// The backend lost at the batch: nothing of the write is there, and the
	/// repo still verifies.
	#[beet_core::test]
	async fn a_write_lands_whole_or_not_at_all() {
		let rows = FaultyTableStore::new(InMemoryTableStore::new());
		let hosted = over(rows.clone()).await;
		let pds = public(&hosted);
		pds.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap();
		let before = hosted.commit().await.unwrap();
		rows.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
		pds.put_record(&collection(), note("b", value!({})))
			.await
			.unwrap_err();
		rows.set_fault(TableOp::Apply, None);
		hosted.commit().await.unwrap().xpect_eq(before);
		verified(&hosted).await.records.len().xpect_eq(1);
		hosted.owed().await.unwrap().len().xpect_eq(2);
	}

	#[beet_core::test]
	async fn writers_at_once_all_land() {
		let hosted = HostedPds::temp().await.unwrap();
		async_ext::try_join_all((0..6).map(|index| {
			let pds = public(&hosted);
			async move {
				pds.put_record(
					&collection(),
					note(&format!("k{index}"), value!({ "n": index })),
				)
				.await
			}
		}))
		.await
		.unwrap();
		verified(&hosted).await.records.len().xpect_eq(6);
	}

	/// A write overtaken between any two of its reads is made again, as one
	/// overtaken before it lands is, and whoever reads the commit meanwhile
	/// reads one.
	///
	/// REGRESSION: one reading the tree as another write retired its blocks
	/// was refused, the repo said to lack a block.
	#[beet_core::test]
	async fn an_overtaken_write_is_made_again() {
		let hosted =
			over(FaultyTableStore::new(InMemoryTableStore::new()).yielding())
				.await;
		let pds = public(&hosted);
		for steps in 0..24 {
			let put = async |name: &str| {
				let record =
					note(&format!("{name}{steps}"), value!({ "n": steps }));
				pds.put_record(&collection(), record).await
			};
			let late = async {
				for _ in 0..steps {
					futures_lite::future::yield_now().await;
				}
				futures_lite::future::try_zip(put("late"), async {
					hosted.commit().await?.unwrap().xok()
				})
				.await
			};
			futures_lite::future::try_zip(put("early"), late)
				.await
				.unwrap();
		}
		verified(&hosted).await.records.len().xpect_eq(48);
	}

	#[beet_core::test]
	async fn moves_whole_and_under_a_new_key() {
		let from = HostedPds::temp().await.unwrap();
		let pds = public(&from);
		let blob = pds.upload_blob("png", MediaType::Png).await.unwrap();
		pds.apply_writes(
			(0..40)
				.map(|index| RecordWrite::Create {
					collection: collection(),
					record: note(&format!("k{index}"), value!({ "n": index })),
				})
				.collect(),
		)
		.await
		.unwrap();
		pds.put_record(&collection(), picture("img", &blob))
			.await
			.unwrap();
		let space = pds.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let secret = space.upload_blob("secret", MediaType::Png).await.unwrap();
		space
			.put_record(&collection(), picture("img", &secret))
			.await
			.unwrap();

		let to = HostedPds::temp().await.unwrap();
		// a record left over from an earlier try is replaced
		public(&to)
			.put_record(&collection(), note("stale", value!({})))
			.await
			.unwrap();
		to.import(&from.export().await.unwrap()).await.unwrap();
		let (old, new) = (verified(&from).await, verified(&to).await);
		new.records.xpect_eq(old.records);
		new.commit.data.xpect_eq(old.commit.data);
		(new.commit.rev > old.commit.rev).xpect_true();
		to.missing_blobs()
			.await
			.unwrap()
			.xpect_eq(vec![blob.cid.clone()]);

		// a space keeps its revision and digest, so a reader follows on
		let meta = from
			.with_scope(space.scope().clone())
			.export_space()
			.await
			.unwrap();
		let moved = public(&to).package_space("todos").unwrap();
		moved.create_space().await.unwrap();
		meta.policy.xpect_eq(SpacePolicy::personal());
		let (commit, records) = space.get_repo().await.unwrap().unwrap();
		to.with_scope(space.scope().clone())
			.import_repo(&commit, records)
			.await
			.unwrap();
		moved
			.latest_commit()
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(commit);
		let mut missing = vec![blob.cid, secret.cid];
		missing.sort();
		to.missing_blobs().await.unwrap().xpect_eq(missing);

		// another account's archive, and part of one
		let other = HostedPds::new(
			Did::parse("did:web:other.example").unwrap(),
			TableStore::new(InMemoryTableStore::new()),
			BlobStore::temp(),
			Es256Key::generate().unwrap(),
		);
		other
			.create_account(AccountStatus::Active, Vec::new())
			.await
			.unwrap();
		to.import(&other.export().await.unwrap())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("did:web:other.example");
	}

	/// A file sent again under another type is still the one its record names,
	/// and once nothing names it is what it was last sent as.
	#[beet_core::test]
	async fn keeps_the_type_a_record_names() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		let blob = pds.upload_blob("words", MediaType::Text).await.unwrap();
		pds.put_record(&collection(), picture("img", &blob))
			.await
			.unwrap();
		pds.upload_blob("words", MediaType::Html)
			.await
			.unwrap()
			.xpect_eq(blob.clone());
		pds.put_record(&collection(), picture("again", &blob))
			.await
			.unwrap();
		for key in ["img", "again"] {
			pds.delete_record(&collection(), &rkey(key)).await.unwrap();
		}
		(pds.upload_blob("words", MediaType::Html)
			.await
			.unwrap()
			.mime_type
			== blob.mime_type)
			.xpect_false();
	}

	/// A file is written before anything is known of it, so one refused, cut
	/// short or held already leaves no bytes behind.
	#[beet_core::test]
	async fn an_upload_not_kept_leaves_nothing() {
		let hosted = HostedPds::temp().await.unwrap().with_limits(PdsLimits {
			file_bytes: 8,
			..PdsLimits::NONE
		});
		let store = async |chunks: Vec<Result<Bytes>>| {
			let chunks = beet_core::exports::futures_lite::stream::iter(chunks);
			hosted
				.store_file(Body::stream(chunks), MediaType::Text)
				.await
		};
		let chunks = |chunks: &[&'static str]| {
			chunks.iter().map(|chunk| Ok((*chunk).into())).collect()
		};
		let kept = store(chunks(&["wo", "rds"])).await.unwrap();
		kept.xpect_eq(BlobRef::of(b"words", MediaType::Text));
		store(chunks(&["words"])).await.unwrap();
		PdsRefusal::is(
			&store(chunks(&["many ", "words"])).await.unwrap_err(),
			"BlobTooLarge",
		)
		.xpect_true();
		store(vec![Ok("wor".into()), Err(bevyhow!("cut short"))])
			.await
			.unwrap_err();
		hosted.files.list().await.unwrap().len().xpect_eq(1);
	}

	/// A file whose bytes were lost or cut short is kept again when sent
	/// again, in the room it had.
	#[beet_core::test]
	async fn a_lost_file_sent_again_is_kept() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		let blob = pds.upload_blob("words", MediaType::Text).await.unwrap();
		pds.put_record(&collection(), picture("img", &blob))
			.await
			.unwrap();
		let used =
			async || hosted.account().await.unwrap().unwrap().spent.bytes();
		let room = used().await;
		for cut in [None, Some("wor")] {
			let path = hosted.files.list().await.unwrap().remove(0);
			hosted.files.remove(&path).await.unwrap();
			if let Some(cut) = cut {
				hosted.files.insert(&path, cut).await.unwrap();
			}
			pds.has_blob(&blob).await.unwrap().xpect_false();
			if cut.is_none() {
				// another repo copying it is told it is missing
				pds.get_blob(&blob.cid).await.unwrap().xpect_none();
				Pds::temp()
					.copy_blob(&pds, &blob)
					.await
					.unwrap_err()
					.is::<BlobMissing>()
					.xpect_true();
			}
			pds.upload_blob("words", MediaType::Text)
				.await
				.unwrap()
				.xpect_eq(blob.clone());
			pds.has_blob(&blob).await.unwrap().xpect_true();
			pds.get_blob(&blob.cid)
				.await
				.unwrap()
				.unwrap()
				.xpect_eq(Bytes::from("words"));
			hosted.files.list().await.unwrap().len().xpect_eq(1);
			used().await.xpect_eq(room);
		}

		// nor does one lost once nothing names it stop a sweep
		pds.delete_record(&collection(), &rkey("img"))
			.await
			.unwrap();
		let path = hosted.files.list().await.unwrap().remove(0);
		hosted.files.remove(&path).await.unwrap();
		hosted
			.sweep(Timestamp::now() + Duration::from_hours(7))
			.await
			.unwrap()
			.xpect_eq(vec![blob.cid]);
	}

	/// An upload told it failed, though its row landed, leaves that row its
	/// bytes.
	#[beet_core::test]
	async fn an_upload_unheard_of_keeps_its_bytes() {
		let rows = FaultyTableStore::new(InMemoryTableStore::new());
		let hosted = over(rows.clone()).await;
		let pds = public(&hosted);
		rows.lose_answer();
		pds.upload_blob("words", MediaType::Text)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("answer was lost");
		let blob = BlobRef::of(b"words", MediaType::Text);
		pds.put_record(&collection(), picture("img", &blob))
			.await
			.unwrap();
		pds.has_blob(&blob).await.unwrap().xpect_true();
		// and one whose row never landed leaves none
		rows.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
		pds.upload_blob("more words", MediaType::Text)
			.await
			.unwrap_err();
		hosted.files.list().await.unwrap().len().xpect_eq(1);
	}

	/// Records, members and files share one account's room, given back as
	/// each goes.
	#[beet_core::test]
	async fn everything_kept_takes_room() {
		let hosted = HostedPds::temp().await.unwrap().with_limits(PdsLimits {
			total_bytes: 1000,
			..PdsLimits::NONE
		});
		let pds = public(&hosted);
		let long = |key: &str, length: usize| {
			note(key, value!({ "text": ("a".repeat(length)) }))
		};
		let used =
			async || hosted.account().await.unwrap().unwrap().spent.bytes();
		pds.put_record(&collection(), long("a", 600)).await.unwrap();
		PdsRefusal::is(
			&pds.put_record(&collection(), long("b", 600))
				.await
				.unwrap_err(),
			"AccountFull",
		)
		.xpect_true();
		// a longer one in its own place counts as itself alone
		pds.put_record(&collection(), long("a", 800)).await.unwrap();
		pds.delete_record(&collection(), &rkey("a")).await.unwrap();
		used().await.xpect_eq(0);

		let space = pds.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space
			.put_record(&collection(), long("a", 300))
			.await
			.unwrap();
		(used().await > 300).xpect_true();
		space.delete_space().await.unwrap();
		used().await.xpect_eq(0);
	}

	#[beet_core::test]
	async fn keeps_a_file_while_a_record_names_it() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		let blob = pds.upload_blob("png", MediaType::Png).await.unwrap();
		// not served until a record takes it up
		pds.get_blob(&blob.cid).await.unwrap().xpect_none();
		pds.put_record(&collection(), picture("img", &blob))
			.await
			.unwrap();
		let late = Timestamp::now() + Duration::from_hours(7);
		hosted.sweep(late).await.unwrap().xpect_empty();
		pds.get_blob(&blob.cid).await.unwrap().unwrap();

		// dropped by its record, it stays its uploader's a while
		pds.delete_record(&collection(), &rkey("img"))
			.await
			.unwrap();
		hosted.sweep(Timestamp::now()).await.unwrap().xpect_empty();
		pds.put_record(&collection(), picture("again", &blob))
			.await
			.unwrap();
		pds.delete_record(&collection(), &rkey("again"))
			.await
			.unwrap();
		hosted
			.sweep(late)
			.await
			.unwrap()
			.xpect_eq(vec![blob.cid.clone()]);
		pds.put_record(&collection(), picture("img", &blob))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never uploaded");
	}

	#[beet_core::test]
	async fn only_a_member_writes_and_a_foreign_policy_is_refused() {
		let hosted = HostedPds::temp().await.unwrap();
		let space = public(&hosted).package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let ada = Did::parse("did:web:ada.example").unwrap();
		let theirs = space.member(ada.clone()).unwrap();
		theirs
			.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("NotAuthorized");
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		space
			.put_members(vec![SpaceMember::writer(ada.clone())])
			.await
			.unwrap();
		theirs
			.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap();
		space.list_writers().await.unwrap()[0]
			.repo
			.clone()
			.xpect_eq(ada);
		// a policy nothing here enforces is never read as an open one
		space
			.update_space(
				SpacePolicy::new(
					value!({ "$type": "com.example.club" }).try_into().unwrap(),
				)
				.unwrap(),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("UnsupportedPolicy");
	}

	/// A role's grant lets a member write, and taking the role away stops
	/// them, their list gone with the policy that kept it.
	#[beet_core::test]
	async fn a_group_member_writes_by_their_role() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		let space = pds.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let ada = Did::parse("did:web:ada.example").unwrap();
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		space
			.put_members(vec![SpaceMember::writer(ada.clone())])
			.await
			.unwrap();
		let mut policy = GroupPolicy::package();
		policy.set_grant(RoleGrant::new(RoleId::MEMBER).with_write(true));
		space
			.update_space(SpacePolicy::of_group(&policy))
			.await
			.unwrap();
		let members = pds.group_members(pds.did()).unwrap();
		members.create_space().await.unwrap();
		let branch = space.member(ada.clone()).unwrap();
		let refused = async || {
			branch
				.put_record(&collection(), note("a", value!({})))
				.await
				.err()
				.is_some_and(|err| PdsRefusal::is(&err, "NotAuthorized"))
		};
		refused().await.xpect_true();
		let membership = MembershipRecord::rkey_of(&ada).unwrap();
		members
			.put(&Rkeyed::new(
				membership.clone(),
				MembershipRecord::new([RoleId::MEMBER]),
			))
			.await
			.unwrap();
		refused().await.xpect_false();
		members
			.delete_record(&MembershipRecord::COLLECTION, &membership)
			.await
			.unwrap();
		refused().await.xpect_true();
		// a memberspace once more lists no one it was not told of since
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		space.list_members().await.unwrap().xpect_empty();
		refused().await.xpect_true();
	}

	/// The policy a space publishes is its host's to say, in a batch and an
	/// archive alike.
	#[beet_core::test]
	async fn a_published_policy_is_the_spaces() {
		let hosted = HostedPds::temp().await.unwrap();
		let space = public(&hosted).package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let group = |member_writes: bool| {
			let mut policy = GroupPolicy::package();
			policy.set_grant(
				RoleGrant::new(RoleId::MEMBER).with_write(member_writes),
			);
			SpacePolicy::of_group(&policy)
		};
		space.update_space(group(true)).await.unwrap();
		PdsRefusal::is(
			&space
				.apply_writes(vec![RecordWrite::Delete {
					collection: SpacePolicyRecord::COLLECTION,
					rkey: Rkey::SELF,
				}])
				.await
				.unwrap_err(),
			"NotAuthorized",
		)
		.xpect_true();
		let (commit, records) = space.get_repo().await.unwrap().unwrap();
		let repo = hosted.with_scope(space.scope().clone());
		repo.import_repo(&commit, records.clone()).await.unwrap();
		space.update_space(group(false)).await.unwrap();
		PdsRefusal::is(
			&repo.import_repo(&commit, records).await.unwrap_err(),
			"InvalidRepoFile",
		)
		.xpect_true();
	}

	#[beet_core::test]
	async fn a_policy_refuses_a_write_for_what_it_means() {
		/// Every note says who wrote it.
		struct Club;
		impl SpacePolicyProvider for Club {
			fn lexicon(&self) -> Nsid { nsid!("com.example.club") }
			fn access(
				&self,
				_: &SpacePolicy,
				_: Option<&MemberAccess>,
			) -> SpaceAccessRights {
				default()
			}
			fn check_write(
				&self,
				write: SpaceWrite,
			) -> SendBoxedFuture<Result> {
				Box::pin(async move {
					for (_, rkey, value) in &write.changes {
						if value.as_ref().is_some_and(|value| {
							value["author"].as_str().is_err()
						}) {
							bevybail!("`{rkey}` names no author");
						}
					}
					OK
				})
			}
		}
		let hosted = HostedPds::temp()
			.await
			.unwrap()
			.with_policies(SpacePolicies::default().with(Club));
		let space = public(&hosted).package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space
			.update_space(
				SpacePolicy::new(
					value!({ "$type": "com.example.club" }).try_into().unwrap(),
				)
				.unwrap(),
			)
			.await
			.unwrap();
		space
			.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("names no author");
		space
			.put_record(&collection(), note("a", value!({ "author": "ada" })))
			.await
			.unwrap();
	}

	/// An account closed here, perhaps to open elsewhere, takes no record
	/// that would be left behind, but an archive that would bring it back.
	#[beet_core::test]
	async fn a_closed_account_takes_only_an_archive() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		pds.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap();
		let archive = hosted.export().await.unwrap();
		hosted
			.set_status(AccountStatus::Deactivated, Vec::new())
			.await
			.unwrap();
		PdsRefusal::is(
			&pds.put_record(&collection(), note("b", value!({})))
				.await
				.unwrap_err(),
			"AccountDeactivated",
		)
		.xpect_true();
		pds.upload_blob("png", MediaType::Png).await.unwrap();
		hosted.import(&archive).await.unwrap();
	}

	#[beet_core::test]
	async fn an_account_not_active_takes_no_write() {
		let hosted = HostedPds::temp().await.unwrap();
		let pds = public(&hosted);
		pds.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap();
		let blob = pds.upload_blob("png", MediaType::Png).await.unwrap();
		hosted
			.set_status(AccountStatus::Takendown, Vec::new())
			.await
			.unwrap();
		pds.put_record(&collection(), note("b", value!({})))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is takendown");
		hosted.delete_account(Vec::new()).await.unwrap();
		hosted
			.rows()
			.table::<HostedRecord>()
			.get_all()
			.await
			.unwrap()
			.xpect_empty();
		hosted
			.account()
			.await
			.unwrap()
			.unwrap()
			.status
			.xpect_eq(AccountStatus::Deleted);
		pds.get_blob(&blob.cid).await.unwrap().xpect_none();
	}
}
