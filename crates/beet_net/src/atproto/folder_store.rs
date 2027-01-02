//! [`FolderStore`]: a package's tree of folders read, edited and retired in
//! one repo.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;

/// The [`FolderRecord`]s of one repo: a file found by reading its ancestors
/// alone, a tree read whole a level at a time, and an edit written as the
/// folders above it, then the swap of the root its branch names.
///
/// A folder record is named by its cid and checked against it as it is read,
/// so one read once is kept: a change read after it fetches the folders that
/// changed and no other. Clones share what they keep, and readers wanting a
/// record at once share the one read of it.
///
/// # Writes
///
/// [`swap`](Self::swap) writes the records an edit makes, then the record
/// naming the root, under a precondition on the version it was edited from:
/// nobody reads a root whose folders are not there, and of two writers one
/// is told the record moved and edits what the other left.
///
/// # Retiring
///
/// An edit leaves behind the folders it rewrote, which the record it swaps
/// lists ([`DroppedFolders`]). Once a record lists
/// [`RETIRE_AFTER`](Self::RETIRE_AFTER) of them its next swap deletes those
/// that no branch, package, release or backup of the repo reaches, found by
/// walking every one. A folder reached by nothing and listed by nobody, a write in
/// flight's or one that failed, is only listed, for a later swap to delete
/// if it is still unreached: a write is never that long in flight. The one
/// write that could still name a folder as it is deleted is one putting back
/// what another just undid, so each side checks after it has written: a
/// write that found one of its folders already there reads it again once its
/// swap lands and puts it back if it went, and a swap that deleted reads the
/// roots again and puts back what one now reaches. The blobs only the deleted
/// folders named stay named by that record until its next deletion, so there
/// is a file for each put back.
#[derive(Debug, Clone)]
pub struct FolderStore {
	pds: Pds,
	records: Arc<RwLock<HashMap<Cid, Arc<FolderRecord>>>>,
	/// The records being fetched, one reader fetching each as the rest wait
	/// for it to be kept.
	fetching: KeyedLocks,
}

/// A tree read whole.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FolderTree {
	/// The folder it starts at, `None` for a package holding no file.
	pub root: Option<Cid>,
	/// Every file by its path.
	pub files: FileIndex,
	/// Every folder with a store of its own, by its path.
	pub backings: BTreeMap<FwdPath, FolderBacking>,
}

impl FolderTree {
	/// The edits making its backings `next`.
	pub fn backings_to(
		&self,
		next: &BTreeMap<FwdPath, FolderBacking>,
	) -> Vec<(FwdPath, Option<FolderBacking>)> {
		self.backings
			.keys()
			.filter(|path| !next.contains_key(*path))
			.map(|path| (path.clone(), None))
			.chain(
				next.iter()
					.filter(|(path, backing)| {
						self.backings.get(*path) != Some(*backing)
					})
					.map(|(path, backing)| {
						(path.clone(), Some(backing.clone()))
					}),
			)
			.collect()
	}
}

/// What one edit of a tree puts at its path, or takes from it where it is
/// none.
enum FolderOp {
	File(Option<PackageFile>),
	Backing(Option<FolderBacking>),
}

impl FolderOp {
	/// Whether this only takes something away.
	fn is_removal(&self) -> bool {
		matches!(self, Self::File(None) | Self::Backing(None))
	}
}

/// A record naming a tree, a branch's, a package's, a release's or a backup's,
/// and the tree, read together.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRecord {
	/// The record as it was read, what a write of it is conditional on.
	pub record: StrongRef,
	/// Its components.
	pub body: EntityBodyRecord,
	/// Its files.
	pub tree: FolderTree,
}

/// What a tree becomes under some edits, none of it written yet.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FolderEdit {
	/// The root of the edited tree.
	pub root: Option<Cid>,
	/// The records it takes that the tree before did not hold, each after
	/// those it names.
	pub written: Vec<Rkeyed<AtprotoValue>>,
	/// The records of the tree before that a rewritten folder was held in.
	pub dropped: Vec<Cid>,
}

/// A folder record its repo does not hold: a reader of a tree edited
/// meanwhile reads the record naming the root again.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{repo} holds no folder {folder}")]
pub struct FolderMissing {
	/// The repo read.
	pub repo: String,
	/// The folder's cid.
	pub folder: Cid,
}

impl FolderStore {
	/// How many folders a record lists as dropped before a swap of it
	/// retires them: few enough that the list stays a fraction of a folder,
	/// many enough that walking every root is rare.
	pub const RETIRE_AFTER: usize = 128;
	/// How many folders a record lists as dropped at most, a fraction of its
	/// size. Any past it are reached by nothing and listed by nobody, so a
	/// later swap finds them again.
	const MAX_LISTED: usize = 4096;
	/// How many blobs a record holds for the folders it deletes, past which
	/// it leaves the rest to its next swap: far fewer than a record's size
	/// allows.
	const MAX_HELD_BLOBS: usize = 1024;
	/// How many records are read or written at once.
	const IN_FLIGHT: usize = 32;

	/// The folders of the repo `pds` is scoped to.
	pub fn new(pds: Pds) -> Self {
		Self {
			pds,
			records: default(),
			fetching: default(),
		}
	}

	/// This store reading and writing through `pds`, another handle on the
	/// same repo, ie a [dry](Pds::dry) one, sharing what is kept.
	pub fn through(&self, pds: Pds) -> Self {
		Self {
			pds,
			..self.clone()
		}
	}

	/// The repo read.
	pub fn pds(&self) -> &Pds { &self.pds }

	/// Whether nothing is kept yet.
	fn is_empty(&self) -> bool { self.records.read().unwrap().is_empty() }

	fn kept(&self, cid: &Cid) -> Option<Arc<FolderRecord>> {
		self.records.read().unwrap().get(cid).cloned()
	}

	/// The record `cid` names, kept or else fetched, by one reader alone
	/// however many ask at once.
	async fn record(&self, cid: &Cid) -> Result<Arc<FolderRecord>> {
		if let Some(record) = self.kept(cid) {
			return record.xok();
		}
		let _fetching = self.fetching.lock(cid.as_str()).await;
		if let Some(record) = self.kept(cid) {
			return record.xok();
		}
		let entry = self
			.pds
			.get_record(&FolderRecord::COLLECTION, &Rkey::from(cid))
			.await?
			.ok_or_else(|| FolderMissing {
				repo: self.pds.describe(),
				folder: cid.clone(),
			})?;
		let record = Arc::new(FolderRecord::verified(cid, entry.value)?);
		self.records
			.write()
			.unwrap()
			.insert(cid.clone(), record.clone());
		record.xok()
	}

	/// The records `cids` name, in order, those not kept fetched together.
	async fn records(&self, cids: &[Cid]) -> Result<Vec<Arc<FolderRecord>>> {
		async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			cids.iter().map(|cid| self.record(cid)),
		)
		.await
	}

	/// The folder `cid` names whole, and the records it is held in.
	async fn folder(&self, cid: &Cid) -> Result<(Folder, Vec<Cid>)> {
		let mut folder = Folder::default();
		let mut held = Vec::new();
		let mut level = vec![cid.clone()];
		while !level.is_empty() {
			let records = self.records(&level).await?;
			held.append(&mut level);
			for record in records {
				level.extend(record.parts.iter().map(|part| part.part.clone()));
				folder.extend((*record).clone());
			}
		}
		(folder, held).xok()
	}

	/// What the folder `cid` holds at `name`, of a large one reading only
	/// the parts leading to it.
	async fn entry(
		&self,
		cid: &Cid,
		name: &PathSegment,
	) -> Result<Option<FolderChild>> {
		let mut record = self.record(cid).await?;
		loop {
			let after =
				record.parts.partition_point(|part| &part.first <= name);
			if after == 0 {
				break;
			}
			let part = record.parts[after - 1].part.clone();
			record = self.record(&part).await?;
		}
		let folder = record
			.folders
			.binary_search_by(|child| child.name.cmp(name))
			.ok()
			.map(|index| {
				let child = &record.folders[index];
				FolderChild::Folder(HeldFolder {
					folder: child.folder.clone(),
					backing: child.backing.clone(),
				})
			});
		let file = || {
			record
				.files
				.binary_search_by(|child| child.name.cmp(name))
				.ok()
				.map(|index| {
					FolderChild::File(record.files[index].file.clone())
				})
		};
		folder.or_else(file).xok()
	}

	/// What the tree at `root` holds at `path`, reading its ancestors alone.
	async fn at(
		&self,
		root: Option<&Cid>,
		path: &FwdPath,
	) -> Result<Option<FolderChild>> {
		let mut found = root
			.cloned()
			.map(|root| FolderChild::Folder(HeldFolder::new(root)));
		for name in path.segments() {
			let Some(FolderChild::Folder(HeldFolder {
				folder: Some(folder),
				..
			})) = found
			else {
				return Ok(None);
			};
			found = self.entry(&folder, &PathSegment::parse(name)?).await?;
		}
		found.xok()
	}

	/// The file at `path` of the tree at `root`, reading its ancestors
	/// alone.
	pub async fn file(
		&self,
		root: Option<&Cid>,
		path: &FwdPath,
	) -> Result<Option<PackageFile>> {
		match self.at(root, path).await? {
			Some(FolderChild::File(file)) => file.xsome(),
			_ => None,
		}
		.xok()
	}

	/// The files at `paths` of the tree at `root`, those there are, found
	/// together.
	pub async fn files_at(
		&self,
		root: Option<&Cid>,
		paths: impl IntoIterator<Item = FwdPath>,
	) -> Result<FileIndex> {
		async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			paths.into_iter().map(|path| async move {
				self.file(root, &path)
					.await?
					.map(|file| (path, file))
					.xok::<BevyError>()
			}),
		)
		.await?
		.into_iter()
		.flatten()
		.collect::<BTreeMap<_, _>>()
		.xmap(FileIndex)
		.xok()
	}

	/// The immediate children of the folder at `path` of the tree at `root`,
	/// none where there is no folder.
	pub async fn list_folder(
		&self,
		root: Option<&Cid>,
		path: &FwdPath,
	) -> Result<BlobFolder> {
		let mut listing = BlobFolder::default();
		if let Some(FolderChild::Folder(HeldFolder {
			folder: Some(folder),
			..
		})) = self.at(root, path).await?
		{
			for (name, entry) in self.folder(&folder).await?.0.0 {
				match entry {
					FolderChild::File(_) => &mut listing.files,
					// one holding no file is no folder of files
					FolderChild::Folder(HeldFolder {
						folder: None, ..
					}) => continue,
					FolderChild::Folder(_) => &mut listing.folders,
				}
				.push(name.as_str().into());
			}
		}
		listing.xok()
	}

	/// Every file beneath the folder at `path` of the tree at `root`, by its
	/// path within that folder.
	pub async fn files(
		&self,
		root: Option<&Cid>,
		path: &FwdPath,
	) -> Result<FileIndex> {
		match self.at(root, path).await? {
			Some(FolderChild::Folder(HeldFolder {
				folder: Some(folder),
				..
			})) => self.tree(Some(&folder)).await?.files,
			_ => default(),
		}
		.xok()
	}

	/// The tree at `root` whole: its folder records in one answer where the
	/// repo sends them together, else a level at a time.
	pub async fn tree(&self, root: Option<&Cid>) -> Result<FolderTree> {
		let Some(root) = root else {
			return FolderTree::default().xok();
		};
		// a reader keeping some of an earlier version fetches what changed
		if self.is_empty() {
			let _fetching = self.fetching.lock(root.as_str()).await;
			if self.is_empty() {
				self.fetch_together(root).await?;
			}
		}
		let mut files = BTreeMap::new();
		let mut backings = BTreeMap::new();
		let mut read = HashSet::<Cid>::default();
		let mut level = vec![(FwdPath::default(), root.clone())];
		while !level.is_empty() {
			let cids =
				level.iter().map(|(_, cid)| cid.clone()).collect::<Vec<_>>();
			let records = self.records(&cids).await?;
			read.extend(cids);
			let mut next = Vec::new();
			for ((path, _), record) in level.into_iter().zip(records) {
				for part in &record.parts {
					next.push((path.clone(), part.part.clone()));
				}
				for child in &record.folders {
					let path = path.join_segment(&child.name);
					if let Some(backing) = &child.backing {
						backings.insert(path.clone(), backing.clone());
					}
					next.extend(child.folder.clone().map(|cid| (path, cid)));
				}
				for child in &record.files {
					files.insert(
						path.join_segment(&child.name),
						child.file.clone(),
					);
				}
			}
			level = next;
		}
		self.forget_beyond(&read);
		FolderTree {
			root: Some(root.clone()),
			files: FileIndex(files),
			backings,
		}
		.xok()
	}

	/// Keep only the records of `read`, the tree just read, once as many
	/// again of earlier versions are kept beside them.
	fn forget_beyond(&self, read: &HashSet<Cid>) {
		let mut kept = self.records.write().unwrap();
		if kept.len() > read.len() * 2 + Self::RETIRE_AFTER {
			kept.retain(|cid, _| read.contains(cid));
		}
	}

	/// Keep every folder record beneath `root` from one answer, where the
	/// repo gives one: each is checked against its cid, so one that is not
	/// what was asked for is left to be fetched by name.
	async fn fetch_together(&self, root: &Cid) -> Result {
		let Some(values) = self.pds.get_folder_tree(root).await? else {
			return OK;
		};
		let mut kept = self.records.write().unwrap();
		for value in values {
			let cid = value.cid();
			kept.insert(cid, Arc::new(value.into_serde()?));
		}
		OK
	}

	/// Every file of the package whose branch, package or release record
	/// `body` is.
	pub async fn files_of(&self, body: &EntityBodyRecord) -> Result<FileIndex> {
		let root = body.try_get::<RootFolder>()?.map(|root| root.0);
		self.tree(root.as_ref()).await?.files.xok()
	}

	/// The branch, package or release record at `rkey` of `collection` with
	/// its tree whole, `None` where there is none. A folder missing beneath a
	/// record that moved as it was walked is one an edit retired, so the
	/// record is read again.
	pub async fn read(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Option<TreeRecord>> {
		let mut last = None;
		loop {
			let Some(entry) = self.pds.get_record(collection, rkey).await?
			else {
				return Ok(None);
			};
			let body = EntityBodyRecord::try_from(entry.value)?;
			let root = body.try_get::<RootFolder>()?.map(|root| root.0);
			match self.tree(root.as_ref()).await {
				Ok(tree) => {
					return TreeRecord {
						record: StrongRef::new(entry.uri, entry.cid),
						body,
						tree,
					}
					.xsome()
					.xok();
				}
				Err(err)
					if err.downcast_ref::<FolderMissing>().is_some()
						&& last.as_ref() != Some(&entry.cid) =>
				{
					last = Some(entry.cid);
				}
				Err(err) => return Err(err),
			}
		}
	}

	/// Every record of the tree at `root`, those deeper first, for a copy of
	/// the tree to write before the record naming it.
	pub async fn records_of(
		&self,
		root: &Cid,
	) -> Result<Vec<Rkeyed<AtprotoValue>>> {
		let mut found = Vec::new();
		let mut seen = HashSet::<Cid>::default();
		let mut level = vec![root.clone()];
		while !level.is_empty() {
			let records = self.records(&level).await?;
			level = records
				.iter()
				.flat_map(|record| record.children())
				.filter(|cid| seen.insert((*cid).clone()))
				.cloned()
				.collect();
			for record in records {
				found.push(record.rkeyed()?);
			}
		}
		found.reverse();
		found.xok()
	}

	/// Every record of the trees at `roots` and every blob they name, those
	/// not kept read and not kept, so walking every release holds none of
	/// them after.
	async fn reached(
		&self,
		roots: impl IntoIterator<Item = Cid>,
	) -> Result<(HashSet<Cid>, HashSet<Cid>)> {
		let passing = Self {
			pds: self.pds.clone(),
			records: Arc::new(RwLock::new(
				self.records.read().unwrap().clone(),
			)),
			fetching: default(),
		};
		let mut reached = HashSet::default();
		let mut blobs = HashSet::default();
		let mut level = roots
			.into_iter()
			.filter(|cid| reached.insert(cid.clone()))
			.collect::<Vec<_>>();
		while !level.is_empty() {
			let records = passing.records(&level).await?;
			blobs.extend(
				records.iter().flat_map(|record| record.blobs()).cloned(),
			);
			level = records
				.iter()
				.flat_map(|record| record.children())
				.filter(|cid| reached.insert((*cid).clone()))
				.cloned()
				.collect();
		}
		(reached, blobs).xok()
	}

	/// What the tree at `root` becomes once each path holds the file beside
	/// it, or none.
	///
	/// ## Errors
	/// Errors where a path is both a file and a folder.
	pub async fn edit(
		&self,
		root: Option<&Cid>,
		edits: impl IntoIterator<Item = (FwdPath, Option<PackageFile>)>,
	) -> Result<FolderEdit> {
		self.edit_backed(root, edits, []).await
	}

	/// [`edit`](Self::edit), and each folder of `backings` given the store
	/// beside it, or none of its own.
	///
	/// ## Errors
	/// Errors as [`edit`](Self::edit) does, a path given a store being a
	/// folder.
	pub async fn edit_backed(
		&self,
		root: Option<&Cid>,
		edits: impl IntoIterator<Item = (FwdPath, Option<PackageFile>)>,
		backings: impl IntoIterator<Item = (FwdPath, Option<FolderBacking>)>,
	) -> Result<FolderEdit> {
		let edits = edits
			.into_iter()
			.map(|(path, file)| (path, FolderOp::File(file)))
			.chain(
				backings
					.into_iter()
					.map(|(path, backing)| (path, FolderOp::Backing(backing))),
			)
			.map(|(path, op)| {
				let names = path
					.segments()
					.into_iter()
					.map(PathSegment::parse)
					.collect::<Result<Vec<_>>>()?;
				if names.is_empty() {
					bevybail!("a package holds no file at its own root");
				}
				(names, op).xok()
			})
			.collect::<Result<Vec<_>>>()?;
		let mut edit = self
			.edit_folder(FwdPath::default(), root.cloned(), edits)
			.await?;
		// a record both dropped and written, or written for two folders
		// holding the same files, is written once
		let mut seen = HashSet::<Cid>::default();
		edit.written.retain(|record| seen.insert(record.cid()));
		edit.dropped.retain(|cid| seen.insert(cid.clone()));
		edit.xok()
	}

	/// [`edit`](Self::edit) of the one folder at `path`, held at `base`,
	/// each edit's names within it.
	fn edit_folder(
		&self,
		path: FwdPath,
		base: Option<Cid>,
		edits: Vec<(Vec<PathSegment>, FolderOp)>,
	) -> SendBoxedFuture<Result<FolderEdit>> {
		let this = self.clone();
		Box::pin(async move {
			let (mut folder, held) = match &base {
				Some(base) => this.folder(base).await?,
				None => default(),
			};
			let mut beneath = BTreeMap::<PathSegment, Vec<_>>::new();
			let mut files = Vec::new();
			let mut backings = Vec::new();
			for (mut names, op) in edits {
				let name = names.remove(0);
				match (names.is_empty(), op) {
					(false, op) => {
						beneath.entry(name).or_default().push((names, op))
					}
					(true, FolderOp::Backing(backing)) => {
						backings.push((name, backing))
					}
					(true, FolderOp::File(Some(file))) => {
						files.push((name, file))
					}
					(true, FolderOp::File(None)) => {
						if let Some(FolderChild::File(_)) = folder.0.get(&name)
						{
							folder.0.remove(&name);
						}
					}
				}
			}
			// each child folder edited, together
			let mut children = Vec::with_capacity(beneath.len());
			for (name, edits) in beneath {
				let base = match folder.0.get(&name) {
					Some(FolderChild::Folder(entry)) => entry.folder.clone(),
					// nothing is beneath a file to remove
					Some(FolderChild::File(_))
						if edits.iter().all(|(_, op)| op.is_removal()) =>
					{
						continue;
					}
					Some(FolderChild::File(_)) => bevybail!(
						"`{}` is a file, so it holds nothing beneath it",
						path.join_segment(&name)
					),
					None => None,
				};
				let edited =
					this.edit_folder(path.join_segment(&name), base, edits);
				children.push(async move {
					(name, edited.await?).xok::<BevyError>()
				});
			}
			let mut edit = FolderEdit::default();
			for (name, child) in
				async_ext::try_join_all_bounded(Self::IN_FLIGHT, children)
					.await?
			{
				let backing = match folder.0.remove(&name) {
					Some(FolderChild::Folder(entry)) => entry.backing,
					_ => None,
				};
				let entry = HeldFolder {
					folder: child.root,
					backing,
				};
				// a folder is its files and its store, so one with neither is
				// gone
				if !entry.is_empty() {
					folder.0.insert(name, FolderChild::Folder(entry));
				}
				edit.written.extend(child.written);
				edit.dropped.extend(child.dropped);
			}
			for (name, file) in files {
				if let Some(FolderChild::Folder(_)) = folder.0.get(&name) {
					bevybail!(
						"`{}` is a folder, so no file is written over it",
						path.join_segment(&name)
					);
				}
				folder.0.insert(name, FolderChild::File(file));
			}
			for (name, backing) in backings {
				let folder_at = match folder.0.remove(&name) {
					Some(FolderChild::File(_)) => bevybail!(
						"`{}` is a file, so it has no store of its own",
						path.join_segment(&name)
					),
					Some(FolderChild::Folder(entry)) => entry.folder,
					None => None,
				};
				let entry = HeldFolder {
					folder: folder_at,
					backing,
				};
				if !entry.is_empty() {
					folder.0.insert(name, FolderChild::Folder(entry));
				}
			}
			if folder.0.is_empty() {
				edit.dropped.extend(held);
				return edit.xok();
			}
			let records = folder.records()?;
			edit.root = Some(records.cid.clone());
			if edit.root == base {
				return edit.xok();
			}
			let made = records
				.records
				.iter()
				.map(|record| record.cid())
				.collect::<HashSet<_>>();
			edit.dropped.extend(
				held.iter().filter(|cid| !made.contains(*cid)).cloned(),
			);
			edit.written.extend(
				records
					.records
					.into_iter()
					.filter(|record| !held.contains(&record.cid())),
			);
			edit.xok()
		})
	}

	/// Write the tree holding `files`, the root a record then names, `None`
	/// where there are none.
	pub async fn write_files(
		&self,
		files: FileIndex,
	) -> Result<Option<RootFolder>> {
		let edit = self
			.edit(
				None,
				files.0.into_iter().map(|(path, file)| (path, Some(file))),
			)
			.await?;
		self.write(&edit.written).await?;
		edit.root.map(RootFolder).xok()
	}

	/// Write each of `records` not already here, answering those that were.
	pub async fn write(
		&self,
		records: &[Rkeyed<AtprotoValue>],
	) -> Result<Vec<Rkeyed<AtprotoValue>>> {
		let found = self
			.pds
			.create_records(&FolderRecord::COLLECTION, records.to_vec())
			.await?;
		let mut kept = self.records.write().unwrap();
		for record in records {
			kept.insert(
				record.cid(),
				Arc::new((**record).clone().into_serde()?),
			);
		}
		found.xok()
	}

	/// Write `edit`'s folders, then `body` naming its root as a `T`, where
	/// `precondition` holds of the record there, retiring what the record's
	/// edits have dropped once there is enough of it, see the [type
	/// docs](Self). `body` carries the [`DroppedFolders`] of the version it
	/// was edited from.
	///
	/// ## Errors
	/// A [`RecordConflict`] where the record moved, its folders already
	/// written: read it again, and edit what it names now.
	pub async fn swap<T: EntityCollection>(
		&self,
		mut body: EntityBodyRecord,
		edit: &FolderEdit,
		precondition: Precondition,
	) -> Result<StrongRef> {
		let found = self.write(&edit.written).await?;
		match &edit.root {
			Some(root) => body.insert(&RootFolder(root.clone()))?,
			None => {
				body.remove(&RootFolder::DEF);
			}
		}
		let listed = body.try_get::<DroppedFolders>()?.unwrap_or_default();
		let retiring = match listed.folders.len() < Self::RETIRE_AFTER {
			true => None,
			false => {
				Some(self.retirable(&listed.folders, edit.root.as_ref()).await?)
			}
		};
		// what stays listed: what is not deleted now, what this edit
		// dropped, and never what it names again
		let written = edit
			.written
			.iter()
			.map(|record| record.cid())
			.collect::<HashSet<_>>();
		let mut seen = HashSet::<Cid>::default();
		let mut dropped = match &retiring {
			Some(retiring) => DroppedFolders {
				folders: retiring.kept.clone(),
				blobs: retiring.blobs.clone(),
			},
			None => listed,
		};
		dropped.folders.extend(edit.dropped.iter().cloned());
		dropped
			.folders
			.retain(|cid| !written.contains(cid) && seen.insert(cid.clone()));
		dropped.folders.truncate(Self::MAX_LISTED);
		match dropped.is_empty() {
			true => {
				body.remove(&DroppedFolders::DEF);
			}
			false => body.insert(&dropped)?,
		}
		let record = T::accept(body)?;
		let swapped = self
			.pds
			.put_record_if(
				&T::COLLECTION,
				Rkeyed::new(
					record.rkey().clone(),
					AtprotoValue::from(record.body().clone()),
				),
				precondition,
			)
			.await?;
		self.restore(&found).await?;
		// the write has landed, so failing to tidy after it fails nothing
		if let Some(retiring) = retiring
			&& let Err(err) = self.retire(retiring).await
		{
			warn!("folders left behind were not deleted: {err}");
		}
		swapped.xok()
	}

	/// Delete the `T` `record`, where it is as it was read, with every folder
	/// of its tree, and each its edits dropped, that no other record reaches,
	/// their blobs going with them. One that another keeps, ie a release that
	/// froze it, stays whole.
	///
	/// The record goes last, listing what is deleted until it is, so one cut
	/// short is finished by another, as far as a record lists folders
	/// (`MAX_LISTED`).
	///
	/// ## Errors
	/// A [`RecordConflict`] where the record moved.
	pub async fn remove<T: EntityCollection>(
		&self,
		record: &TreeRecord,
	) -> Result {
		let mut body = record.body.clone();
		let rkey = record.record.uri.rkey();
		let mut listed = body
			.try_get::<DroppedFolders>()?
			.unwrap_or_default()
			.folders
			.into_iter()
			.collect::<HashSet<_>>();
		if let Some(root) = &record.tree.root {
			listed.extend(
				self.records_of(root)
					.await?
					.iter()
					.map(|folder| folder.cid()),
			);
		}
		// it reaches nothing from here on, and lists what it did
		body.remove(&RootFolder::DEF);
		let mut latest = record.record.cid.clone();
		let mut hold = async |listed: &HashSet<Cid>, blobs: Vec<BlobRef>| {
			body.insert(&DroppedFolders {
				folders: listed
					.iter()
					.take(Self::MAX_LISTED)
					.cloned()
					.collect(),
				blobs,
			})?;
			latest = self
				.pds
				.put_record_if(
					&T::COLLECTION,
					Rkeyed::new(rkey.clone(), AtprotoValue::from(body.clone())),
					Precondition::Matches(latest.clone()),
				)
				.await?
				.cid;
			OK
		};
		hold(&listed, Vec::new()).await?;
		loop {
			let folders = listed.iter().cloned().collect::<Vec<_>>();
			let retiring = self.retirable(&folders, None).await?;
			if retiring.deleted.is_empty() {
				break;
			}
			// one a record comes to name as it goes is put back whole
			hold(&listed, retiring.blobs.clone()).await?;
			// one written meanwhile is another's, whose record is to name it
			listed.retain(|cid| retiring.kept.contains(cid));
			self.retire(retiring).await?;
		}
		self.pds
			.delete_record_if(
				&T::COLLECTION,
				rkey,
				Precondition::Matches(latest),
			)
			.await
	}

	/// Write again each of `records` no longer here.
	async fn restore(&self, records: &[Rkeyed<AtprotoValue>]) -> Result {
		async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			records.iter().map(|record| async move {
				if self
					.pds
					.get_record(&FolderRecord::COLLECTION, record.rkey())
					.await?
					.is_none()
				{
					self.pds
						.put_record(&FolderRecord::COLLECTION, record.clone())
						.await?;
				}
				OK
			}),
		)
		.await?;
		OK
	}

	/// The root of every branch, package, release and backup of this repo.
	async fn roots(&self) -> Result<HashSet<Cid>> {
		let mut roots = HashSet::default();
		for collection in [
			BranchRecord::COLLECTION,
			PackageRecord::COLLECTION,
			ReleaseRecord::COLLECTION,
			BackupRecord::COLLECTION,
		] {
			for entry in self.pds.list_records(&collection).await? {
				roots.extend(Self::roots_of(&entry.value.try_into()?)?);
			}
		}
		roots.xok()
	}

	/// The root of every tree the branch, package, release or backup record
	/// `body` keeps: its own, and each a release froze.
	pub fn roots_of(body: &EntityBodyRecord) -> Result<Vec<Cid>> {
		body.try_get::<RootFolder>()?
			.map(|root| root.0)
			.into_iter()
			.chain(
				body.try_get::<FrozenFolders>()?
					.unwrap_or_default()
					.0
					.into_values(),
			)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Which folders a swap to `root` may delete, those of `listed` nothing
	/// reaches, as many as it can hold the blobs of, and which it lists
	/// instead: the rest, and those neither reached nor listed.
	async fn retirable(
		&self,
		listed: &[Cid],
		root: Option<&Cid>,
	) -> Result<Retiring> {
		let roots = self.roots().await?;
		let (reached, reached_blobs) =
			self.reached(roots.iter().chain(root).cloned()).await?;
		let listed = listed.iter().collect::<HashSet<_>>();
		let mut retiring = Retiring { roots, ..default() };
		let mut held = HashSet::<Cid>::default();
		for found in self.pds.list_refs().await? {
			if found.uri.collection() != &FolderRecord::COLLECTION
				|| reached.contains(&found.cid)
			{
				continue;
			}
			if !listed.contains(&found.cid)
				|| retiring.blobs.len() >= Self::MAX_HELD_BLOBS
			{
				retiring.kept.push(found.cid);
				continue;
			}
			let record = match self.record(&found.cid).await {
				Ok(record) => record,
				// another swap deleted it first
				Err(err) if err.downcast_ref::<FolderMissing>().is_some() => {
					continue;
				}
				Err(err) => return Err(err),
			};
			retiring.blobs.extend(
				record
					.files
					.iter()
					.map(|child| &child.file.blob)
					.filter(|blob| {
						!reached_blobs.contains(&blob.cid)
							&& held.insert(blob.cid.clone())
					})
					.cloned(),
			);
			retiring.deleted.push(record.rkeyed()?);
		}
		retiring.xok()
	}

	/// Delete what `retiring` found nothing reaching, putting back any a
	/// root swapped meanwhile reaches.
	async fn retire(&self, retiring: Retiring) -> Result {
		let deleted = retiring
			.deleted
			.iter()
			.map(|record| (record.cid(), record))
			.collect::<HashMap<_, _>>();
		for batch in
			RecordWrite::batches(retiring.deleted.iter().map(|record| {
				RecordWrite::Delete {
					collection: FolderRecord::COLLECTION,
					rkey: record.rkey().clone(),
				}
			})) {
			self.pds.apply_writes(batch).await?;
		}
		{
			let mut kept = self.records.write().unwrap();
			for cid in deleted.keys() {
				kept.remove(cid);
			}
		}
		let moved = self
			.roots()
			.await?
			.into_iter()
			.filter(|root| !retiring.roots.contains(root))
			.collect::<Vec<_>>();
		if moved.is_empty() {
			return OK;
		}
		// walk what the moved roots reach, putting back what is missing
		let mut level = moved;
		let mut seen = HashSet::<Cid>::default();
		while let Some(cid) = level.pop() {
			if !seen.insert(cid.clone()) {
				continue;
			}
			if let Some(record) = deleted.get(&cid) {
				self.restore(core::slice::from_ref(*record)).await?;
			}
			level.extend(self.record(&cid).await?.children().cloned());
		}
		OK
	}
}

/// What a swap found to retire.
#[derive(Debug, Default)]
struct Retiring {
	/// Every root as it was found.
	roots: HashSet<Cid>,
	/// Folders a record listed as dropped that nothing reaches, as they were
	/// before they are deleted, to put back.
	deleted: Vec<Rkeyed<AtprotoValue>>,
	/// The blobs of those that nothing reached names.
	blobs: Vec<BlobRef>,
	/// Folders nothing reaches, left for a later swap.
	kept: Vec<Cid>,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::exports::futures_lite::future::zip;
	use beet_core::prelude::*;

	const RKEY: Rkey = rkey!("todos:main");

	/// A package space with nothing in it.
	async fn space() -> Pds {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space
	}

	/// An edit writing `text` at `path`.
	fn file(path: &str, text: &str) -> (FwdPath, Option<PackageFile>) {
		(
			FwdPath::new(path).unwrap(),
			Some(PackageFile::new(BlobRef::of(
				text.as_bytes(),
				MediaType::Text,
			))),
		)
	}

	/// Upload what `files` hold, so a record may name it.
	async fn upload(space: &Pds, texts: &[&str]) {
		for text in texts {
			space
				.upload_blob(text.as_bytes().to_vec(), MediaType::Text)
				.await
				.unwrap();
		}
	}

	fn body<T: AtprotoRecord>() -> EntityBodyRecord {
		EntityBodyRecord::new(T::COLLECTION)
			.with(&Provenance {
				created: Timestamp::default(),
				..default()
			})
			.unwrap()
			.with(&Package::implicit("todos"))
			.unwrap()
			.with(&Branch::new(
				PackageName::parse("todos").unwrap(),
				BranchName::MAIN,
			))
			.unwrap()
			.with(&SourceBranch(StrongRef {
				uri: AtUri::new(
					Did::parse("did:web:localhost").unwrap(),
					BranchRecord::COLLECTION,
					RKEY,
				),
				cid: Cid::raw(b"branch"),
			}))
			.unwrap()
	}

	/// Edit the `T` at [`RKEY`], created where there is none, answering what
	/// the edit made.
	async fn commit<T: EntityCollection + AtprotoRecord>(
		folders: &FolderStore,
		edits: impl IntoIterator<Item = (FwdPath, Option<PackageFile>)>,
	) -> FolderEdit {
		let found = folders.read(&T::COLLECTION, &RKEY).await.unwrap();
		let root = found.as_ref().and_then(|found| found.tree.root.clone());
		let edit = folders.edit(root.as_ref(), edits).await.unwrap();
		let (body, precondition) = match found {
			Some(found) => {
				(found.body, Precondition::Matches(found.record.cid))
			}
			None => (body::<T>(), Precondition::Absent),
		};
		folders.swap::<T>(body, &edit, precondition).await.unwrap();
		edit
	}

	/// The cid of every folder record the repo holds.
	async fn held(space: &Pds) -> HashSet<Cid> {
		space
			.list_refs()
			.await
			.unwrap()
			.into_iter()
			.filter(|found| found.uri.collection() == &FolderRecord::COLLECTION)
			.map(|found| found.cid)
			.collect()
	}

	/// A folder given a store of its own is listed with it, whatever is
	/// edited around and beneath it, and one without files or a store is
	/// gone.
	#[beet_core::test]
	async fn a_folder_names_its_store() {
		let space = space().await;
		upload(&space, &["seed", "main"]).await;
		let folders = FolderStore::new(space);
		let threads = fwd_path!("home/threads");
		let backing = FolderBacking {
			store: "threads".into(),
			backup: Rkey::digest("threads"),
		};
		let edit =
			async |root: Option<&Cid>, files: Vec<_>, backings: Vec<_>| {
				let edit = folders.edit_backed(root, files, backings).await?;
				folders.write(&edit.written).await?;
				edit.root.xok::<BevyError>()
			};
		let backed = [(threads.clone(), Some(backing.clone()))];
		// with no file of its own, then a seed beneath it, then without
		let bare = edit(None, vec![file("main.bsx", "main")], backed.to_vec())
			.await
			.unwrap();
		let tree = folders.tree(bare.as_ref()).await.unwrap();
		tree.backings.get(&threads).xpect_eq(Some(&backing));
		tree.files.paths().count().xpect_eq(1);
		folders
			.list_folder(bare.as_ref(), &fwd_path!("home"))
			.await
			.unwrap()
			.folders
			.xpect_empty();
		let seed = file("home/threads/a.md", "seed");
		let seeded = edit(bare.as_ref(), vec![seed.clone()], vec![])
			.await
			.unwrap();
		let tree = folders.tree(seeded.as_ref()).await.unwrap();
		tree.backings.get(&threads).xpect_eq(Some(&backing));
		tree.files.paths().count().xpect_eq(2);
		edit(seeded.as_ref(), vec![(seed.0.clone(), None)], vec![])
			.await
			.unwrap()
			.xpect_eq(bare.clone());

		// the store taken from it leaves its files, and nothing where it has
		// none
		let plain =
			edit(seeded.as_ref(), vec![], vec![(threads.clone(), None)])
				.await
				.unwrap();
		plain.xpect_eq(
			edit(None, vec![file("main.bsx", "main"), seed], vec![])
				.await
				.unwrap(),
		);
		edit(bare.as_ref(), vec![], vec![(threads, None)])
			.await
			.unwrap()
			.xpect_eq(
				edit(None, vec![file("main.bsx", "main")], vec![])
					.await
					.unwrap(),
			);
		// a file has none
		edit(bare.as_ref(), vec![], vec![(
			fwd_path!("main.bsx"),
			Some(backing),
		)])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("is a file");
	}

	/// One set of files is one root, however and in whatever order it was
	/// written, a large folder among them.
	#[beet_core::test]
	async fn any_order_gives_one_root() {
		let files = (0..600)
			.map(|index| file(&format!("notes/{index}.md"), "note"))
			.chain([file("main.bsx", "main"), file("a/b/c.md", "deep")])
			.collect::<Vec<_>>();
		let space = space().await;
		upload(&space, &["note", "main", "deep"]).await;
		let folders = FolderStore::new(space);
		let whole = folders
			.edit(None, files.clone())
			.await
			.unwrap()
			.root
			.unwrap();
		// in runs, last first, beside one then removed
		let mut root = None;
		for run in files.rchunks(97) {
			let edit = folders
				.edit(
					root.as_ref(),
					run.iter().cloned().chain([file("a/gone.md", "note")]),
				)
				.await
				.unwrap();
			folders.write(&edit.written).await.unwrap();
			root = edit.root;
		}
		let edit = folders
			.edit(root.as_ref(), [(fwd_path!("a/gone.md"), None)])
			.await
			.unwrap();
		edit.root.xpect_eq(Some(whole));
	}

	/// An edit writes one record for each folder above the file, whatever
	/// else the package holds, and drops as many.
	#[beet_core::test]
	async fn an_edit_writes_the_folders_above_it() {
		let space = space().await;
		upload(&space, &["one", "two"]).await;
		let folders = FolderStore::new(space);
		commit::<BranchRecord>(
			&folders,
			(0..20)
				.flat_map(|folder| {
					(0..20).map(move |index| {
						file(&format!("{folder}/deep/{index}.md"), "one")
					})
				})
				.chain([file("main.bsx", "one")]),
		)
		.await;
		let edit =
			commit::<BranchRecord>(&folders, [file("7/deep/3.md", "two")])
				.await;
		edit.written.len().xpect_eq(3);
		edit.dropped.len().xpect_eq(3);
		let edit =
			commit::<BranchRecord>(&folders, [file("main.bsx", "two")]).await;
		edit.written.len().xpect_eq(1);
	}

	/// A path that is both a file and a folder is refused, and emptying a
	/// folder leaves none.
	#[beet_core::test]
	async fn a_folder_is_its_files() {
		let space = space().await;
		upload(&space, &["one"]).await;
		let folders = FolderStore::new(space);
		let root = commit::<BranchRecord>(&folders, [
			file("docs/a.md", "one"),
			file("main.bsx", "one"),
		])
		.await
		.root;
		folders
			.edit(root.as_ref(), [file("main.bsx/a.md", "one")])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`main.bsx` is a file");
		folders
			.edit(root.as_ref(), [file("docs", "one")])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`docs` is a folder");
		let edit =
			commit::<BranchRecord>(&folders, [(fwd_path!("docs/a.md"), None)])
				.await;
		folders
			.list_folder(edit.root.as_ref(), &fwd_path!(""))
			.await
			.unwrap()
			.xpect_eq(BlobFolder {
				folders: default(),
				files: vec!["main.bsx".into()],
			});
		commit::<BranchRecord>(&folders, [(fwd_path!("main.bsx"), None)])
			.await
			.root
			.xpect_none();
	}

	/// What a package's edits leave behind is deleted: many edits later the
	/// repo holds the folders in use and no more than one pass's worth
	/// beside them, a failed write's among those deleted, while a release's
	/// folders stay as long as it does.
	#[beet_core::test]
	async fn unreached_folders_are_deleted() {
		let space = space().await;
		let texts = (0..FolderStore::RETIRE_AFTER + 8)
			.map(|index| index.to_string())
			.collect::<Vec<_>>();
		upload(
			&space,
			&texts.iter().map(String::as_str).collect::<Vec<_>>(),
		)
		.await;
		let folders = FolderStore::new(space.clone());
		let released =
			commit::<BranchRecord>(&folders, [file("docs/note.md", "0")]).await;
		folders
			.swap::<ReleaseRecord>(
				body::<ReleaseRecord>(),
				&released,
				Precondition::Absent,
			)
			.await
			.unwrap();
		// a write that failed before its record named it
		let orphan = folders.edit(None, [file("lost.md", "1")]).await.unwrap();
		folders.write(&orphan.written).await.unwrap();
		// two folders an edit, so a pass every half as many, twice over
		for text in &texts[1..] {
			commit::<BranchRecord>(&folders, [file("docs/note.md", text)])
				.await;
		}
		let held = held(&space).await;
		(held.len() <= FolderStore::RETIRE_AFTER + 8).xpect_true();
		held.contains(orphan.root.as_ref().unwrap()).xpect_false();
		// both trees still read, by a reader keeping nothing
		let fresh = FolderStore::new(space);
		fresh
			.tree(released.root.as_ref())
			.await
			.unwrap()
			.files
			.xpect_eq(FileIndex(
				[file("docs/note.md", "0")]
					.into_iter()
					.map(|(path, file)| (path, file.unwrap()))
					.collect(),
			));
		fresh
			.read(&BranchRecord::COLLECTION, &RKEY)
			.await
			.unwrap()
			.unwrap()
			.tree
			.files
			.blob(&fwd_path!("docs/note.md"))
			.unwrap()
			.xpect_eq(BlobRef::of(
				texts.last().unwrap().as_bytes(),
				MediaType::Text,
			));
	}

	/// A repo whose branch lists enough dropped folders that its next swap
	/// deletes them, the one holding `note.md` as `kept` among them.
	async fn about_to_retire() -> Pds {
		let space = space().await;
		upload(&space, &["kept", "next", "last"]).await;
		let folders = FolderStore::new(space.clone());
		commit::<BranchRecord>(&folders, [file("note.md", "kept")]).await;
		commit::<BranchRecord>(&folders, [file("note.md", "next")]).await;
		let mut found = folders
			.read(&BranchRecord::COLLECTION, &RKEY)
			.await
			.unwrap()
			.unwrap();
		let mut dropped = found.body.get::<DroppedFolders>().unwrap();
		dropped.folders.extend(
			(0..FolderStore::RETIRE_AFTER)
				.map(|index| Cid::raw(index.to_string().as_bytes())),
		);
		found.body.insert(&dropped).unwrap();
		space
			.put(&BranchRecord::accept(found.body).unwrap().rkeyed())
			.await
			.unwrap();
		space
	}

	/// The package record of `space` reads whole.
	async fn package_reads(space: &Pds) {
		FolderStore::new(space.clone())
			.read(&PackageRecord::COLLECTION, &RKEY)
			.await
			.unwrap()
			.unwrap()
			.tree
			.files
			.blob(&fwd_path!("note.md"))
			.unwrap()
			.xpect_eq(BlobRef::of(b"kept", MediaType::Text));
	}

	/// A write that found its folder there, deleted before the write named
	/// it, puts it back.
	#[beet_core::test]
	async fn a_write_in_flight_keeps_its_folders() {
		let space = about_to_retire().await;
		let (gated, gate) = space.gated(PackageRecord::COLLECTION);
		let writer = FolderStore::new(gated);
		let retiring = FolderStore::new(space.clone());
		zip(
			commit::<PackageRecord>(&writer, [file("note.md", "kept")]),
			async {
				gate.arrived().await;
				commit::<BranchRecord>(&retiring, [file("note.md", "last")])
					.await;
				gate.open();
			},
		)
		.await;
		package_reads(&space).await;
	}

	/// A pass that finds a folder unreached, named before it is deleted,
	/// puts it back.
	#[beet_core::test]
	async fn a_pass_puts_back_what_was_named_since() {
		let space = about_to_retire().await;
		// the branch's own new folder is written ahead, so what waits at the
		// gate is the pass's delete
		let last = FolderStore::new(space.clone())
			.edit(None, [file("note.md", "last")])
			.await
			.unwrap();
		FolderStore::new(space.clone())
			.write(&last.written)
			.await
			.unwrap();
		let (gated, gate) = space.gated(FolderRecord::COLLECTION);
		let retiring = FolderStore::new(gated);
		let writer = FolderStore::new(space.clone());
		let found = retiring
			.read(&BranchRecord::COLLECTION, &RKEY)
			.await
			.unwrap()
			.unwrap();
		zip(
			async {
				retiring
					.swap::<BranchRecord>(
						found.body,
						&FolderEdit {
							root: last.root.clone(),
							..default()
						},
						Precondition::Matches(found.record.cid),
					)
					.await
					.unwrap();
			},
			async {
				gate.arrived().await;
				commit::<PackageRecord>(&writer, [file("note.md", "kept")])
					.await;
				gate.open();
			},
		)
		.await;
		package_reads(&space).await;
	}

	/// Folders altered under their cid are refused, named by both.
	#[beet_core::test]
	async fn refuses_an_altered_folder() {
		let space = space().await;
		upload(&space, &["one", "two"]).await;
		let folders = FolderStore::new(space.clone());
		let root = commit::<BranchRecord>(&folders, [file("a.md", "one")])
			.await
			.root
			.unwrap();
		let other = folders.edit(None, [file("a.md", "two")]).await.unwrap();
		let altered = other.written[0].clone();
		space
			.put_record(
				&FolderRecord::COLLECTION,
				Rkeyed::new(Rkey::from(&root), (*altered).clone()),
			)
			.await
			.unwrap();
		FolderStore::new(space)
			.tree(Some(&root))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(root.as_str())
			.xpect_contains(altered.cid().as_str());
	}

	/// A folder's backup keeps what it names, though a branch that held the
	/// same retires it.
	#[beet_core::test]
	async fn a_branch_retires_no_backup() {
		let space = about_to_retire().await;
		let folders = FolderStore::new(space.clone());
		let edit = folders.edit(None, [file("note.md", "kept")]).await.unwrap();
		let folder = BackupOf::new(
			PackageName::parse("todos").unwrap(),
			fwd_path!("threads"),
		);
		folders
			.swap::<BackupRecord>(
				EntityBodyRecord::new(BackupRecord::COLLECTION)
					.with(&Provenance::default())
					.unwrap()
					.with(&folder)
					.unwrap(),
				&edit,
				Precondition::Absent,
			)
			.await
			.unwrap();
		commit::<BranchRecord>(&folders, [file("note.md", "last")]).await;
		FolderStore::new(space)
			.read(&BackupRecord::COLLECTION, &folder.rkey())
			.await
			.unwrap()
			.unwrap()
			.tree
			.files
			.blob(&fwd_path!("note.md"))
			.unwrap()
			.xpect_eq(BlobRef::of(b"kept", MediaType::Text));
	}
}
