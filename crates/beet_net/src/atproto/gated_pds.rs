//! A repo whose writes to one collection wait at a gate, so a test holds a
//! writer between its read and its write while another lands.
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use bytes::Bytes;

/// A [`PdsProvider`] over another repo that holds every write to one
/// collection at a [`WriteGate`] until the gate opens, everything else
/// passing straight through. A race between two writers of one record is
/// then reproduced, never hoped for: the gated writer reads, reaches the
/// gate, another lands, and the gate opens on a write whose precondition
/// no longer holds. [`Pds::gated`] makes one, every scope of it sharing the
/// gate.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp();
/// let collection = nsid!("com.example.note");
/// let (gated, gate) = pds.gated(collection.clone());
/// let rkey = Rkey::parse("first").unwrap();
/// let write = gated.put_record_if(
/// 	&collection,
/// 	Rkeyed::new(rkey.clone(), value!({ "text": "late" }).try_into()?),
/// 	Precondition::Absent,
/// );
/// let other = async {
/// 	gate.arrived().await;
/// 	pds.put_record(&collection, Rkeyed::new(rkey.clone(), value!({ "text": "first" }).try_into()?))
/// 		.await?;
/// 	gate.open();
/// 	Ok::<_, BevyError>(())
/// };
/// let (write, other) = beet_core::exports::futures_lite::future::zip(write, other).await;
/// other?;
/// RecordConflict::of(&write.unwrap_err()).xpect_some();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct GatedPds {
	/// The repo beneath, written once the gate opens.
	repo: Pds,
	/// The collection whose writes wait.
	collection: Nsid,
	/// Where they wait.
	gate: WriteGate,
}

/// Where a [`GatedPds`]'s writes wait: each announces it has
/// [`arrived`](Self::arrived), then waits until the gate
/// [opens](Self::open), which it does once and for good, so a writer's
/// retry passes straight through. Cloning shares the gate.
#[derive(Debug, Clone)]
pub struct WriteGate {
	/// One message per write reaching the gate.
	arrivals: (async_channel::Sender<()>, async_channel::Receiver<()>),
	/// Closed to open the gate, never sent on.
	opened: (async_channel::Sender<()>, async_channel::Receiver<()>),
}

impl WriteGate {
	/// A closed gate.
	fn new() -> Self {
		Self {
			arrivals: async_channel::unbounded(),
			opened: async_channel::bounded(1),
		}
	}

	/// Wait until a write reaches the gate, one per call.
	pub async fn arrived(&self) {
		// the gate holds a sender, so the channel never closes
		self.arrivals.1.recv().await.ok();
	}

	/// Open the gate, letting every waiting and later write through.
	pub fn open(&self) { self.opened.0.close(); }

	/// Announce a write and wait for the gate to open, at once where it is.
	async fn pass(&self) {
		if self.opened.1.is_closed() {
			return;
		}
		self.arrivals.0.send(()).await.ok();
		// nothing is ever sent, so this returns as the gate opens
		self.opened.1.recv().await.ok();
	}
}

impl Pds {
	/// A [`GatedPds`] over this repo holding every write to `collection`,
	/// and the gate it holds them at.
	pub fn gated(&self, collection: Nsid) -> (Self, WriteGate) {
		let gate = WriteGate::new();
		let gated = Self::new(GatedPds {
			repo: self.clone(),
			collection,
			gate: gate.clone(),
		});
		(gated, gate)
	}
}

impl GatedPds {
	/// Provider id, see [`PdsProvider::id`].
	pub const ID: &'static str = "gated";

	fn provider(&self) -> &dyn PdsProvider { self.repo.provider() }
}

impl PdsProvider for GatedPds {
	fn box_clone(&self) -> Box<dyn PdsProvider> { Box::new(self.clone()) }

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		format!("{} over {}", Self::ID, self.repo.describe())
	}

	fn did(&self) -> &Did { self.repo.did() }

	fn is_dry_run(&self) -> bool { self.repo.is_dry_run() }

	fn did_change(&self, event: &BlobEvent) -> bool {
		self.repo.did_change(event)
	}

	fn hold(&self) -> SendBoxedFuture<Result<Option<PdsWriter>>> {
		let repo = self.repo.clone();
		Box::pin(async move { repo.hold().await })
	}

	fn shared(&self) -> SendBoxedFuture<Result<Box<dyn PdsProvider>>> {
		let this = self.clone();
		Box::pin(async move {
			let repo = this.repo.shared().await?;
			let shared: Box<dyn PdsProvider> = Box::new(Self { repo, ..this });
			shared.xok()
		})
	}

	fn alone(&self) -> Result<Option<PdsAlone>> { self.repo.alone() }

	fn scope(&self) -> &RepoScope { self.repo.scope() }

	fn proxies(&self, aud: &str) -> bool { self.repo.proxies(aud) }

	fn proxies_call(&self, aud: &str, method: &str) -> bool {
		self.repo.proxies_call(aud, method)
	}

	fn is_session(&self) -> bool { self.repo.is_session() }

	fn keeps_spaces(&self) -> bool { self.repo.keeps_spaces() }

	fn assert_service(&self, aud: SmolStr) -> SendBoxedFuture<Result> {
		self.provider().assert_service(aud)
	}

	fn proxy(
		&self,
		aud: SmolStr,
		request: Request,
	) -> SendBoxedFuture<Result<Response>> {
		self.provider().proxy(aud, request)
	}

	fn xrpc(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		self.provider().xrpc(request)
	}

	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>> {
		let scoped: Box<dyn PdsProvider> = Box::new(Self {
			repo: self.repo.scoped(scope)?,
			collection: self.collection.clone(),
			gate: self.gate.clone(),
		});
		scoped.xok()
	}

	fn get_folder_tree(
		&self,
		root: Cid,
	) -> SendBoxedFuture<Result<Option<Vec<AtprotoValue>>>> {
		self.provider().get_folder_tree(root)
	}

	fn get_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result<Option<RecordEntry>>> {
		self.provider().get_record(collection, rkey)
	}

	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>> {
		let this = self.clone();
		Box::pin(async move {
			if collection == this.collection {
				this.gate.pass().await;
			}
			this.provider()
				.put_record(collection, record, precondition)
				.await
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
			if collection == this.collection {
				this.gate.pass().await;
			}
			this.provider()
				.delete_record(collection, rkey, precondition)
				.await
		})
	}

	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>> {
		self.provider().list_records(collection)
	}

	fn upload_blob(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> SendBoxedFuture<Result<BlobRef>> {
		self.provider().upload_blob(origin, blob)
	}

	fn open_blob(
		&self,
		cid: Cid,
	) -> SendBoxedFuture<Result<Option<BlobContent>>> {
		self.provider().open_blob(cid)
	}

	fn get_blob(&self, cid: Cid) -> SendBoxedFuture<Result<Option<Bytes>>> {
		self.provider().get_blob(cid)
	}

	fn has_blob(&self, blob: BlobRef) -> SendBoxedFuture<Result<bool>> {
		self.provider().has_blob(blob)
	}

	fn blob_limit(&self) -> SendBoxedFuture<Result<Option<u64>>> {
		self.provider().blob_limit()
	}

	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>> {
		self.provider().list_blobs()
	}

	fn blob_pool(&self) -> Option<SmolStr> { self.provider().blob_pool() }

	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>> {
		let this = self.clone();
		Box::pin(async move {
			if writes
				.iter()
				.any(|write| write.collection() == &this.collection)
			{
				this.gate.pass().await;
			}
			this.provider().apply_writes(writes).await
		})
	}

	fn clear_records(&self) -> SendBoxedFuture<Result> {
		self.provider().clear_records()
	}

	fn get_space(&self) -> SendBoxedFuture<Result<Option<SpacePolicy>>> {
		self.provider().get_space()
	}

	fn create_space(
		&self,
		policy: SpacePolicy,
	) -> SendBoxedFuture<Result<bool>> {
		self.provider().create_space(policy)
	}

	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result> {
		self.provider().update_space(policy)
	}

	fn delete_space(&self) -> SendBoxedFuture<Result> {
		self.provider().delete_space()
	}

	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		self.provider().list_spaces(r#type)
	}

	fn written_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		self.provider().written_spaces(r#type)
	}

	fn latest_commit(&self) -> SendBoxedFuture<Result<Option<SpaceCommit>>> {
		self.provider().latest_commit()
	}

	fn list_repo_ops(
		&self,
		since: Option<Tid>,
	) -> SendBoxedFuture<Result<RepoOps>> {
		self.provider().list_repo_ops(since)
	}

	fn get_repo(
		&self,
	) -> SendBoxedFuture<Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>>> {
		self.provider().get_repo()
	}

	fn list_refs(&self) -> SendBoxedFuture<Result<Vec<StrongRef>>> {
		self.provider().list_refs()
	}

	fn list_writers(&self) -> SendBoxedFuture<Result<Vec<WriterState>>> {
		self.provider().list_writers()
	}

	fn put_members(
		&self,
		members: Vec<SpaceMember>,
	) -> SendBoxedFuture<Result> {
		self.provider().put_members(members)
	}

	fn remove_members(&self, members: Vec<Did>) -> SendBoxedFuture<Result> {
		self.provider().remove_members(members)
	}

	fn remove_writer(&self, repo: Did) -> SendBoxedFuture<Result> {
		self.provider().remove_writer(repo)
	}

	fn list_members(&self) -> SendBoxedFuture<Result<Vec<SpaceMember>>> {
		self.provider().list_members()
	}

	fn register_sync(
		&self,
		registration: SyncRegistration,
	) -> SendBoxedFuture<Result> {
		self.provider().register_sync(registration)
	}
}
