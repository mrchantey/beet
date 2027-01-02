//! An atproto repo laid out in any [`BlobStore`], doing a PDS's duties on write.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// A [`PdsProvider`] over any [`BlobStore`]: the PDS a test writes to, and
/// the one a package's space that never leaves the machine (or lives in a
/// bucket) is.
///
/// Authoritative on the layout, which is plain enough to read in a file
/// browser and to mirror with `BlobSync`. Each [`RepoScope`] is a
/// self-contained root with its own records and blobs, the public repo at the
/// top and each member's repo within a space beneath it, the account itself
/// written `self` wherever it is the authority or the author, so one root is
/// one partition, one root hosts the account's repos in other accounts'
/// spaces too, and a blob of a space never sits in the pool a public bucket
/// serves:
///
/// ```text
/// records/<collection>/<rkey>.cbor           a record body in its storage format
/// blobs/<cid>                                a blob's bytes
/// space/<authority>/<type>/<key>/policy.cbor a space the account created
/// space/<authority>/<type>/<key>/members.cbor its members, a memberspace's
/// space/<authority>/<type>/<key>/<author>/   a member's repo in a space,
///                                            laid out as the public one,
///                                            and beside its records:
///   commit.cbor                              its revision and set hash
///   log/<rev>.cbor                           the ops one revision wrote
/// ```
///
/// A record is stored in its [`storage_format`](Self::storage_format),
/// [`MediaType::DagCbor`] by default, through [`MediaType::serialize`] and
/// [`MediaType::deserialize`], and named with that format's extension so a
/// store that picks a media type by extension serves it correctly; an rkey may
/// hold a dot, so exactly one suffix is stripped. Under DAG-CBOR a record file
/// is exactly the block its cid hashes, so a read re-encodes nothing;
/// [`with_storage_format`](Self::with_storage_format) selects
/// [`MediaType::Json`] for a bucket meant to be read by eye.
///
/// Every system takes the names: a `:` of a did or a key is written `@`, which
/// neither holds, so the package record `todos:main` is `todos@main.cbor`.
///
/// And authoritative on the PDS's duties on write, so a repo here and one on a
/// real PDS cannot drift apart:
///
/// - the record cid is computed over canonical DAG-CBOR under CIDv1, exactly
///   as a PDS computes it ([`AtprotoValue::cid`]), so a record's strong ref
///   and any rkey derived from it are the same in a bucket and on the network;
/// - a record's `$type` must be its collection, it encodes to at most
///   [`Pds::MAX_RECORD_SIZE`], and every blob it references must have been
///   uploaded;
/// - the authority's own space exists before it writes there
///   ([`Pds::create_space`]), and once deleted refuses every write;
/// - a space the account created takes another author's writes only from a
///   writing member of its memberspace ([`Pds::put_members`]), every
///   member's repo beneath it, so one root is the space's host and two
///   members' branches of one package never meet in a repo;
/// - a blob is retained exactly while a current record references it: a write
///   or delete that drops a record's last reference to a blob deletes the
///   blob, and [`sweep`](Self::sweep) collects uploads no record ever took up,
///   the PDS's periodic garbage collection;
/// - a listing is per collection, in rkey order;
/// - a batch ([`Pds::apply_writes`]) checks every write before it applies
///   any, so one refused write leaves the repo as it was;
/// - a repo in a space keeps its commit as a host does: each write moves
///   its revision and folds into its [`LtHash`], a batch at one revision,
///   and logs its ops, so [`Pds::latest_commit`], [`Pds::list_repo_ops`]
///   and [`Pds::get_repo`] answer what a real host would, and a syncer
///   verifies a copy of either the same way.
#[derive(Debug, Clone, Get, SetWith)]
pub struct EmulatorPds {
	#[get(skip)]
	#[set_with(skip)]
	did: Did,
	/// The account's whole tree, every scope beneath it.
	#[set_with(skip)]
	root: BlobStore,
	#[get(skip)]
	#[set_with(skip)]
	scope: RepoScope,
	/// The store this scope's repo is laid out in.
	#[set_with(skip)]
	store: BlobStore,
	/// The format a record body is stored in, [`MediaType::DagCbor`] by
	/// default.
	storage_format: MediaType,
	/// The largest blob the repo says it takes ([`Pds::check_blob_limit`]),
	/// as a server states its own: none by default, what the store beneath
	/// takes being its own to refuse.
	#[get(skip)]
	#[set_with(unwrap_option)]
	blob_limit: Option<u64>,
	/// This process's place among those using the root, which each write is
	/// made under, see [`shared`](Self::shared).
	#[get(skip)]
	#[set_with(skip)]
	lock: Option<PdsLock>,
	/// What every write is refused with, see [`refusing`](Self::refusing).
	#[get(skip)]
	#[set_with(skip)]
	refusal: Option<PdsHeld>,
}

impl EmulatorPds {
	/// The provider id.
	pub const ID: &'static str = "emulator";
	/// The did a test repo answers for when none is given.
	pub const TEST_DID: &'static str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

	const RECORDS: FwdPath = fwd_path!("records");
	const BLOBS: FwdPath = fwd_path!("blobs");
	/// The folder every space sits beneath, the protocol's `at:space/`.
	const SPACES: FwdPath = fwd_path!("space");
	/// The file stem a created space's policy is stored in, beside its repos.
	const POLICY: &'static str = "policy";
	/// The file stem a memberspace's member list is stored in, beside its
	/// policy.
	const MEMBERS: &'static str = "members";
	/// The folder naming the account itself, as authority or author.
	const SELF_FOLDER: PathSegment = path_segment!("self");
	/// The file stem a space repo's commit state is stored in.
	const COMMIT: &'static str = "commit";
	/// The folder a space repo's operation log is kept in.
	const LOG: FwdPath = fwd_path!("log");
	/// The file naming the blobs a release kept for another process still
	/// reading, one cid a line.
	#[cfg(feature = "std")]
	const DROPPED: FwdPath = fwd_path!("dropped");

	/// The collection whose records `path` of the layout is, or is among,
	/// `None` where it is of no collection, ie a blob or a repo's commit.
	pub fn collection_at(path: &FwdPath) -> Option<&str> {
		let mut segments = path.as_str().split('/');
		let mut folder = segments.next()?;
		// a space's repo sits beneath its authority, type, key and author,
		// any of which may be named as a folder of a repo is
		if folder == Self::SPACES.as_str() {
			folder = segments.nth(4)?;
		}
		match folder == Self::RECORDS.as_str() {
			true => segments.next(),
			false => None,
		}
	}

	/// The public repo of `did` laid out in `store`, its records in DAG-CBOR.
	pub fn new(did: Did, store: BlobStore) -> Self {
		Self {
			did,
			root: store.clone(),
			scope: RepoScope::Public,
			store,
			storage_format: MediaType::DagCbor,
			blob_limit: None,
			lock: None,
			refusal: None,
		}
	}

	/// Use the root beside other processes, through a [`PdsLock`]: each write
	/// holds it for the write alone, waiting for another process's to end, and
	/// what a write drops is deleted once no other process reads. A root that
	/// is no local directory is used as it is.
	///
	/// ## Errors
	/// Errors where the directory refuses the lock's files.
	pub async fn shared(mut self) -> Result<Self> {
		self.lock = PdsLock::read(&self.root).await?;
		self.xok()
	}

	/// This repo to read alone, every write refused with `held`: a form
	/// compiled beside the process holding the package, which goes as this
	/// process ends, so nothing written there would be kept.
	pub fn refusing(mut self, held: PdsHeld) -> Self {
		self.refusal = Some(PdsHeld {
			is_apart: true,
			..held
		});
		self
	}

	/// This process's place among those using the root, `None` where it is
	/// used alone.
	pub fn lock(&self) -> Option<&PdsLock> { self.lock.as_ref() }

	/// Hold the root for one write, nothing where it is used alone.
	///
	/// ## Errors
	/// Errors as [`PdsLock::write`] does, and always where it is
	/// [`refusing`](Self::refusing).
	async fn writing(&self) -> Result<Option<PdsWriter>> {
		if let Some(refusal) = &self.refusal {
			return Err(refusal.clone().into());
		}
		match &self.lock {
			Some(lock) => lock.write().await?.xsome().xok(),
			None => Ok(None),
		}
	}

	/// This account's repo `scope`, laid out beneath the same root.
	pub fn with_scope(&self, scope: RepoScope) -> Self {
		let store = match &scope {
			RepoScope::Public => self.root.clone(),
			RepoScope::Space { space, author } => self.root.with_subfolder(
				self.space_folder(space)
					.join_segment(&self.folder_of(author)),
			),
		};
		Self {
			scope,
			store,
			..self.clone()
		}
	}

	/// `did`'s folder name, [`SELF_FOLDER`](Self::SELF_FOLDER) for the account.
	fn folder_of(&self, did: &Did) -> PathSegment {
		match did == &self.did {
			true => Self::SELF_FOLDER,
			false => Self::name_of(did),
		}
	}

	/// The file or folder name `value` takes: its text with each `:` an `@`,
	/// since a Windows path holds no `:` and an rkey or a did no `@`, so
	/// [`text_of`](Self::text_of) reads it back.
	pub fn name_of(value: &impl SegmentText) -> PathSegment {
		PathSegment::parse(&value.to_string().replace(':', "@"))
			.expect("a segment is still one with its colons replaced")
	}

	/// The text [`name_of`](Self::name_of) named `name` for, `None` for a name
	/// it never answers, one holding a `:`.
	fn text_of(name: &str) -> Option<String> {
		(!name.contains(':')).then(|| name.replace('@', ":"))
	}

	/// The did [`folder_of`](Self::folder_of) named `folder` for, `None` for a
	/// folder that is none's.
	fn did_of(&self, folder: &str) -> Result<Option<Did>> {
		match folder == Self::SELF_FOLDER.as_str() {
			true => self.did.clone().xsome().xok(),
			false => Self::text_of(folder)
				.map(|did| Did::parse(&did))
				.transpose(),
		}
	}

	/// The folder `space` sits in beneath the root.
	fn space_folder(&self, space: &SpaceRef) -> FwdPath {
		Self::SPACES
			.join_segment(&self.folder_of(&space.authority))
			.join_segment(&PathSegment::of(&space.r#type))
			.join_segment(&Self::name_of(&space.key))
	}

	/// Where `space`'s policy is stored once it is created.
	fn policy_path(&self, space: &SpaceRef) -> Result<FwdPath> {
		self.space_folder(space).try_join(format!(
			"{}{}",
			Self::POLICY,
			self.suffix()
		))
	}

	/// Where `space`'s member list is stored.
	fn members_path(&self, space: &SpaceRef) -> Result<FwdPath> {
		self.space_folder(space).try_join(format!(
			"{}{}",
			Self::MEMBERS,
			self.suffix()
		))
	}

	/// The space this scope is within, else the error that `act` needs one.
	fn scoped_space(&self, act: &str) -> Result<&SpaceRef> {
		self.scope.space_ref().ok_or_else(|| {
			bevyhow!("{} cannot {act} in the public repo", self.describe())
		})
	}

	/// Refuse a write to the account's own space before it is created or
	/// after it is deleted, as the PDS refuses it: another member's repo is
	/// created by its first write, on its own host, and a copy of another
	/// account's space (a syncer's) is created by its first write here.
	async fn check_writable(&self) -> Result {
		let RepoScope::Space { space, author } = &self.scope else {
			return OK;
		};
		if author == &space.authority
			&& author == &self.did
			&& !self.root.exists(&self.policy_path(space)?).await?
		{
			return Err(RepoDuties::space_not_created(space));
		}
		// a space this root hosts takes another author's writes from a
		// writing member alone
		if author != &space.authority
			&& self.space_policy().await?.is_some()
			&& !Pds::new(self.clone()).member_access(author).await?.write
		{
			return Err(RepoDuties::not_a_writer(space, author));
		}
		OK
	}

	/// Refuse a hand's write to `collection` where it is the policy this
	/// scope's space publishes, which its host alone writes.
	async fn check_published(&self, collection: &Nsid) -> Result {
		if collection == &SpacePolicyRecord::COLLECTION
			&& self.hosts_authority().await?
		{
			return Err(RepoDuties::written_by_host());
		}
		OK
	}

	/// Whether this scope is the authority's repo of a space this root
	/// hosts, rather than a copy of another account's.
	async fn hosts_authority(&self) -> Result<bool> {
		match &self.scope {
			RepoScope::Space { space, author }
				if author == &space.authority =>
			{
				self.space_policy().await?.is_some().xok()
			}
			_ => Ok(false),
		}
	}

	/// The member list of this scope's space, empty where none is kept.
	async fn members(&self) -> Result<Vec<SpaceMember>> {
		let space = self.scoped_space("list members")?;
		self.read_root(&self.members_path(space)?)
			.await?
			.map(|value| value.into_serde::<MemberList>())
			.transpose()?
			.map(|list| list.members)
			.unwrap_or_default()
			.xok()
	}

	/// Write `members` as this scope's member list, refused for a space this
	/// root does not hold under a memberspace policy.
	async fn set_members(&self, members: Vec<SpaceMember>) -> Result {
		let space = self.scoped_space("list members")?;
		match self.space_policy().await? {
			Some(policy) if policy.r#type()? == SpacePolicy::MEMBER => {}
			Some(_) => return Err(RepoDuties::not_a_memberspace(space)),
			None => return Err(RepoDuties::space_not_found(space)),
		}
		let mut members = members;
		members.sort();
		let value = AtprotoValue::from_serde(&MemberList { members })?;
		self.root
			.insert(
				&self.members_path(space)?,
				self.storage_format.serialize(&value)?,
			)
			.await
	}

	/// A repo in a fresh in-memory store, answering for [`Self::TEST_DID`].
	pub fn temp() -> Self {
		Self::new(
			Did::parse(Self::TEST_DID).expect("the test did is a did:plc"),
			BlobStore::temp(),
		)
	}

	/// Delete every blob no current record references, answering their cids:
	/// what a PDS does to an upload no record took up.
	pub async fn sweep(&self) -> Result<Vec<Cid>> {
		let _writing = self.writing().await?;
		let blobs = self
			.store
			.list_folder(&Self::BLOBS)
			.await?
			.files
			.into_iter()
			.map(|file| Cid::parse(&file))
			.collect::<Result<HashSet<_>>>()?;
		self.release(blobs).await
	}

	/// The suffix a record file carries, `.` and the storage format's
	/// extension.
	fn suffix(&self) -> String {
		format!(".{}", self.storage_format.extension().unwrap_or("bin"))
	}

	fn record_path(&self, collection: &Nsid, rkey: &Rkey) -> Result<FwdPath> {
		Self::RECORDS.try_join(format!(
			"{collection}/{}{}",
			Self::name_of(rkey),
			self.suffix()
		))
	}

	/// The rkey of the record in `file`, `None` for a file that is no record
	/// of this layout.
	fn rkey_of(&self, file: &str) -> Option<Result<Rkey>> {
		file.strip_suffix(self.suffix().as_str())
			.and_then(Self::text_of)
			.map(|rkey| Rkey::parse(&rkey))
	}

	fn blob_path(cid: &Cid) -> FwdPath { Self::blob_key(cid) }

	/// Where the public repo keeps the blob `cid`, `blobs/<cid>`, relative
	/// to its root: what a reader with no PDS of its own downloads, ie a
	/// box fetching its runtime from a bucket before any beet code runs.
	pub fn blob_key(cid: &Cid) -> FwdPath { Self::BLOBS.join(&cid.into()) }

	/// Rewrite each blob the repo rooted at `repo` holds that differs from a
	/// copy of it laid out under `source`, an emulator's root holding blobs
	/// in its own repo and in each space beneath, answering the cids
	/// rewritten. A writer skips a blob it already holds and an unchanged
	/// record its blobs, so this is what repairs one a failed write or a hand
	/// left altered, which every read of it would otherwise refuse. Compared
	/// by the digest `repo`'s listing answers where its backend has one (an
	/// S3 or R2 single-part object's etag is its MD5) and else by the bytes,
	/// each rewrite logged naming its cid. A blob `repo` lacks is left to the
	/// writer, and a copy whose own bytes do not hash to its cid repairs
	/// nothing.
	pub async fn repair_blobs(
		repo: &BlobStore,
		source: &BlobStore,
	) -> Result<Vec<Cid>> {
		let repo = repo.with_subfolder(Self::BLOBS);
		let held = repo
			.list_stats()
			.await?
			.into_iter()
			.collect::<HashMap<_, _>>();
		let mut repaired = Vec::new();
		for path in source.list().await? {
			// a blob of the repo or of any space, `../blobs/<cid>`
			let Some((folder, name)) = path.as_str().rsplit_once('/') else {
				continue;
			};
			if folder != Self::BLOBS.as_str() && !folder.ends_with("/blobs") {
				continue;
			}
			let (Ok(key), Ok(cid)) = (FwdPath::new(name), Cid::parse(name))
			else {
				continue;
			};
			let Some(found) = held.get(&key) else {
				continue;
			};
			let Some(size) = source.size(&path).await? else {
				continue;
			};
			let copy =
				BlobSource::new(source.clone(), path.clone(), BlobStat {
					size,
					md5: None,
				});
			if copy.hash().await?.cid() != cid {
				warn!(
					"blob {path} in {} does not hash to its cid, so it repairs \
					 nothing",
					source.describe()
				);
				continue;
			}
			let held =
				BlobSource::new(repo.clone(), key.clone(), found.clone());
			if Self::holds(&held, &copy, &cid).await? {
				continue;
			}
			repo.insert_from(&key, copy.with_cid(cid.clone())).await?;
			repaired.push(cid);
		}
		repaired.xok()
	}

	/// Whether `held` is the blob `cid`, judged against `source`, which is:
	/// by size, then by the digest its listing has, and read where it has
	/// none, ie a multipart object. One that is not is about to be rewritten,
	/// and said to be.
	async fn holds(
		held: &BlobSource,
		source: &BlobSource,
		cid: &Cid,
	) -> Result<bool> {
		let whole = held.stat().size == source.stat().size
			&& match &held.stat().md5 {
				Some(md5) => *md5 == source.md5().await?,
				None => held.hash().await?.cid() == *cid,
			};
		if !whole {
			warn!(
				"blob {cid} in {} does not hash to its cid, rewriting it",
				held.store().describe()
			);
		}
		whole.xok()
	}

	/// The [`FolderRecord`] at `path` of `store`, a store any repo is laid
	/// out in, with every folder record of the tree beneath it, each by its
	/// file name: what a mount serving the store answers a reader in one
	/// response, which would else ask for each. `None` where there is no
	/// folder record at `path`.
	pub async fn folder_tree(
		store: &BlobStore,
		path: &FwdPath,
	) -> Result<Option<Vec<(FwdPath, Bytes)>>> {
		let Some((folder, name)) = path.split_last() else {
			return Ok(None);
		};
		if folder
			.last_segment()
			.is_none_or(|segment| segment != FolderRecord::COLLECTION.as_str())
			|| !store.exists(path).await?
		{
			return Ok(None);
		}
		let Some((root, extension)) = name.as_str().rsplit_once('.') else {
			return Ok(None);
		};
		let root = Cid::parse(root)?;
		let format = MediaType::from_extension(extension);
		let mut records = Vec::new();
		let mut seen = HashSet::<Cid>::from_iter([root.clone()]);
		let mut level = vec![root];
		while !level.is_empty() {
			let names = level
				.drain(..)
				.map(|cid| FwdPath::new(format!("{cid}.{extension}")))
				.collect::<Result<Vec<_>>>()?;
			let bodies = async_ext::try_join_all_bounded(
				32,
				names.iter().map(|name| {
					let path = folder.join(name);
					async move { store.get(&path).await }
				}),
			)
			.await?;
			for (name, body) in names.into_iter().zip(bodies) {
				let record = format
					.deserialize::<AtprotoValue>(&body)?
					.into_serde::<FolderRecord>()?;
				level.extend(
					record
						.children()
						.filter(|cid| seen.insert((*cid).clone()))
						.cloned(),
				);
				records.push((name, body));
			}
		}
		records.xsome().xok()
	}

	/// The body stored at `path`, `None` when there is none.
	async fn read(&self, path: &FwdPath) -> Result<Option<AtprotoValue>> {
		self.store
			.try_get(path)
			.await?
			.map(|bytes| {
				self.storage_format.deserialize::<AtprotoValue>(&bytes)
			})
			.transpose()
	}

	async fn get(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Option<RecordEntry>> {
		self.read(&self.record_path(collection, rkey)?)
			.await?
			.map(|value| {
				self.entry(collection, Rkeyed::new(rkey.clone(), value))
			})
			.xok()
	}

	fn uri(&self, collection: &Nsid, rkey: &Rkey) -> AtUri {
		AtUri::scoped(
			self.did.clone(),
			self.scope.clone(),
			collection.clone(),
			rkey.clone(),
		)
	}

	fn entry(
		&self,
		collection: &Nsid,
		record: Rkeyed<AtprotoValue>,
	) -> RecordEntry {
		RecordEntry {
			uri: self.uri(collection, record.rkey()),
			cid: record.cid(),
			value: record.into_value(),
		}
	}

	async fn put(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> Result<StrongRef> {
		self.check_published(&collection).await?;
		let (written, change, dropped) =
			self.write(collection, record, precondition).await?;
		self.release(dropped).await?;
		self.commit(vec![change]).await?;
		written.xok()
	}

	/// Write one record, answering its version, the change the commit folds
	/// in and the blobs it no longer references.
	async fn write(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> Result<(StrongRef, RepoChange, HashSet<Cid>)> {
		let record = record.try_map(|body| body.into_record(&collection))?;
		let uri = self.uri(&collection, record.rkey());
		self.check_writable().await?;
		let path = self.record_path(&collection, record.rkey())?;
		let previous = self.read(&path).await?;
		let prev = previous.as_ref().map(|value| value.cid());
		let referenced =
			self.check_record(&uri, &record, previous.as_ref()).await?;
		let condition = self.precondition(&uri, &path, &precondition).await?;
		let dropped = self.dropped_blobs(previous.as_ref(), &referenced);
		let bytes = self.storage_format.serialize(&*record)?;
		match condition {
			BlobCondition::Any => self.store.insert(&path, bytes).await?,
			condition => {
				if let Err(err) =
					self.store.insert_if(&path, bytes.into(), condition).await
				{
					// the record moved between the check and the write
					if err.downcast_ref::<BlobConflict>().is_none() {
						return Err(err);
					}
					return Err(RecordConflict {
						found: self.read(&path).await?.map(|value| value.cid()),
						uri,
						expected: precondition,
					}
					.into());
				}
			}
		}
		let change = RepoChange {
			collection,
			rkey: record.rkey().clone(),
			prev,
			cid: Some(record.cid()),
		};
		(StrongRef::new(uri, record.cid()), change, dropped).xok()
	}

	/// Refuse `record` at `uri` as a PDS does, answering the blobs it
	/// references: over [`Pds::MAX_RECORD_SIZE`], or naming a blob never
	/// uploaded here. A blob the `previous` version references is here, a
	/// referenced blob never being released, so only those it newly
	/// references are looked for: a record rewritten over a package's files
	/// costs nothing per file.
	async fn check_record(
		&self,
		uri: &AtUri,
		record: &AtprotoValue,
		previous: Option<&AtprotoValue>,
	) -> Result<HashSet<Cid>> {
		let missing = RepoDuties::check_record(uri, record, previous)?;
		async_ext::try_join_all_bounded(
			16,
			missing.iter().map(|blob| async move {
				match self.store.exists(&Self::blob_path(blob)).await? {
					true => OK,
					false => Err(RepoDuties::missing_blob(uri, blob)),
				}
			}),
		)
		.await?;
		RepoDuties::blob_cids(record).xok()
	}

	/// Check `precondition` against the record at `path`, answering the
	/// condition the write then makes on the stored object, so a store with
	/// conditional writes checks and writes as one step. A store without them
	/// checks before the write, which holds for one writer.
	async fn precondition(
		&self,
		uri: &AtUri,
		path: &FwdPath,
		precondition: &Precondition,
	) -> Result<BlobCondition> {
		if *precondition == Precondition::Any {
			return BlobCondition::Any.xok();
		}
		let decode = |bytes: &Bytes| -> Result<Cid> {
			self.storage_format
				.deserialize::<AtprotoValue>(bytes)?
				.cid()
				.xok()
		};
		if !self.store.conditional_writes() {
			let found = self.read(path).await?.map(|value| value.cid());
			RecordConflict::check(precondition, uri, found.as_ref())?;
			return BlobCondition::Any.xok();
		}
		match self.store.get_versioned(path).await? {
			Some((bytes, version)) => {
				RecordConflict::check(
					precondition,
					uri,
					Some(&decode(&bytes)?),
				)?;
				BlobCondition::Matches(version)
			}
			None => {
				RecordConflict::check(precondition, uri, None)?;
				BlobCondition::Absent
			}
		}
		.xok()
	}

	async fn delete(
		&self,
		collection: Nsid,
		rkey: Rkey,
		precondition: Precondition,
	) -> Result {
		self.check_published(&collection).await?;
		if precondition != Precondition::Any {
			let found = self.get(&collection, &rkey).await?;
			RecordConflict::check(
				&precondition,
				&self.uri(&collection, &rkey),
				found.map(|entry| entry.cid).as_ref(),
			)?;
		}
		let Some((change, dropped)) = self.remove(collection, rkey).await?
		else {
			return OK;
		};
		self.release(dropped).await?;
		self.commit(vec![change]).await
	}

	/// Delete one record, answering the change the commit folds in and the
	/// blobs it referenced, `None` when there was none.
	async fn remove(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> Result<Option<(RepoChange, HashSet<Cid>)>> {
		self.check_writable().await?;
		let path = self.record_path(&collection, &rkey)?;
		let Some(previous) = self.read(&path).await? else {
			return Ok(None);
		};
		let prev = previous.cid();
		let dropped = self.dropped_blobs(Some(&previous), &HashSet::default());
		self.store.remove(&path).await?;
		let change = RepoChange {
			collection,
			rkey,
			prev: Some(prev),
			cid: None,
		};
		(change, dropped).xsome().xok()
	}

	async fn list(&self, collection: &Nsid) -> Result<Vec<RecordEntry>> {
		let mut rkeys = self
			.store
			.list_folder(&Self::RECORDS.try_join(collection.to_string())?)
			.await?
			.files
			.into_iter()
			.filter_map(|file| self.rkey_of(&file))
			.collect::<Result<Vec<_>>>()?;
		rkeys.sort();
		let mut entries = Vec::with_capacity(rkeys.len());
		for rkey in rkeys {
			if let Some(entry) = self.get(collection, &rkey).await? {
				entries.push(entry);
			}
		}
		entries.xok()
	}

	async fn upload(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> Result<BlobRef> {
		let path = Self::blob_path(&blob.cid);
		let source = match origin.open(&blob.cid).await? {
			BlobContent::File(source) => source,
			BlobContent::Body(Body::Bytes(bytes)) => {
				BlobSource::of_bytes(bytes).await?
			}
			// read once, so nothing here can be compared with it first
			BlobContent::Body(body) => {
				self.store.insert_body(&path, body).await?;
				return blob.xok();
			}
		};
		// a blob already here is checked rather than trusted, so a push
		// repairs one a failed write or a hand left altered, which every boot
		// of a release naming it would otherwise refuse
		if let Some(stat) = self.store.stat(&path).await? {
			let held = BlobSource::new(self.store.clone(), path.clone(), stat);
			if Self::holds(&held, &source, &blob.cid).await? {
				return blob.xok();
			}
		}
		self.store.insert_from(&path, source).await?;
		blob.xok()
	}

	/// Check every write of the batch against the repo, then apply each.
	async fn apply(
		&self,
		writes: Vec<RecordWrite>,
	) -> Result<Vec<Option<StrongRef>>> {
		self.check_writable().await?;
		for write in &writes {
			self.check_published(write.collection()).await?;
			let uri = self.uri(write.collection(), write.rkey());
			let previous = self.get(write.collection(), write.rkey()).await?;
			let found = previous.as_ref().map(|entry| entry.cid.clone());
			write.check(&uri, found.as_ref())?;
			if let RecordWrite::Create { record, .. }
			| RecordWrite::Update { record, .. } = write
			{
				self.check_record(
					&uri,
					record,
					previous.as_ref().map(|entry| &entry.value),
				)
				.await?;
			}
		}
		let mut results = Vec::with_capacity(writes.len());
		let mut changes = Vec::with_capacity(writes.len());
		let mut dropped = HashSet::default();
		for write in writes {
			results.push(match write {
				RecordWrite::Create { collection, record }
				| RecordWrite::Update { collection, record } => {
					let (written, change, blobs) = self
						.write(collection, record, Precondition::Any)
						.await?;
					changes.push(change);
					dropped.extend(blobs);
					Some(written)
				}
				RecordWrite::Delete { collection, rkey } => {
					if let Some((change, blobs)) =
						self.remove(collection, rkey).await?
					{
						changes.push(change);
						dropped.extend(blobs);
					}
					None
				}
			});
		}
		// looked for once the batch is written, since a later write of it
		// may reference what an earlier one dropped
		self.release(dropped).await?;
		// one batch, one revision
		self.commit(changes).await?;
		results.xok()
	}

	/// Delete every record of this scope and every blob they held, at one
	/// new revision, but for the policy its host publishes there.
	async fn clear(&self) -> Result {
		self.scoped_space("clear records")?;
		self.check_writable().await?;
		let published = match self.hosts_authority().await? {
			true => Some(
				self.record_path(&SpacePolicyRecord::COLLECTION, &Rkey::SELF)?,
			),
			false => None,
		};
		let changes = self
			.records()
			.await?
			.into_iter()
			.filter(|record| {
				published.is_none()
					|| record.collection != SpacePolicyRecord::COLLECTION
			})
			.map(|record| RepoChange {
				collection: record.collection,
				rkey: record.rkey,
				prev: Some(record.cid),
				cid: None,
			})
			.collect();
		for path in self
			.store
			.list()
			.await?
			.into_iter()
			.filter(|path| Some(path) != published.as_ref())
		{
			if path.strip_prefix(&Self::RECORDS).is_some()
				|| path.strip_prefix(&Self::BLOBS).is_some()
			{
				self.store.remove(&path).await?;
			}
		}
		self.commit(changes).await
	}

	/// Every record of this scope across its collections, in strict path
	/// order, the order a repo archive keeps.
	async fn records(&self) -> Result<Vec<ArchiveRecord>> {
		let mut records = Vec::new();
		for path in self.store.list().await? {
			let Some(relative) = path.strip_prefix(&Self::RECORDS) else {
				continue;
			};
			let relative = relative.to_string();
			let Some((collection, file)) = relative.split_once('/') else {
				continue;
			};
			let Some(rkey) = self.rkey_of(file) else {
				continue;
			};
			if let Some(value) = self.read(&path).await? {
				records.push(ArchiveRecord::new(
					Nsid::parse(collection)?,
					rkey?,
					value,
				));
			}
		}
		records.sort_by_key(ArchiveRecord::path);
		records.xok()
	}

	fn commit_path(&self) -> Result<FwdPath> {
		FwdPath::new(format!("{}{}", Self::COMMIT, self.suffix()))
	}

	fn log_path(&self, rev: Tid) -> Result<FwdPath> {
		Self::LOG.try_join(format!("{rev}{}", self.suffix()))
	}

	/// This space repo's revision and set hash, `None` before its first
	/// write.
	async fn commit_state(&self) -> Result<Option<(Tid, LtHash)>> {
		let Some(state) = self.read(&self.commit_path()?).await? else {
			return Ok(None);
		};
		let state = state.decode();
		(
			Tid::parse(state["rev"].as_str()?)?,
			LtHash::from_bytes(state["state"].as_bytes()?)?,
		)
			.xsome()
			.xok()
	}

	/// Fold `changes` into this space repo's commit at one new revision and
	/// log them; the public repo keeps no commit, and a batch that changed
	/// nothing moves nothing.
	async fn commit(&self, changes: Vec<RepoChange>) -> Result {
		if self.scope.space_ref().is_none() {
			return OK;
		}
		let Some((rev, hash, ops)) =
			RepoDuties::fold(self.commit_state().await?, changes)
		else {
			return OK;
		};
		self.store
			.insert(
				&self.log_path(rev)?,
				self.storage_format
					.serialize(&AtprotoValue::from_serde(&ops)?)?,
			)
			.await?;
		let state = AtprotoValue::try_from(value!({
			"rev": (rev.to_string()),
			"state": (Value::Bytes(hash.to_bytes())),
		}))?;
		self.store
			.insert(
				&self.commit_path()?,
				self.storage_format.serialize(&state)?,
			)
			.await
	}

	/// This space repo's commit, `None` before its first write.
	async fn latest(&self) -> Result<Option<SpaceCommit>> {
		let RepoScope::Space { space, author } = &self.scope else {
			bevybail!("{} keeps no commit of the public repo", self.describe());
		};
		self.commit_state()
			.await?
			.map(|(rev, hash)| {
				SpaceCommit::new(author.clone(), space.clone(), rev, &hash)
			})
			.xok()
	}

	/// The ops logged after `since`, oldest first, each inlining the
	/// record's current value where it is still the record's version.
	async fn ops(&self, since: Option<Tid>) -> Result<RepoOps> {
		let Some(commit) = self.latest().await? else {
			bevybail!(
				"RepoNotFound: {} has never been written",
				self.describe()
			);
		};
		let suffix = self.suffix();
		let mut revs = self
			.store
			.list_folder(&Self::LOG)
			.await?
			.files
			.into_iter()
			.filter_map(|file| {
				file.strip_suffix(suffix.as_str()).map(Tid::parse)
			})
			.collect::<Result<Vec<_>>>()?;
		revs.retain(|rev| since.is_none_or(|since| *rev > since));
		revs.sort();
		let mut ops = Vec::new();
		for rev in revs {
			let Some(logged) = self.read(&self.log_path(rev)?).await? else {
				continue;
			};
			for mut op in logged.into_serde::<Vec<RepoOp>>()? {
				if let Some(cid) = &op.cid
					&& let Some(current) =
						self.get(&op.collection, &op.rkey).await?
					&& &current.cid == cid
				{
					op.value = Some(current.value);
				}
				ops.push(op);
			}
		}
		RepoOps { ops, commit }.xok()
	}

	/// This space repo whole, refused when its records do not digest to its
	/// commit, as a reader of its archive would refuse it.
	async fn archive(
		&self,
	) -> Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>> {
		let Some(commit) = self.latest().await? else {
			return Ok(None);
		};
		let records = self.records().await?;
		RepoDuties::check_archive(self.describe(), &commit, &records)?;
		(commit, records).xsome().xok()
	}

	/// The writer set of this scope's space: every repo beneath it with its
	/// commit.
	async fn writers(&self) -> Result<Vec<WriterState>> {
		let space = self.scoped_space("list writers")?.clone();
		let folders = self
			.root
			.list_folder(&self.space_folder(&space))
			.await?
			.folders;
		let mut writers = Vec::new();
		for folder in folders {
			let Some(author) = self.did_of(&folder)? else {
				continue;
			};
			if let Some(commit) = self
				.with_scope(RepoScope::space(space.clone(), author))
				.latest()
				.await?
			{
				writers.push(WriterState {
					repo: commit.repo,
					repo_rev: commit.rev,
					data: commit.data,
					space_rev: None,
				});
			}
		}
		writers.sort_by(|left, right| left.repo.cmp(&right.repo));
		writers.xok()
	}

	async fn blobs(&self) -> Result<Vec<Cid>> {
		let mut cids = self
			.store
			.list_folder(&Self::BLOBS)
			.await?
			.files
			.into_iter()
			.map(|file| Cid::parse(&file))
			.collect::<Result<Vec<_>>>()?;
		cids.sort();
		cids.xok()
	}

	async fn space_policy(&self) -> Result<Option<SpacePolicy>> {
		let space = self.scoped_space("read a space")?;
		self.read_root(&self.policy_path(space)?)
			.await?
			.map(SpacePolicy::new)
			.transpose()
	}

	async fn create(&self, policy: SpacePolicy) -> Result<bool> {
		let space = self.scoped_space("create a space")?;
		let path = self.policy_path(space)?;
		if self.root.exists(&path).await? {
			return Ok(false);
		}
		self.root
			.insert(&path, self.storage_format.serialize(policy.value())?)
			.await?;
		self.publish_policy(&policy).await?;
		Ok(true)
	}

	/// Make the authority's repo hold what `policy` publishes to the
	/// space's readers: itself, or nothing.
	async fn publish_policy(&self, policy: &SpacePolicy) -> Result {
		let space = self.scoped_space("publish a policy")?.clone();
		let authority = space.authority.clone();
		let repo = self.with_scope(RepoScope::space(space, authority));
		let written = match policy.is_published() {
			true => {
				let record = SpacePolicyRecord {
					policy: policy.clone(),
				};
				let (_, change, dropped) = repo
					.write(
						SpacePolicyRecord::COLLECTION,
						Rkeyed::new(
							Rkey::SELF,
							AtprotoValue::from_serde(&record)?,
						),
						Precondition::Any,
					)
					.await?;
				Some((change, dropped))
			}
			false => {
				repo.remove(SpacePolicyRecord::COLLECTION, Rkey::SELF)
					.await?
			}
		};
		let Some((change, dropped)) = written else {
			return OK;
		};
		repo.release(dropped).await?;
		repo.commit(vec![change]).await
	}

	async fn set_policy(&self, policy: SpacePolicy) -> Result {
		let space = self.scoped_space("update a space")?;
		let path = self.policy_path(space)?;
		if !self.root.exists(&path).await? {
			return Err(RepoDuties::space_not_found(space));
		}
		self.root
			.insert(&path, self.storage_format.serialize(policy.value())?)
			.await?;
		// a member list goes with the policy it was kept under
		let members = self.members_path(space)?;
		if policy.r#type()? != SpacePolicy::MEMBER
			&& self.root.exists(&members).await?
		{
			self.root.remove(&members).await?;
		}
		self.publish_policy(&policy).await
	}

	/// Remove the space's policy and every repo within it; for another
	/// account's space, the copies this root holds of it.
	async fn remove_space(&self) -> Result {
		let space = self.scoped_space("delete a space")?;
		if space.authority == self.did
			&& !self.root.exists(&self.policy_path(space)?).await?
		{
			return Err(RepoDuties::space_not_found(space));
		}
		let folder = self.root.with_subfolder(self.space_folder(space));
		for path in folder.list().await? {
			folder.remove(&path).await?;
		}
		OK
	}

	/// Every space of `type` the account created, in uri order.
	async fn spaces(&self, r#type: Nsid) -> Result<Vec<SpaceRef>> {
		let keys = self
			.root
			.list_folder(
				&Self::SPACES
					.join_segment(&Self::SELF_FOLDER)
					.join_segment(&PathSegment::of(&r#type)),
			)
			.await?
			.folders;
		let mut spaces = Vec::with_capacity(keys.len());
		for key in keys.iter().filter_map(|key| Self::text_of(key)) {
			let space =
				SpaceRef::keyed(self.did.clone(), r#type.clone(), &key)?;
			if self.root.exists(&self.policy_path(&space)?).await? {
				spaces.push(space);
			}
		}
		spaces.xok()
	}

	/// Every space of `type` of another account this one has written in, in
	/// uri order.
	async fn written(&self, r#type: Nsid) -> Result<Vec<SpaceRef>> {
		let mut spaces = Vec::new();
		for folder in self.root.list_folder(&Self::SPACES).await?.folders {
			let Some(authority) =
				self.did_of(&folder)?.filter(|did| did != &self.did)
			else {
				continue;
			};
			let keys = self
				.root
				.list_folder(
					&Self::SPACES
						.join_segment(&self.folder_of(&authority))
						.join_segment(&PathSegment::of(&r#type)),
				)
				.await?
				.folders;
			for key in keys.iter().filter_map(|key| Self::text_of(key)) {
				let space =
					SpaceRef::keyed(authority.clone(), r#type.clone(), &key)?;
				let repo = self.with_scope(RepoScope::space(
					space.clone(),
					self.did.clone(),
				));
				if repo.latest().await?.is_some() {
					spaces.push(space);
				}
			}
		}
		spaces.sort();
		spaces.xok()
	}

	/// Remove the copy this root holds of `repo` in this scope's space.
	async fn drop_writer(&self, repo: &Did) -> Result {
		let space = self.scoped_space("drop a writer")?;
		if space.authority != self.did || repo == &self.did {
			bevybail!(
				"NotAuthorized: only the authority of `{space}` drops a \
				 writer, and never itself"
			);
		}
		let folder = self.root.with_subfolder(
			self.space_folder(space).join_segment(&self.folder_of(repo)),
		);
		for path in folder.list().await? {
			folder.remove(&path).await?;
		}
		OK
	}

	/// The body stored at `path` beneath the root rather than this scope.
	async fn read_root(&self, path: &FwdPath) -> Result<Option<AtprotoValue>> {
		self.root
			.try_get(path)
			.await?
			.map(|bytes| {
				self.storage_format.deserialize::<AtprotoValue>(&bytes)
			})
			.transpose()
	}

	/// The blobs the `previous` version of a record references that `kept`
	/// does not.
	fn dropped_blobs(
		&self,
		previous: Option<&AtprotoValue>,
		kept: &HashSet<Cid>,
	) -> HashSet<Cid> {
		previous
			.map(RepoDuties::blob_cids)
			.unwrap_or_default()
			.into_iter()
			.filter(|cid| !kept.contains(cid))
			.collect()
	}

	/// The blobs a release kept for another process still reading.
	#[cfg(feature = "std")]
	async fn kept_dropped(&self) -> Result<HashSet<Cid>> {
		let Some(bytes) = self.store.try_get(&Self::DROPPED).await? else {
			return HashSet::default().xok();
		};
		core::str::from_utf8(&bytes)?
			.lines()
			.map(Cid::parse)
			.collect::<Result<HashSet<_>, _>>()?
			.xok()
	}

	/// Keep `blobs` for a later release.
	#[cfg(feature = "std")]
	async fn keep_dropped(&self, blobs: HashSet<Cid>) -> Result {
		let mut lines = blobs
			.into_iter()
			.map(|cid| cid.to_string())
			.collect::<Vec<_>>();
		lines.sort();
		self.store.insert(&Self::DROPPED, lines.join("\n")).await
	}

	/// Delete each of `candidates` no current record references, or keep them
	/// where another process reads the root, for the next release that finds
	/// none to delete ([`DROPPED`](Self::DROPPED)): what that process
	/// opened may name them. Scans every record, so it runs only when a write
	/// actually dropped a reference.
	async fn release(&self, mut candidates: HashSet<Cid>) -> Result<Vec<Cid>> {
		if candidates.is_empty() {
			return Ok(Vec::new());
		}
		// whether the blobs kept for this are listed, until they are gone
		#[cfg(feature = "std")]
		let mut clears = false;
		#[cfg(feature = "std")]
		let _alone = match &self.lock {
			Some(lock) => {
				let kept = self.kept_dropped().await?;
				let Some(alone) = lock.try_alone()? else {
					if !candidates.is_subset(&kept) {
						candidates.extend(kept);
						self.keep_dropped(candidates).await?;
					}
					return Ok(Vec::new());
				};
				clears = !kept.is_empty();
				candidates.extend(kept);
				Some(alone)
			}
			None => None,
		};
		// this scope's records alone: a space beneath the public root is
		// another partition
		let records = self
			.store
			.list()
			.await?
			.into_iter()
			.filter(|path| path.strip_prefix(&Self::RECORDS).is_some());
		for path in records {
			if let Some(record) = self.read(&path).await? {
				for cid in RepoDuties::blob_cids(&record) {
					candidates.remove(&cid);
				}
			}
		}
		let mut released = candidates.into_iter().collect::<Vec<_>>();
		released.sort();
		for cid in &released {
			let path = Self::blob_path(cid);
			// another writer dropping the last reference may have deleted it
			// first, so a failure is one only where the blob is still here
			if let Err(err) = self.store.remove(&path).await
				&& self.store.exists(&path).await?
			{
				return Err(err);
			}
		}
		#[cfg(feature = "std")]
		if clears {
			self.store.remove(&Self::DROPPED).await?;
		}
		released.xok()
	}
}

impl PdsProvider for EmulatorPds {
	fn box_clone(&self) -> Box<dyn PdsProvider> { Box::new(self.clone()) }

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		format!("{} {} in {}", Self::ID, self.did, self.store.describe())
	}

	fn did(&self) -> &Did { &self.did }

	fn did_change(&self, event: &BlobEvent) -> bool {
		self.store.did_change(event)
	}

	fn hold(&self) -> SendBoxedFuture<Result<Option<PdsWriter>>> {
		let this = self.clone();
		Box::pin(async move { this.writing().await })
	}

	fn shared(&self) -> SendBoxedFuture<Result<Box<dyn PdsProvider>>> {
		let this = self.clone();
		Box::pin(async move {
			#[cfg(feature = "std")]
			{
				// joined where it is, never made by looking for it
				let is_there = match this.root.write_dir() {
					Some(root) => fs_ext::exists(root)?,
					None => false,
				};
				if is_there && this.lock.is_none() {
					match this.clone().shared().await {
						Ok(shared) => return Ok(shared.box_clone()),
						// one only read has no writer to share it with
						Err(err)
							if err
								.downcast_ref::<FsError>()
								.is_some_and(FsError::is_access_refused) => {}
						Err(err) => return Err(err),
					}
				}
			}
			Ok(this.box_clone())
		})
	}

	fn alone(&self) -> Result<Option<PdsAlone>> {
		match &self.lock {
			Some(lock) => lock.try_alone(),
			None => PdsAlone::default().xsome().xok(),
		}
	}

	fn scope(&self) -> &RepoScope { &self.scope }

	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>> {
		let scoped: Box<dyn PdsProvider> = Box::new(self.with_scope(scope));
		scoped.xok()
	}

	/// The answer of a store read over a mount that walks the tree itself,
	/// [`EmulatorPds::folder_tree`].
	fn get_folder_tree(
		&self,
		root: Cid,
	) -> SendBoxedFuture<Result<Option<Vec<AtprotoValue>>>> {
		let this = self.clone();
		Box::pin(async move {
			let path = this
				.record_path(&FolderRecord::COLLECTION, &Rkey::from(&root))?;
			let Some(records) = this.store.get_folder_tree(&path).await? else {
				return Ok(None);
			};
			records
				.into_iter()
				.map(|(_, bytes)| {
					this.storage_format.deserialize::<AtprotoValue>(&bytes)
				})
				.collect::<Result<Vec<_>>>()?
				.xsome()
				.xok()
		})
	}

	fn get_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result<Option<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move { this.get(&collection, &rkey).await })
	}

	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.put(collection, record, precondition).await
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
			let _writing = this.writing().await?;
			this.delete(collection, rkey, precondition).await
		})
	}

	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move { this.list(&collection).await })
	}

	fn upload_blob(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> SendBoxedFuture<Result<BlobRef>> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.upload(origin, blob).await
		})
	}

	/// The blob's own file, its size alone asked, its cid being what checks it.
	fn open_blob(
		&self,
		cid: Cid,
	) -> SendBoxedFuture<Result<Option<BlobContent>>> {
		let store = self.store.clone();
		Box::pin(async move {
			let path = Self::blob_path(&cid);
			store
				.size(&path)
				.await?
				.map(|size| {
					let stat = BlobStat { size, md5: None };
					BlobContent::File(BlobSource::new(store, path, stat))
				})
				.xok()
		})
	}

	/// The blob's own file in one read.
	fn get_blob(&self, cid: Cid) -> SendBoxedFuture<Result<Option<Bytes>>> {
		self.store.try_get(&Self::blob_path(&cid))
	}

	fn has_blob(&self, blob: BlobRef) -> SendBoxedFuture<Result<bool>> {
		let size = self.store.size(&Self::blob_path(&blob.cid));
		Box::pin(async move { (size.await? == Some(blob.size)).xok() })
	}

	fn blob_limit(&self) -> SendBoxedFuture<Result<Option<u64>>> {
		let limit = self.blob_limit;
		Box::pin(async move { limit.xok() })
	}

	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>> {
		let this = self.clone();
		Box::pin(async move { this.blobs().await })
	}

	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.apply(writes).await
		})
	}

	fn clear_records(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.clear().await
		})
	}

	fn get_space(&self) -> SendBoxedFuture<Result<Option<SpacePolicy>>> {
		let this = self.clone();
		Box::pin(async move { this.space_policy().await })
	}

	fn create_space(
		&self,
		policy: SpacePolicy,
	) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.create(policy).await
		})
	}

	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.set_policy(policy).await
		})
	}

	fn delete_space(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.remove_space().await
		})
	}

	fn put_members(
		&self,
		members: Vec<SpaceMember>,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			let mut listed = this.members().await?;
			listed.retain(|member| {
				!members.iter().any(|put| put.did == member.did)
			});
			listed.extend(members);
			this.set_members(listed).await
		})
	}

	fn remove_members(&self, members: Vec<Did>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			let mut listed = this.members().await?;
			listed.retain(|member| !members.contains(&member.did));
			this.set_members(listed).await
		})
	}

	fn list_members(&self) -> SendBoxedFuture<Result<Vec<SpaceMember>>> {
		let this = self.clone();
		Box::pin(async move { this.members().await })
	}

	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move { this.spaces(r#type).await })
	}

	fn written_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move { this.written(r#type).await })
	}

	fn remove_writer(&self, repo: Did) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let _writing = this.writing().await?;
			this.drop_writer(&repo).await
		})
	}

	fn latest_commit(&self) -> SendBoxedFuture<Result<Option<SpaceCommit>>> {
		let this = self.clone();
		Box::pin(async move { this.latest().await })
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
		Box::pin(async move { this.archive().await })
	}

	fn list_refs(&self) -> SendBoxedFuture<Result<Vec<StrongRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.records()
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
		Box::pin(async move { this.writers().await })
	}
}


/// A memberspace's member list as the emulator stores it, an object since a
/// record body is one.
#[derive(Serialize, Deserialize)]
struct MemberList {
	members: Vec<SpaceMember>,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn collection() -> Nsid { nsid!("com.example.card") }
	fn rkey(key: &str) -> Rkey { Rkey::parse(key).unwrap() }

	/// A fresh repo in each storage format this build can write: DAG-CBOR,
	/// and json under `json`.
	fn emulators() -> Vec<EmulatorPds> {
		#[allow(unused_mut)]
		let mut emulators = vec![EmulatorPds::temp()];
		#[cfg(feature = "json")]
		emulators
			.push(EmulatorPds::temp().with_storage_format(MediaType::Json));
		emulators
	}

	/// `value` at `key`.
	fn record(key: &str, value: Value) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(rkey(key), value.try_into().unwrap())
	}

	/// A card at `key` holding `blob`, the shape every retention case
	/// writes.
	fn card(key: &str, blob: &BlobRef) -> Rkeyed<AtprotoValue> {
		record(key, value!({ "image": (Value::from_serde(blob).unwrap()) }))
	}

	/// The layout is the documented one, the record file named for its
	/// format, and the cid a written record answers is the one a read
	/// recomputes.
	#[beet_core::test]
	async fn lays_out_records_and_blobs() {
		for emulator in emulators() {
			let pds = Pds::new(emulator.clone());
			let blob = pds.upload_blob("png", MediaType::Png).await.unwrap();
			let written = pds
				.put_record(&collection(), card("a", &blob))
				.await
				.unwrap();
			let mut paths = emulator.store().list().await.unwrap();
			paths.sort();
			paths.xpect_eq(vec![
				FwdPath::new(format!("blobs/{}", blob.cid)).unwrap(),
				FwdPath::new(format!(
					"records/com.example.card/a.{}",
					emulator.storage_format().extension().unwrap()
				))
				.unwrap(),
			]);
			pds.get_record(&collection(), &rkey("a"))
				.await
				.unwrap()
				.unwrap()
				.strong_ref()
				.xpect_eq(written);
			pds.get_record(&collection(), &rkey("b"))
				.await
				.unwrap()
				.xpect_none();
		}
	}

	/// A replica's one writer is held beside its local half, where its
	/// writes land, never in the folder it reads.
	///
	/// REGRESSION: the lock was taken in the upstream, so a package in a
	/// folder its user cannot write, ie one installed under `/usr/share`,
	/// was refused before it opened.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_replica_locks_its_local_half() {
		let (local, upstream) =
			(TempDir::new().unwrap(), TempDir::new().unwrap());
		let store =
			|dir: &TempDir| BlobStore::new(FsStore::new(AbsPath::clone(dir)));
		let replica =
			BlobStore::new(StoreReplica::new(store(&local), store(&upstream)));
		let held = EmulatorPds::new(
			Did::parse("did:web:localhost").unwrap(),
			replica.with_subfolder(fwd_path!(".beet/pds")),
		)
		.shared()
		.await
		.unwrap();
		let _holding = held.writing().await.unwrap();
		fs_ext::exists(local.join(".beet/pds.lock"))
			.unwrap()
			.xpect_true();
		fs_ext::exists(upstream.join(".beet"))
			.unwrap()
			.xpect_false();
	}

	/// A blob a write drops stays while another process reads the repo, and
	/// goes with the next one dropped once none does.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_blob_another_process_may_read_is_kept() {
		let dir = TempDir::new().unwrap();
		let emulator = EmulatorPds::new(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			BlobStore::new(FsStore::new(dir.path().join("pds"))),
		)
		.shared()
		.await
		.unwrap();
		let pds = Pds::new(emulator.clone());
		let rewrite = async |text: &str| {
			let blob = pds
				.upload_blob(text.to_string(), MediaType::Png)
				.await
				.unwrap();
			pds.put_record(&collection(), card("a", &blob))
				.await
				.unwrap();
			blob
		};
		let first = rewrite("first").await;
		// another process is another open file, which the kernel tells apart
		let reader =
			std::fs::File::open(dir.path().join("pds.readers")).unwrap();
		reader.try_lock_shared().unwrap();
		let second = rewrite("second").await;
		let third = rewrite("third").await;
		for blob in [&first, &second, &third] {
			pds.has_blob(blob).await.unwrap().xpect_true();
		}
		reader.unlock().unwrap();
		let fourth = rewrite("fourth").await;
		for blob in [&first, &second, &third] {
			pds.has_blob(blob).await.unwrap().xpect_false();
		}
		pds.has_blob(&fourth).await.unwrap().xpect_true();
		emulator
			.store()
			.exists(&EmulatorPds::DROPPED)
			.await
			.unwrap()
			.xpect_false();
	}

	/// A blob kept for a reader is still listed after a release that failed,
	/// so the next one deletes it.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_release_that_failed_forgets_no_blob() {
		let dir = TempDir::new().unwrap();
		let emulator = EmulatorPds::new(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			BlobStore::new(FsStore::new(dir.path().join("pds"))),
		)
		.shared()
		.await
		.unwrap();
		let pds = Pds::new(emulator.clone());
		let rewrite = async |text: &str| {
			let blob = pds
				.upload_blob(text.to_string(), MediaType::Png)
				.await
				.unwrap();
			pds.put_record(&collection(), card("a", &blob)).await?;
			blob.xok::<BevyError>()
		};
		let first = rewrite("first").await.unwrap();
		let reader =
			std::fs::File::open(dir.path().join("pds.readers")).unwrap();
		reader.try_lock_shared().unwrap();
		rewrite("second").await.unwrap();
		reader.unlock().unwrap();

		// a record no release reads
		let unread = fwd_path!("records/com.example.note/unread.json");
		emulator.store().insert(&unread, "{").await.unwrap();
		rewrite("third").await.xpect_err();
		pds.has_blob(&first).await.unwrap().xpect_true();
		emulator.store().remove(&unread).await.unwrap();
		rewrite("fourth").await.unwrap();
		pds.has_blob(&first).await.unwrap().xpect_false();
	}

	/// A repo in a folder this process may only read is one it reads, sharing
	/// no lock there.
	#[cfg(all(feature = "fs", target_os = "linux"))]
	#[beet_core::test]
	async fn a_folder_only_read_is_shared_with_nobody() {
		// where the kernel makes no file for anyone, root included
		let store =
			BlobStore::new(FsStore::new(AbsPath::new("/sys/kernel").unwrap()));
		Pds::new(EmulatorPds::new(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			store,
		))
		.shared()
		.await
		.xpect_ok();
	}

	/// A repo held for several writes lets no other process write between
	/// them, and takes its own.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_held_repo_is_written_by_its_holder_alone() {
		let dir = TempDir::new().unwrap();
		let pds = Pds::new(
			EmulatorPds::new(
				Did::parse(EmulatorPds::TEST_DID).unwrap(),
				BlobStore::new(FsStore::new(dir.path().join("pds"))),
			)
			.shared()
			.await
			.unwrap(),
		);
		let holding = pds.hold().await.unwrap();
		pds.upload_blob("first".to_string(), MediaType::Png)
			.await
			.unwrap();
		let other = std::fs::File::open(dir.path().join("pds.lock")).unwrap();
		other.try_lock().is_err().xpect_true();
		drop(holding);
		other.try_lock().unwrap();
	}

	/// A repair reaches the blobs of a space as well as the repo's own, and
	/// rewrites only the one that differs, whatever digest the source lists.
	///
	/// REGRESSION: a package's blobs are its space's, which a repair listing
	/// only the source's top `blobs/` never saw.
	#[beet_core::test]
	async fn repairs_only_the_altered_blob_of_any_space() {
		let source = BlobStore::temp();
		let repo = BlobStore::temp();
		let mut cids = Vec::new();
		for (folder, body) in
			[("blobs", "own"), ("space/self/pkg/self/blobs", "spaced")]
		{
			let cid = BlobRef::of(body.as_bytes(), MediaType::Text).cid;
			source
				.insert(&FwdPath::new(format!("{folder}/{cid}")).unwrap(), body)
				.await
				.unwrap();
			repo.insert(&EmulatorPds::blob_key(&cid), body)
				.await
				.unwrap();
			cids.push(cid);
		}
		EmulatorPds::repair_blobs(&repo, &source)
			.await
			.unwrap()
			.xpect_empty();
		repo.insert(&EmulatorPds::blob_key(&cids[1]), "altered")
			.await
			.unwrap();
		EmulatorPds::repair_blobs(&repo, &source)
			.await
			.unwrap()
			.xpect_eq(vec![cids[1].clone()]);
		repo.get(&EmulatorPds::blob_key(&cids[1]))
			.await
			.unwrap()
			.as_ref()
			.xpect_eq(b"spaced");
	}

	/// A blob read whole is one read of the store, as a record is, and one no
	/// repo holds is asked for once too.
	#[beet_core::test]
	async fn reads_a_blob_and_a_record_once() {
		let written = EmulatorPds::temp();
		let blob = Pds::new(written.clone())
			.upload_blob("png", MediaType::Png)
			.await
			.unwrap();
		let counting = CountingBlobStore::new(written.store().clone());
		let pds = Pds::new(EmulatorPds::new(
			written.did().clone(),
			BlobStore::new(counting.clone()),
		));
		pds.get_blob(&blob.cid)
			.await
			.unwrap()
			.unwrap()
			.as_ref()
			.xpect_eq(b"png");
		counting.calls(BlobOp::Get).xpect_eq(1);
		counting.total_calls().xpect_eq(1);
		let missing = Cid::new(Cid::RAW, b"missing");
		pds.get_blob(&missing).await.unwrap().xpect_none();
		counting.total_calls().xpect_eq(2);
		pds.get_record(
			&BranchRecord::COLLECTION,
			&Rkey::parse("missing").unwrap(),
		)
		.await
		.unwrap()
		.xpect_none();
		counting.total_calls().xpect_eq(3);
	}

	/// An upload over a blob altered in the store rewrites it.
	///
	/// REGRESSION: an upload skipped every blob whose key existed, so a push
	/// never repaired a corrupted bucket and every boot of its release failed.
	#[beet_core::test]
	async fn upload_repairs_an_altered_blob() {
		let emulator = EmulatorPds::temp();
		let pds = Pds::new(emulator.clone());
		let blob = pds.upload_blob("png", MediaType::Png).await.unwrap();
		let path = FwdPath::new(format!("blobs/{}", blob.cid)).unwrap();
		emulator.store().insert(&path, "altered").await.unwrap();
		pds.upload_blob("png", MediaType::Png).await.unwrap();
		emulator
			.store()
			.get(&path)
			.await
			.unwrap()
			.as_ref()
			.xpect_eq(b"png");
	}

	/// A DAG-CBOR record file is exactly the block its cid hashes, and a
	/// float survives both formats.
	#[beet_core::test]
	async fn stores_the_hashed_block() {
		let emulator = EmulatorPds::temp();
		let written = Pds::new(emulator.clone())
			.put_record(&collection(), record("a", value!({ "scale": 0.5 })))
			.await
			.unwrap();
		let file = emulator
			.store()
			.get(&fwd_path!("records/com.example.card/a.cbor"))
			.await
			.unwrap();
		Cid::new(Cid::DAG_CBOR, &file).xpect_eq(written.cid);
		for emulator in emulators() {
			let pds = Pds::new(emulator);
			pds.put_record(
				&collection(),
				record("a", value!({ "scale": 0.5 })),
			)
			.await
			.unwrap();
			pds.get_record(&collection(), &rkey("a"))
				.await
				.unwrap()
				.unwrap()
				.value
				.decode()
				.xpect_eq(
					value!({ "$type": "com.example.card", "scale": 0.5 }),
				);
		}
	}

	/// A json store in a build without `json` fails exactly as any json write
	/// and read does, so a disabled format fails identically everywhere.
	#[cfg(not(feature = "json"))]
	#[beet_core::test]
	async fn json_store_needs_json() {
		let message =
			|result: Result<()>| result.map_err(|err| err.to_string());
		let emulator = EmulatorPds::temp().with_storage_format(MediaType::Json);
		let pds = Pds::new(emulator.clone());
		pds.put_record(&collection(), record("a", value!({})))
			.await
			.map(|_| ())
			.xmap(message)
			.xpect_eq(message(
				MediaType::Json.serialize(&value!({})).map(|_| ()),
			));
		emulator
			.store()
			.insert(&fwd_path!("records/com.example.card/a.json"), "{}")
			.await
			.unwrap();
		pds.get_record(&collection(), &rkey("a"))
			.await
			.map(|_| ())
			.xmap(message)
			.xpect_eq(message(
				MediaType::Json
					.deserialize::<AtprotoValue>(b"{}")
					.map(|_| ()),
			));
	}

	/// A record's `$type` is its collection, and a blob it names must exist.
	#[beet_core::test]
	async fn refuses_what_a_pds_refuses() {
		for emulator in emulators() {
			let pds = Pds::new(emulator);
			pds.put_record(
				&collection(),
				record("a", value!({ "$type": "com.example.other" })),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("declares `$type");
			let blob = BlobRef::of(b"never uploaded", MediaType::Png);
			pds.put_record(&collection(), card("a", &blob))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("never uploaded");
		}
	}

	/// A blob lives exactly while a current record references it.
	#[beet_core::test]
	async fn retains_referenced_blobs() {
		for emulator in emulators() {
			let pds = Pds::new(emulator.clone());
			let exists = async |blob: &BlobRef| {
				emulator
					.store()
					.exists(
						&FwdPath::new(format!("blobs/{}", blob.cid)).unwrap(),
					)
					.await
					.unwrap()
			};
			let first = pds.upload_blob("one", MediaType::Png).await.unwrap();
			let second = pds.upload_blob("two", MediaType::Png).await.unwrap();
			// two records share the first blob
			pds.put_record(&collection(), card("a", &first))
				.await
				.unwrap();
			pds.put_record(&collection(), card("b", &first))
				.await
				.unwrap();
			// replacing one keeps the blob the other still holds
			pds.put_record(&collection(), card("a", &second))
				.await
				.unwrap();
			exists(&first).await.xpect_true();
			// deleting the last holder releases it
			pds.delete_record(&collection(), &rkey("b")).await.unwrap();
			exists(&first).await.xpect_false();
			exists(&second).await.xpect_true();
			// an upload no record takes up is swept
			let orphan =
				pds.upload_blob("three", MediaType::Png).await.unwrap();
			emulator
				.sweep()
				.await
				.unwrap()
				.xpect_eq(vec![orphan.cid.clone()]);
			exists(&orphan).await.xpect_false();
			exists(&second).await.xpect_true();
		}
	}

	/// Two writers dropping the last references to one blob at once both find
	/// it unreferenced, and the one finding it deleted already lands all the
	/// same: two launches compiling one package, whose branch and package
	/// records name each file.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_blob_is_released_by_two_at_once() {
		// a directory, whose reads and writes yield
		let dir = TempDir::new().unwrap();
		let emulator = EmulatorPds::new(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			BlobStore::new(FsStore::new(dir.path().clone())),
		);
		let pds = Pds::new(emulator.clone());
		let blob = pds.upload_blob("one", MediaType::Png).await.unwrap();
		let dropped = HashSet::from_iter([blob.cid.clone()]);
		async_ext::try_join_all([
			emulator.release(dropped.clone()),
			emulator.release(dropped),
		])
		.await
		.unwrap();
		pds.get_blob(&blob.cid).await.unwrap().xpect_none();
	}

	/// A rewrite looks only for the blobs it newly references: one its
	/// previous version holds is never looked up again, so a package record
	/// rewritten over all its files costs nothing per file (a browser's
	/// store asking each one over IndexedDB and then http hung a write).
	#[beet_core::test]
	async fn a_rewrite_looks_only_for_new_blobs() {
		for emulator in emulators() {
			let pds = Pds::new(emulator.clone());
			let blob = pds.upload_blob("one", MediaType::Png).await.unwrap();
			pds.put_record(&collection(), card("a", &blob))
				.await
				.unwrap();
			// gone underneath the repo, so a lookup would refuse
			emulator
				.store()
				.remove(&FwdPath::new(format!("blobs/{}", blob.cid)).unwrap())
				.await
				.unwrap();
			let image = Value::from_serde(&blob).unwrap();
			pds.put_record(
				&collection(),
				record("a", value!({ "image": (image), "edited": true })),
			)
			.await
			.unwrap();
			pds.put_record(&collection(), card("b", &blob))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("never uploaded");
		}
	}

	/// A path's collection is read by its place, so a space or an account
	/// named as a folder of the layout is hides none.
	#[beet_core::test]
	fn reads_the_collection_of_a_path() {
		for (path, collection) in [
			("records/com.example.card/a.cbor", Some("com.example.card")),
			("records/com.example.card", Some("com.example.card")),
			("records", None),
			("blobs/bafy", None),
			(
				"space/self/org.beet.space.package/records/self/records/com.example.card/a.cbor",
				Some("com.example.card"),
			),
			(
				"space/self/org.beet.space.package/records/self/commit.cbor",
				None,
			),
			(
				"space/self/org.beet.space.package/records/policy.cbor",
				None,
			),
			("space/self/org.beet.space.package/records", None),
		] {
			EmulatorPds::collection_at(&FwdPath::new(path).unwrap())
				.xpect_eq(collection);
		}
	}

	/// Each scope is a root of its own: a space's records and blobs sit
	/// beneath the public root, never in its pool, the account written
	/// `self` as authority and author, and its addresses carry the space.
	#[beet_core::test]
	async fn scopes_are_self_contained_roots() {
		let emulator = EmulatorPds::temp();
		let public = Pds::new(emulator.clone());
		let space = public.package_space("todos").unwrap();
		space.create_space().await.unwrap().xpect_true();
		let blob = space.upload_blob("private", MediaType::Png).await.unwrap();
		let written = space
			.put_record(&collection(), card("a", &blob))
			.await
			.unwrap();
		written.uri.scope().xpect_eq(space.scope().clone());
		written.uri.to_string().xpect_starts_with(&format!(
			"at:space/{did}/org.beet.space.package/todos/{did}/",
			did = public.did()
		));
		let rev = space.latest_commit().await.unwrap().unwrap().rev;
		let mut paths = emulator.store().list().await.unwrap();
		paths.sort();
		paths.xpect_eq(vec![
			fwd_path!("space/self/org.beet.space.package/todos/policy.cbor"),
			FwdPath::new(format!(
				"space/self/org.beet.space.package/todos/self/blobs/{}",
				blob.cid
			))
			.unwrap(),
			fwd_path!("space/self/org.beet.space.package/todos/self/commit.cbor"),
			FwdPath::new(format!(
				"space/self/org.beet.space.package/todos/self/log/{rev}.cbor"
			))
			.unwrap(),
			fwd_path!(
				"space/self/org.beet.space.package/todos/self/records/com.example.card/a.cbor"
			),
		]);
		public
			.get_record(&collection(), &rkey("a"))
			.await
			.unwrap()
			.xpect_none();
		// a public write retains nothing of the space and releases nothing
		// of it either
		let public_blob =
			public.upload_blob("public", MediaType::Png).await.unwrap();
		public
			.put_record(&collection(), card("a", &public_blob))
			.await
			.unwrap();
		public
			.delete_record(&collection(), &rkey("a"))
			.await
			.unwrap();
		emulator
			.store()
			.exists(
				&FwdPath::new(format!(
					"space/self/org.beet.space.package/todos/self/blobs/{}",
					blob.cid
				))
				.unwrap(),
			)
			.await
			.unwrap()
			.xpect_true();
		// the account's repo in another authority's space is written by its
		// first write, beneath that authority
		let other = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
		let other_folder = EmulatorPds::name_of(&other);
		let theirs = public
			.space(SpaceRef::package(other.clone(), "todos").unwrap())
			.unwrap();
		theirs
			.put_record(&collection(), record("b", value!({})))
			.await
			.unwrap();
		emulator
			.store()
			.exists(
				&FwdPath::new(format!(
					"space/{other_folder}/org.beet.space.package/todos/self/records/com.example.card/b.cbor"
				))
				.unwrap(),
			)
			.await
			.unwrap()
			.xpect_true();
		// and another member's repo in the account's space is its own root
		public
			.scoped(RepoScope::space(
				SpaceRef::package(public.did().clone(), "todos").unwrap(),
				other,
			))
			.unwrap()
			.get_record(&collection(), &rkey("a"))
			.await
			.unwrap()
			.xpect_none();
	}

	#[beet_core::test]
	async fn names_every_file_as_windows_takes_it() {
		for emulator in emulators() {
			let pds = Pds::new(emulator.clone());
			let other = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
			let space = pds
				.space(SpaceRef::package(other.clone(), "todos").unwrap())
				.unwrap();
			for repo in [&pds, &space] {
				repo.put_record(&collection(), record("a:1.0.0", value!({})))
					.await
					.unwrap();
				repo.list_records(&collection())
					.await
					.unwrap()
					.into_iter()
					.map(|entry| entry.uri.rkey().to_string())
					.collect::<Vec<_>>()
					.xpect_eq(vec!["a:1.0.0".to_string()]);
			}
			space.get_repo().await.unwrap().unwrap().1.len().xpect_eq(1);
			// and what it wrote in is found by those names
			pds.written_spaces(&SpaceRef::PACKAGE)
				.await
				.unwrap()
				.xpect_eq(vec![
					SpaceRef::package(other.clone(), "todos").unwrap(),
				]);
			let files = emulator.store().list().await.unwrap();
			files
				.iter()
				.filter(|path| path.as_str().contains("/a@1.0.0."))
				.count()
				.xpect_eq(2);
			files
				.iter()
				.any(|path| {
					path.as_str().contains([':', '<', '>', '"', '|', '?', '*'])
				})
				.xpect_false();
		}
	}

	#[beet_core::test]
	async fn lists_a_collection_in_rkey_order() {
		for emulator in emulators() {
			let pds = Pds::new(emulator);
			for key in ["c", "a", "b"] {
				pds.put_record(
					&collection(),
					record(key, value!({ "key": key })),
				)
				.await
				.unwrap();
			}
			pds.put_record(
				&nsid!("com.example.other"),
				record("z", value!({})),
			)
			.await
			.unwrap();
			pds.list_records(&collection())
				.await
				.unwrap()
				.iter()
				.map(|entry| entry.uri.rkey().to_string())
				.collect::<Vec<_>>()
				.xpect_eq(vec!["a", "b", "c"]);
			pds.delete_record(&collection(), &rkey("missing"))
				.await
				.unwrap();
		}
	}

	/// A create refuses a taken rkey and a swap a moved record, naming both
	/// cids, here and through a dry run over the repo alike.
	#[beet_core::test]
	async fn writes_under_a_precondition() {
		let repos = emulators().into_iter().map(Pds::new);
		let dry = emulators()
			.into_iter()
			.map(|emulator| Pds::new(emulator).dry());
		for pds in repos.chain(dry) {
			let first = pds
				.put_record_if(
					&collection(),
					record("a", value!({ "n": 1 })),
					Precondition::Absent,
				)
				.await
				.unwrap();
			let refused = pds
				.put_record_if(
					&collection(),
					record("a", value!({ "n": 2 })),
					Precondition::Absent,
				)
				.await
				.unwrap_err();
			RecordConflict::of(&refused)
				.unwrap()
				.found
				.clone()
				.xpect_eq(Some(first.cid.clone()));
			let second = pds
				.put_record_if(
					&collection(),
					record("a", value!({ "n": 2 })),
					Precondition::Matches(first.cid.clone()),
				)
				.await
				.unwrap();
			pds.put_record_if(
				&collection(),
				record("a", value!({ "n": 3 })),
				Precondition::Matches(first.cid.clone()),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(first.cid.as_str())
			.xpect_contains(second.cid.as_str());
			pds.get_record(&collection(), &rkey("a"))
				.await
				.unwrap()
				.unwrap()
				.cid
				.xpect_eq(second.cid);
		}
	}
}
