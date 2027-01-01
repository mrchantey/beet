//! [`PackageDocStore`]: the documents a package compiled to.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;

/// The documents of a compiled package, a branch's or a release's, over the
/// tree of folders its record names: each its scene's metadata with its body,
/// a [`SceneBody`], in a blob.
///
/// ```text
/// org.beet.package/main ──► org.beet.folder ──► chat.md: scene, metadata
/// ```
///
/// - A listing reads the folders and nothing else, so it answers each
///   document's frontmatter, and a caller asking for more has each fetched
///   ([`unlisted`](DocProvider::unlisted)).
/// - A file with no scene, ie a png, is no document.
/// - A document is at the version of its scene record, so an edit to its text
///   changing nothing it compiles to is no new version. One a branch patches
///   is answered patched.
/// - A document of a package it depends on is read by the name its own give it
///   ([`with_dependency`](Self::with_dependency)), and no listing holds one.
/// - Every write is refused. The truth is the text its author keeps, which
///   beet never writes: they change it and compile, or a patch is laid over
///   it. A folder of documents beet does write has a store of its own
///   ([`DocStore::with_folder`]).
///
/// It is of one version, so a page and the documents beside it agree: a
/// runtime that loads another shows that one's.
#[derive(Debug, Clone)]
pub struct PackageDocStore {
	package: PdsStore,
	scenes: SceneRecordStore,
	/// The root of the version's tree, `None` for a package holding no file.
	root: Option<RootFolder>,
	/// What each dependency exports, by the prefix its documents are named by.
	dependencies:
		Arc<BTreeMap<PackageName, (Arc<ExportedNames>, PackageDocStore)>>,
}

impl PackageDocStore {
	/// The documents of the package `package` reads at the version whose tree
	/// starts at `root`, `None` for one holding no file, sharing the folders
	/// and the blobs it keeps and the records `scenes` does.
	pub fn new(
		package: PdsStore,
		scenes: SceneRecordStore,
		root: Option<RootFolder>,
	) -> Self {
		Self {
			package,
			scenes,
			root,
			dependencies: default(),
		}
	}

	/// With each document `names` exports of `documents`, a package this one
	/// depends on, read at its name beneath `prefix`, one of this package's
	/// own at the same path winning.
	pub fn with_dependency(
		mut self,
		prefix: PackageName,
		names: Arc<ExportedNames>,
		documents: PackageDocStore,
	) -> Self {
		Arc::make_mut(&mut self.dependencies)
			.insert(prefix, (names, documents));
		self
	}

	/// The scene at `path` and the package holding it: this one, else the dependency whose prefix the path begins with.
	async fn locate(
		&self,
		path: &FwdPath,
	) -> Result<Option<(&Self, SceneRef)>> {
		if let Some(scene) = self.scene(path).await? {
			return (self, scene).xsome().xok();
		}
		let Some((prefix, name)) = path.as_str().split_once('/') else {
			return Ok(None);
		};
		let Some((names, documents)) = PackageName::parse(prefix)
			.ok()
			.and_then(|prefix| self.dependencies.get(&prefix))
		else {
			return Ok(None);
		};
		let Some(file) = names.get(&FwdPath::new(name)?) else {
			return Ok(None);
		};
		documents
			.scene(file)
			.await?
			.map(|scene| (documents, scene))
			.xok()
	}

	/// The scene this package's own file at `path` compiled to.
	async fn scene(&self, path: &FwdPath) -> Result<Option<SceneRef>> {
		self.package
			.folders()
			.file(self.root(), path)
			.await?
			.and_then(|file| file.scene)
			.xok()
	}

	/// The package's store.
	pub fn package(&self) -> &PdsStore { &self.package }

	fn root(&self) -> Option<&Cid> { self.root.as_ref().map(|root| &root.0) }

	/// The collection of the record naming what the package compiled to.
	fn collection(&self) -> Nsid {
		match self.package.variant().is_release() {
			true => ReleaseRecord::COLLECTION,
			false => PackageRecord::COLLECTION,
		}
	}

	fn rkey(&self) -> Rkey { self.package.variant().rkey(self.package.name()) }

	/// The document at `path` whole, as `scene` compiled.
	async fn document(
		&self,
		path: FwdPath,
		scene: SceneRef,
	) -> Result<StoredDocument> {
		let key = scene.resolved().record;
		let scene = self.scenes.get(&key).await?;
		let scene = scene.body();
		let mut record = DocumentRecord::default().with(&Spilled(
			[(SceneBody::DEF, scene.get::<BlobRef>()?)].into(),
		))?;
		for (def, value) in scene.components() {
			if def != &BlobRef::DEF {
				record.insert_value(def.clone(), value.clone())?;
			}
		}
		StoredDocument {
			path,
			cid: key.cid,
			record,
		}
		.xok()
	}

	/// The document at `path` as its folder lists it.
	fn listed(path: FwdPath, scene: SceneRef) -> Result<StoredDocument> {
		let mut record = DocumentRecord::default();
		for (def, value) in scene.meta.iter() {
			record.insert_value(
				DefId::parse(def.as_str())?,
				AtprotoValue::try_from(value.clone())?,
			)?;
		}
		StoredDocument {
			path,
			cid: scene.resolved().record.cid,
			record,
		}
		.xok()
	}

	fn refuse_write(&self) -> BevyError {
		bevyhow!(
			"the documents of {} are compiled from their text, which beet \
			 never writes: change it and compile, lay a patch over it, or \
			 give the folder a store of its own",
			self.describe()
		)
	}
}

impl StoreBackend for PackageDocStore {
	fn id(&self) -> &'static str { "package_docs" }

	fn describe(&self) -> String {
		self.package
			.pds()
			.uri(&self.collection(), &self.rkey())
			.to_string()
	}

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			this.package
				.pds()
				.get_record(&this.collection(), &this.rkey())
				.await?
				.is_some()
				.xok()
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}
}

impl DocProvider for PackageDocStore {
	fn supports_documents(&self, _capability: Capability) -> bool { false }

	fn unlisted(&self) -> Vec<DefId> {
		SceneRecord::components()
			.into_iter()
			.map(|component| component.def)
			.chain([SceneBody::DEF])
			.collect()
	}

	fn get_document(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<StoredDocument>>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			match this.locate(&path).await? {
				Some((package, scene)) => {
					package.document(path, scene).await?.xsome()
				}
				None => None,
			}
			.xok()
		})
	}

	fn list_documents(
		&self,
		scan: DocScan,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>> {
		let this = self.clone();
		Box::pin(async move {
			let files = this
				.package
				.folders()
				.files(this.root(), &scan.folder)
				.await?;
			let scenes = files.0.into_iter().filter_map(|(path, file)| {
				(scan.folder.join(&path), file.scene?).xsome()
			});
			scan.page(scenes)?
				.try_map(|(path, scene)| Self::listed(path, scene))
		})
	}

	fn apply_documents(
		&self,
		_writes: Vec<DocWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<Cid>>>> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn get_document_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
	) -> SendBoxedFuture<Result<Bytes>> {
		let (this, path) = (self.clone(), path.clone());
		let blob = blob.clone();
		Box::pin(async move {
			let package = match this.locate(&path).await? {
				Some((package, ..)) => &package.package,
				None => &this.package,
			};
			let pds = package.pds();
			match package.cache() {
				Some(cache) => cache.get(pds, &blob.cid).await?.bytes.xok(),
				None => DocBlobs::Pds(pds.clone()).get(None, &blob).await,
			}
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::store::document::doc_test::Progress;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;

	/// The package `todos`, compiled by hand into a repo of its own: a png
	/// and a document at each of `paths`, each saying its path in its
	/// metadata and provenance, its body a root of its own name.
	async fn todos(paths: &[&str]) -> (Pds, PackageDocStore) {
		let pds = Pds::temp();
		let name = PackageName::parse("todos").unwrap();
		let branch = Branch::new(name.clone(), BranchName::MAIN);
		let upload = async |bytes: Vec<u8>, media_type: MediaType| {
			pds.upload_blob(bytes, media_type).await.unwrap()
		};
		let mut files = FileIndex::from_iter([(
			fwd_path!("logo.png"),
			upload(b"png".to_vec(), MediaType::Png).await,
		)]);
		for path in paths {
			let mut root = Map::default();
			root.insert(DefId::of::<Name>().as_str(), *path);
			let body = SceneBody::root(EntityBody::from(root));
			let body = upload(
				MediaType::Postcard.serialize(&body).unwrap(),
				MediaType::Postcard,
			)
			.await;
			let said = Words(path.to_string());
			let scene = EntityBodyRecord::new(SceneRecord::COLLECTION)
				.with(&Provenance::default())
				.unwrap()
				.with(&body)
				.unwrap()
				.with(&said)
				.unwrap();
			let scene = pds
				.put(&SceneRecord::accept(scene).unwrap().rkeyed())
				.await
				.unwrap();
			let mut meta = Map::default();
			meta.insert(Words::DEF.as_str(), Value::from_serde(&said).unwrap());
			let text = upload(path.as_bytes().to_vec(), MediaType::Text).await;
			let mut file = PackageFile::new(text);
			file.scene = Some(SceneRef {
				record: SceneKey::of(&scene).unwrap(),
				meta,
				heads: default(),
				patched: None,
			});
			files.0.insert(FwdPath::new(*path).unwrap(), file);
		}
		let root = FolderStore::new(pds.clone())
			.write_files(files)
			.await
			.unwrap()
			.unwrap();
		let package = EntityBodyRecord::new(PackageRecord::COLLECTION)
			.with(&Provenance::default())
			.unwrap()
			.with(&branch)
			.unwrap()
			.with(&SourceBranch(StrongRef::new(
				pds.uri(&BranchRecord::COLLECTION, &branch.rkey()),
				Cid::new(Cid::DAG_CBOR, b"branch"),
			)))
			.unwrap()
			.with(&root)
			.unwrap();
		pds.put(&PackageRecord::accept(package).unwrap().rkeyed())
			.await
			.unwrap();
		let variant = PackageVariant::Branch(BranchName::MAIN);
		let documents = PackageDocStore::new(
			PdsStore::new(pds.clone(), name, variant),
			SceneRecordStore::new(pds.clone()),
			root.xsome(),
		);
		(pds, documents)
	}

	fn said<T>(page: &TablePage<LoadedDocument<T>>) -> Vec<String> {
		page.rows
			.iter()
			.map(|document| document.path().to_string())
			.collect()
	}

	/// A package's documents list with what their folders say of them, and
	/// one asked for more is fetched.
	#[beet_core::test]
	async fn reads_a_package() {
		let (_, package) =
			todos(&["index.md", "issues/a.md", "issues/b.md"]).await;
		let store = DocStore::new(package);
		let page = store
			.list::<Words>(DocScan::beneath(default()))
			.await
			.unwrap();
		// a png is no document
		said(&page).xpect_eq(vec!["index.md", "issues/a.md", "issues/b.md"]);
		page.rows[1].0.as_str().xpect_eq("issues/a.md");
		let issues = || DocScan::beneath(fwd_path!("issues"));
		let page = store
			.list::<Words>(issues().reverse().limit(1))
			.await
			.unwrap();
		said(&page).xpect_eq(vec!["issues/b.md"]);
		let page = store
			.list::<Words>(issues().reverse().with_cursor(page.cursor))
			.await
			.unwrap();
		said(&page).xpect_eq(vec!["issues/a.md"]);

		// one version, listed or read whole
		let listed = &page.rows[0];
		let whole = store
			.get::<(Words, Provenance)>(listed.path())
			.await
			.unwrap()
			.unwrap();
		whole.cid().xpect_eq(listed.cid().clone());
		// what a listing leaves out is there for a caller asking
		listed
			.get::<Provenance>()
			.unwrap_err()
			.to_string()
			.xpect_contains("the listing `issues/a.md` was read from leaves");
		store
			.list::<Provenance>(issues())
			.await
			.unwrap()
			.rows
			.len()
			.xpect_eq(2);
		store
			.load::<SceneBody>(listed)
			.await
			.unwrap()
			.entities
			.len()
			.xpect_eq(1);
		store
			.get::<()>(&fwd_path!("logo.png"))
			.await
			.unwrap()
			.xpect_none();
		store
			.get::<()>(&fwd_path!("issues"))
			.await
			.unwrap()
			.xpect_none();
		store
			.set(&fwd_path!("index.md"), words("mine"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never writes");
	}

	/// A folder of a package on a PDS with a store of its own, whichever
	/// backs it: one tree of paths through one store, and nothing written in
	/// the folder changes a record of the package's.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_folder_with_a_store_of_its_own() {
		let backings = [
			// the records of the package's own repo, for none
			None,
			TableDocStore::temp().xsome(),
			TableDocStore::new(
				JsonTableStore::over(BlobStore::temp()).unwrap(),
				DocBlobs::Store(BlobStore::temp()),
			)
			.xsome(),
			TableDocStore::new(
				RowFileTableStore::over(BlobStore::temp()).unwrap(),
				DocBlobs::Store(BlobStore::temp()),
			)
			.with_partition(DocPartition::Child)
			.xsome(),
			#[cfg(all(feature = "sqlite", not(target_arch = "wasm32")))]
			TableDocStore::new(
				TableStore::new(SqliteStore::memory("package-folder")),
				DocBlobs::Store(BlobStore::temp()),
			)
			.with_partition(DocPartition::Child)
			.xsome(),
		];
		for backing in backings {
			let (pds, package) = todos(&["index.md", "threads/seed.md"]).await;
			let backing =
				backing.unwrap_or_else(|| TableDocStore::of_pds(pds.clone()));
			let records = async || {
				let mut versions = Vec::new();
				for collection in [
					PackageRecord::COLLECTION,
					FolderRecord::COLLECTION,
					SceneRecord::COLLECTION,
				] {
					versions.extend(
						pds.list_records(&collection)
							.await
							.unwrap()
							.into_iter()
							.map(|entry| (entry.uri, entry.cid)),
					);
				}
				versions
			};
			let before = records().await;
			(before.len() >= 5).xpect_true();
			let store = DocStore::new(package)
				.with_folder(fwd_path!("threads"), DocStore::new(backing));
			let post = fwd_path!("threads/chat/posts/a");
			store
				.create(&post, words("w".repeat(90_000)))
				.await
				.unwrap();
			store
				.edit(&post, |record| record.insert(&Progress::new(0.5)))
				.await
				.unwrap();
			store
				.create(&fwd_path!("threads/chat/index"), words("a chat"))
				.await
				.unwrap();
			// each side through the one store
			store
				.get::<Words>(&fwd_path!("index.md"))
				.await
				.unwrap()
				.unwrap()
				.0
				.as_str()
				.xpect_eq("index.md");
			store
				.get::<(Words, Progress)>(&post)
				.await
				.unwrap()
				.unwrap()
				.0
				.0
				.len()
				.xpect_eq(90_000);
			let list = async |folder: FwdPath| {
				store
					.list::<Words>(DocScan::beneath(folder))
					.await
					.unwrap()
					.xmap(|page| said(&page))
			};
			list(fwd_path!("threads/chat"))
				.await
				.xpect_eq(vec!["threads/chat/index", "threads/chat/posts/a"]);
			// the package's listing holds its own files, the folder's none
			list(default()).await.xpect_eq(vec!["index.md"]);
			records().await.xpect_eq(before);
		}
	}
}
