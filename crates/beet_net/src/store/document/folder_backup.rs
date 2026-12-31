//! [`FolderBackup`]: a [`DocFolder`] kept in its package's space, and the
//! operator's verbs over it.
use crate::prelude::*;
use crate::store::document::doc_folder::FolderState;
use beet_core::prelude::*;

/// On a [`DocFolder`] once it is open: what backs it up to its package's space
/// every so often ([`DocFolder::backup`]), for as long as the runtime runs.
/// Each run then sweeps the blobs its documents no longer name
/// ([`TableDocStore::sweep`]), so only the store the latest backup is of ever
/// removes any, and a folder backed up nowhere keeps them all.
///
/// A store opened empty where the folder has a backup, ie on the machine
/// taking a lost one's place, begins from it, before anything reads or writes
/// there.
#[derive(Debug, Clone, Component)]
pub struct FolderBackup {
	backup: TableBackup,
	documents: TableDocStore,
	every: Duration,
}

impl FolderBackup {
	/// How long a runtime has been up before it backs anything up, so one
	/// answering a single command never does.
	const SETTLED: Duration = Duration::from_secs(60);
	/// The longest wait after a backup that failed.
	const RETRY: Duration = Duration::from_secs(60 * 60);

	/// The backup of `folder`, whose documents are `documents`: `None` where
	/// it asks for none, and where this runtime has no space of the package's
	/// to write to.
	pub(super) async fn new(
		entity: &AsyncEntity,
		folder: &DocFolder,
		documents: &TableDocStore,
	) -> Result<Option<Self>> {
		if folder.backup.is_zero() || documents.tables().is_records_only() {
			return Ok(None);
		}
		let found = entity
			.with_state::<(AncestorQuery<&LinkedRepo>, PdsQuery), _>(
				|entity, (repos, accounts)| {
					repos.get(entity).ok().map(|repo| {
						let account = accounts.declared(entity)?;
						repo.writable_space(account.as_ref())
							.map(|space| (space, repo.name().clone()))
					})
				},
			)
			.await?
			.transpose()?;
		let Some((space, name)) = found else {
			// a tree no package compiled to
			return Ok(None);
		};
		let Some(space) = space.filter(Pds::keeps_spaces) else {
			warn!(
				"the folder `{}` of `{name}` is not backed up: nothing here \
				 may write to the package's space, ie an `<AtprotoAccount/>` \
				 above it",
				folder.path
			);
			return Ok(None);
		};
		Self {
			backup: TableBackup::of_documents(
				documents,
				space,
				BackupOf::new(name, folder.path.clone()),
			),
			documents: documents.clone(),
			every: folder.backup,
		}
		.xsome()
		.xok()
	}

	/// The folder backed up.
	pub fn folder(&self) -> &BackupOf { self.backup.folder() }

	/// Whether a [`begin`](Self::begin) of an earlier run was cut short.
	pub(super) async fn is_beginning(&self) -> Result<bool> {
		self.backup.is_restoring().await
	}

	/// Bring the latest backup into the folder's new store, answering whether
	/// there is one.
	///
	/// ## Errors
	/// Errors where there may be one and it cannot be had: a folder opened
	/// without it would go on from nothing.
	pub(super) async fn begin(&self) -> Result<bool> {
		let restored = Backoff::default()
			.with_max_attempts(5)
			.retry_async(|_| async {
				match self.backup.pds().get_space().await? {
					Some(_) => self.backup.restore().await,
					None => Ok(None),
				}
			})
			.await
			.map_err(|err| {
				bevyhow!(
					"the folder `{}` has a new store, and whether a backup is \
					 to be restored there cannot be told: {err}",
					self.folder().path
				)
			})?;
		if let Some(report) = &restored {
			info!(
				"restored the folder `{}` from its backup: {} rows, {} blobs",
				self.folder().path,
				report.rows,
				report.blobs
			);
			self.warn_missing(&report.missing);
		}
		restored.is_some().xok()
	}

	/// Back the folder up now, its package's space made where there is none,
	/// then remove the blobs no document of it has named for a week.
	///
	/// ## Errors
	/// Errors as [`TableBackup::run`] does, having removed nothing. A backup
	/// stands whether or not the sweep after it does.
	pub async fn run(&self) -> Result<TableBackupReport> {
		self.backup.pds().create_package_space().await?;
		let report = self.backup.run().await?;
		self.warn_missing(&report.missing);
		let path = &self.folder().path;
		match self.documents.sweep().await {
			Ok(Some(swept)) => debug!(
				"swept {} blobs of `{path}`, {} more unnamed",
				swept.removed.len(),
				swept.unnamed
			),
			Ok(None) => {}
			Err(err) => {
				warn!("the blobs of the folder `{path}` were not swept: {err}")
			}
		}
		report.xok()
	}

	/// Say which blobs the folder is without, if any.
	fn warn_missing(&self, missing: &[Cid]) {
		if missing.is_empty() {
			return;
		}
		warn!(
			"the backup of the folder `{}` is without {} blobs its documents \
			 name and no store holds: {}",
			self.folder().path,
			missing.len(),
			missing
				.iter()
				.map(Cid::as_str)
				.collect::<Vec<_>>()
				.join(", ")
		);
	}

	/// Back the folder up each time it is due, until dropped.
	pub(super) async fn keep(self) {
		let mut wait = self.due().await;
		loop {
			// no work of its own, so nothing settling waits it out
			AsyncSpawner::idle(time_ext::sleep(wait)).await;
			wait = match self.run().await {
				Ok(report) => {
					debug!("backed up `{}`: {report:?}", self.folder().path);
					self.every
				}
				// another process of the runtime's was first
				Err(err) if RecordConflict::of(&err).is_some() => self.every,
				Err(err) => {
					warn!(
						"the folder `{}` was not backed up, its last backup \
						 as it was: {err}",
						self.folder().path
					);
					self.every.min(Self::RETRY)
				}
			};
		}
	}

	/// How long until the next backup, by when the last was taken.
	async fn due(&self) -> Duration {
		let settled = Self::SETTLED.min(self.every);
		let taken =
			BackedUpTables::open(self.backup.pds(), self.backup.folder())
				.await
				.ok()
				.flatten()
				.and_then(|backup| backup.taken());
		let Some(taken) = taken else {
			return settled;
		};
		let due = (taken + self.every).millis() - Timestamp::now().millis();
		Duration::from_millis(due.max(0) as u64).max(settled)
	}
}

/// The copy of a [`DocFolder`] that the release a runtime runs from keeps
/// ([`FrozenFolders`]): what the folder begins with for whoever runs somebody
/// else's package, whose store goes its own way from there.
pub(super) struct FrozenCopy {
	/// The backup the copy is a version of, in the release's repo.
	backup: TableBackup,
	/// The root of its files.
	root: Cid,
}

impl FrozenCopy {
	/// The copy of `folder`, whose documents are `documents`, `None` where the
	/// package read keeps none.
	pub(super) async fn new(
		entity: &AsyncEntity,
		folder: &DocFolder,
		documents: &TableDocStore,
	) -> Result<Option<Self>> {
		if documents.tables().is_records_only() {
			return Ok(None);
		}
		let path = folder.path.clone();
		entity
			.with_state::<AncestorQuery<&LinkedRepo>, _>(
				move |entity, repos| {
					let repo = repos.get(entity).ok()?;
					let root = repo.frozen(&path)?.clone();
					(
						repo.pds().clone(),
						BackupOf::new(repo.name().clone(), path),
						root,
					)
						.xsome()
				},
			)
			.await?
			.map(|(pds, of, root)| Self {
				backup: TableBackup::of_documents(documents, pds, of),
				root,
			})
			.xok()
	}

	/// Whether a [`begin`](Self::begin) of an earlier run was cut short.
	pub(super) async fn is_beginning(&self) -> Result<bool> {
		self.backup.is_restoring().await
	}

	/// Bring the copy into the folder's new store.
	pub(super) async fn begin(&self) -> Result {
		let report = self.backup.restore_at(&self.root).await?;
		info!(
			"began the folder `{}` with the copy its release keeps: {} rows, \
			 {} blobs, {} missing",
			self.backup.folder().path,
			report.rows,
			report.blobs,
			report.missing.len()
		);
		OK
	}
}

/// `<BackupVerbs/>`: an operator's verbs over the backups of their package's
/// folders ([`DocFolder::backup`]), authored beneath a route of their command
/// line and never in a url space anybody reaches:
///
/// ```bsx
/// <Route path="backup"><BackupVerbs/></Route>
/// ```
///
/// ```sh
/// beet backup/now                     # back every folder up now
/// beet backup/adopt --folder=threads  # give up a backup of another store
/// ```
#[template]
pub fn BackupVerbs() -> impl Bundle {
	children![
		(PathPartial::new("now"), BackupNowVerb),
		(PathPartial::new("adopt"), BackupAdoptVerb),
	]
}

/// Back up each folder with a store of its own, or the one named, answering
/// what each sent. One that is not open fails this once the rest are backed
/// up.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BackupNowVerb(
	/// The folder, every one unless named.
	#[param]
	folder: Option<FwdPath>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let mut lines = Vec::new();
	let (backups, shut) = FolderBackup::declared(&cx.caller, folder).await?;
	for backup in backups {
		let report = backup.run().await?;
		let path = &backup.folder().path;
		lines.push(match report.is_unchanged {
			true => format!("{path}: unchanged"),
			false => format!(
				"{path}: {} rows, {} files and {} blobs sent, {} bytes",
				report.rows,
				report.sent_files,
				report.sent_blobs,
				report.sent_bytes
			),
		});
	}
	if !shut.is_empty() {
		lines.extend(shut);
		bevybail!("{}", lines.join("\n"));
	}
	Response::ok_text(lines.join("\n")).xok()
}

/// Give up the backup a folder has from another store, so this one's next
/// replaces it. What it holds and this store does not is lost: to have it
/// back instead, start the runtime with an empty store.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BackupAdoptVerb(
	/// The folder.
	#[param]
	folder: FwdPath,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (backups, shut) =
		FolderBackup::declared(&cx.caller, Some(folder.clone())).await?;
	if !shut.is_empty() {
		bevybail!("{}", shut.join("\n"));
	}
	for backup in backups {
		backup.backup.adopt().await?;
	}
	Response::ok_text(format!(
		"the next backup of `{folder}` replaces the one there"
	))
	.xok()
}

impl FolderBackup {
	/// The backups of the package `verb` is of, or the one of `folder`, once
	/// each has opened, and a line for each of them that could not be.
	async fn declared(
		verb: &AsyncEntity,
		folder: Option<FwdPath>,
	) -> Result<(Vec<Self>, Vec<String>)> {
		// every folder has opened, or could not be, once this answers
		DocStoreQuery::resolve(verb).await?;
		let (found, shut) = verb
			.with_state::<(
				OwnPackageQuery,
				Query<(Entity, &DocFolder, &FolderState, Option<&Self>)>,
			), _>(move |verb, (packages, folders)| {
				let package = packages.package_root(verb).ok();
				let (mut found, mut shut) = (Vec::new(), Vec::new());
				for (entity, declared, state, backup) in &folders {
					if packages.package_root(entity).ok() != package
						|| folder
							.as_ref()
							.is_some_and(|folder| folder != &declared.path)
					{
						continue;
					}
					match state {
						FolderState::Shut(reason) => shut.push(format!(
							"{}: could not be opened: {reason}",
							declared.path
						)),
						_ => found.extend(backup.cloned()),
					}
				}
				(found, shut)
			})
			.await?;
		if found.is_empty() && shut.is_empty() {
			bevybail!(
				"no folder here is backed up: declare one, ie `<DocFolder \
				 path=\"threads\" .. backup=\"1d\"/>`, in a package whose \
				 space this runtime may write to"
			);
		}
		(found, shut).xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;
	use beet_action::prelude::*;
	use beet_core::prelude::*;

	const SEED: FwdPath = fwd_path!("threads/lobby/index.md");
	const BESIDE: FwdPath = fwd_path!("index.md");
	const POST: FwdPath = fwd_path!("threads/lobby/posts/1.md");

	/// A package authoring [`SEED`], read from `pds`, run on `machine` and
	/// backed up `every` so often.
	async fn package(
		pds: &Pds,
		machine: &TableStore,
		every: Duration,
	) -> (World, Entity) {
		let authored = DocStore::new(TableDocStore::temp());
		authored.create(&SEED, words("hello")).await.unwrap();
		authored.create(&BESIDE, words("a page")).await.unwrap();
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let root = world
			.spawn((
				PackageStore::root(BlobStore::temp()),
				LinkedRepo::new(
					pds.clone(),
					PackageName::parse("todos").unwrap(),
				),
				authored,
			))
			.id();
		let tables = world
			.spawn((ChildOf(root), machine.clone(), BlobStore::temp()))
			.id();
		world.spawn((ChildOf(root), DocFolder {
			path: fwd_path!("threads"),
			store: Some(tables),
			partition: DocPartition::Child,
			backup: every,
			..default()
		}));
		(world, root)
	}

	fn machine() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	/// This runtime's own store, as a source directory keeps it.
	fn local() -> Pds { local_in(BlobStore::temp()) }

	fn local_in(store: BlobStore) -> Pds {
		let did = Did::parse(LinkedRepo::LOCAL_DID).unwrap();
		Pds::new(EmulatorPds::new(did, store))
	}

	fn folder() -> BackupOf {
		BackupOf::new(
			PackageName::parse("todos").unwrap(),
			fwd_path!("threads"),
		)
	}

	/// Whether the lobby of the latest backup in `pds` holds so many
	/// `documents`.
	async fn backed_up(pds: &Pds, documents: usize) -> bool {
		let space = pds.package_space("todos").unwrap();
		let Ok(Some(backup)) = BackedUpTables::open(&space, &folder()).await
		else {
			return false;
		};
		let lobby = PartitionId::parse("lobby").unwrap();
		let tables = backup.partition(Some(&lobby)).await.unwrap();
		TableStore::new(tables)
			.scan(DocumentRecord::COLLECTION.as_str(), Scan::default())
			.await
			.is_ok_and(|page| page.rows.len() == documents)
	}

	/// A folder is seeded, backed up as it runs, and on another machine is
	/// what it was and not what it was authored with.
	#[beet_core::test]
	async fn a_lost_folder_comes_back() {
		let pds = local();
		let often = Duration::from_millis(20);
		let (mut world, root) = package(&pds, &machine(), often).await;
		let space = pds.clone();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.get::<Words>(&SEED).await?.xpect_some();
				documents.create(&POST, words("w".repeat(90_000))).await?;
				documents.remove(&SEED).await?;
				while !backed_up(&space, 1).await {
					time_ext::sleep_millis(5).await;
				}
				OK
			})
			.await
			.unwrap();
		drop(world);

		let (mut world, root) = package(&pds, &machine(), often).await;
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.get::<()>(&SEED).await?.xpect_none();
				documents
					.get::<Words>(&POST)
					.await?
					.unwrap()
					.0
					.len()
					.xpect_eq(90_000);
				OK
			})
			.await
			.unwrap();
	}

	/// A folder whose backup cannot be read stays shut, neither seeded nor
	/// begun empty: whatever was written there next would part from it. What is
	/// beside it is read as ever.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_unreadable_backup_opens_nothing() {
		let repo = BlobStore::temp();
		let daily = DocFolder::default().backup;
		let (mut world, root) =
			package(&local_in(repo.clone()), &machine(), daily).await;
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(&mut world, now, "now").await.unwrap();
		for path in repo.list().await.unwrap() {
			if path.as_str().contains(BackupRecord::COLLECTION.as_str()) {
				repo.insert(&path, "not a record").await.unwrap();
			}
		}

		let lost = machine();
		let (mut world, root) = package(&local_in(repo), &lost, daily).await;
		world
			.run_async_local_then(async move |world: AsyncWorld| {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.get::<Words>(&BESIDE).await?.xpect_some();
				documents.get::<Words>(&SEED).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`threads` could not be opened");
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(&mut world, now, "now")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("threads: could not be opened");
		TableDocStore::new(lost, DocBlobs::Store(BlobStore::temp()))
			.xmap(DocStore::new)
			.root()
			.wants_seed()
			.await
			.unwrap()
			.xpect_true();
	}

	/// A folder whose restore was cut short stays shut, and opens whole once
	/// the rest of its backup is had: never on the part that came.
	/// Whoever runs somebody else's release begins its folder with the copy it
	/// keeps, one cut short finished by the next run, and goes their own way:
	/// a later release's copy brings nothing.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_release_begins_its_folder() {
		let repo = BlobStore::temp();
		let name = PackageName::parse("todos").unwrap();
		let author = Did::parse("did:web:author.test").unwrap();
		let pds = Pds::new(EmulatorPds::new(author, repo.clone()))
			.package_space("todos")
			.unwrap();
		pds.create_package_space().await.unwrap();
		// the author's folder, what they first wrote there removed since
		let released_docs =
			TableDocStore::temp().with_partition(DocPartition::Child);
		let documents = DocStore::new(released_docs.clone());
		// as a folder is once opened, so nothing authored is brought in again
		documents
			.root()
			.set_seeded(SeededMark {
				seed: "authored".into(),
			})
			.await
			.unwrap();
		let attic = fwd_path!("attic/index.md");
		documents.create(&attic, words("the attic")).await.unwrap();
		let backup = TableBackup::of_documents(
			&released_docs,
			pds.clone(),
			BackupOf::new(name.clone(), fwd_path!("threads")),
		);
		let copy = async || {
			backup.run().await.unwrap();
			BackedUpTables::open(&pds, backup.folder())
				.await
				.unwrap()
				.unwrap()
				.root()
				.unwrap()
				.clone()
		};
		let post = fwd_path!("lobby/posts/1.md");
		documents.create(&post, words("a post")).await.unwrap();
		let released = copy().await;
		let late = fwd_path!("lobby/posts/2.md");
		documents.create(&late, words("a late one")).await.unwrap();
		let since = copy().await;

		let machine = machine();
		let open = async |root: Cid| {
			let (mut world, package) = package(&pds, &machine, default()).await;
			world.entity_mut(package).insert(
				LinkedRepo::new(pds.clone(), name.clone()).with_frozen(
					FrozenFolders([(fwd_path!("threads"), root)].into()),
				),
			);
			world
				.run_async_local_then(async move |world: AsyncWorld| {
					let documents =
						DocStoreQuery::resolve(&world.entity(package)).await?;
					let mut found = Vec::new();
					for path in [
						SEED,
						fwd_path!("threads/attic/index.md"),
						POST,
						fwd_path!("threads/lobby/posts/2.md"),
					] {
						found.push(documents.get::<()>(&path).await?.is_some());
					}
					found.xok::<BevyError>()
				})
				.await
		};
		// the lobby's rows as released are out of reach
		let mut lost = Vec::new();
		for path in repo.list().await.unwrap() {
			let bytes = repo.get(&path).await.unwrap();
			let text = String::from_utf8_lossy(&bytes);
			if text.contains("a post") && !text.contains("a late one") {
				repo.remove(&path).await.unwrap();
				lost.push((path, bytes));
			}
		}
		lost.len().xpect_eq(1);
		open(released.clone())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`threads` could not be opened");
		for (path, bytes) in lost {
			repo.insert(&path, bytes).await.unwrap();
		}
		for root in [released, since] {
			open(root)
				.await
				.unwrap()
				.xpect_eq(vec![false, true, true, false]);
		}
	}

	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_restore_cut_short_is_finished() {
		let repo = BlobStore::temp();
		let daily = DocFolder::default().backup;
		let attic = fwd_path!("threads/attic/index.md");
		let (mut world, root) =
			package(&local_in(repo.clone()), &machine(), daily).await;
		let path = attic.clone();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.create(&path, words("kept in the attic")).await?;
				documents.remove(&SEED).await?;
				documents.create(&POST, words("a post")).await?;
				OK
			})
			.await
			.unwrap();
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(&mut world, now, "now").await.unwrap();
		drop(world);

		// what holds the lobby is out of reach
		let mut lost = Vec::new();
		for path in repo.list().await.unwrap() {
			let bytes = repo.get(&path).await.unwrap();
			if String::from_utf8_lossy(&bytes).contains("a post") {
				repo.remove(&path).await.unwrap();
				lost.push((path, bytes));
			}
		}
		lost.len().xpect_eq(1);
		let part = machine();
		let open = async |pds: Pds| {
			let (mut world, root) = package(&pds, &part, daily).await;
			let attic = attic.clone();
			world
				.run_async_local_then(async move |world: AsyncWorld| {
					let documents =
						DocStoreQuery::resolve(&world.entity(root)).await?;
					(
						documents.get::<()>(&SEED).await?.is_some(),
						documents.get::<()>(&attic).await?.is_some(),
						documents.get::<()>(&POST).await?.is_some(),
					)
						.xok::<BevyError>()
				})
				.await
		};
		open(local_in(repo.clone()))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`threads` could not be opened");
		for (path, bytes) in lost {
			repo.insert(&path, bytes).await.unwrap();
		}
		open(local_in(repo))
			.await
			.unwrap()
			.xpect_eq((false, true, true));
	}

	/// The verbs back a folder up now, and give up another store's backup.
	#[beet_core::test]
	async fn the_verbs_answer_an_operator() {
		let pds = local();
		let daily = DocFolder::default().backup;
		let first = machine();
		let (mut world, root) = package(&pds, &first, daily).await;
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				for text in ["a", "b"] {
					documents.set(&POST, words(text.repeat(90_000))).await?;
				}
				OK
			})
			.await
			.unwrap();
		answer(&mut world, now, "now")
			.await
			.unwrap()
			.xpect_starts_with("threads: ");
		answer(&mut world, now, "now")
			.await
			.unwrap()
			.xpect_eq("threads: unchanged");
		// each run sweeps what the folder's documents no longer name
		first
			.partition(DocKey::partition("lobby").unwrap())
			.unwrap()
			.tables()
			.await
			.unwrap()
			.iter()
			.any(|table| table == "unnamed_blobs")
			.xpect_true();
		answer(&mut world, now, "now?folder=notes")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no folder here is backed up");

		// a store that went its own way before it ever saw the backup
		let other = machine();
		DocStore::new(
			TableDocStore::new(
				other.clone(),
				DocBlobs::Store(BlobStore::temp()),
			)
			.with_partition(DocPartition::Child),
		)
		.root()
		.set_seeded(SeededMark {
			seed: "other".into(),
		})
		.await
		.unwrap();
		let (mut world, root) = package(&pds, &other, daily).await;
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		let adopt = world.spawn((ChildOf(root), BackupAdoptVerb)).id();
		let refused = answer(&mut world, now, "now").await.unwrap_err();
		refused.downcast_ref::<BackupUnrelated>().xpect_some();
		answer(&mut world, adopt, "adopt?folder=threads")
			.await
			.unwrap();
		answer(&mut world, now, "now").await.unwrap();
	}

	/// What `verb` answers a request for `path`.
	async fn answer(
		world: &mut World,
		verb: Entity,
		path: &str,
	) -> Result<String> {
		world
			.entity_mut(verb)
			.call::<Request, Response>(Request::post(path))
			.await?
			.text()
			.await
	}
}
