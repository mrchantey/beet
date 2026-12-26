//! A repo a dry run writes to, leaving the repo beneath it untouched.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;

/// A [`PdsProvider`] over another repo that keeps every write in memory:
/// reads fall through to the repo beneath unless this run wrote or deleted
/// the record, and a blob uploads nowhere, what it would be read from
/// remembered ([`BlobOrigin`]) so a later step can read it back from there. So a dry run is the real run against a dry repo, and
/// each of its steps reads what the steps before it would have written.
///
/// [`Pds::dry`] makes one, and a [`ConvergeReport`] over one words its lines
/// as what a run would do.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp();
/// let dry = pds.dry();
/// let collection = nsid!("com.example.note");
/// let rkey = Rkey::parse("first").unwrap();
/// dry.put_record(&collection, Rkeyed::new(rkey.clone(), value!({ "text": "hi" }).try_into()?))
/// 	.await?;
/// dry.get_record(&collection, &rkey).await?.xpect_some();
/// pds.get_record(&collection, &rkey).await?.xpect_none();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct DryRunPds {
	/// The repo beneath, only ever read.
	repo: Pds,
	/// What this run wrote (`Some`) or deleted (`None`), by scope, collection
	/// and rkey, shared by every scope of the run.
	writes: Arc<RwLock<HashMap<(RepoScope, Nsid, Rkey), Option<RecordEntry>>>>,
	/// Where each blob this run uploaded is read from, by scope and cid.
	blobs: Arc<RwLock<HashMap<(RepoScope, Cid), BlobOrigin>>>,
	/// The spaces this run created or updated (`Some`) or deleted (`None`).
	spaces: Arc<RwLock<HashMap<SpaceRef, Option<SpacePolicy>>>>,
	/// The scopes this run cleared, read as empty beneath its later writes.
	cleared: Arc<RwLock<HashSet<RepoScope>>>,
}

impl DryRunPds {
	/// Provider id, see [`PdsProvider::id`].
	pub const ID: &'static str = "dry-run";

	/// A dry repo over `repo`, nothing written yet.
	pub fn new(repo: Pds) -> Self {
		Self {
			repo,
			writes: default(),
			blobs: default(),
			spaces: default(),
			cleared: default(),
		}
	}

	fn is_cleared(&self) -> bool {
		self.cleared
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.contains(self.repo.scope())
	}

	/// The policy of the scope's space as this run sees it: what it did to
	/// the space, else the repo's.
	async fn space(&self) -> Result<Option<SpacePolicy>> {
		let Some(space) = self.repo.scope().space_ref() else {
			bevybail!("{} is scoped to the public repo", self.describe());
		};
		let done = self
			.spaces
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.get(space)
			.cloned();
		match done {
			Some(policy) => policy.xok(),
			None => self.repo.get_space().await,
		}
	}

	/// Record what this run did to the scope's space.
	fn set_space(&self, policy: Option<SpacePolicy>) {
		if let Some(space) = self.repo.scope().space_ref() {
			self.spaces
				.write()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.insert(space.clone(), policy);
		}
	}

	/// Refuse a write the repo would: the authority's own space must exist.
	async fn check_writable(&self) -> Result {
		let RepoScope::Space { space, author } = self.repo.scope() else {
			return OK;
		};
		if author == &space.authority
			&& author == self.repo.did()
			&& self.space().await?.is_none()
		{
			bevybail!(
				"SpaceNotFound: `{space}` does not exist, so its authority \
				 cannot write there: create it first (`Pds::create_space`)"
			);
		}
		OK
	}

	/// Refuse to `act` on what this run has written to the scope: a dry
	/// run keeps no commit, so the repo beneath answers only while the run
	/// has left the scope as the repo has it.
	fn check_unwritten(&self, act: &str) -> Result {
		let scope = self.repo.scope();
		let written = self.is_cleared()
			|| self
				.writes
				.read()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.keys()
				.any(|(written, ..)| written == scope)
			|| self
				.blobs
				.read()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.keys()
				.any(|(written, _)| written == scope);
		match written {
			true => bevybail!(
				"{} cannot {act}: a dry run keeps no commit of what it would \
				 write",
				self.describe()
			),
			false => OK,
		}
	}

	/// What this run did at `collection` and `rkey`: `None` when it did
	/// nothing there, `Some(None)` when it deleted the record.
	fn written(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Option<Option<RecordEntry>> {
		self.writes
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.get(&(self.repo.scope().clone(), collection.clone(), rkey.clone()))
			.cloned()
	}

	/// Where the blob `cid` this run uploaded to the scope is read from.
	fn uploaded(&self, cid: &Cid) -> Option<BlobOrigin> {
		self.blobs
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.get(&(self.repo.scope().clone(), cid.clone()))
			.cloned()
	}

	/// Record `entry` (`None` deletes) as this run's at `collection` and
	/// `rkey`.
	fn write(&self, collection: Nsid, rkey: Rkey, entry: Option<RecordEntry>) {
		self.writes
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.insert((self.repo.scope().clone(), collection, rkey), entry);
	}

	/// Refuse where `precondition` does not hold of what the run has written
	/// over the repo.
	async fn check(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
		precondition: &Precondition,
	) -> Result {
		if *precondition == Precondition::Any {
			return OK;
		}
		let found = self.get(collection.clone(), rkey.clone()).await?;
		RecordConflict::check(
			precondition,
			&self.repo.uri(collection, rkey),
			found.map(|entry| entry.cid).as_ref(),
		)
	}

	async fn get(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> Result<Option<RecordEntry>> {
		match self.written(&collection, &rkey) {
			Some(entry) => entry.xok(),
			None if self.is_cleared() => Ok(None),
			None => self.repo.get_record(&collection, &rkey).await,
		}
	}

	async fn list(&self, collection: Nsid) -> Result<Vec<RecordEntry>> {
		let listed = match self.is_cleared() {
			true => Vec::new(),
			false => self.repo.list_records(&collection).await?,
		};
		let mut entries = listed
			.into_iter()
			.map(|entry| (entry.rkey().clone(), entry))
			.collect::<HashMap<_, _>>();
		let writes = self
			.writes
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.iter()
			.filter(|((scope, written, _), _)| {
				scope == self.repo.scope() && *written == collection
			})
			.map(|((_, _, rkey), entry)| (rkey.clone(), entry.clone()))
			.collect::<Vec<_>>();
		for (rkey, entry) in writes {
			match entry {
				Some(entry) => entries.insert(rkey, entry),
				None => entries.remove(&rkey),
			};
		}
		let mut entries = entries.into_values().collect::<Vec<_>>();
		entries.sort_by(|left, right| left.rkey().cmp(right.rkey()));
		entries.xok()
	}
}

impl PdsProvider for DryRunPds {
	fn box_clone(&self) -> Box<dyn PdsProvider> { Box::new(self.clone()) }

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		format!("{} over {}", Self::ID, self.repo.describe())
	}

	fn did(&self) -> &Did { self.repo.did() }

	fn did_change(&self, event: &BlobEvent) -> bool {
		self.repo.did_change(event)
	}

	fn is_dry_run(&self) -> bool { true }

	fn scope(&self) -> &RepoScope { self.repo.scope() }

	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>> {
		let scoped: Box<dyn PdsProvider> = Box::new(Self {
			repo: self.repo.scoped(scope)?,
			writes: self.writes.clone(),
			blobs: self.blobs.clone(),
			spaces: self.spaces.clone(),
			cleared: self.cleared.clone(),
		});
		scoped.xok()
	}

	fn get_folder_tree(
		&self,
		root: Cid,
	) -> SendBoxedFuture<Result<Option<Vec<AtprotoValue>>>> {
		self.repo.provider().get_folder_tree(root)
	}

	fn get_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result<Option<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move { this.get(collection, rkey).await })
	}

	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_writable().await?;
			let rkey = record.rkey().clone();
			let uri = this.repo.uri(&collection, &rkey);
			this.check(&collection, &rkey, &precondition).await?;
			let entry = RecordEntry {
				uri,
				cid: record.cid(),
				value: record.into_value(),
			};
			let strong_ref = entry.strong_ref();
			this.write(collection, rkey, Some(entry));
			strong_ref.xok()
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
			this.check_writable().await?;
			this.check(&collection, &rkey, &precondition).await?;
			this.write(collection, rkey, None);
			OK
		})
	}

	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move { this.list(collection).await })
	}

	fn upload_blob(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> SendBoxedFuture<Result<BlobRef>> {
		let this = self.clone();
		Box::pin(async move {
			// the one failure of the real run that is seen without reading it
			if let BlobOrigin::Repo(from) = &origin
				&& !from.has_blob(&blob).await?
			{
				return Err(BlobMissing {
					repo: from.describe(),
					cid: blob.cid,
				}
				.into());
			}
			this.blobs
				.write()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.insert((this.repo.scope().clone(), blob.cid.clone()), origin);
			blob.xok()
		})
	}

	fn open_blob(
		&self,
		cid: Cid,
	) -> SendBoxedFuture<Result<Option<BlobContent>>> {
		let uploaded = self.uploaded(&cid);
		let repo = self.repo.clone();
		Box::pin(async move {
			match uploaded {
				Some(origin) => origin.open(&cid).await?.xsome().xok(),
				None => repo.open_blob(&cid).await,
			}
		})
	}

	fn get_blob(&self, cid: Cid) -> SendBoxedFuture<Result<Option<Bytes>>> {
		let uploaded = self.uploaded(&cid);
		let repo = self.repo.clone();
		Box::pin(async move {
			match uploaded {
				Some(origin) => {
					origin.open(&cid).await?.into_bytes().await?.xsome().xok()
				}
				None => repo.get_blob(&cid).await,
			}
		})
	}

	fn has_blob(&self, blob: BlobRef) -> SendBoxedFuture<Result<bool>> {
		let uploaded = self.uploaded(&blob.cid).is_some();
		let repo = self.repo.clone();
		Box::pin(async move { (uploaded || repo.has_blob(&blob).await?).xok() })
	}

	/// The repo's own, so a run it would refuse is refused dry.
	fn blob_limit(&self) -> SendBoxedFuture<Result<Option<u64>>> {
		self.repo.provider().blob_limit()
	}

	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>> {
		let this = self.clone();
		Box::pin(async move {
			let mut cids = this.repo.list_blobs().await?;
			cids.extend(
				this.blobs
					.read()
					.unwrap_or_else(
						bevy::platform::sync::PoisonError::into_inner,
					)
					.keys()
					.filter(|(scope, _)| scope == this.repo.scope())
					.map(|(_, cid)| cid.clone()),
			);
			cids.sort();
			cids.dedup();
			cids.xok()
		})
	}

	fn blob_pool(&self) -> Option<SmolStr> { self.repo.provider().blob_pool() }

	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_writable().await?;
			for write in &writes {
				let found = this
					.get(write.collection().clone(), write.rkey().clone())
					.await?
					.map(|entry| entry.cid);
				write.check(
					&this.repo.uri(write.collection(), write.rkey()),
					found.as_ref(),
				)?;
			}
			let mut results = Vec::with_capacity(writes.len());
			for write in writes {
				results.push(match write {
					RecordWrite::Create { collection, record }
					| RecordWrite::Update { collection, record } => this
						.put_record(collection, record, Precondition::Any)
						.await?
						.xsome(),
					RecordWrite::Delete { collection, rkey } => {
						this.write(collection, rkey, None);
						None
					}
				});
			}
			results.xok()
		})
	}

	fn clear_records(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.check_writable().await?;
			let scope = this.repo.scope().clone();
			this.writes
				.write()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.retain(|(written, _, _), _| written != &scope);
			this.cleared
				.write()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.insert(scope);
			OK
		})
	}

	fn get_space(&self) -> SendBoxedFuture<Result<Option<SpacePolicy>>> {
		let this = self.clone();
		Box::pin(async move { this.space().await })
	}

	fn create_space(
		&self,
		policy: SpacePolicy,
	) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			if this.space().await?.is_some() {
				return Ok(false);
			}
			this.set_space(Some(policy));
			Ok(true)
		})
	}

	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			if this.space().await?.is_none() {
				bevybail!("SpaceNotFound: {} has no space", this.describe());
			}
			this.set_space(Some(policy));
			OK
		})
	}

	fn delete_space(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			if this.space().await?.is_none() {
				bevybail!("SpaceNotFound: {} has no space", this.describe());
			}
			this.set_space(None);
			OK
		})
	}

	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move {
			let mut spaces = this
				.repo
				.list_spaces(&r#type)
				.await?
				.into_iter()
				.collect::<HashSet<_>>();
			for (space, policy) in this
				.spaces
				.read()
				.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
				.iter()
				.filter(|(space, _)| {
					space.r#type == r#type && &space.authority == this.did()
				}) {
				match policy {
					Some(_) => spaces.insert(space.clone()),
					None => spaces.remove(space),
				};
			}
			let mut spaces = spaces.into_iter().collect::<Vec<_>>();
			spaces.sort();
			spaces.xok()
		})
	}

	fn written_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move { this.repo.written_spaces(&r#type).await })
	}

	fn latest_commit(&self) -> SendBoxedFuture<Result<Option<SpaceCommit>>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_unwritten("answer its commit")?;
			this.repo.latest_commit().await
		})
	}

	fn list_repo_ops(
		&self,
		since: Option<Tid>,
	) -> SendBoxedFuture<Result<RepoOps>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_unwritten("answer its operation log")?;
			this.repo.list_repo_ops(since).await
		})
	}

	fn get_repo(
		&self,
	) -> SendBoxedFuture<Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_unwritten("answer its archive")?;
			this.repo.get_repo().await
		})
	}

	fn list_refs(&self) -> SendBoxedFuture<Result<Vec<StrongRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_unwritten("list its records")?;
			this.repo.list_refs().await
		})
	}

	fn list_members(&self) -> SendBoxedFuture<Result<Vec<SpaceMember>>> {
		let this = self.clone();
		Box::pin(async move { this.repo.list_members().await })
	}

	fn list_writers(&self) -> SendBoxedFuture<Result<Vec<WriterState>>> {
		let this = self.clone();
		Box::pin(async move {
			this.check_unwritten("list its writers")?;
			this.repo.list_writers().await
		})
	}
}

/// The dry repo of each account one run writes to, carried in its request's
/// [`Extensions`] so every step a sequence threads the request through
/// writes to, and reads from, the same dry repos.
#[derive(Default, Clone)]
pub struct DryRunRepos(HashMap<Did, Pds>);

impl DryRunRepos {
	/// `pds` as the run `request` is sees it: unchanged unless `dry_run`,
	/// else the run's dry repo over it, made the first time a step asks.
	pub fn resolve(request: &mut Request, pds: Pds, dry_run: bool) -> Pds {
		if !dry_run {
			return pds;
		}
		request
			.extensions
			.get_or_default::<Self>()
			.0
			.entry(pds.did().clone())
			.or_insert_with(|| pds.dry())
			.clone()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A note at `rkey`.
	fn note(rkey: &str, text: &str) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(
			Rkey::parse(rkey).unwrap(),
			value!({ "text": text }).try_into().unwrap(),
		)
	}

	const NOTES: Nsid = nsid!("com.example.note");

	/// A listing reads the repo beneath with this run's writes and deletes
	/// laid over it, in rkey order, and the repo beneath is untouched.
	#[beet_core::test]
	async fn lists_its_writes_over_the_repo() {
		let pds = Pds::temp();
		let written =
			pds.put_record(&NOTES, note("bbb", "kept")).await.unwrap();
		pds.put_record(&NOTES, note("ddd", "gone")).await.unwrap();
		let dry = pds.dry();
		dry.is_dry_run().xpect_true();
		let created = dry.put_record(&NOTES, note("aaa", "new")).await.unwrap();
		dry.delete_record(&NOTES, &Rkey::parse("ddd").unwrap())
			.await
			.unwrap();
		dry.list_records(&NOTES)
			.await
			.unwrap()
			.into_iter()
			.map(|entry| entry.strong_ref())
			.collect::<Vec<_>>()
			.xpect_eq(vec![created.clone(), written]);
		// the cid is the one the repo answers for the same write
		pds.put_record(&NOTES, note("aaa", "new"))
			.await
			.unwrap()
			.xpect_eq(created);
		pds.list_records(&NOTES).await.unwrap().len().xpect_eq(3);
	}

	/// One run's steps share one dry repo per account through the request.
	#[beet_core::test]
	async fn a_request_carries_its_dry_repos() {
		let pds = Pds::temp();
		let mut request = Request::get("/publish");
		DryRunRepos::resolve(&mut request, pds.clone(), false)
			.is_dry_run()
			.xpect_false();
		DryRunRepos::resolve(&mut request, pds.clone(), true)
			.put_record(&NOTES, note("aaa", "new"))
			.await
			.unwrap();
		DryRunRepos::resolve(&mut request, pds.clone(), true)
			.get_record(&NOTES, &Rkey::parse("aaa").unwrap())
			.await
			.unwrap()
			.xpect_some();
		pds.list_records(&NOTES).await.unwrap().xpect_empty();
	}

	/// An upload is read back from where it would have been sent, none of it
	/// kept: the file's own store answers it, and one since altered is
	/// refused.
	#[beet_core::test]
	async fn reads_an_upload_back_from_its_source() {
		let pds = Pds::temp();
		let dry = pds.dry();
		let store = BlobStore::temp();
		let path = fwd_path!("film.mp4");
		store.insert(&path, "a film").await.unwrap();
		let source = BlobSource::open(&store, &path).await.unwrap();
		let blob = source.blob_ref().await.unwrap();
		dry.upload_blob_from(source, &blob).await.unwrap();
		dry.has_blob(&blob).await.unwrap().xpect_true();
		pds.has_blob(&blob).await.unwrap().xpect_false();
		dry.get_blob(&blob.cid)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq("a film");
		store.insert(&path, "a song").await.unwrap();
		dry.get_blob(&blob.cid).await.unwrap_err();

		// a copy naming a blob its repo lacks fails dry as it would for real
		let lost = BlobRef::of(b"lost", MediaType::Text);
		pds.dry()
			.copy_blob(&Pds::temp(), &lost)
			.await
			.unwrap_err()
			.downcast_ref::<BlobMissing>()
			.xpect_some();
	}
}
