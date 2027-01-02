//! The provider-agnostic seam an account's PDS lives behind.
use super::takedown::*;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;
use core::fmt;

/// One repo of an account: a real PDS over xrpc, an emulated one in a
/// [`BlobStore`], or anything else downstream. A handle is scoped to the one
/// repo it was resolved for, the account's public repo or a member's within one
/// space ([`RepoScope`]), exactly as a [`BlobStore`] is scoped to a folder,
/// so every method takes a collection and an rkey and the provider composes
/// the address. A caller (the converge, the compiler) works on a scope without
/// knowing which it holds; [`scoped`](Self::scoped) and
/// [`space`](Self::space) answer another repo of the same account.
///
/// The erased-provider pattern: an `Arc<dyn PdsProvider>` cloned by every
/// consumer, landed on the declaring entity by `<AtprotoAccount/>`'s attach
/// and resolved by [`PdsQuery`]. [`Debug`] prints the provider and the did,
/// never a credential.
///
/// Bodies cross as [`AtprotoValue`], sealed in the protocol's data model, so
/// nothing a repo would refuse reaches one. The typed conveniences read and
/// write [`AtprotoRecord`] types, a write pairing the body with its rkey in an
/// [`Rkeyed`] and writing its `$type` as its collection when the type does
/// not, and [`converge`](Self::converge) makes a collection match what a
/// document declares.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp();
/// let collection = nsid!("com.example.note");
/// let rkey = Rkey::parse("first").unwrap();
/// let written = pds
/// 	.put_record(&collection, Rkeyed::new(rkey.clone(), value!({ "text": "hi" }).try_into()?))
/// 	.await?;
/// pds.get_record(&collection, &rkey)
/// 	.await?
/// 	.unwrap()
/// 	.strong_ref()
/// 	.xpect_eq(written);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone, Component)]
pub struct Pds {
	provider: Arc<dyn PdsProvider>,
	/// What the account last read of each space's labels.
	pub(super) space_labels: SpaceLabels,
	/// Whether what is taken down is read too, see
	/// [`reviewing`](Self::reviewing).
	pub(super) is_reviewing: bool,
}

impl fmt::Debug for Pds {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Pds")
			.field("provider", &self.provider.id())
			.field("did", self.provider.did())
			.finish()
	}
}

impl Pds {
	/// The most writes one [`apply_writes`](Self::apply_writes) takes.
	pub const MAX_WRITES: usize = 200;
	/// The largest record a repo stores, its DAG-CBOR encoding in bytes.
	pub const MAX_RECORD_SIZE: usize = 1024 * 1024;
	/// The largest request a PDS takes a write in, its json in bytes: what
	/// bounds a record's size before [`MAX_RECORD_SIZE`](Self::MAX_RECORD_SIZE)
	/// does, json being the longer, and a batch's across all its writes.
	pub const MAX_BODY_SIZE: usize = 1_000_000;
	/// What a write takes of a request beside its record: the repo, the
	/// collection, the key and the version swapped.
	pub(crate) const WRITE_ENVELOPE: usize = 1024;

	/// The bytes a write of `record` takes in a request.
	pub(crate) fn body_size(record: &AtprotoValue) -> usize {
		record.to_json_string().len() + Self::WRITE_ENVELOPE
	}

	/// The erased handle over `provider`.
	pub fn new(provider: impl PdsProvider) -> Self {
		Self {
			provider: Arc::new(provider),
			space_labels: default(),
			is_reviewing: false,
		}
	}

	/// An [`EmulatorPds`] in a fresh in-memory store, for a test.
	pub fn temp() -> Self { Self::new(EmulatorPds::temp()) }

	/// The provider's id, ie `emulator`, `xrpc`.
	pub fn id(&self) -> &'static str { self.provider.id() }

	/// The provider beneath, for a provider layered over another.
	pub(crate) fn provider(&self) -> &dyn PdsProvider { &*self.provider }

	/// How a log names this repo: the provider and the did.
	pub fn describe(&self) -> String { self.provider.describe() }

	/// Whether `event` changed this scope's repo, true only of a repo laid
	/// out in a store ([`EmulatorPds`]): how a runtime watching a package
	/// record hears it rewritten, as a [`BlobStore`] hears its files.
	pub fn did_change(&self, event: &BlobEvent) -> bool {
		self.provider.did_change(event)
	}

	/// Hold the repo until the answer drops, so what is written over what was
	/// read here loses no other process's write between the two: each waits
	/// for the other, and a [`Precondition`] is what tells two writes of one
	/// process apart. `None` for a repo no other process writes beside this
	/// one, and for one reached over the network.
	///
	/// ## Errors
	/// Errors as [`PdsLock::write`] does.
	pub async fn hold(&self) -> Result<Option<PdsWriter>> {
		self.provider.hold().await
	}

	/// This repo used beside the other processes sharing its directory, as
	/// [`EmulatorPds::shared`] does, and as it is where none can: it is in no
	/// local directory, or in one this process may only read.
	///
	/// ## Errors
	/// Errors as [`EmulatorPds::shared`] does.
	pub async fn shared(&self) -> Result<Self> {
		Self {
			provider: Arc::from(self.provider.shared().await?),
			..self.clone()
		}
		.xok()
	}

	/// Keep every other process from reading the repo until the answer drops,
	/// so what no record names can go: `None` while one reads it, which may
	/// yet open what it found named. Asked under a [`hold`](Self::hold).
	///
	/// ## Errors
	/// Errors where the directory refuses the lock's files.
	pub fn alone(&self) -> Result<Option<PdsAlone>> { self.provider.alone() }

	/// The account whose repo this is.
	pub fn did(&self) -> &Did { self.provider.did() }

	/// Whether a write here reaches no repo, see [`DryRunPds`].
	pub fn is_dry_run(&self) -> bool { self.provider.is_dry_run() }

	/// The repo of the account this handle is scoped to.
	pub fn scope(&self) -> &RepoScope { self.provider.scope() }

	/// Whether this is an account's PDS, which proxies a call to the
	/// service `aud` as the account ([`proxy`](Self::proxy)), its session
	/// granted that.
	pub fn proxies(&self, aud: &str) -> bool { self.provider.proxies(aud) }

	/// [`proxies`](Self::proxies) for a call of `method` alone, which its
	/// session may not have been granted.
	pub fn proxies_call(&self, aud: &str, method: &str) -> bool {
		self.provider.proxies_call(aud, method)
	}

	/// Whether this is the session of an account signed in, whatever it was
	/// granted.
	pub fn is_session(&self) -> bool { self.provider.is_session() }

	/// Whether this account may keep private spaces here, as far as its
	/// session says: one signed in without them reaches none.
	pub fn keeps_spaces(&self) -> bool { self.provider.keeps_spaces() }

	/// Check that `aud`, a did and `#fragment`, is a service its did document
	/// names, so an address mistyped is refused before the account is asked
	/// to grant it anything.
	///
	/// ## Errors
	/// Errors where the did does not resolve or names no such service.
	pub async fn assert_service(&self, aud: &str) -> Result {
		self.provider.assert_service(aud.into()).await
	}

	/// Send `request`, an xrpc call, to the service `aud` names (its did
	/// and `#fragment`) through this account's PDS, which forwards it with a
	/// service auth token it signs for the account ([`ServiceAuth`]),
	/// answering the service's response as it is, a refusal included.
	///
	/// ## Errors
	/// Errors where this is no account's PDS, or the PDS refuses the
	/// account's credential.
	pub async fn proxy(&self, aud: &str, request: Request) -> Result<Response> {
		self.provider.proxy(aud.into(), request).await
	}

	/// Send `request`, an xrpc call, to this account's own PDS as the
	/// account, answering its response as it is, a refusal included: a
	/// method no other call here has, ie one a group's host serves its
	/// groups' sessions.
	///
	/// ## Errors
	/// Errors where this is no account's PDS, or the PDS refuses the
	/// account's credential.
	pub async fn xrpc(&self, request: Request) -> Result<Response> {
		self.provider.xrpc(request).await
	}

	/// The handle to `scope` of the same account.
	///
	/// ## Errors
	/// Errors when the provider cannot reach that repo.
	pub fn scoped(&self, scope: RepoScope) -> Result<Self> {
		Self {
			provider: Arc::from(self.provider.scoped(scope)?),
			..self.clone()
		}
		.xok()
	}

	/// The account's own repo within `space`.
	pub fn space(&self, space: SpaceRef) -> Result<Self> {
		self.scoped(RepoScope::space(space, self.did().clone()))
	}

	/// The account's public repo.
	pub fn public(&self) -> Result<Self> { self.scoped(RepoScope::Public) }

	/// `author`'s repo within the space this handle is scoped within: another
	/// member's branches of the same package.
	///
	/// ## Errors
	/// Errors when this handle is scoped to the public repo, or the provider
	/// cannot reach that repo.
	pub fn member(&self, author: Did) -> Result<Self> {
		let space = self.space_of("reach a member's repo")?.clone();
		self.scoped(RepoScope::space(space, author))
	}

	/// The account's own repo within the space of its package `name`, the
	/// account the space's authority.
	pub fn package_space(&self, name: &str) -> Result<Self> {
		self.space(SpaceRef::package(self.did().clone(), name)?)
	}

	/// The account's own repo within the space the backups of its package
	/// `name` are kept in ([`BackupSpaces`]).
	pub fn backup_space(&self, name: &str) -> Result<Self> {
		self.space(SpaceRef::backup(self.did().clone(), name)?)
	}

	/// A [`DryRunPds`] over this repo, or this repo when it already is one.
	pub fn dry(&self) -> Self {
		match self.is_dry_run() {
			true => self.clone(),
			false => Self::new(DryRunPds::new(self.clone())),
		}
	}

	/// The address of `rkey` in `collection` of this repo.
	pub fn uri(&self, collection: &Nsid, rkey: &Rkey) -> AtUri {
		AtUri::scoped(
			self.did().clone(),
			self.scope().clone(),
			collection.clone(),
			rkey.clone(),
		)
	}

	/// The scene record `key` names, in this repo.
	pub fn scene_ref(&self, key: &SceneKey) -> StrongRef {
		StrongRef::new(
			self.uri(&SceneRecord::COLLECTION, &key.rkey()),
			key.cid.clone(),
		)
	}

	/// The record at `rkey`, `None` when there is none, and in another
	/// member's repo when the space's authority took it down
	/// ([`takedowns`](Self::takedowns)).
	pub async fn get_record(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Option<RecordEntry>> {
		let Some(entry) = self
			.provider
			.get_record(collection.clone(), rkey.clone())
			.await?
		else {
			return Ok(None);
		};
		let down = self.hidden_here().await?;
		(!Self::is_hidden(down.as_ref(), &entry))
			.then_some(entry)
			.xok()
	}

	fn is_hidden(down: Option<&Takedowns>, entry: &RecordEntry) -> bool {
		down.is_some_and(|down| {
			down.hides(&entry.uri, Some(&entry.cid), Timestamp::now())
		})
	}

	/// The package this repo's [`HomeRecord`] names, `None` where it holds
	/// none: what `@handle` alone means.
	///
	/// ## Errors
	/// Errors when the repo does not read, or its home record is no
	/// [`Home`].
	pub async fn home_package(&self) -> Result<Option<PackageName>> {
		let Some(record) = self
			.get_record(
				&HomeRecord::COLLECTION,
				&Rkey::parse(HomeRecord::RKEY)?,
			)
			.await?
		else {
			return Ok(None);
		};
		HomeRecord::accept(EntityBodyRecord::try_from(record.value)?)?
			.body()
			.get::<Home>()?
			.package
			.xsome()
			.xok()
	}

	/// Create or replace `record` at its rkey, answering the version
	/// written. A body with no `$type` is written as `collection`; one naming
	/// another collection is refused ([`AtprotoValue::into_record`]).
	pub async fn put_record(
		&self,
		collection: &Nsid,
		record: Rkeyed<AtprotoValue>,
	) -> Result<StrongRef> {
		self.put_record_if(collection, record, Precondition::Any)
			.await
	}

	/// [`put_record`](Self::put_record) when `precondition` holds of the
	/// record at its rkey, checked and written as one step: atproto's
	/// `swapRecord`, [`Precondition::Absent`] a create and
	/// [`Precondition::Matches`] a swap. A [`RecordConflict`] when it does not
	/// hold.
	pub async fn put_record_if(
		&self,
		collection: &Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> Result<StrongRef> {
		let record = record.try_map(|body| body.into_record(collection))?;
		let size = Self::body_size(&record);
		if size > Self::MAX_BODY_SIZE {
			bevybail!(
				"writing {} takes a request of {size} bytes, over the {} a PDS \
				 takes",
				self.uri(collection, record.rkey()),
				Self::MAX_BODY_SIZE
			);
		}
		let written = self
			.provider
			.put_record(collection.clone(), record, precondition)
			.await?;
		self.forget_labels([collection]);
		written.xok()
	}

	/// Read the space's labels again after a write to `collections` holding
	/// them.
	fn forget_labels<'a>(
		&self,
		collections: impl IntoIterator<Item = &'a Nsid>,
	) {
		if collections
			.into_iter()
			.any(|collection| collection == &LabelRecord::COLLECTION)
		{
			self.space_labels.forget();
		}
	}

	/// Every folder record of the tree at `root`, where this repo's other end
	/// sends them together in one answer, else `None`: they are read by cid.
	/// None is checked here, a reader holding each against the cid naming
	/// it ([`FolderStore`]).
	pub(crate) async fn get_folder_tree(
		&self,
		root: &Cid,
	) -> Result<Option<Vec<AtprotoValue>>> {
		self.provider.get_folder_tree(root.clone()).await
	}

	/// Delete the record at `rkey`; one already gone is not an error.
	pub async fn delete_record(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result {
		self.delete_record_if(collection, rkey, Precondition::Any)
			.await
	}

	/// [`delete_record`](Self::delete_record) when `precondition` holds of
	/// the record at `rkey`, as [`put_record_if`](Self::put_record_if)
	/// writes one.
	pub async fn delete_record_if(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
		precondition: Precondition,
	) -> Result {
		self.provider
			.delete_record(collection.clone(), rkey.clone(), precondition)
			.await?;
		self.forget_labels([collection]);
		OK
	}

	/// Every record in `collection`, paginated to exhaustion, in rkey order,
	/// without what the space's authority took down of another member's repo
	/// ([`takedowns`](Self::takedowns)).
	pub async fn list_records(
		&self,
		collection: &Nsid,
	) -> Result<Vec<RecordEntry>> {
		let mut entries =
			self.provider.list_records(collection.clone()).await?;
		if !entries.is_empty()
			&& let Some(down) = self.hidden_here().await?
		{
			entries.retain(|entry| !Self::is_hidden(Some(&down), entry));
		}
		entries.xok()
	}

	/// Upload `bytes` as a blob, answering the reference a record embeds to
	/// retain it.
	pub async fn upload_blob(
		&self,
		bytes: impl Into<Bytes>,
		mime_type: MediaType,
	) -> Result<BlobRef> {
		let bytes = bytes.into();
		let blob = BlobRef::of(&bytes, mime_type);
		let name = Self::blob_name(&blob);
		self.upload(&name, BlobOrigin::Bytes(bytes), &blob).await
	}

	/// [`upload_blob`](Self::upload_blob) of the content of the file at
	/// `path`, which an error then names.
	pub async fn upload_file(
		&self,
		path: &FwdPath,
		bytes: impl Into<Bytes>,
		mime_type: MediaType,
	) -> Result<BlobRef> {
		let bytes = bytes.into();
		let blob = BlobRef::of(&bytes, mime_type);
		self.upload(path.as_str(), BlobOrigin::Bytes(bytes), &blob)
			.await
	}

	/// What an error calls a blob no file is known for.
	fn blob_name(blob: &BlobRef) -> String { format!("blob {}", blob.cid) }

	/// Upload the file `source` names as `blob`, the reference it hashes to
	/// ([`BlobSource::blob_ref`]), a part at a time: a file of any length
	/// costs a few parts.
	///
	/// ## Errors
	/// Errors when the file is no longer the one `blob` names, and before any
	/// of it is sent when it is larger than the server takes
	/// ([`check_blob_limit`](Self::check_blob_limit)).
	pub async fn upload_blob_from(
		&self,
		source: BlobSource,
		blob: &BlobRef,
	) -> Result<BlobRef> {
		let name = source.path().to_string();
		self.upload(&name, BlobOrigin::File(source), blob).await
	}

	/// Copy `blob` from the repo `from`, a part at a time and checked as it
	/// passes, unless this repo already holds it.
	///
	/// ## Errors
	/// Errors with a [`BlobMissing`] when `from` holds no such blob, and as
	/// [`upload_blob_from`](Self::upload_blob_from) does.
	pub async fn copy_blob(&self, from: &Pds, blob: &BlobRef) -> Result {
		if !self.has_blob(blob).await? {
			let name = Self::blob_name(blob);
			let copied =
				self.upload(&name, BlobOrigin::Repo(from.clone()), blob);
			if let Err(err) = copied.await {
				// one opened as a file its store has lost fails as it is read
				return match err.is::<BlobMissing>()
					|| from.has_blob(blob).await.unwrap_or(true)
				{
					true => Err(err),
					false => Err(BlobMissing {
						repo: from.describe(),
						cid: blob.cid.clone(),
					}
					.into()),
				};
			}
		}
		OK
	}

	/// Upload `blob` from `origin`, `name` what an error calls it.
	async fn upload(
		&self,
		name: &str,
		origin: BlobOrigin,
		blob: &BlobRef,
	) -> Result<BlobRef> {
		self.check_blob_limit(&[(name.into(), blob.clone())])
			.await?;
		self.provider.upload_blob(origin, blob.clone()).await
	}

	/// Refuse `blobs`, each beside the name an error calls it, where the
	/// server takes none so large: asked of a whole package before any of it
	/// is sent, so a file too large leaves nothing half published. One the
	/// repo already holds passes, and so does every blob where the server
	/// states no limit, whose own refusal is then the answer.
	///
	/// ## Errors
	/// Errors naming each blob over the limit, its size, the server and the
	/// limit.
	pub async fn check_blob_limit(
		&self,
		blobs: &[(SmolStr, BlobRef)],
	) -> Result {
		let Some(limit) = self.provider.blob_limit().await? else {
			return OK;
		};
		let mut over = Vec::new();
		for (name, blob) in blobs {
			if blob.size > limit && !self.has_blob(blob).await? {
				over.push(format!("`{name}` is {} bytes", blob.size));
			}
		}
		if !over.is_empty() {
			bevybail!(
				"{} takes a blob of up to {limit} bytes, and {}",
				self.describe(),
				over.join(", ")
			);
		}
		OK
	}

	/// Whether this repo holds `blob`, asked without reading it. A blob under
	/// its cid of another length is not held, being a damaged one.
	pub async fn has_blob(&self, blob: &BlobRef) -> Result<bool> {
		self.provider.has_blob(blob.clone()).await
	}

	/// The blob `cid` opened to be read, `None` when this repo holds none:
	/// checked as it passes, so reading it to its end is an error where it is
	/// not the content `cid` names.
	pub async fn open_blob(&self, cid: &Cid) -> Result<Option<BlobContent>> {
		self.provider
			.open_blob(cid.clone())
			.await?
			.map(|content| content.checked(&self.describe(), cid))
			.transpose()
	}

	/// Write the blob `cid` at `path` in `store`, answering whether this repo
	/// holds it: a part at a time, and shown there only once it is whole and
	/// checked.
	pub async fn fetch_blob(
		&self,
		cid: &Cid,
		store: &BlobStore,
		path: &FwdPath,
	) -> Result<bool> {
		match self.open_blob(cid).await? {
			Some(content) => {
				let file = match &content {
					BlobContent::File(file) => Some(file.clone()),
					BlobContent::Body(_) => None,
				};
				let Err(err) = content.write(store, path).await else {
					return Ok(true);
				};
				// the repo's own store may have lost it
				match file {
					Some(file)
						if matches!(
							file.store().size(file.path()).await,
							Ok(None)
						) =>
					{
						Ok(false)
					}
					_ => Err(err),
				}
			}
			None => Ok(false),
		}
	}

	/// The bytes of the blob `cid`, `None` when this repo holds none, verified
	/// against `cid` before they are answered: bytes hashing to another cid
	/// are an error naming both. The whole blob is held:
	/// [`fetch_blob`](Self::fetch_blob) writes one of any length to a store.
	pub async fn get_blob(&self, cid: &Cid) -> Result<Option<Bytes>> {
		let Some(bytes) = self.provider.get_blob(cid.clone()).await? else {
			return Ok(None);
		};
		BlobContent::Body(bytes.into())
			.checked(&self.describe(), cid)?
			.into_bytes()
			.await?
			.xsome()
			.xok()
	}

	/// The cid of every blob this repo holds, in cid order.
	pub async fn list_blobs(&self) -> Result<Vec<Cid>> {
		self.provider.list_blobs().await
	}

	/// Whether this repo and `other` keep their blobs in one pool, so a blob
	/// either holds is already the other's to reference: every repo of an
	/// account on one PDS, never two emulated roots.
	pub fn shares_blobs_with(&self, other: &Pds) -> bool {
		match (self.provider.blob_pool(), other.provider.blob_pool()) {
			(Some(this), Some(other)) => this == other,
			_ => false,
		}
	}

	/// Apply `writes` in one step, all or none, answering each write's
	/// version (`None` for a delete). A create over a record, an update of
	/// none, or more than one request carries
	/// ([`MAX_WRITES`](Self::MAX_WRITES), [`MAX_BODY_SIZE`](Self::MAX_BODY_SIZE))
	/// refuses the whole batch: cut it with [`RecordWrite::batches`].
	pub async fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> Result<Vec<Option<StrongRef>>> {
		if writes.len() > Self::MAX_WRITES {
			bevybail!(
				"{} takes at most {} writes in a batch, given {}",
				self.describe(),
				Self::MAX_WRITES,
				writes.len()
			);
		}
		let writes = writes
			.into_iter()
			.map(|write| match write {
				RecordWrite::Create { collection, record } => {
					RecordWrite::Create {
						record: record
							.try_map(|body| body.into_record(&collection))?,
						collection,
					}
					.xok()
				}
				RecordWrite::Update { collection, record } => {
					RecordWrite::Update {
						record: record
							.try_map(|body| body.into_record(&collection))?,
						collection,
					}
					.xok()
				}
				delete => delete.xok(),
			})
			.collect::<Result<Vec<_>>>()?;
		let size = writes.iter().map(RecordWrite::body_size).sum::<usize>();
		if size > Self::MAX_BODY_SIZE {
			bevybail!(
				"a batch of {} writes to {} takes a request of {size} bytes, \
				 over the {} a PDS takes",
				writes.len(),
				self.describe(),
				Self::MAX_BODY_SIZE
			);
		}
		let collections = writes
			.iter()
			.map(|write| write.collection().clone())
			.collect::<Vec<_>>();
		let written = self.provider.apply_writes(writes).await?;
		self.forget_labels(&collections);
		written.xok()
	}

	/// Write each of `records`, all named by their content, that is not
	/// already in `collection`, answering those that were.
	///
	/// Nearly always every one is new, so a batch is written before asking,
	/// and only one refused writes each alone to learn which is there.
	pub async fn create_records(
		&self,
		collection: &Nsid,
		records: Vec<Rkeyed<AtprotoValue>>,
	) -> Result<Vec<Rkeyed<AtprotoValue>>> {
		/// How many records are written at once where each is written alone.
		const IN_FLIGHT: usize = 32;
		let mut found = Vec::new();
		for batch in RecordWrite::batches(records.into_iter().map(|record| {
			RecordWrite::Create {
				collection: collection.clone(),
				record,
			}
		})) {
			if self.apply_writes(batch.clone()).await.is_ok() {
				continue;
			}
			let written = async_ext::try_join_all_bounded(
				IN_FLIGHT,
				batch.into_iter().filter_map(RecordWrite::into_record).map(
					|record| async move {
						let put = self
							.put_record_if(
								collection,
								record.clone(),
								Precondition::Absent,
							)
							.await;
						match put {
							Ok(_) => Ok(None),
							Err(err) if RecordConflict::of(&err).is_some() => {
								Ok(Some(record))
							}
							Err(err) => Err(err),
						}
					},
				),
			)
			.await?;
			found.extend(written.into_iter().flatten());
		}
		found.xok()
	}

	/// Delete every record of this repo at a new revision: a space repo is
	/// never deleted, only emptied. The public repo refuses.
	pub async fn clear_records(&self) -> Result {
		self.space_of("clear its records")?;
		self.provider.clear_records().await
	}

	/// Whether `err` is the account's server saying it keeps no spaces at
	/// all, rather than refusing this one.
	pub fn is_spaceless(err: &BevyError) -> bool {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				XrpcError::is_lacking(err)
			} else {
				let _ = err;
				false
			}
		}
	}

	/// The policy of the space this handle is scoped within, `None` when
	/// the space does not exist. The public repo refuses.
	pub async fn get_space(&self) -> Result<Option<SpacePolicy>> {
		self.space_of("read its space")?;
		self.provider.get_space().await
	}

	/// Create the space this handle is scoped within, under the
	/// [personalspace](SpacePolicy::personal) policy, answering whether it
	/// was created: one that exists is present, never refused, so every
	/// writer calls this before its first write. The authority's own space
	/// must exist before it writes there.
	pub async fn create_space(&self) -> Result<bool> {
		self.create_space_under(SpacePolicy::personal()).await
	}

	/// [`create_space`](Self::create_space) under `policy`, which a space
	/// that exists keeps its own over.
	pub async fn create_space_under(
		&self,
		policy: SpacePolicy,
	) -> Result<bool> {
		let space = self.space_of("create a space")?;
		if space.authority != *self.did() {
			bevybail!(
				"{} cannot create `{space}`: only its authority creates a space",
				self.describe()
			);
		}
		self.provider.create_space(policy).await
	}

	/// Create the package space this handle is scoped within, or that of its
	/// backups, where its account has none, answering whether it was created:
	/// under [`GroupPolicy::package`] where the account is a group, so its
	/// admins do everything and its members read, under
	/// [`GroupPolicy::backup`] for a group's backups, its admins' alone, and a
	/// person's own otherwise. One that exists keeps its policy and asks no
	/// permission to make it.
	///
	/// ## Errors
	/// Errors where another account is its authority, and where a group's
	/// session may not create one, naming the permission.
	pub async fn create_package_space(&self) -> Result<bool> {
		if self.get_space().await?.is_some() {
			return Ok(false);
		}
		self.create_space_under(self.new_package_policy().await?)
			.await
	}

	/// The policy the package space this handle is scoped within, or that of
	/// its backups, is made under.
	pub(super) async fn new_package_policy(&self) -> Result<SpacePolicy> {
		let space = self.space_of("make its policy")?;
		match (self.is_group().await?, space.r#type == SpaceRef::BACKUP) {
			(true, true) => SpacePolicy::of_group(&GroupPolicy::backup()),
			(true, false) => SpacePolicy::of_group(&GroupPolicy::package()),
			(false, _) => SpacePolicy::personal(),
		}
		.xok()
	}

	/// Create the account's home ([`SpaceRef::home`]) where it has none,
	/// answering whether it keeps one. A group keeps none: it is several
	/// people's to act as, so what one of them set or allowed is not the
	/// others'.
	///
	/// ## Errors
	/// Errors where the session may not create it.
	pub async fn create_home_space(&self) -> Result<bool> {
		let home = self.space(SpaceRef::home(self.did().clone()))?;
		if home.get_space().await?.is_some() {
			return Ok(true);
		}
		if self.is_group().await? {
			return Ok(false);
		}
		home.create_space().await?;
		Ok(true)
	}

	/// Whether `err` is a server refusing its caller a call it understood: the
	/// session was never granted it, or the account may not make it whoever
	/// signs it in.
	pub fn is_unallowed(err: &BevyError) -> bool {
		#[cfg(feature = "atproto")]
		if err
			.downcast_ref::<XrpcError>()
			.is_some_and(XrpcError::is_forbidden)
		{
			return true;
		}
		Self::is_ungranted(err)
			|| err
				.downcast_ref::<PdsRefusal>()
				.is_some_and(|refusal| refusal.status == StatusCode::FORBIDDEN)
	}

	/// Whether `err` is a server refusing a call its caller's session was never
	/// granted, which signing in again may grant.
	#[cfg_attr(not(feature = "atproto"), allow(unused_variables))]
	pub fn is_ungranted(err: &BevyError) -> bool {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				XrpcError::is_ungranted(err)
			} else {
				false
			}
		}
	}

	/// Whether this handle's account is a group: it keeps a members space.
	pub async fn is_group(&self) -> Result<bool> {
		self.group_members(self.did())?
			.get_space()
			.await?
			.is_some()
			.xok()
	}

	/// Replace the policy of the space this handle is scoped within,
	/// migrating it when the policy's type changes.
	pub async fn update_space(&self, policy: SpacePolicy) -> Result {
		self.space_of("update its space")?;
		self.provider.update_space(policy).await
	}

	/// Delete the space this handle is scoped within, every repo in it
	/// with it; its writes are refused after.
	pub async fn delete_space(&self) -> Result {
		self.space_of("delete its space")?;
		self.provider.delete_space().await
	}

	/// The spaces of `type` this account is the authority of, in uri order.
	pub async fn list_spaces(&self, r#type: &Nsid) -> Result<Vec<SpaceRef>> {
		self.provider.list_spaces(r#type.clone()).await
	}

	/// The spaces of `type` of other accounts this one has written in, in
	/// uri order: the groups a person confirmed they are in, by
	/// [`SpaceRef::MEMBERS`].
	pub async fn written_spaces(&self, r#type: &Nsid) -> Result<Vec<SpaceRef>> {
		self.provider.written_spaces(r#type.clone()).await
	}

	/// This space repo's latest commit, `None` for a repo never written
	/// (an empty repo and an absent one are the same thing). The public
	/// repo refuses: its commit is a signed tree, which beet does not build.
	pub async fn latest_commit(&self) -> Result<Option<SpaceCommit>> {
		self.space_of("answer a space commit")?;
		self.provider.latest_commit().await
	}

	/// This space repo's operation log after `since` (all of it when
	/// `None`), oldest first, with the commit it reached. A host may compact
	/// its log, so a syncer trusts the copy the ops build only when its set
	/// hash digests to the commit ([`SpaceSyncer`]). Refused for a repo
	/// never written, and by the public repo.
	pub async fn list_repo_ops(&self, since: Option<Tid>) -> Result<RepoOps> {
		self.space_of("answer an operation log")?;
		self.provider.list_repo_ops(since).await
	}

	/// This space repo whole, its commit and every record in path order,
	/// verified: the records digest to the commit, and over the wire the
	/// commit is the one its MAC covers. `None` for a repo never written;
	/// the public repo refuses.
	pub async fn get_repo(
		&self,
	) -> Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>> {
		self.space_of("answer a space archive")?;
		self.provider.get_repo().await
	}

	/// Every record of this space repo across its collections, its address
	/// and cid alone, in path order: what a syncer compares a copy against
	/// to heal it (`listRecords` with no collection and no values). The
	/// public repo refuses.
	pub async fn list_refs(&self) -> Result<Vec<StrongRef>> {
		self.space_of("list a space repo's records")?;
		self.provider.list_refs().await
	}

	/// List `members` in the memberspace this handle is scoped within, each
	/// replacing an earlier listing of the same account. Only its authority
	/// lists members, and a space of another policy refuses
	/// (`PolicyMismatch`): migrate it first ([`update_space`](Self::update_space)
	/// with [`SpacePolicy::member`]).
	pub async fn put_members(&self, members: Vec<SpaceMember>) -> Result {
		self.space_of("list its members")?;
		self.provider.put_members(members).await
	}

	/// Remove `members` from the memberspace this handle is scoped within,
	/// so their writes there are refused after. Their repos stay where they
	/// are, a removal deciding only who the space takes writes from.
	pub async fn remove_members(&self, members: Vec<Did>) -> Result {
		self.space_of("remove its members")?;
		self.provider.remove_members(members).await
	}

	/// Drop `repo` from the writer set of the space this handle is scoped
	/// within, so what it wrote there is no longer read, until it writes
	/// again. Only the space's authority drops a writer.
	pub async fn remove_writer(&self, repo: &Did) -> Result {
		self.space_of("drop a writer")?;
		self.provider.remove_writer(repo.clone()).await
	}

	/// The members the memberspace this handle is scoped within lists, by
	/// did, its authority not among them.
	pub async fn list_members(&self) -> Result<Vec<SpaceMember>> {
		self.space_of("list its members")?;
		self.provider.list_members().await
	}

	/// What `did` is in the space this handle is scoped within, as the
	/// space's policy has it: its authority alone in a personal space, who
	/// is listed in a memberspace, and in a group's the roles its
	/// [`MembershipRecord`] holds and what they are granted there. The one
	/// answer to who is a member, over every provider.
	///
	/// ## Errors
	/// Errors where the space does not exist, and where this handle's
	/// account may not read who is in it.
	pub async fn member_access(&self, did: &Did) -> Result<MemberAccess> {
		let policy = self.space_policy().await?.ok_or_else(|| {
			bevyhow!(
				"SpaceNotFound: {} has no space to be a member of",
				self.describe()
			)
		})?;
		self.member_access_under(&policy, did).await
	}

	/// [`member_access`](Self::member_access) by a `policy` of the space
	/// already read.
	pub(crate) async fn member_access_under(
		&self,
		policy: &SpacePolicy,
		did: &Did,
	) -> Result<MemberAccess> {
		let space = self.space_of("answer who is in it")?.clone();
		let of_authority = did == &space.authority;
		let Some(group) = policy.group()? else {
			return match policy.r#type()? == SpacePolicy::MEMBER {
				_ if of_authority => MemberAccess::authority(did.clone()),
				true => self
					.list_members()
					.await?
					.into_iter()
					.find(|member| &member.did == did)
					.map_or_else(
						|| MemberAccess {
							write: policy.public_write(),
							..MemberAccess::none(did.clone())
						},
						|member| {
							MemberAccess::listed(
								member.did,
								member.read,
								member.write,
							)
						},
					),
				false => MemberAccess::none(did.clone()),
			}
			.xok();
		};
		let members = self.group_members(&space.authority)?;
		if of_authority {
			return MemberAccess {
				roles: members.group_roles().await?,
				..MemberAccess::authority(did.clone())
			}
			.xok();
		}
		// a did no record is keyed by has no membership
		let roles = match MembershipRecord::rkey_of(did) {
			Ok(rkey) => members
				.get::<MembershipRecord>(&rkey)
				.await?
				.map(|membership| membership.value.roles)
				.unwrap_or_default(),
			Err(_) => Vec::new(),
		};
		MemberAccess::of_roles(did.clone(), roles, &group).xok()
	}

	/// The roles who is in the space this handle is scoped within may hold,
	/// `None` where its authority has no such space: a group's own, and on a
	/// person's account `admin`, the account itself, and `member`.
	///
	/// ## Errors
	/// Errors where this handle's account may not read them.
	pub async fn space_roles(&self) -> Result<Option<Vec<RoleId>>> {
		let Some(policy) = self.space_policy().await? else {
			return Ok(None);
		};
		match policy.group()? {
			Some(_) => {
				let space = self.space_of("list its roles")?;
				self.group_members(&space.authority)?.group_roles().await?
			}
			None => vec![RoleId::ADMIN, RoleId::MEMBER],
		}
		.xsome()
		.xok()
	}

	/// The id of each role of the group whose [`group_members`](Self::group_members)
	/// this is.
	async fn group_roles(&self) -> Result<Vec<RoleId>> {
		self.list::<RoleRecord>()
			.await?
			.iter()
			.map(|role| RoleId::parse(role.rkey().as_str()))
			.collect()
	}

	/// The repo the group `group` keeps its members and roles in.
	pub fn group_members(&self, group: &Did) -> Result<Self> {
		self.scoped(RepoScope::space(
			SpaceRef::members(group.clone()),
			group.clone(),
		))
	}

	/// The policy of the space this handle is scoped within, `None` where
	/// its authority has no such space: asked of its host by its authority,
	/// and by another reader read where the host publishes it.
	///
	/// ## Errors
	/// Errors where the reader is let in to neither.
	pub async fn space_policy(&self) -> Result<Option<SpacePolicy>> {
		let space = self.space_of("read its policy")?;
		if &space.authority == self.did() {
			return self.get_space().await;
		}
		self.scoped(RepoScope::space(space.clone(), space.authority.clone()))?
			.get::<SpacePolicyRecord>(&Rkey::SELF)
			.await?
			.map(|record| Some(record.value.policy))
			.ok_or_else(|| {
				bevyhow!(
					"`{space}` publishes no policy, so who is in it is its \
					 authority's alone to read, not {}'s",
					self.did()
				)
			})
	}

	/// The writer set of the space this handle is scoped within, as its
	/// host tracks it: each repo's latest revision and digest, and the space
	/// revision that recorded it. The public repo refuses.
	pub async fn list_writers(&self) -> Result<Vec<WriterState>> {
		self.space_of("list a space's writers")?;
		self.provider.list_writers().await
	}

	/// Ask the space's host to notify `registration`'s endpoint of every
	/// write in the space this handle is scoped within, for as long as this
	/// handle keeps its credential. Only a host over the network notifies:
	/// a local repo refuses.
	pub async fn register_sync(
		&self,
		registration: SyncRegistration,
	) -> Result {
		self.space_of("register for a space's notifications")?;
		self.provider.register_sync(registration).await
	}

	/// The names of the account's packages, each a space of
	/// [`SpaceRef::PACKAGE`]: the account's package list.
	pub async fn packages(&self) -> Result<Vec<Rkey>> {
		self.list_spaces(&SpaceRef::PACKAGE)
			.await?
			.into_iter()
			.map(|space| space.key)
			.collect::<Vec<_>>()
			.xok()
	}

	/// The space this handle is scoped within, else an error saying it
	/// cannot `act` on the public repo.
	pub(crate) fn space_of(&self, act: &str) -> Result<&SpaceRef> {
		self.scope().space_ref().ok_or_else(|| {
			bevyhow!(
				"{} cannot {act}: it is scoped to the public repo, not a space",
				self.describe()
			)
		})
	}

	/// The `T` at `rkey`, `None` when there is none.
	pub async fn get<T: AtprotoRecord>(
		&self,
		rkey: &Rkey,
	) -> Result<Option<RecordEntry<T>>> {
		self.get_record(&T::COLLECTION, rkey)
			.await?
			.map(RecordEntry::into_typed)
			.transpose()
	}

	/// Write `record` at its rkey.
	pub async fn put<T: AtprotoRecord>(
		&self,
		record: &Rkeyed<T>,
	) -> Result<StrongRef> {
		self.put_if(record, Precondition::Any).await
	}

	/// Write `record` at its rkey when `precondition` holds, see
	/// [`put_record_if`](Self::put_record_if).
	pub async fn put_if<T: AtprotoRecord>(
		&self,
		record: &Rkeyed<T>,
		precondition: Precondition,
	) -> Result<StrongRef> {
		self.put_record_if(
			&T::COLLECTION,
			record.as_ref().try_map(AtprotoValue::from_serde)?,
			precondition,
		)
		.await
	}

	/// Every `T` in its collection, with its address and cid, in rkey order:
	/// the listing an index is rebuilt from. A record of the collection that
	/// does not read as a `T` is an error naming it.
	pub async fn list<T: AtprotoRecord>(&self) -> Result<Vec<RecordEntry<T>>> {
		self.list_records(&T::COLLECTION)
			.await?
			.into_iter()
			.map(RecordEntry::into_typed)
			.collect()
	}
}

/// An account's repo backend, see [`Pds`].
///
/// No `create_record`: the client mints every rkey, so a record never exists
/// without one and nothing waits on the PDS to mint, and a create is the one
/// write under [`Precondition::Absent`]. A public read needs no credential; a
/// space read, and any write, a provider cannot authorize is an error naming
/// what is missing. A write to the authority's own space before
/// [`create_space`](Self::create_space) is refused, as the PDS refuses it.
pub trait PdsProvider: 'static + Send + Sync {
	/// A boxed clone, so a default method can own the provider across an
	/// await.
	fn box_clone(&self) -> Box<dyn PdsProvider>;

	/// Stable provider discriminator, ie `emulator`, `xrpc`.
	fn id(&self) -> &'static str;

	/// Where the repo lives, for a log: the id and the did by default.
	fn describe(&self) -> String { format!("{} {}", self.id(), self.did()) }

	/// The account whose repo this is.
	fn did(&self) -> &Did;

	/// Whether a write here reaches no repo, see [`DryRunPds`].
	fn is_dry_run(&self) -> bool { false }

	/// See [`Pds::did_change`]; a repo in no store hears nothing.
	fn did_change(&self, event: &BlobEvent) -> bool {
		let _ = event;
		false
	}

	/// See [`Pds::hold`]; a repo other processes share no directory of holds
	/// nothing.
	fn hold(&self) -> SendBoxedFuture<Result<Option<PdsWriter>>> {
		Box::pin(async { Ok(None) })
	}

	/// See [`Pds::shared`]; a repo no process shares the directory of is used
	/// as it is.
	fn shared(&self) -> SendBoxedFuture<Result<Box<dyn PdsProvider>>> {
		let this = self.box_clone();
		Box::pin(async move { Ok(this) })
	}

	/// See [`Pds::alone`]; a repo other processes share no directory of is
	/// read by none.
	fn alone(&self) -> Result<Option<PdsAlone>> {
		PdsAlone::default().xsome().xok()
	}

	/// See [`Pds::scope`].
	fn scope(&self) -> &RepoScope;

	/// See [`Pds::proxies`].
	fn proxies(&self, _aud: &str) -> bool { false }

	/// See [`Pds::proxies_call`].
	fn proxies_call(&self, aud: &str, _method: &str) -> bool {
		self.proxies(aud)
	}

	/// See [`Pds::is_session`].
	fn is_session(&self) -> bool { false }

	/// See [`Pds::assert_service`]; a repo reaching no network finds each.
	fn assert_service(&self, _aud: SmolStr) -> SendBoxedFuture<Result> {
		Box::pin(async { OK })
	}

	/// See [`Pds::keeps_spaces`].
	fn keeps_spaces(&self) -> bool { true }

	/// See [`Pds::proxy`]; only an account's PDS proxies a call.
	fn proxy(
		&self,
		aud: SmolStr,
		request: Request,
	) -> SendBoxedFuture<Result<Response>> {
		let _ = (aud, request);
		let refusal = bevyhow!(
			"{} proxies no call: only an account's PDS signs one for a service",
			self.describe()
		);
		Box::pin(async move { Err(refusal) })
	}

	/// See [`Pds::xrpc`]; only an account's PDS takes one.
	fn xrpc(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		let _ = request;
		let refusal = bevyhow!(
			"{} takes no xrpc call: it is no account's PDS",
			self.describe()
		);
		Box::pin(async move { Err(refusal) })
	}

	/// See [`Pds::scoped`].
	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>>;

	/// See [`Pds::get_record`].
	fn get_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result<Option<RecordEntry>>>;

	/// See `Pds::get_folder_tree`; a repo reading each record by name answers
	/// `None`, the default.
	fn get_folder_tree(
		&self,
		root: Cid,
	) -> SendBoxedFuture<Result<Option<Vec<AtprotoValue>>>> {
		let _ = root;
		Box::pin(async { Ok(None) })
	}

	/// See [`Pds::put_record_if`]; `record` already carries its `$type`.
	/// A failed `precondition` is a [`RecordConflict`].
	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>>;

	/// See [`Pds::delete_record_if`]. A failed `precondition` is a
	/// [`RecordConflict`].
	fn delete_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result>;

	/// See [`Pds::list_records`].
	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>>;

	/// Upload the blob `origin` names, `blob` the reference it should come to
	/// ([`Pds::upload_blob_from`]): read a part at a time, opened again for
	/// each attempt, and never kept where it hashes to another cid.
	fn upload_blob(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> SendBoxedFuture<Result<BlobRef>>;

	/// The blob `cid` opened to be read, `None` where the repo holds none.
	/// Unchecked: [`Pds::open_blob`] and [`Pds::get_blob`] verify it.
	fn open_blob(
		&self,
		cid: Cid,
	) -> SendBoxedFuture<Result<Option<BlobContent>>>;

	/// The blob `cid` held whole, `None` where the repo holds none, unchecked
	/// as [`open_blob`](Self::open_blob) is. The default reads what that
	/// opens; a repo that must ask a store for a blob's size to open it
	/// overrides this, a whole read needing none.
	fn get_blob(&self, cid: Cid) -> SendBoxedFuture<Result<Option<Bytes>>> {
		let content = self.open_blob(cid);
		Box::pin(async move {
			let Some(content) = content.await? else {
				return Ok(None);
			};
			match content.into_bytes().await {
				Ok(bytes) => bytes.xsome().xok(),
				// a file the repo's own store has lost
				Err(err) if BlobStore::is_not_found(&err) => Ok(None),
				Err(err) => Err(err),
			}
		})
	}

	/// See [`Pds::has_blob`].
	fn has_blob(&self, blob: BlobRef) -> SendBoxedFuture<Result<bool>>;

	/// The largest blob the repo's server takes, in bytes, `None` where it
	/// states none, see [`Pds::check_blob_limit`].
	fn blob_limit(&self) -> SendBoxedFuture<Result<Option<u64>>>;

	/// See [`Pds::list_blobs`].
	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>>;

	/// The pool this repo's blobs live in, `None` when no other repo shares
	/// it, see [`Pds::shares_blobs_with`].
	fn blob_pool(&self) -> Option<SmolStr> { None }

	/// See [`Pds::apply_writes`]; each record already carries its `$type`
	/// and the batch is within [`Pds::MAX_WRITES`].
	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>>;

	/// See [`Pds::clear_records`], called on a space scope alone.
	fn clear_records(&self) -> SendBoxedFuture<Result>;

	/// See [`Pds::get_space`], called on a space scope alone.
	fn get_space(&self) -> SendBoxedFuture<Result<Option<SpacePolicy>>>;

	/// See [`Pds::create_space`], called on a space scope of the account's
	/// own authority alone.
	fn create_space(
		&self,
		policy: SpacePolicy,
	) -> SendBoxedFuture<Result<bool>>;

	/// See [`Pds::update_space`], called on a space scope alone.
	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result>;

	/// See [`Pds::delete_space`], called on a space scope alone.
	fn delete_space(&self) -> SendBoxedFuture<Result>;

	/// See [`Pds::list_spaces`].
	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>>;

	/// See [`Pds::written_spaces`].
	fn written_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>>;

	/// See [`Pds::latest_commit`], called on a space scope alone.
	fn latest_commit(&self) -> SendBoxedFuture<Result<Option<SpaceCommit>>>;

	/// See [`Pds::list_repo_ops`], called on a space scope alone.
	fn list_repo_ops(
		&self,
		since: Option<Tid>,
	) -> SendBoxedFuture<Result<RepoOps>>;

	/// See [`Pds::get_repo`], called on a space scope alone, its answer
	/// already verified.
	fn get_repo(
		&self,
	) -> SendBoxedFuture<Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>>>;

	/// See [`Pds::list_refs`], called on a space scope alone.
	fn list_refs(&self) -> SendBoxedFuture<Result<Vec<StrongRef>>>;

	/// See [`Pds::list_writers`], called on a space scope alone.
	fn list_writers(&self) -> SendBoxedFuture<Result<Vec<WriterState>>>;

	/// See [`Pds::put_members`], called on a space scope alone; a provider
	/// keeping no member list refuses, the default.
	fn put_members(
		&self,
		members: Vec<SpaceMember>,
	) -> SendBoxedFuture<Result> {
		let describe = self.describe();
		let _ = members;
		Box::pin(async move { bevybail!("{describe} keeps no member list") })
	}

	/// See [`Pds::remove_members`], called on a space scope alone; a provider
	/// keeping no member list refuses, the default.
	fn remove_members(&self, members: Vec<Did>) -> SendBoxedFuture<Result> {
		let describe = self.describe();
		let _ = members;
		Box::pin(async move { bevybail!("{describe} keeps no member list") })
	}

	/// See [`Pds::remove_writer`], called on a space scope alone; a provider
	/// keeping no writer set of its own refuses, the default.
	fn remove_writer(&self, repo: Did) -> SendBoxedFuture<Result> {
		let describe = self.describe();
		let _ = repo;
		Box::pin(async move { bevybail!("{describe} drops no writer") })
	}

	/// See [`Pds::list_members`], called on a space scope alone; a provider
	/// keeping no member list refuses, the default.
	fn list_members(&self) -> SendBoxedFuture<Result<Vec<SpaceMember>>> {
		let describe = self.describe();
		Box::pin(async move { bevybail!("{describe} keeps no member list") })
	}

	/// See [`Pds::register_sync`], called on a space scope alone; a
	/// provider that notifies nobody refuses, the default.
	fn register_sync(
		&self,
		registration: SyncRegistration,
	) -> SendBoxedFuture<Result> {
		let describe = self.describe();
		let _ = registration;
		Box::pin(async move {
			bevybail!("{describe} notifies nobody of a space's writes")
		})
	}
}

/// A write whose [`Precondition`] did not hold of the record at its rkey:
/// the error a create against an existing record, or a swap against a moved
/// one, is. Recover it from a [`BevyError`] with [`RecordConflict::of`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("conflict at {uri}: expected {expected}, found {}", Precondition::describe_found(found.as_ref()))]
pub struct RecordConflict {
	/// The record written.
	pub uri: AtUri,
	/// What the write required.
	pub expected: Precondition,
	/// The cid there instead, `None` for no record.
	pub found: Option<Cid>,
}

impl RecordConflict {
	/// `precondition` checked against `found`, the cid of the record at
	/// `uri`, else the conflict naming what was found.
	pub fn check(
		precondition: &Precondition,
		uri: &AtUri,
		found: Option<&Cid>,
	) -> Result {
		match precondition.holds(found) {
			true => Ok(()),
			false => Err(Self {
				uri: uri.clone(),
				expected: precondition.clone(),
				found: found.cloned(),
			}
			.into()),
		}
	}

	/// The conflict `err` carries, if it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

/// A record naming a blob its repo does not hold: never uploaded, or retired
/// since by another writer dropping its last reference, so the writer uploads
/// it again. Recover it from a [`BevyError`] with [`RecordBlobMissing::of`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error(
	"{uri} references blob {blob}, which this repo does not hold: it was never uploaded, or was retired since"
)]
pub struct RecordBlobMissing {
	/// The record written.
	pub uri: AtUri,
	/// The blob it names.
	pub blob: Cid,
}

impl RecordBlobMissing {
	/// The missing blob `err` carries, if it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

/// One record as a package stores it: its address, its cid and its body, the
/// `getRecord` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordEntry<T = AtprotoValue> {
	/// The record's address.
	pub uri: AtUri,
	/// Its content id at this version.
	pub cid: Cid,
	/// Its body.
	pub value: T,
}

impl<T> RecordEntry<T> {
	/// The strong reference to this version.
	pub fn strong_ref(&self) -> StrongRef {
		StrongRef::new(self.uri.clone(), self.cid.clone())
	}

	/// The record's key.
	pub fn rkey(&self) -> &Rkey { self.uri.rkey() }

	/// The body paired with its key, ready to write back.
	pub fn into_rkeyed(self) -> Rkeyed<T> {
		Rkeyed::new(self.uri.rkey().clone(), self.value)
	}
}

impl RecordEntry {
	/// The body read as a `T`, an error naming the record when it is not one.
	pub fn into_typed<T: DeserializeOwned>(self) -> Result<RecordEntry<T>> {
		let uri = self.uri;
		RecordEntry {
			value: self.value.into_serde::<T>().map_err(|err| {
				bevyhow!(
					"{uri} does not read as a `{}`: {err}",
					TypeName::of::<T>()
				)
			})?,
			uri,
			cid: self.cid,
		}
		.xok()
	}
}
