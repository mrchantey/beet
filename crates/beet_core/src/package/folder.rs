//! A package's tree of folders: [`FolderRecord`], one folder as its repo
//! holds it, [`Folder`], the same whole and by name, [`RootFolder`], the
//! folder a branch, a package or a release names, and [`DroppedFolders`],
//! those its edits left behind.
//!
//! A folder lists only its direct children, files and folders alike, and is
//! keyed by its content, as git's tree is. A child folder and a scene are
//! named by content key alone, never by an address holding a did or a space,
//! so a folder is the same bytes in every repo it is copied to. The tree is
//! the only index of a package its repo holds: a reader wanting every path at
//! once builds a [`FileIndex`] of its own.
//!
//! A folder with a store of its own is opaque here: its entry names that store
//! and the folder's backup ([`FolderBacking`]) and none of the documents the
//! store holds, so what is written there changes nothing of the package. What
//! its files list is its seed.
//!
//! # Parts
//!
//! A folder whose entries outgrow [`Folder::PART_SIZE`] is written as parts,
//! each a [`FolderRecord`] holding a run of its entries by name, beneath one
//! naming them. Where it is cut is a function of the entries alone, by the
//! hash of each name as atproto's own tree draws its boundaries: a run too
//! large is cut before its entry of least hash, and each side again until
//! every run fits. So the same entries give the same records whatever order
//! they were written in, and an edit moves only the cuts of the run it lands
//! in.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
#[cfg(feature = "dag_cbor")]
use sha2::Digest;
#[cfg(feature = "dag_cbor")]
use sha2::Sha256;

/// `org.beet.core#rootFolder`, on a branch record, a package record and a
/// release: the [`FolderRecord`] its tree of files starts at, by content key.
/// Absent where the package holds no file.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, LexiconDef, Serialize, Deserialize)]
pub struct RootFolder(pub Cid);

/// `org.beet.core#droppedFolders`, on a branch record and a package record:
/// the folders its edits stopped naming, waiting to be deleted once nothing
/// else in the space is found naming them.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct DroppedFolders {
	/// The folders, by content key.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub folders: Vec<Cid>,
	/// The blobs only the folders last deleted named, held here until the
	/// next are, so a write that named one of those folders as it went can
	/// put it back whole: a repo drops a blob with the last record naming it.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub blobs: Vec<BlobRef>,
}

impl DroppedFolders {
	/// Whether there is nothing to delete, nor anything held for what was.
	pub fn is_empty(&self) -> bool {
		self.folders.is_empty() && self.blobs.is_empty()
	}
}

/// `org.beet.folder`: one folder of a package, or one part of a large one,
/// rkey its own cid. Two branches or releases whose folder holds the same
/// files name the same record, and a [`BlobRef`] here is what keeps a file's
/// blob retained. Each list is in name order.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
pub struct FolderRecord {
	/// The folders directly within, by name.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub folders: Vec<ChildFolder>,
	/// The files directly within, by name.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub files: Vec<ChildFile>,
	/// The parts holding this folder's entries, for one too large to list
	/// them itself.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub parts: Vec<FolderPart>,
}

/// A folder within a [`FolderRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct ChildFolder {
	/// Its name.
	pub name: PathSegment,
	/// Its record's cid, which is its rkey, absent where the package holds no
	/// file beneath it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub folder: Option<Cid>,
	/// What holds its documents, for a folder with a store of its own, the
	/// files beneath it then its seed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub backing: Option<FolderBacking>,
}

/// The store of a folder with one of its own, as its package's tree names it.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct FolderBacking {
	/// The store, by the name the package's entry gives it, so one package
	/// runs on a file at home and in a cloud deployed.
	pub store: SmolStr,
	/// Its latest [`BackupRecord`], by the rkey no backup changes, there once
	/// it is first backed up.
	pub backup: Rkey,
}

/// `org.beet.core#backedFolders`, hoisted from the declarations an entry holds
/// that give a folder a store of its own: each folder and the name of its
/// store. A compile writes them into the package's tree ([`FolderBacking`]).
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct BackedFolders(pub BTreeMap<FwdPath, SmolStr>);

impl BackedFolders {
	/// Add the folder at `path`, kept in `store`.
	///
	/// ## Errors
	/// Errors where it is within another, holds another or is one already,
	/// since a document has one store.
	pub fn insert(&mut self, path: FwdPath, store: SmolStr) -> Result {
		if let Some(other) = self.0.keys().find(|other| {
			path.strip_prefix(other).is_some()
				|| other.strip_prefix(&path).is_some()
		}) {
			bevybail!(
				"the folders `{other}` and `{path}` each have a store, and a \
				 document has one: declare one of them"
			);
		}
		self.0.insert(path, store);
		OK
	}

	/// What the tree of `package` says of each folder.
	pub fn backings(
		&self,
		package: &PackageName,
	) -> BTreeMap<FwdPath, FolderBacking> {
		self.0
			.iter()
			.map(|(path, store)| {
				(path.clone(), FolderBacking {
					store: store.clone(),
					backup: BackupOf::new(package.clone(), path.clone()).rkey(),
				})
			})
			.collect()
	}
}

/// A file within a [`FolderRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct ChildFile {
	/// Its name, extension kept, so `Card.bsx` and `Card.md` are two files.
	pub name: PathSegment,
	/// What the package holds of it.
	pub file: PackageFile,
}

/// A run of a large folder's entries, held by a record of its own.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct FolderPart {
	/// The first name within.
	pub first: PathSegment,
	/// The part's record, a [`FolderRecord`] by its cid.
	pub part: Cid,
}

/// A file of a package: its blob, and in a compiled package what its
/// document compiled to. A file whose media type has a parser is a document
/// and compiles into a scene; any other is loaded as its blob.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct PackageFile {
	/// Its bytes.
	pub blob: BlobRef,
	/// The scene it compiled to, absent for a plain file and in a branch,
	/// which holds nothing compiled.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub scene: Option<SceneRef>,
	/// Everything one round trip fetches when it is a load root.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub load: Option<LoadSet>,
}

impl PackageFile {
	/// A plain file, or a document not compiled.
	pub fn new(blob: BlobRef) -> Self {
		Self {
			blob,
			scene: None,
			load: None,
		}
	}
}

impl AtprotoRecord for FolderRecord {
	const COLLECTION: Nsid = nsid!("org.beet.folder");
}

// a record is named by its canonical encoding
#[cfg(feature = "dag_cbor")]
impl FolderRecord {
	/// The record as written, at the rkey its content derives.
	pub fn rkeyed(&self) -> Result<Rkeyed<AtprotoValue>> {
		let value =
			AtprotoValue::from_serde(self)?.into_record(&Self::COLLECTION)?;
		Rkeyed::new(Rkey::from(&value.cid()), value).xok()
	}

	/// The record `value` holds, refused where it is not the one `cid`
	/// names.
	///
	/// ## Errors
	/// Errors naming both cids where they differ, and when it is no folder
	/// record.
	pub fn verified(cid: &Cid, value: AtprotoValue) -> Result<Self> {
		let found = value.cid();
		if &found != cid {
			bevybail!("the folder {cid} was answered as {found}");
		}
		value.into_serde()
	}
}

impl FolderRecord {
	/// The blob of each file directly within.
	pub fn blobs(&self) -> impl Iterator<Item = &Cid> {
		self.files.iter().map(|child| &child.file.blob.cid)
	}

	/// The records this one names: its child folders' and its parts'.
	pub fn children(&self) -> impl Iterator<Item = &Cid> {
		self.parts.iter().map(|part| &part.part).chain(
			self.folders
				.iter()
				.filter_map(|child| child.folder.as_ref()),
		)
	}
}

/// What a [`Folder`] holds at a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChild {
	/// A file.
	File(PackageFile),
	/// A folder.
	Folder(HeldFolder),
}

/// A folder as the one holding it lists it: its record and its backing, one
/// of them at least.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HeldFolder {
	/// Its record's cid, `None` where the package holds no file beneath it.
	pub folder: Option<Cid>,
	/// What holds its documents, where it has a store of its own.
	pub backing: Option<FolderBacking>,
}

impl HeldFolder {
	/// The folder of the package's own tree at `folder`.
	pub fn new(folder: Cid) -> Self {
		Self {
			folder: Some(folder),
			backing: None,
		}
	}

	/// Whether there is nothing to list.
	pub fn is_empty(&self) -> bool {
		self.folder.is_none() && self.backing.is_none()
	}
}

/// A folder whole, its entries by name whatever parts its records split them
/// into.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Folder(pub BTreeMap<PathSegment, FolderChild>);

/// A [`Folder`] as its repo holds it.
#[cfg(feature = "dag_cbor")]
#[derive(Debug, Clone, PartialEq)]
pub struct FolderRecords {
	/// The record naming the folder.
	pub cid: Cid,
	/// Every record it is held in, each after those it names, so its own is
	/// last.
	pub records: Vec<Rkeyed<AtprotoValue>>,
}

impl Folder {
	/// Take in the entries `record` lists itself, its parts the caller's to
	/// read.
	pub fn extend(&mut self, record: FolderRecord) {
		self.0.extend(record.folders.into_iter().map(|child| {
			(
				child.name,
				FolderChild::Folder(HeldFolder {
					folder: child.folder,
					backing: child.backing,
				}),
			)
		}));
		self.0.extend(
			record
				.files
				.into_iter()
				.map(|child| (child.name, FolderChild::File(child.file))),
		);
	}
}

#[cfg(feature = "dag_cbor")]
impl Folder {
	/// The most bytes of entries one record holds before the folder is
	/// written in parts: small enough that an edit in a large folder rewrites
	/// little, and far beneath what a PDS stores.
	pub const PART_SIZE: usize = 64 * 1024;
	/// The most bytes one entry encodes to, an entry never being split: well
	/// beneath the request a PDS takes once written as json.
	pub const MAX_ENTRY: usize = 512 * 1024;

	/// The records holding this folder.
	///
	/// ## Errors
	/// Errors naming an entry too large for a record.
	pub fn records(&self) -> Result<FolderRecords> {
		let mut entries = Vec::with_capacity(self.0.len());
		for (name, entry) in &self.0 {
			let mut record = FolderRecord::default();
			match entry {
				FolderChild::File(file) => record.files.push(ChildFile {
					name: name.clone(),
					file: file.clone(),
				}),
				FolderChild::Folder(entry) => {
					record.folders.push(ChildFolder {
						name: name.clone(),
						folder: entry.folder.clone(),
						backing: entry.backing.clone(),
					})
				}
			}
			let size = record.size()?;
			if size > Self::MAX_ENTRY {
				bevybail!(
					"`{name}` takes {size} bytes to list in its folder, over \
					 the {} one entry may: shorten its frontmatter",
					Self::MAX_ENTRY
				);
			}
			entries.push((name, size, record));
		}
		let mut records = Vec::new();
		// each level's runs become the entries of the one above, until one
		// record holds them all
		loop {
			let sizes = entries
				.iter()
				.map(|(name, size, _)| (*name, *size))
				.collect::<Vec<_>>();
			let runs = Self::runs(&sizes);
			let single = runs.len() == 1;
			let mut rest = entries.into_iter();
			let mut above = Vec::with_capacity(runs.len());
			for len in runs {
				let mut first = None;
				let mut merged = FolderRecord::default();
				for (name, _, record) in rest.by_ref().take(len) {
					first.get_or_insert(name);
					merged.folders.extend(record.folders);
					merged.files.extend(record.files);
					merged.parts.extend(record.parts);
				}
				let record = merged.rkeyed()?;
				let cid = record.cid();
				records.push(record);
				if single {
					return FolderRecords { cid, records }.xok();
				}
				let first =
					first.expect("a run cut from a folder holds a name");
				let part = FolderRecord {
					parts: vec![FolderPart {
						first: first.clone(),
						part: cid,
					}],
					..default()
				};
				above.push((first, part.size()?, part));
			}
			entries = above;
		}
	}

	/// How many entries each run holds, `entries` each a name and the bytes
	/// it takes: one run where they fit, else cut before the entry of least
	/// hash, and each side again.
	fn runs(entries: &[(&PathSegment, usize)]) -> Vec<usize> {
		let fits = |entries: &[(&PathSegment, usize)]| {
			entries.len() <= 1
				|| entries.iter().map(|(_, size)| size).sum::<usize>()
					<= Self::PART_SIZE
		};
		if fits(entries) {
			return vec![entries.len()];
		}
		let hashes = entries
			.iter()
			.map(|(name, _)| Sha256::digest(name.as_str().as_bytes()))
			.collect::<Vec<_>>();
		let mut runs = Vec::new();
		// the runs still to check, the first in name order on top
		let mut pending = vec![0..entries.len()];
		while let Some(run) = pending.pop() {
			if fits(&entries[run.clone()]) {
				runs.push(run.len());
				continue;
			}
			let cut = (run.start + 1..run.end)
				.min_by_key(|index| &hashes[*index])
				.expect("a run too large holds two entries");
			pending.push(cut..run.end);
			pending.push(run.start..cut);
		}
		runs
	}
}

#[cfg(feature = "dag_cbor")]
impl FolderRecord {
	/// The bytes this record encodes to.
	fn size(&self) -> Result<usize> {
		MediaType::DagCbor
			.serialize(&AtprotoValue::from_serde(self)?)?
			.len()
			.xok()
	}
}

/// Every file of a package by its path: the index a reader keeps of a tree
/// it read whole, never stored, so the tree is the one place a path is
/// written.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileIndex(pub BTreeMap<FwdPath, PackageFile>);

impl FileIndex {
	/// The file at `path`.
	pub fn get(&self, path: &FwdPath) -> Option<&PackageFile> {
		self.0.get(path)
	}

	/// The blob of the file at `path`.
	pub fn blob(&self, path: &FwdPath) -> Option<&BlobRef> {
		self.0.get(path).map(|file| &file.blob)
	}

	/// Every path whose file differs from `previous`'s, one added or gone
	/// among them, sorted.
	pub fn changed_since(&self, previous: &Self) -> Vec<FwdPath> {
		self.paths()
			.chain(previous.paths())
			.filter(|path| {
				self.blob(path).map(|blob| &blob.cid)
					!= previous.blob(path).map(|blob| &blob.cid)
			})
			.cloned()
			.collect::<BTreeSet<_>>()
			.into_iter()
			.collect()
	}

	/// The scene the document at `path` compiled to.
	pub fn scene(&self, path: &FwdPath) -> Option<&SceneRef> {
		self.0.get(path)?.scene.as_ref()
	}

	/// The load set of the document at `path`.
	pub fn load_set(&self, path: &FwdPath) -> Option<&LoadSet> {
		self.0.get(path)?.load.as_ref()
	}

	/// Every path, in order.
	pub fn paths(&self) -> impl Iterator<Item = &FwdPath> { self.0.keys() }

	/// Every file's blob by its path, in path order.
	pub fn blobs(&self) -> impl Iterator<Item = (&FwdPath, &BlobRef)> {
		self.0.iter().map(|(path, file)| (path, &file.blob))
	}

	/// Every compiled document and its scene, in path order.
	pub fn scenes(&self) -> impl Iterator<Item = (&FwdPath, &SceneRef)> {
		self.0
			.iter()
			.filter_map(|(path, file)| Some((path, file.scene.as_ref()?)))
	}

	/// Every file beneath the folder at `folder`, in path order, with its
	/// path within that folder: every one for the package's own root.
	pub fn beneath<'a>(
		&'a self,
		folder: &'a FwdPath,
	) -> impl Iterator<Item = (&'a FwdPath, FwdPath, &'a PackageFile)> {
		// a folder's files sort together, from its path and the separator
		self.0
			.range(folder.clone()..)
			.skip_while(move |(path, _)| {
				path.as_str().starts_with(folder.as_str())
					&& !folder.is_empty()
					&& path
						.strip_prefix(folder)
						.is_none_or(|within| within.is_empty())
			})
			.map_while(move |(path, file)| {
				let within = match folder.is_empty() {
					true => path.clone(),
					false => path.strip_prefix(folder)?,
				};
				Some((path, within, file))
			})
	}

	/// Every path that names `path` with its extension left off, ie
	/// `layouts/Article.bsx` for `layouts/Article`: the file itself where it
	/// exists, else every file of that stem.
	pub fn completions(&self, path: &FwdPath) -> Vec<FwdPath> {
		Self::completions_among(
			self.0.range(path.clone()..).map(|(path, _)| path),
			path,
		)
	}

	/// [`completions`](Self::completions) of `path` among `paths`, the names
	/// a reference may take in order, from `path` on.
	pub fn completions_among<'a>(
		paths: impl IntoIterator<Item = &'a FwdPath>,
		path: &FwdPath,
	) -> Vec<FwdPath> {
		let mut paths = paths
			.into_iter()
			.take_while(|candidate| {
				candidate.as_str().starts_with(path.as_str())
			})
			.peekable();
		if paths.peek() == Some(&path) {
			return vec![path.clone()];
		}
		paths
			.filter(|candidate| {
				candidate.as_str()[path.as_str().len()..]
					.strip_prefix('.')
					.is_some_and(|extension| !extension.contains('/'))
			})
			.cloned()
			.collect()
	}

	/// The edits making `self` hold what `next` does: each path whose file
	/// differs, `None` where `next` holds none.
	pub fn edits_to(&self, next: &Self) -> Vec<(FwdPath, Option<PackageFile>)> {
		let removed = self
			.0
			.keys()
			.filter(|path| !next.0.contains_key(*path))
			.map(|path| (path.clone(), None));
		let written = next
			.0
			.iter()
			.filter(|(path, file)| self.0.get(*path) != Some(*file))
			.map(|(path, file)| (path.clone(), Some(file.clone())));
		removed.chain(written).collect()
	}

	/// The files with each patched document resolved, as a release holds
	/// them ([`SceneRef::resolved`]), and each load set naming what the
	/// documents then show: the scene a patched document resolves to joins
	/// every set naming the one it was compiled to, which stays only where
	/// an unpatched document still shows it.
	pub fn resolved(mut self) -> Self {
		let mut patched = HashMap::<Cid, Vec<Cid>>::default();
		let mut kept = HashSet::<Cid>::default();
		for (_, scene) in self.scenes() {
			match &scene.patched {
				Some(resolved) => patched
					.entry(scene.record.body.clone())
					.or_default()
					.push(resolved.body.clone()),
				None => {
					kept.insert(scene.record.body.clone());
				}
			}
		}
		if patched.is_empty() {
			return self;
		}
		for file in self.0.values_mut() {
			file.scene = file.scene.take().map(SceneRef::resolved);
			let Some(set) = &mut file.load else {
				continue;
			};
			let mut next = Vec::with_capacity(set.scenes.len());
			for cid in &set.scenes {
				let resolved = patched.get(cid);
				if resolved.is_none() || kept.contains(cid) {
					next.push(cid.clone());
				}
				for resolved in resolved.into_iter().flatten() {
					if !next.contains(resolved) {
						next.push(resolved.clone());
					}
				}
			}
			set.scenes = next;
		}
		self
	}
}

impl FromIterator<(FwdPath, BlobRef)> for FileIndex {
	/// Plain files, or a branch's documents, which hold nothing compiled.
	fn from_iter<T: IntoIterator<Item = (FwdPath, BlobRef)>>(files: T) -> Self {
		Self(
			files
				.into_iter()
				.map(|(path, blob)| (path, PackageFile::new(blob)))
				.collect(),
		)
	}
}

#[cfg(all(test, feature = "dag_cbor"))]
mod test {
	use crate::prelude::*;

	fn name(name: &str) -> PathSegment { PathSegment::parse(name).unwrap() }

	/// A plain file whose content is `text`.
	fn file(text: &str) -> FolderChild {
		FolderChild::File(PackageFile::new(BlobRef::of(
			text.as_bytes(),
			MediaType::Text,
		)))
	}

	/// A folder of `len` files.
	fn large(len: usize) -> Folder {
		Folder(
			(0..len)
				.map(|index| (name(&format!("{index}.txt")), file("one")))
				.collect(),
		)
	}

	/// The entries every record of `records` lists.
	fn read(records: &FolderRecords) -> Folder {
		let mut folder = Folder::default();
		for record in &records.records {
			folder.extend((**record).clone().into_serde().unwrap());
		}
		folder
	}

	/// A document has one store, so no folder with one is within another.
	#[crate::test]
	fn folders_with_stores_stand_apart() {
		let mut folders = BackedFolders::default();
		folders.insert(fwd_path!("home/a"), "a".into()).unwrap();
		folders.insert(fwd_path!("home/ab"), "a".into()).unwrap();
		for path in [
			fwd_path!("home"),
			fwd_path!("home/a"),
			fwd_path!("home/a/deep"),
		] {
			folders
				.insert(path, "b".into())
				.unwrap_err()
				.to_string()
				.xpect_contains("a document has one");
		}
	}

	#[crate::test]
	fn a_small_folder_is_one_record() {
		let mut folder = large(3);
		folder.0.insert(
			name("sub"),
			FolderChild::Folder(HeldFolder::new(Cid::raw(b"sub"))),
		);
		let records = folder.records().unwrap();
		records.records.len().xpect_eq(1);
		records.records[0].cid().xpect_eq(records.cid.clone());
		records.records[0]
			.rkey()
			.as_str()
			.xpect_eq(records.cid.as_str());
		read(&records).xpect_eq(folder);
	}

	/// A folder of any size is held in records each far beneath what a
	/// repo takes, every entry among them.
	#[crate::test]
	fn a_large_folder_is_split() {
		let folder = large(5_000);
		let records = folder.records().unwrap();
		(records.records.len() > 5).xpect_true();
		for record in &records.records {
			let size = MediaType::DagCbor.serialize(&**record).unwrap().len();
			(size <= Folder::PART_SIZE + 1024).xpect_true();
		}
		read(&records).xpect_eq(folder);
	}

	/// Changing, adding or removing one file of a large folder rewrites the
	/// part holding it and those above, never the rest.
	#[crate::test]
	fn an_edit_keeps_the_other_parts() {
		let folder = large(1_500);
		let cids = |folder: &Folder| {
			folder
				.records()
				.unwrap()
				.records
				.iter()
				.map(|record| record.cid())
				.collect::<HashSet<_>>()
		};
		let before = cids(&folder);
		before.len().xpect_greater_than(5);
		let mut changed = folder.clone();
		changed.0.insert(name("750.txt"), file("two"));
		let mut added = folder.clone();
		added.0.insert(name("750-new.txt"), file("new"));
		let mut removed = folder.clone();
		removed.0.remove(&name("750.txt"));
		for edited in [changed, added, removed] {
			// the part, and the folder naming it: a cut that moves makes one
			// more
			(cids(&edited).difference(&before).count() <= 3).xpect_true();
		}
	}

	#[crate::test]
	fn refuses_an_entry_too_large_to_list() {
		let mut folder = Folder::default();
		let FolderChild::File(mut file) = file("one") else {
			unreachable!()
		};
		file.load = Some(LoadSet {
			requires: Some("x".repeat(Folder::MAX_ENTRY).into()),
			..default()
		});
		folder.0.insert(name("huge.md"), FolderChild::File(file));
		folder
			.records()
			.unwrap_err()
			.to_string()
			.xpect_contains("`huge.md` takes");
	}

	/// A stem names every file of it, and a file its whole name alone,
	/// whatever sorts between them.
	#[crate::test]
	fn completes_a_stem() {
		let files = FileIndex::from_iter(
			[
				"Card-old.bsx",
				"Card.bsx",
				"Card.md",
				"Card/index.md",
				"Cards.md",
			]
			.map(|path| {
				(
					FwdPath::new(path).unwrap(),
					BlobRef::of(b"", MediaType::Text),
				)
			}),
		);
		let completions = |path: &str| {
			files
				.completions(&FwdPath::new(path).unwrap())
				.into_iter()
				.map(|path| path.to_string())
				.collect::<Vec<_>>()
		};
		completions("Card")
			.xpect_eq(vec!["Card.bsx".to_string(), "Card.md".to_string()]);
		completions("Card.md").xpect_eq(vec!["Card.md".to_string()]);
		completions("Car").xpect_empty();
		files
			.beneath(&fwd_path!("Card"))
			.map(|(_, within, _)| within.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["index.md".to_string()]);
		files.beneath(&fwd_path!("")).count().xpect_eq(5);
		files.beneath(&fwd_path!("missing")).count().xpect_eq(0);
	}
}
