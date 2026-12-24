//! Keeping a verified copy of a space.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// Keeps a local copy of every writer's repo in one space (proposal 0016,
/// "Incremental sync", "Full-state recovery", "Write notifications").
///
/// `remote` reads the space as its reader (an `XrpcPds` with a space
/// credential, or any [`Pds`] scoped within the space) and `copy` keeps
/// the copies, each writer's repo at its own scope beneath the copy's root
/// (an [`EmulatorPds`], ie the runtime's `.beet/pds/`). A copy is trusted
/// only once its set hash digests to the writer's MAC'd commit, never
/// because every op arrived, so each [`sync_repo`](Self::sync_repo) tries
/// the cheapest route that ends there:
///
/// 1. **Current**: the copy's digest is already the commit's.
/// 2. **Ops**: the operation log since the last revision synced, folded in;
///    a host may compact its log, and an op whose `prev` is not the copy's
///    marks it diverged.
/// 3. **Healed**: the remote's listing of every record and cid compared
///    against the copy's, each differing record read (MAC'd) and each extra
///    one deleted.
/// 4. **Archive**: the whole repo, its records digesting to its commit.
///
/// The blobs a copied record references are fetched beside it. A syncer
/// that registers ([`register`](Self::register)) is told of every write by
/// the space's host through `<SpaceSyncRoutes/>`: a notice syncs the
/// writer it names, a gap in space revisions syncs every writer
/// ([`sync_all`](Self::sync_all)), a lapsed registration authorizes again
/// and a deleted space drops every copy. The last revision synced per
/// writer is held in memory, so a fresh syncer starts from the digests.
#[derive(Clone, Component)]
pub struct SpaceSyncer {
	space: SpaceRef,
	remote: Pds,
	copy: Pds,
	state: Arc<RwLock<SyncState>>,
	/// One sync at a time, so a notice arriving mid sync waits its turn.
	running: Arc<async_lock::Mutex<()>>,
}

#[derive(Debug, Default)]
struct SyncState {
	/// The last space revision a notice or a writer listing carried.
	space_rev: Option<Tid>,
	/// The revision each writer's copy was last verified at.
	revs: HashMap<Did, Tid>,
	registration: Option<SyncRegistration>,
}

impl core::fmt::Debug for SpaceSyncer {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SpaceSyncer")
			.field("space", &self.space)
			.field("remote", &self.remote)
			.field("copy", &self.copy)
			.finish_non_exhaustive()
	}
}

/// How one [`SpaceSyncer::sync_repo`] brought a copy to its writer's
/// commit, see the route list on [`SpaceSyncer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOutcome {
	/// The copy already digested to the commit.
	Current,
	/// The operation log, this many ops.
	Ops(usize),
	/// A listing compared, this many records written or deleted.
	Healed(usize),
	/// The whole archive, this many records written or deleted.
	Archive(usize),
	/// The writer's repo is gone, so its copy was emptied.
	Removed,
}

/// One record a copy must hold: its path and cid, and its value when the
/// remote already answered it.
struct Target {
	collection: Nsid,
	rkey: Rkey,
	cid: Option<Cid>,
	value: Option<AtprotoValue>,
}

impl SpaceSyncer {
	/// The space's own methods a syncer serves.
	pub const CONFIRM_REGISTRATION: &'static str =
		"com.atproto.space.confirmRegistration";
	/// See [`CONFIRM_REGISTRATION`](Self::CONFIRM_REGISTRATION).
	pub const NOTIFY_SPACE_UPDATE: &'static str =
		"com.atproto.space.notifySpaceUpdate";

	/// Keep copies of `space`, read through `remote`, in `copy`.
	pub fn new(space: SpaceRef, remote: Pds, copy: Pds) -> Self {
		Self {
			space,
			remote,
			copy,
			state: default(),
			running: default(),
		}
	}

	/// The space this keeps copies of.
	pub fn space(&self) -> &SpaceRef { &self.space }

	/// The copy of `author`'s repo.
	pub fn copy_of(&self, author: &Did) -> Result<Pds> {
		self.copy
			.scoped(RepoScope::space(self.space.clone(), author.clone()))
	}

	fn remote_of(&self, author: &Did) -> Result<Pds> {
		self.remote
			.scoped(RepoScope::space(self.space.clone(), author.clone()))
	}

	/// The remote scoped to the space, for its host calls.
	fn remote_space(&self) -> Result<Pds> {
		self.remote_of(&self.space.authority)
	}

	fn state(&self) -> bevy::platform::sync::RwLockWriteGuard<'_, SyncState> {
		self.state
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
	}

	/// The revision `author`'s copy was last verified at, `None` before
	/// its first sync.
	pub fn synced_rev(&self, author: &Did) -> Option<Tid> {
		self.state().revs.get(author).copied()
	}

	/// Bring the copy of `author`'s repo to its latest commit.
	pub async fn sync_repo(&self, author: &Did) -> Result<SyncOutcome> {
		let _running = self.running.lock().await;
		self.sync_locked(author).await
	}

	async fn sync_locked(&self, author: &Did) -> Result<SyncOutcome> {
		let remote = self.remote_of(author)?;
		let copy = self.copy_of(author)?;
		let Some(commit) = remote.latest_commit().await? else {
			if !copy.list_refs().await?.is_empty() {
				copy.clear_records().await?;
			}
			self.state().revs.remove(author);
			return Ok(SyncOutcome::Removed);
		};
		if self.digest(&copy).await? == commit.data {
			return self.verified(author, &commit, SyncOutcome::Current);
		}
		// the operation log since the last verified revision
		if let Some(since) = self.synced_rev(author)
			&& let Ok(ops) = remote.list_repo_ops(Some(since)).await
		{
			let count = ops.ops.len();
			if self.apply_ops(&remote, &copy, ops.ops).await?
				&& self.digest(&copy).await? == ops.commit.data
			{
				return self.verified(
					author,
					&ops.commit,
					SyncOutcome::Ops(count),
				);
			}
		}
		// a listing compared, where there is a copy to heal
		if !copy.list_refs().await?.is_empty() {
			let targets = remote
				.list_refs()
				.await?
				.into_iter()
				.map(|reference| Target {
					collection: reference.uri.collection().clone(),
					rkey: reference.uri.rkey().clone(),
					cid: Some(reference.cid),
					value: None,
				})
				.collect();
			let count = self.converge(&remote, &copy, targets, true).await?;
			if self.digest(&copy).await? == commit.data {
				return self.verified(
					author,
					&commit,
					SyncOutcome::Healed(count),
				);
			}
		}
		// the whole archive
		let Some((commit, records)) = remote.get_repo().await? else {
			bevybail!("{} answered a commit but no archive", remote.describe());
		};
		let targets = records
			.into_iter()
			.map(|record| Target {
				collection: record.collection,
				rkey: record.rkey,
				cid: Some(record.cid),
				value: Some(record.value),
			})
			.collect();
		let count = self.converge(&remote, &copy, targets, true).await?;
		if self.digest(&copy).await? != commit.data {
			bevybail!(
				"the copy of {author}'s repo in `{}` does not digest to its commit \
				 at {} even from its archive",
				self.space,
				commit.rev
			);
		}
		self.verified(author, &commit, SyncOutcome::Archive(count))
	}

	fn verified(
		&self,
		author: &Did,
		commit: &SpaceCommit,
		outcome: SyncOutcome,
	) -> Result<SyncOutcome> {
		self.state().revs.insert(author.clone(), commit.rev);
		outcome.xok()
	}

	/// The copy's digest, the empty digest before its first write.
	async fn digest(&self, copy: &Pds) -> Result<[u8; 32]> {
		copy.latest_commit()
			.await?
			.map_or(LtHash::EMPTY_DIGEST, |commit| commit.data)
			.xok()
	}

	/// Fold `ops` into the copy, answering whether it was as they expected:
	/// each path's first `prev` the copy's cid there.
	async fn apply_ops(
		&self,
		remote: &Pds,
		copy: &Pds,
		ops: Vec<RepoOp>,
	) -> Result<bool> {
		// each path once: the first op's prev, the last op's result
		let mut paths: Vec<(RepoOp, Option<Cid>)> = Vec::new();
		for op in ops {
			match paths.iter_mut().find(|(last, _)| {
				last.collection == op.collection && last.rkey == op.rkey
			}) {
				Some((last, _)) => *last = op,
				None => {
					let prev = op.prev.clone();
					paths.push((op, prev));
				}
			}
		}
		let mut targets = Vec::with_capacity(paths.len());
		for (op, prev) in paths {
			let found = copy
				.get_record(&op.collection, &op.rkey)
				.await?
				.map(|entry| entry.cid);
			if found != prev {
				return Ok(false);
			}
			targets.push(Target {
				collection: op.collection,
				rkey: op.rkey,
				cid: op.cid,
				value: op.value,
			});
		}
		self.converge(remote, copy, targets, false).await?;
		Ok(true)
	}

	/// Make the copy hold `targets`, reading each value the remote has not
	/// answered and fetching each blob the copy lacks; when `whole`, the
	/// targets are every record, so a record of the copy among none of them
	/// is deleted. Answers the records written or deleted.
	async fn converge(
		&self,
		remote: &Pds,
		copy: &Pds,
		targets: Vec<Target>,
		whole: bool,
	) -> Result<usize> {
		let held = copy
			.list_refs()
			.await?
			.into_iter()
			.map(|reference| {
				(
					(
						reference.uri.collection().clone(),
						reference.uri.rkey().clone(),
					),
					reference.cid,
				)
			})
			.collect::<HashMap<_, _>>();
		let mut writes = Vec::new();
		let mut kept = HashSet::<(Nsid, Rkey)>::default();
		for target in targets {
			let key = (target.collection.clone(), target.rkey.clone());
			kept.insert(key.clone());
			let found = held.get(&key);
			match (target.cid, found) {
				(None, None) => {}
				(None, Some(_)) => writes.push(RecordWrite::Delete {
					collection: target.collection,
					rkey: target.rkey,
				}),
				(Some(cid), Some(found)) if &cid == found => {}
				(Some(cid), found) => {
					let value = match target.value {
						Some(value) => value,
						None => {
							remote
								.get_record(&target.collection, &target.rkey)
								.await?
								.filter(|entry| entry.cid == cid)
								.ok_or_else(|| {
									bevyhow!(
										"{} moved {}/{} while it was read",
										remote.describe(),
										target.collection,
										target.rkey
									)
								})?
								.value
						}
					};
					self.fetch_blobs(remote, copy, &value).await?;
					let record = Rkeyed::new(target.rkey, value);
					writes.push(match found {
						Some(_) => RecordWrite::Update {
							collection: target.collection,
							record,
						},
						None => RecordWrite::Create {
							collection: target.collection,
							record,
						},
					});
				}
			}
		}
		if whole {
			for (collection, rkey) in
				held.into_keys().filter(|key| !kept.contains(key))
			{
				writes.push(RecordWrite::Delete { collection, rkey });
			}
		}
		let count = writes.len();
		for batch in writes.chunks(Pds::MAX_WRITES) {
			copy.apply_writes(batch.to_vec()).await?;
		}
		count.xok()
	}

	/// Copy every blob `value` references that the copy lacks.
	async fn fetch_blobs(
		&self,
		remote: &Pds,
		copy: &Pds,
		value: &AtprotoValue,
	) -> Result {
		for blob in value.blob_refs() {
			if copy.get_blob(&blob.cid).await?.is_some() {
				continue;
			}
			let Some(bytes) = remote.get_blob(&blob.cid).await? else {
				bevybail!(
					"{} references blob {} it does not serve",
					remote.describe(),
					blob.cid
				);
			};
			copy.upload_blob(bytes, blob.mime_type.clone()).await?;
		}
		OK
	}

	/// Sync every writer of the space as its host lists them, emptying the
	/// copy of a repo that left the writer set.
	pub async fn sync_all(&self) -> Result<Vec<(Did, SyncOutcome)>> {
		let _running = self.running.lock().await;
		let writers = self.remote_space()?.list_writers().await?;
		let mut outcomes = Vec::with_capacity(writers.len());
		for writer in &writers {
			let outcome = match self
				.digest(&self.copy_of(&writer.repo)?)
				.await? == writer.data
			{
				true => self.verified(
					&writer.repo,
					&SpaceCommit {
						ver: SpaceCommit::VERSION,
						repo: writer.repo.clone(),
						space: self.space.clone(),
						rev: writer.repo_rev,
						data: writer.data,
					},
					SyncOutcome::Current,
				)?,
				false => self.sync_locked(&writer.repo).await?,
			};
			outcomes.push((writer.repo.clone(), outcome));
		}
		let listed = writers
			.iter()
			.map(|writer| &writer.repo)
			.collect::<HashSet<_>>();
		for copied in self.copy_space()?.list_writers().await? {
			if !listed.contains(&copied.repo) {
				self.copy_of(&copied.repo)?.clear_records().await?;
				self.state().revs.remove(&copied.repo);
				outcomes.push((copied.repo, SyncOutcome::Removed));
			}
		}
		if let Some(latest) =
			writers.iter().filter_map(|writer| writer.space_rev).max()
		{
			self.state().space_rev = Some(latest);
		}
		outcomes.xok()
	}

	/// The copy's root scoped to the space, for its writer listing.
	fn copy_space(&self) -> Result<Pds> { self.copy_of(&self.space.authority) }

	/// Ask the space's host to notify `endpoint` of every write, under the
	/// space's token, kept stable in `secrets` (minted on first use).
	pub async fn register(
		&self,
		endpoint: &str,
		secrets: &SecretStore,
	) -> Result<SyncRegistration> {
		let secret = self.token_secret();
		let token = match secrets.get(&secret).await? {
			Some(token) => SmolStr::new(token.expose()),
			None => {
				let token = SyncRegistration::mint_token()?;
				secrets
					.create(
						&secret,
						&token,
						Some("a space syncer's notification token"),
						SecretRoll::Remint,
					)
					.await?;
				token
			}
		};
		let registration = SyncRegistration::new(endpoint, token);
		// set first: the host confirms before it answers
		self.state().registration = Some(registration.clone());
		self.remote_space()?
			.register_sync(registration.clone())
			.await?;
		registration.xok()
	}

	/// The secret the space's notification token is kept in, named by a
	/// digest of the space so every space has its own.
	pub fn token_secret(&self) -> SecretRef {
		use sha2::Digest;
		let digest = sha2::Sha256::digest(self.space.to_string().as_bytes());
		SecretRef::new(format!(
			"SPACE_SYNC_TOKEN_{}",
			super::lthash::hex(&digest[..8]).to_ascii_uppercase()
		))
	}

	/// Whether `token` is this space's registered token.
	fn check_token(&self, token: &str) -> Result {
		match self.state().registration.as_ref() {
			Some(registration) if registration.token == token => OK,
			_ => bevybail!("the notification token is not `{}`'s", self.space),
		}
	}

	/// Answer the host's `confirmRegistration`: the challenge echoed when
	/// the token is this space's.
	pub fn confirm(&self, token: &str, challenge: &str) -> Result<SmolStr> {
		self.check_token(token)?;
		SmolStr::new(challenge).xok()
	}

	/// Act on one `notifySpaceUpdate` from the space's host.
	pub async fn notice(&self, token: &str, notice: SpaceNotice) -> Result {
		self.check_token(token)?;
		match notice {
			SpaceNotice::RepoWrite {
				writer,
				prev_space_rev,
			} => {
				if self.gap(prev_space_rev) {
					self.sync_all().await?;
				} else if self.digest(&self.copy_of(&writer.repo)?).await?
					!= writer.data
				{
					self.sync_repo(&writer.repo).await?;
				}
				self.advance(writer.space_rev);
			}
			SpaceNotice::RepoRemoved {
				repo,
				space_rev,
				prev_space_rev,
			} => {
				match self.gap(prev_space_rev) {
					true => {
						self.sync_all().await?;
					}
					false => {
						self.copy_of(&repo)?.clear_records().await?;
						self.state().revs.remove(&repo);
					}
				}
				self.advance(Some(space_rev));
			}
			SpaceNotice::SpaceDeleted => self.drop_copies().await?,
			SpaceNotice::RegistrationExpired { .. } => {
				let Some(registration) = self.state().registration.clone()
				else {
					bevybail!(
						"`{}` holds no registration to renew",
						self.space
					);
				};
				self.remote_space()?.register_sync(registration).await?;
				// writes since it lapsed were never told
				self.sync_all().await?;
			}
		}
		OK
	}

	/// Whether a notice whose previous space revision is `prev` follows a
	/// missed one.
	fn gap(&self, prev: Option<Tid>) -> bool {
		match (self.state().space_rev, prev) {
			(None, _) => false,
			(Some(last), Some(prev)) => last != prev,
			(Some(_), None) => true,
		}
	}

	fn advance(&self, space_rev: Option<Tid>) {
		if let Some(space_rev) = space_rev {
			self.state().space_rev = Some(space_rev);
		}
	}

	/// Drop every copy of the space, which its authority deleted.
	pub async fn drop_copies(&self) -> Result {
		self.copy_space()?.delete_space().await?;
		let mut state = self.state();
		state.revs.clear();
		state.space_rev = None;
		state.registration = None;
		OK
	}

	/// Answer one of the two syncer methods, `body` its input: what
	/// `<SpaceSyncRoutes/>` serves, the syncer chosen among `syncers` by the
	/// space it names.
	pub async fn answer(
		syncers: &[SpaceSyncer],
		method: &str,
		body: &Value,
	) -> Result<Value> {
		let space = SpaceRef::parse(body["space"].as_str()?)?;
		let Some(syncer) = syncers.iter().find(|syncer| syncer.space == space)
		else {
			bevybail!("no syncer keeps `{space}`");
		};
		let token = body["token"].as_str()?;
		match method {
			Self::CONFIRM_REGISTRATION => {
				value!({ "challenge": (syncer.confirm(token, body["challenge"].as_str()?)?.as_str()) })
			}
			Self::NOTIFY_SPACE_UPDATE => {
				syncer
					.notice(token, SpaceNotice::from_value(&body["update"])?)
					.await?;
				value!({})
			}
			other => bevybail!("a syncer serves no `{other}`"),
		}
		.xok()
	}
}

#[cfg(all(
	test,
	feature = "pds_host",
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use super::*;
	use crate::atproto::hosted::test_pds::TestPds;
	use alloc::sync::Arc;
	use core::sync::atomic::AtomicU32;
	use core::sync::atomic::Ordering;

	fn authority() -> Did {
		Did::parse("did:plc:hosthosthosthosthosthost").unwrap()
	}
	fn member() -> Did {
		Did::parse("did:plc:membermembermembermember").unwrap()
	}
	fn stranger() -> Did {
		Did::parse("did:plc:strangerstrangerstranger").unwrap()
	}
	fn collection() -> Nsid { nsid!("org.beet.branch") }

	fn note(key: &str, n: i64) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(
			Rkey::parse(key).unwrap(),
			value!({ "n": n }).try_into().unwrap(),
		)
	}

	/// The authority's memberspace `todos`, one record from each of the
	/// authority and its member, each signed in to its host.
	struct Collaborators {
		host: TestPds,
		space: SpaceRef,
		authority: Pds,
		member: Pds,
	}

	impl Collaborators {
		async fn new(policy: SpacePolicy) -> Self {
			let host = TestPds::spawn(authority()).await;
			host.add_account(&member()).await;
			host.add_account(&stranger()).await;
			let (authority_pds, _) = host.pds(&host.login().await);
			let (member_pds, _) = host.pds(&host.login_as(&member()).await);
			let own = authority_pds.package_space("todos").unwrap();
			own.create_space().await.unwrap();
			own.update_space(policy).await.unwrap();
			let space = own.scope().space_ref().unwrap().clone();
			host.add_member(&space, &member(), true, true).await;
			own.put_record(&collection(), note("todos:main", 1))
				.await
				.unwrap();
			member_pds
				.space(space.clone())
				.unwrap()
				.put_record(&collection(), note("todos:feature", 2))
				.await
				.unwrap();
			Self {
				host,
				space,
				authority: authority_pds,
				member: member_pds,
			}
		}

		/// The member's repo as the authority reads it, through a credential.
		fn members_repo(&self) -> Pds {
			self.authority
				.scoped(RepoScope::space(self.space.clone(), member()))
				.unwrap()
		}

		/// The member writes `key` into its repo in the space.
		async fn member_writes(&self, key: &str, n: i64) {
			self.member
				.space(self.space.clone())
				.unwrap()
				.put_record(&collection(), note(key, n))
				.await
				.unwrap();
		}
	}

	/// A collaborator's repo read through a credential: each record and
	/// commit MAC'd, the archive verified, and never written.
	#[beet_core::test]
	async fn reads_a_collaborators_repo() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let repo = team.members_repo();
		let commit = repo.latest_commit().await.unwrap().unwrap();
		commit.repo.clone().xpect_eq(member());
		let entry = repo
			.get_record(&collection(), &Rkey::parse("todos:feature").unwrap())
			.await
			.unwrap()
			.unwrap();
		entry.value.cid().xpect_eq(entry.cid.clone());
		repo.list_records(&collection())
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		let (archived, records) = repo.get_repo().await.unwrap().unwrap();
		archived.xpect_eq(commit.clone());
		records.len().xpect_eq(1);
		repo.list_repo_ops(None)
			.await
			.unwrap()
			.commit
			.xpect_eq(commit);
		repo.put_record(&collection(), note("x", 0))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("its author's to write");
		team.host.seen().credentials.xpect_eq(1);
	}

	/// A lapsed credential is replaced and the read sent once more.
	#[beet_core::test]
	async fn refreshes_a_lapsed_credential() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let repo = team.members_repo();
		repo.latest_commit().await.unwrap().xpect_some();
		team.host.expire_credentials().await;
		repo.latest_commit().await.unwrap().xpect_some();
		team.host.seen().credentials.xpect_eq(2);
	}

	/// A credential revoked by its `jti` is refused, replaced and the read
	/// sent once more.
	#[beet_core::test]
	async fn replaces_a_revoked_credential() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let repo = team.members_repo();
		repo.latest_commit().await.unwrap().xpect_some();
		team.host
			.host
			.end_credentials(&team.space, None)
			.await
			.unwrap()
			.xpect_eq(1);
		repo.latest_commit().await.unwrap().xpect_some();
		team.host.seen().credentials.xpect_eq(2);
	}

	/// A credential inside its refresh window is replaced before it lapses,
	/// each with a key of its own.
	#[beet_core::test]
	async fn reauthorizes_before_expiry() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let reader = team.host.xrpc(&team.host.login().await);
		// a clock nine and a half minutes ahead of the host's: every
		// credential lapses inside the window
		let access = reader
			.space_access(&team.space)
			.with_clock(|| Timestamp::from_secs(Timestamp::now().secs() + 570));
		let repo = SpaceRepoReader::new(access.clone(), member());
		repo.latest_commit().await.unwrap().xpect_some();
		let first = access.credential_id().await.unwrap();
		repo.latest_commit().await.unwrap().xpect_some();
		(access.credential_id().await.unwrap() != first).xpect_true();
		team.host.seen().credentials.xpect_eq(2);
	}

	/// A rotated KEM key fails the MAC once: the author's did document is
	/// resolved afresh and the read sent again.
	#[beet_core::test]
	async fn refreshes_a_rotated_kem_key() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let repo = team.members_repo();
		repo.latest_commit().await.unwrap().xpect_some();
		team.host.rotate_kem(&member()).await;
		repo.get_record(&collection(), &Rkey::parse("todos:feature").unwrap())
			.await
			.unwrap()
			.xpect_some();
	}

	/// A personalspace admits its authority alone; a memberspace reading
	/// publicly admits a reader with no account at all.
	#[beet_core::test]
	async fn admits_by_policy() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let (stranger, _) =
			team.host.pds(&team.host.login_as(&stranger()).await);
		stranger
			.scoped(RepoScope::space(team.space.clone(), authority()))
			.unwrap()
			.latest_commit()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("AccountNotAuthorized");
		team.authority
			.package_space("todos")
			.unwrap()
			.update_space(SpacePolicy::member(true))
			.await
			.unwrap();
		let anonymous = Pds::new(
			XrpcPds::new(stranger.did().clone())
				.with_resolver(team.host.resolver()),
		);
		anonymous
			.scoped(RepoScope::space(team.space.clone(), authority()))
			.unwrap()
			.latest_commit()
			.await
			.unwrap()
			.xpect_some();
		team.authority
			.package_space("todos")
			.unwrap()
			.update_space(SpacePolicy::personal())
			.await
			.unwrap();
		team.members_repo()
			.latest_commit()
			.await
			.unwrap()
			.xpect_some();
		let (member_reader, _) =
			team.host.pds(&team.host.login_as(&member()).await);
		member_reader
			.scoped(RepoScope::space(team.space.clone(), authority()))
			.unwrap()
			.latest_commit()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("AccountNotAuthorized");
	}

	/// A syncer copies every writer, catches up by ops, heals a diverged
	/// copy by listing, and its copies digest to the writers' commits.
	#[beet_core::test]
	async fn syncs_every_route() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let syncer = SpaceSyncer::new(
			team.space.clone(),
			team.authority.clone(),
			Pds::temp(),
		);
		let mut outcomes = syncer.sync_all().await.unwrap();
		outcomes.sort_by(|left, right| left.0.cmp(&right.0));
		outcomes
			.iter()
			.map(|(_, outcome)| *outcome)
			.collect::<Vec<_>>()
			.xpect_eq(vec![SyncOutcome::Archive(1), SyncOutcome::Archive(1)]);
		let copy = syncer.copy_of(&member()).unwrap();
		let digest = |pds: Pds| async move {
			pds.latest_commit().await.unwrap().unwrap().data
		};
		digest(copy.clone())
			.await
			.xpect_eq(digest(team.members_repo()).await);
		// caught up by the log
		team.member_writes("todos:next", 3).await;
		syncer
			.sync_repo(&member())
			.await
			.unwrap()
			.xpect_eq(SyncOutcome::Ops(1));
		syncer
			.sync_repo(&member())
			.await
			.unwrap()
			.xpect_eq(SyncOutcome::Current);
		// a copy edited beneath the syncer is healed by listing
		copy.delete_record(&collection(), &Rkey::parse("todos:next").unwrap())
			.await
			.unwrap();
		syncer
			.sync_repo(&member())
			.await
			.unwrap()
			.xpect_eq(SyncOutcome::Healed(1));
		digest(copy)
			.await
			.xpect_eq(digest(team.members_repo()).await);
	}

	/// The syncer's endpoint: what `<SpaceSyncRoutes/>` serves, over the
	/// syncers given, and how often it was asked to confirm a registration.
	async fn endpoint(syncer: &SpaceSyncer) -> (String, Arc<AtomicU32>) {
		let syncers = vec![syncer.clone()];
		let confirmed = Arc::new(AtomicU32::new(0));
		let counted = confirmed.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let (syncers, counted) = (syncers.clone(), counted.clone());
				async move {
					let method = request
						.url()
						.path_string()
						.trim_start_matches("/xrpc/")
						.to_string();
					if method == SpaceSyncer::CONFIRM_REGISTRATION {
						counted.fetch_add(1, Ordering::Relaxed);
					}
					let body = request
						.deserialize::<Value>()
						.await
						.unwrap_or_default();
					match SpaceSyncer::answer(&syncers, &method, &body).await {
						Ok(answer) => {
							Response::ok_text(answer.to_json_string())
								.with_content_type(MediaType::Json)
						}
						Err(err) => {
							Response::from_status(StatusCode::BAD_REQUEST)
								.with_body(err.to_string())
						}
					}
				}
			},
		))
		.await;
		(url, confirmed)
	}

	/// A registered syncer follows the space by notice: a write, a missed
	/// notice recovered by listing the writers, a lapsed registration
	/// renewed, and a deleted space dropped.
	#[beet_core::test]
	async fn follows_notices() {
		let team = Collaborators::new(SpacePolicy::member(false)).await;
		let syncer = SpaceSyncer::new(
			team.space.clone(),
			team.authority.clone(),
			Pds::temp(),
		);
		syncer.sync_all().await.unwrap();
		let secrets = SecretStore::new(MemorySecretStore::default());
		let (url, confirmed) = endpoint(&syncer).await;
		let registration = syncer.register(&url, &secrets).await.unwrap();
		confirmed.load(Ordering::Relaxed).xpect_eq(1);
		// the token is the space's, stable across registrations
		syncer
			.register(&url, &secrets)
			.await
			.unwrap()
			.token
			.xpect_eq(registration.token.clone());
		let has = |key: &'static str| {
			let copy = syncer.copy_of(&member()).unwrap();
			async move {
				copy.get_record(&collection(), &Rkey::parse(key).unwrap())
					.await
					.unwrap()
					.is_some()
			}
		};
		// a write, told
		team.member_writes("todos:a", 1).await;
		team.host.deliver().await.unwrap().xpect_eq(1);
		has("todos:a").await.xpect_true();
		// a notice lost: the next reveals the gap, and the writer listing
		// catches the copy up
		team.member_writes("todos:b", 2).await;
		team.host.drop_notices().await.xpect_eq(1);
		team.member_writes("todos:c", 3).await;
		team.host.deliver().await.unwrap().xpect_eq(1);
		has("todos:b").await.xpect_true();
		has("todos:c").await.xpect_true();
		// the registration lapses with its credential: one notice says so,
		// the syncer authorizes again and catches up
		team.host.expire_credentials().await;
		team.member_writes("todos:d", 4).await;
		team.host.deliver().await.unwrap().xpect_eq(1);
		// an endpoint that confirmed its token once is not asked again
		confirmed.load(Ordering::Relaxed).xpect_eq(1);
		has("todos:d").await.xpect_true();
		team.member_writes("todos:e", 5).await;
		team.host.deliver().await.unwrap().xpect_eq(1);
		has("todos:e").await.xpect_true();
		// a notice under another token is refused
		SpaceSyncer::answer(
			&[syncer.clone()],
			SpaceSyncer::NOTIFY_SPACE_UPDATE,
			&value!({
				"space": (team.space.to_string()),
				"token": "forged",
				"update": (SpaceNotice::SpaceDeleted.to_value()),
			}),
		)
		.await
		.unwrap_err();
		// the space deleted: every copy dropped
		team.authority
			.package_space("todos")
			.unwrap()
			.delete_space()
			.await
			.unwrap();
		team.host.deliver().await.unwrap().xpect_eq(1);
		has("todos:a").await.xpect_false();
		syncer
			.copy_of(&authority())
			.unwrap()
			.list_refs()
			.await
			.unwrap()
			.xpect_empty();
	}

	#[beet_core::test]
	fn mounts_the_routes() {
		let mut world = World::new();
		let routes = world.spawn_template(SpaceSyncRoutes).unwrap().id();
		world.flush();
		world
			.entity(routes)
			.get::<Children>()
			.unwrap()
			.len()
			.xpect_eq(2);
	}
}
