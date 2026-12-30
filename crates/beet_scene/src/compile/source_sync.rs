//! [`SourceSync`]: a source directory and the branch it is a projection of.
use super::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

/// A source directory's sync with one branch of its package, one way: the
/// directory is the author's working tree, never merged into, and a branch
/// is its projection path for path.
///
/// - **Push** is the compile: each file is written to the branch as it is,
///   except a structured file the branch holds as Automerge
///   ([`AutomergeFiles`]), which is applied as a change on the heads the
///   directory last synced at, so an edit made in the branch meanwhile, by
///   an editor on another device or another member, merges rather than
///   being reverted by a stale file. A file unchanged since the last sync
///   writes nothing.
/// - **Pull** ([`pull`](Self::pull)) writes each of the branch's files back,
///   a document held as Automerge projected into its file's format, and
///   refuses over a file changed since the last sync ([`DirtySource`]), as
///   git refuses to pull over a dirty tree.
/// - **Merge** ([`merge`](Self::merge)) brings another member's branch of the
///   package in: a document both hold as Automerge merges, any other file
///   replaces this directory's whole, refused over one changed since the
///   last sync, and the next push lands it.
///
/// A pull and a merge write all of their files or none: each is fetched into
/// [`FOLDER`](Self::FOLDER) and checked there, holding none in memory but the
/// documents it projects, and only once every one has arrived are they moved
/// into place.
///
/// What each path last synced as, its file's cid and the heads of the
/// document holding it ([`SyncedFiles`]), is kept in the source directory's
/// `.beet/sync/` beside its compiled form, never in the package.
#[derive(Debug, Clone, Get)]
pub struct SourceSync {
	/// The package's root in the source directory.
	#[get(skip)]
	package: BlobStore,
	/// The source directory, whose `.beet/` keeps what last synced.
	#[get(skip)]
	directory: BlobStore,
	/// The branch it syncs with.
	branch: Branch,
}

/// What a source directory last synced with one branch, by package path.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncedFiles(pub BTreeMap<FwdPath, SyncedFile>);

/// What one path last synced as.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncedFile {
	/// The file's cid as the source directory held it.
	pub file: Cid,
	/// The heads of the Automerge document the branch holds it as, empty
	/// where the branch holds the file as written.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub heads: Vec<ChangeHash>,
}

/// What a [`pull`](SourceSync::pull) wrote into the source directory.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SourcePull {
	/// The files it wrote, each differing from what the directory held.
	pub written: Vec<FwdPath>,
	/// The files it removed, synced before and gone from the branch.
	pub removed: Vec<FwdPath>,
}

/// A pull refused because the source directory changed files since their
/// last sync, which the pull would overwrite.
#[derive(Debug, thiserror::Error)]
#[error(
	"the source directory changed {} since the last sync, so the pull would \
	 overwrite them: compile to push them first, or discard them",
	paths.iter().map(|path| format!("`{path}`")).collect::<Vec<_>>().join(", ")
)]
pub struct DirtySource {
	/// The changed files.
	pub paths: Vec<FwdPath>,
}

impl DirtySource {
	/// The refusal `err` is, when it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

/// What a pull or a merge brings to one path.
#[cfg_attr(
	not(feature = "automerge"),
	allow(dead_code, reason = "a build without it projects no document")
)]
enum IncomingFile {
	/// The repo's blob as it is, read only as it is written.
	Blob(Cid),
	/// A document the repo holds as Automerge, in its file's own format.
	Projection {
		cid: Cid,
		bytes: Bytes,
		/// The heads of the document it was projected from.
		heads: Vec<ChangeHash>,
	},
}

impl IncomingFile {
	/// The cid of the file as the directory will hold it.
	fn cid(&self) -> &Cid {
		match self {
			Self::Blob(cid) | Self::Projection { cid, .. } => cid,
		}
	}

	/// What the path syncs as once the file is in place.
	fn synced(&self) -> SyncedFile {
		SyncedFile {
			file: self.cid().clone(),
			heads: match self {
				Self::Blob(_) => Vec::new(),
				Self::Projection { heads, .. } => heads.clone(),
			},
		}
	}
}

impl SourceSync {
	/// Where the source directory keeps what last synced, one file per
	/// package and branch beneath.
	pub const FOLDER: &'static str = ".beet/sync";

	/// The sync of the package whose entry is `entry` in `directory` with
	/// `branch`.
	pub fn new(directory: &BlobStore, entry: &FwdPath, branch: Branch) -> Self {
		Self {
			package: PackageCompiler::package_root(directory, entry).0,
			directory: directory.clone(),
			branch,
		}
	}

	/// The file keeping what last synced.
	fn state_path(&self) -> Result<FwdPath> { self.kept("json") }

	/// Where this sync keeps its `kind` in the source directory: its state, or
	/// the folder of a merge's documents or a pull's files.
	fn kept(&self, kind: &str) -> Result<FwdPath> {
		FwdPath::new(format!(
			"{}/{}/{}.{kind}",
			Self::FOLDER,
			self.branch.package,
			self.branch.name
		))
	}

	/// What last synced, nothing where the directory never synced.
	///
	/// ## Errors
	/// Errors when the state does not read.
	pub async fn synced(&self) -> Result<SyncedFiles> {
		let path = self.state_path()?;
		match self.directory.try_get(&path).await? {
			Some(bytes) => MediaType::Json.deserialize::<SyncedFiles>(&bytes),
			None => SyncedFiles::default().xok(),
		}
	}

	/// The file [`record`](Self::record) would write `synced` to, `None` where
	/// it already holds it.
	///
	/// ## Errors
	/// Errors when the state does not read.
	pub(super) async fn unkept(
		&self,
		synced: &SyncedFiles,
	) -> Result<Option<FwdPath>> {
		match &self.synced().await? == synced {
			true => Ok(None),
			false => self.state_path()?.xsome().xok(),
		}
	}

	/// Keep `synced` as what last synced, writing only where it moved.
	///
	/// ## Errors
	/// Errors when the directory refuses the write.
	pub async fn record(&self, synced: &SyncedFiles) -> Result {
		let Some(path) = self.unkept(synced).await? else {
			return Ok(());
		};
		let bytes = MediaType::Json
			.serialize_with_options(synced, SerializeOptions {
				pretty: true,
			})?;
		self.directory.insert(&path, bytes).await
	}

	/// Write each of the branch's files in `space` into the source
	/// directory, a document held as Automerge projected into its file's
	/// format, and remove each file synced before and gone from the branch.
	///
	/// ## Errors
	/// Errors with [`DirtySource`] where a file changed since its last sync
	/// would be overwritten or removed, writing nothing, and when the branch
	/// has no record or a blob it names is missing.
	pub async fn pull(&self, space: &Pds) -> Result<SourcePull> {
		let files = self.branch_files(space).await?.ok_or_else(|| {
			bevyhow!("no branch `{}` to pull", self.branch.rkey())
		})?;
		let synced = self.synced().await?;

		let mut incoming = BTreeMap::new();
		for (path, blob) in files.blobs() {
			let file = match Self::is_held(path, blob) {
				true => {
					Self::project(path, &Self::blob(space, path, blob).await?)?
				}
				false => IncomingFile::Blob(blob.cid.clone()),
			};
			incoming.insert(path.clone(), file);
		}
		let removed = synced
			.0
			.keys()
			.filter(|path| !files.0.contains_key(*path))
			.cloned()
			.collect::<Vec<_>>();
		let next = incoming
			.iter()
			.map(|(path, file)| (path.clone(), file.synced()))
			.collect::<BTreeMap<_, _>>()
			.xmap(SyncedFiles);
		let pull = self.land(space, &synced, incoming, removed).await?;
		self.record(&next).await?;
		pull.xok()
	}

	/// Bring `theirs`, another member's repo within the package's space,
	/// into the source directory, `own` being this directory's repo there:
	/// a document both hold as Automerge merges, and every other file of
	/// theirs replaces this directory's whole. The merge lands with the next
	/// push, which merges each merged document into the branch, so neither
	/// member's edits are lost, and writes each replaced file as changed.
	///
	/// ## Errors
	/// Errors with [`DirtySource`] where a file changed since its last sync
	/// would be overwritten, writing nothing, and when their branch has no
	/// record.
	pub async fn merge(&self, own: &Pds, theirs: &Pds) -> Result<SourcePull> {
		let their_files =
			self.branch_files(theirs).await?.ok_or_else(|| {
				bevyhow!("no branch `{}` to merge from", self.branch.rkey())
			})?;
		let own_files = self.branch_files(own).await?.unwrap_or_default();
		let synced = self.synced().await?;

		let mut documents = BTreeMap::new();
		let mut incoming = BTreeMap::new();
		for (path, blob) in their_files.blobs() {
			if own_files.blob(path) == Some(blob) {
				continue;
			}
			let file = match Self::is_held(path, blob) {
				true => {
					let document = Self::blob(theirs, path, blob).await?;
					let document = match own_files
						.blob(path)
						.filter(|own_blob| Self::is_held(path, own_blob))
					{
						Some(own_blob) => Self::merge_documents(
							&Self::blob(own, path, own_blob).await?,
							&document,
						)?,
						None => document,
					};
					let projection = Self::project(path, &document)?;
					documents.insert(path.clone(), document);
					projection
				}
				false => IncomingFile::Blob(blob.cid.clone()),
			};
			incoming.insert(path.clone(), file);
		}

		// a merged document is stashed for the push and synced at its heads,
		// a replaced file left changed since its last sync
		let mut next = synced.clone();
		next.0.extend(
			incoming
				.iter()
				.filter(|(path, _)| documents.contains_key(*path))
				.map(|(path, file)| (path.clone(), file.synced())),
		);
		let merge = self.land(theirs, &synced, incoming, Vec::new()).await?;
		for (path, document) in documents {
			self.merged().insert(&path, document).await?;
		}
		self.record(&next).await?;
		merge.xok()
	}

	/// Write each of `incoming`, a blob read from `repo`, and remove each of
	/// `removed`, all of them or none: every file written is whole in
	/// [`FOLDER`](Self::FOLDER) before the first is moved into place, so one
	/// interrupted while it fetches leaves the directory as it was, and the
	/// next clears what it left.
	///
	/// ## Errors
	/// Errors with [`DirtySource`] where a file changed since its last sync
	/// would be overwritten or removed.
	async fn land(
		&self,
		repo: &Pds,
		synced: &SyncedFiles,
		mut incoming: BTreeMap<FwdPath, IncomingFile>,
		removed: Vec<FwdPath>,
	) -> Result<SourcePull> {
		// 1. refused before anything is fetched, and only what differs is
		let changed = self.refuse_dirty(synced, &incoming, &removed).await?;
		incoming.retain(|path, _| changed.contains(path));

		// 2. every file fetched, then moved
		let folder = self.kept("incoming")?;
		self.directory.remove_folder(&folder).await?;
		let staging = self.directory.with_subfolder(folder.clone());
		let landed = self
			.land_through(&staging, repo, synced, incoming, removed)
			.await;

		// 3. nothing left behind, however it went
		let cleared = self.directory.remove_folder(&folder).await;
		let landed = landed?;
		cleared?;
		landed.xok()
	}

	/// [`land`](Self::land) through the empty store `staging`, `incoming` only
	/// what differs from the directory.
	async fn land_through(
		&self,
		staging: &BlobStore,
		repo: &Pds,
		synced: &SyncedFiles,
		incoming: BTreeMap<FwdPath, IncomingFile>,
		removed: Vec<FwdPath>,
	) -> Result<SourcePull> {
		for (path, file) in &incoming {
			match file {
				IncomingFile::Blob(cid) => {
					if !repo.fetch_blob(cid, staging, path).await? {
						return Err(Self::missing_blob(path, cid));
					}
				}
				IncomingFile::Projection { bytes, .. } => {
					staging.insert(path, bytes.clone()).await?;
				}
			}
		}
		// a file edited while the others were fetched is the author's too
		self.refuse_dirty(synced, &incoming, &removed).await?;

		let mut landed = SourcePull::default();
		for (path, file) in incoming {
			let staged = BlobSource::open_sized(staging, &path)
				.await?
				.with_cid(file.cid().clone());
			self.package.move_from(&path, staged).await?;
			landed.written.push(path);
		}
		for path in removed {
			if self.package.exists(&path).await? {
				self.package.remove(&path).await?;
				landed.removed.push(path);
			}
		}
		landed.xok()
	}

	/// The files of this sync's branch in `repo`, `None` where it has none.
	async fn branch_files(&self, repo: &Pds) -> Result<Option<FileIndex>> {
		FolderStore::new(repo.clone())
			.read(&BranchRecord::COLLECTION, &self.branch.rkey())
			.await?
			.map(|found| found.tree.files)
			.xok()
	}

	/// The bytes of `blob`, the document at `path`, read whole from `repo`.
	async fn blob(repo: &Pds, path: &FwdPath, blob: &BlobRef) -> Result<Bytes> {
		repo.get_blob(&blob.cid)
			.await?
			.ok_or_else(|| Self::missing_blob(path, &blob.cid))
	}

	fn missing_blob(path: &FwdPath, cid: &Cid) -> BevyError {
		bevyhow!("the branch names `{path}`'s blob `{cid}`, missing")
	}

	/// Whether `blob` holds the file at `path` as an Automerge document of
	/// another format.
	fn is_held(path: &FwdPath, blob: &BlobRef) -> bool {
		blob.mime_type == MediaType::Automerge
			&& path.media_type() != Some(MediaType::Automerge)
	}

	/// The paths of `incoming` the directory holds another file at, or none,
	/// refusing where writing one of them or removing one of `removed` would
	/// lose a change since `synced`: a file written or removed since it last
	/// synced, unless it already is what it would become, is the author's.
	async fn refuse_dirty(
		&self,
		synced: &SyncedFiles,
		incoming: &BTreeMap<FwdPath, IncomingFile>,
		removed: &[FwdPath],
	) -> Result<BTreeSet<FwdPath>> {
		let mut dirty = Vec::new();
		let mut changed = BTreeSet::new();
		for path in incoming.keys().chain(removed) {
			let held = self.package.cid(path).await?;
			if held.as_ref() == incoming.get(path).map(IncomingFile::cid) {
				continue;
			}
			match held.as_ref() == synced.0.get(path).map(|file| &file.file) {
				true => changed.insert(path.clone()),
				false => {
					dirty.push(path.clone());
					false
				}
			};
		}
		match dirty.is_empty() {
			true => changed.xok(),
			false => Err(DirtySource { paths: dirty }.into()),
		}
	}

	/// Where a merge stashes each document it merged, by path, until the
	/// push merges it into the branch.
	fn merged(&self) -> BlobStore {
		self.directory.with_subfolder(
			self.kept("merged")
				.expect("a package and branch name are path segments"),
		)
	}

	/// The stashed merges, once a push took them up.
	pub(super) async fn clear_merged(&self) -> Result {
		let merged = self.merged();
		for path in merged.list().await? {
			merged.remove(&path).await?;
		}
		OK
	}

	/// The two Automerge documents `left` and `right` merged.
	fn merge_documents(left: &[u8], right: &[u8]) -> Result<Bytes> {
		cfg_if! {
			if #[cfg(feature = "automerge")] {
				automerge_ext::merge(left, right)?.xmap(Bytes::from).xok()
			} else {
				let _ = (left, right);
				bevybail!("merging Automerge documents needs `automerge`")
			}
		}
	}

	/// The Automerge `document` holding the file at `path`, serialized in the
	/// file's own format.
	fn project(path: &FwdPath, document: &[u8]) -> Result<IncomingFile> {
		cfg_if! {
			if #[cfg(feature = "automerge")] {
				let value = automerge_ext::read(document, None)?;
				let bytes = path
					.media_type()
					.unwrap_or(MediaType::Bytes)
					.serialize_with_options(&value, SerializeOptions { pretty: true })?
					.xmap(Bytes::from);
				IncomingFile::Projection {
					cid: Cid::raw(&bytes),
					heads: automerge_ext::heads(document)?,
					bytes,
				}
				.xok()
			} else {
				let _ = document;
				bevybail!(
					"the branch holds `{path}` as Automerge, which this build \
					 does not read: enable `automerge`"
				)
			}
		}
	}

	/// The files of `source` the branch holds as Automerge, by the
	/// declaration's `patterns`, because `existing`, the branch as it stands
	/// in `space`, already does, or because a merge stashed one: each the
	/// branch's document, any stashed merge merged in, with the file applied
	/// as a change on the heads `synced` keeps, its blob ref in `source`'s
	/// files replaced by the document's.
	///
	/// ## Errors
	/// Errors on a held file of no structured format, a file that does not
	/// read, and a build without `automerge` asked to hold one.
	pub(super) async fn hold(
		&self,
		space: &Pds,
		source: &mut PackageSource,
		patterns: Option<&AutomergeFiles>,
		existing: &FileIndex,
		synced: &SyncedFiles,
	) -> Result {
		let patterns = patterns
			.map(|declared| GitIgnore::parse(&declared.paths.join("\n")))
			.unwrap_or_default();
		let merged = self.merged();
		let stashed = merged.list().await?;
		let candidates = source
			.files
			.blobs()
			.filter(|(path, blob)| {
				blob.mime_type != MediaType::Automerge
					&& (patterns.excludes(path)
						|| stashed.contains(*path)
						|| existing.blob(path).is_some_and(|held| {
							held.mime_type == MediaType::Automerge
						}))
			})
			.map(|(path, blob)| (path.clone(), blob.clone()))
			.collect::<Vec<_>>();
		for (path, blob) in candidates {
			if !MediaType::structured().contains(&blob.mime_type) {
				bevybail!(
					"`{path}` is held as Automerge, which only a structured \
					 file can be: printing a document back to `{}` is no \
					 format's",
					blob.mime_type
				);
			}
			let bytes = source.read_file(&path, &blob).await?;
			// the branch's document, a merge stashed since merged in
			let document = match existing.blob(&path) {
				Some(held) if held.mime_type == MediaType::Automerge => {
					space.get_blob(&held.cid).await?
				}
				_ => None,
			};
			let document = match stashed.contains(&path) {
				true => {
					let stash = merged.get(&path).await?;
					match document {
						Some(document) => {
							Self::merge_documents(&document, &stash)?.xsome()
						}
						None => stash.xsome(),
					}
				}
				false => document,
			};
			let held = Self::apply(
				&path,
				&blob,
				&bytes,
				document,
				synced.0.get(&path),
			)?;
			source.hold(path, blob.cid, held);
		}
		Ok(())
	}

	/// The document holding the file `bytes` at `path`: `document` as it
	/// stands where the file is unchanged since `synced`, else the file's
	/// value applied to it on the heads `synced` keeps, else a document of
	/// the value alone.
	fn apply(
		path: &FwdPath,
		blob: &BlobRef,
		bytes: &[u8],
		document: Option<Bytes>,
		synced: Option<&SyncedFile>,
	) -> Result<Bytes> {
		cfg_if! {
			if #[cfg(feature = "automerge")] {
				let value = blob
					.mime_type
					.deserialize_document::<Value>(bytes)
					.map_err(|err| bevyhow!("`{path}` does not read: {err}"))?;
				match (document, synced) {
					(Some(document), Some(synced)) if synced.file == blob.cid => {
						document.xok()
					}
					(Some(document), synced) => automerge_ext::apply(
						&document,
						synced.map(|synced| synced.heads.as_slice()).unwrap_or_default(),
						&value,
					)?
					.bytes
					.xmap(Bytes::from)
					.xok(),
					(None, _) => automerge_ext::create(&value)?.xmap(Bytes::from).xok(),
				}
			} else {
				let _ = (blob, bytes, document, synced);
				bevybail!(
					"`{path}` is held as Automerge, which this build does not \
					 write: enable `automerge`"
				)
			}
		}
	}

	/// What `source` syncs as once compiled, each file's cid as the
	/// directory holds it and the heads of each it holds as Automerge.
	pub(super) fn synced_of(source: &PackageSource) -> Result<SyncedFiles> {
		source
			.files
			.blobs()
			.map(|(path, blob)| {
				let (file, heads) = match source.held(path) {
					Some((file, bytes)) => (file.clone(), Self::heads(bytes)?),
					None => (blob.cid.clone(), Vec::new()),
				};
				(path.clone(), SyncedFile { file, heads }).xok()
			})
			.collect::<Result<_>>()
			.map(SyncedFiles)
	}

	fn heads(bytes: &[u8]) -> Result<Vec<ChangeHash>> {
		cfg_if! {
			if #[cfg(feature = "automerge")] {
				automerge_ext::heads(bytes)
			} else {
				let _ = bytes;
				Vec::new().xok()
			}
		}
	}
}

#[cfg(all(test, feature = "bsx", feature = "automerge", feature = "json"))]
mod test {
	use super::*;
	use crate::compile::package_compiler::test::*;
	use crate::prelude::*;

	const MAIN: &str = r#"<Package name="todos" version="0.1.0"/>
<AutomergeFiles paths=["theme.json"]/>
<main/>"#;

	fn entry() -> FwdPath { fwd_path!("todos/main.bsx") }

	fn branch() -> Branch {
		Branch::new(PackageName::parse("todos").unwrap(), BranchName::MAIN)
	}

	/// A second source directory of the package `device` compiles into,
	/// another device syncing the same branch.
	fn other_device(device: &BlobStore) -> (BlobStore, PackageCompiler) {
		(
			BlobStore::temp(),
			PackageCompiler::new(
				DocParsers::of(&world()),
				PackageLoader::local_pds(device),
			),
		)
	}

	async fn write(store: &BlobStore, path: &str, text: &str) {
		store
			.insert(&FwdPath::new(path).unwrap(), text.to_string())
			.await
			.unwrap();
	}

	/// The value the branch's document at `path` holds in the laptop's own
	/// repo of `device`.
	async fn branch_value(device: &BlobStore, path: &str) -> Value {
		repo_value(&space(device, "todos"), path).await
	}

	/// The value the branch's document at `path` holds in `space`.
	async fn repo_value(space: &Pds, path: &str) -> Value {
		let files = FolderStore::new(space.clone())
			.read(&BranchRecord::COLLECTION, &branch().rkey())
			.await
			.unwrap()
			.unwrap()
			.tree
			.files;
		let blob = files.blob(&FwdPath::new(path).unwrap()).unwrap();
		blob.mime_type.clone().xpect_eq(MediaType::Automerge);
		let bytes = space.get_blob(&blob.cid).await.unwrap().unwrap();
		automerge_ext::read(&bytes, None).unwrap()
	}

	async fn file_value(store: &BlobStore, path: &str) -> Value {
		MediaType::Json
			.deserialize::<Value>(
				&store.get(&FwdPath::new(path).unwrap()).await.unwrap(),
			)
			.unwrap()
	}

	#[beet_core::test]
	async fn a_held_file_merges_an_edit_made_in_the_branch() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1,"contrast":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		// the phone pulls the branch, edits contrast and pushes
		let (phone, phone_compiler) = other_device(&laptop);
		let phone_sync = SourceSync::new(&phone, &entry(), branch());
		phone_sync
			.pull(&space(&laptop, "todos"))
			.await
			.unwrap()
			.written
			.len()
			.xpect_eq(2);
		write(&phone, "todos/theme.json", r#"{"hue":1,"contrast":2}"#).await;
		phone_compiler.compile(&phone, &entry()).await.unwrap();
		// the laptop's stale file edits hue, and the push merges
		write(&laptop, "todos/theme.json", r#"{"hue":2,"contrast":1}"#).await;
		compile(&laptop).await.unwrap();
		branch_value(&laptop, "theme.json")
			.await
			.xpect_eq(value!({ "contrast": 2u64, "hue": 2u64 }));
		// and a pull brings the merge home
		SourceSync::new(&laptop, &entry(), branch())
			.pull(&space(&laptop, "todos"))
			.await
			.unwrap()
			.written
			.xpect_eq(vec![fwd_path!("theme.json")]);
		file_value(&laptop, "todos/theme.json")
			.await
			.xpect_eq(value!({ "contrast": 2u64, "hue": 2u64 }));
	}

	#[beet_core::test]
	async fn an_unchanged_file_writes_nothing() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		let (phone, phone_compiler) = other_device(&laptop);
		let phone_sync = SourceSync::new(&phone, &entry(), branch());
		phone_sync.pull(&space(&laptop, "todos")).await.unwrap();
		write(&phone, "todos/theme.json", r#"{"hue":2}"#).await;
		phone_compiler.compile(&phone, &entry()).await.unwrap();
		// the laptop never touched the file, so its compile keeps the phone's
		compile(&laptop).await.unwrap();
		branch_value(&laptop, "theme.json")
			.await
			.xpect_eq(value!({ "hue": 2u64 }));
	}

	#[beet_core::test]
	async fn a_pull_refuses_over_a_dirty_file() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		write(&laptop, "todos/theme.json", r#"{"hue":3}"#).await;
		let err = SourceSync::new(&laptop, &entry(), branch())
			.pull(&space(&laptop, "todos"))
			.await
			.unwrap_err();
		DirtySource::of(&err)
			.unwrap()
			.paths
			.clone()
			.xpect_eq(vec![fwd_path!("theme.json")]);
		// and wrote nothing
		file_value(&laptop, "todos/theme.json")
			.await
			.xpect_eq(value!({ "hue": 3u64 }));
	}

	#[beet_core::test]
	async fn a_pull_removes_what_the_branch_removed() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1}"#),
			("todos/notes.md", "# notes"),
		])
		.await;
		compile(&laptop).await.unwrap();
		let (phone, phone_compiler) = other_device(&laptop);
		SourceSync::new(&phone, &entry(), branch())
			.pull(&space(&laptop, "todos"))
			.await
			.unwrap();
		phone.remove(&fwd_path!("todos/notes.md")).await.unwrap();
		phone_compiler.compile(&phone, &entry()).await.unwrap();
		SourceSync::new(&laptop, &entry(), branch())
			.pull(&space(&laptop, "todos"))
			.await
			.unwrap()
			.removed
			.xpect_eq(vec![fwd_path!("notes.md")]);
		laptop
			.exists(&fwd_path!("todos/notes.md"))
			.await
			.unwrap()
			.xpect_false();
	}

	fn member() -> Did {
		Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap()
	}

	/// The laptop's account lets `member` write the package's space.
	async fn invite(device: &BlobStore) {
		let space = space(device, "todos");
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		space
			.put_members(vec![SpaceMember::writer(member())])
			.await
			.unwrap();
	}

	/// A compiler writing the member's repo within the space `device` hosts.
	fn member_compiler(device: &BlobStore) -> PackageCompiler {
		PackageCompiler::new(
			DocParsers::of(&world()),
			PackageLoader::local_pds(device),
		)
		.with_author(member())
	}

	#[beet_core::test]
	async fn two_members_branches_never_meet() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		let theirs = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":5}"#),
		])
		.await;
		// no member yet, so the space takes none of their writes
		member_compiler(&laptop)
			.compile(&theirs, &entry())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("NotAuthorized");
		invite(&laptop).await;
		member_compiler(&laptop)
			.compile(&theirs, &entry())
			.await
			.unwrap();
		// each `main` in its own repo, and the listing names both
		branch_value(&laptop, "theme.json")
			.await
			.xpect_eq(value!({ "hue": 1u64 }));
		let space = space(&laptop, "todos");
		repo_value(&space.member(member()).unwrap(), "theme.json")
			.await
			.xpect_eq(value!({ "hue": 5u64 }));
		compiler(&laptop)
			.branches("todos")
			.await
			.unwrap()
			.into_iter()
			.map(|branch| (branch.author, branch.branch.name))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(member(), BranchName::MAIN),
				(space.did().clone(), BranchName::MAIN),
			]);
	}

	#[beet_core::test]
	async fn merges_a_document_across_members() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1,"contrast":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		invite(&laptop).await;
		let space = space(&laptop, "todos");
		let member_repo = space.member(member()).unwrap();
		// the member starts from the owner's branch, edits contrast, pushes
		let theirs = BlobStore::temp();
		let their_sync = SourceSync::new(&theirs, &entry(), branch());
		their_sync.merge(&member_repo, &space).await.unwrap();
		write(&theirs, "todos/theme.json", r#"{"hue":1,"contrast":2}"#).await;
		member_compiler(&laptop)
			.compile(&theirs, &entry())
			.await
			.unwrap();
		// the owner edits hue meanwhile, then merges the member's branch
		write(&laptop, "todos/theme.json", r#"{"hue":2,"contrast":1}"#).await;
		compile(&laptop).await.unwrap();
		SourceSync::new(&laptop, &entry(), branch())
			.merge(&space, &member_repo)
			.await
			.unwrap()
			.written
			.xpect_eq(vec![fwd_path!("theme.json")]);
		file_value(&laptop, "todos/theme.json")
			.await
			.xpect_eq(value!({ "contrast": 2u64, "hue": 2u64 }));
		// and the push lands the merge in the owner's branch
		compile(&laptop).await.unwrap();
		branch_value(&laptop, "theme.json")
			.await
			.xpect_eq(value!({ "contrast": 2u64, "hue": 2u64 }));
	}

	#[beet_core::test]
	async fn a_merge_refuses_over_a_dirty_file() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1}"#),
			("todos/notes.md", "# notes"),
		])
		.await;
		compile(&laptop).await.unwrap();
		invite(&laptop).await;
		let space = space(&laptop, "todos");
		let member_repo = space.member(member()).unwrap();
		let theirs = BlobStore::temp();
		SourceSync::new(&theirs, &entry(), branch())
			.merge(&member_repo, &space)
			.await
			.unwrap();
		write(&theirs, "todos/notes.md", "# their notes").await;
		member_compiler(&laptop)
			.compile(&theirs, &entry())
			.await
			.unwrap();
		// a text file is replaced whole, so a local edit to it refuses
		write(&laptop, "todos/notes.md", "# my notes").await;
		let err = SourceSync::new(&laptop, &entry(), branch())
			.merge(&space, &member_repo)
			.await
			.unwrap_err();
		DirtySource::of(&err)
			.unwrap()
			.paths
			.clone()
			.xpect_eq(vec![fwd_path!("notes.md")]);
	}

	#[beet_core::test]
	async fn a_removed_members_push_is_refused() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		invite(&laptop).await;
		let theirs = source(&[
			("todos/main.bsx", MAIN),
			("todos/theme.json", r#"{"hue":5}"#),
		])
		.await;
		member_compiler(&laptop)
			.compile(&theirs, &entry())
			.await
			.unwrap();
		space(&laptop, "todos")
			.remove_members(vec![member()])
			.await
			.unwrap();
		write(&theirs, "todos/theme.json", r#"{"hue":6}"#).await;
		member_compiler(&laptop)
			.compile(&theirs, &entry())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("NotAuthorized");
	}

	#[beet_core::test]
	async fn refuses_to_hold_markup() {
		let laptop = source(&[(
			"todos/main.bsx",
			r#"<Package name="todos" version="0.1.0"/>
<AutomergeFiles paths=["*.bsx"]/>"#,
		)])
		.await;
		compile(&laptop)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("only a structured file");
	}

	/// The files `device` holds, bar what the sync keeps, and its `incoming`.
	async fn working_tree(
		device: &BlobStore,
	) -> (Vec<(FwdPath, Vec<u8>)>, Vec<FwdPath>) {
		let files = snapshot(&device.with_subfolder(fwd_path!("todos"))).await;
		let incoming = device
			.list()
			.await
			.unwrap()
			.into_iter()
			.filter(|path| path.as_str().contains(".incoming/"))
			.collect();
		(files, incoming)
	}

	#[beet_core::test]
	async fn a_pull_lands_whole_or_not_at_all() {
		let laptop = source(&[
			("todos/main.bsx", MAIN),
			("todos/a.bin", "a one"),
			("todos/b.bin", "b one"),
			("todos/theme.json", r#"{"hue":1}"#),
		])
		.await;
		compile(&laptop).await.unwrap();
		let phone = BlobStore::temp();
		let sync = SourceSync::new(&phone, &entry(), branch());
		sync.pull(&space(&laptop, "todos")).await.unwrap();
		let before = working_tree(&phone).await;
		before.1.is_empty().xpect_true();

		// the laptop moves on, and one blob of three does not arrive
		write(&laptop, "todos/a.bin", "a two").await;
		write(&laptop, "todos/b.bin", "b two").await;
		write(&laptop, "todos/theme.json", r#"{"hue":2}"#).await;
		compile(&laptop).await.unwrap();
		let lost = laptop
			.list()
			.await
			.unwrap()
			.into_iter()
			.find(|path| {
				path.as_str()
					.ends_with(&format!("blobs/{}", Cid::raw(b"b two")))
			})
			.unwrap();
		laptop.remove(&lost).await.unwrap();
		sync.pull(&space(&laptop, "todos"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`b.bin`");
		working_tree(&phone).await.xpect_eq(before);

		// the next clears what a killed one left, and writes all three
		laptop.insert(&lost, "b two").await.unwrap();
		write(&phone, ".beet/sync/todos/main.incoming/c.bin", "half").await;
		sync.pull(&space(&laptop, "todos"))
			.await
			.unwrap()
			.written
			.xpect_eq(vec![
				fwd_path!("a.bin"),
				fwd_path!("b.bin"),
				fwd_path!("theme.json"),
			]);
		file_value(&phone, "todos/theme.json")
			.await
			.xpect_eq(value!({ "hue": 2u64 }));
		let (files, incoming) = working_tree(&phone).await;
		files[0].1.xpect_eq(b"a two".to_vec());
		files[1].1.xpect_eq(b"b two".to_vec());
		incoming.is_empty().xpect_true();
	}

	#[beet_core::test]
	async fn a_file_removed_on_both_sides_pulls() {
		let laptop =
			source(&[("todos/main.bsx", MAIN), ("todos/notes.md", "# notes")])
				.await;
		compile(&laptop).await.unwrap();
		let phone = BlobStore::temp();
		let sync = SourceSync::new(&phone, &entry(), branch());
		sync.pull(&space(&laptop, "todos")).await.unwrap();
		let notes = fwd_path!("todos/notes.md");
		laptop.remove(&notes).await.unwrap();
		compile(&laptop).await.unwrap();
		phone.remove(&notes).await.unwrap();
		sync.pull(&space(&laptop, "todos"))
			.await
			.unwrap()
			.xpect_eq(SourcePull::default());
	}
}
