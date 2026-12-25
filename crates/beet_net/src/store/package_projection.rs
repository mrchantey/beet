//! [`PackageProjection`]: a compiled package read as text, by path.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;
use bytes::Bytes;
use core::ops::Range;

/// A compiled package read as text, by path and never by cid: a read-only
/// [`BlobProvider`] over the package record of a branch, or a release, in
/// the repo its [`Pds`] is scoped to. A package's compiled form is DAG-CBOR
/// records and postcard blobs named by cid; this is the one way to read it
/// as files an agent greps and a reviewer diffs.
///
/// ```text
/// package.json              the package record
/// index.json                every file by path: its blob, and a document's scene, metadata and load set, cids inside
/// files/<path>              each file of the branch, its bytes as written
/// scenes/<path>.json        each document's scene as its source compiles: { "meta": its scene record, "body": its scene body }
/// resolved/<path>.json      each document's scene with the branch's patches laid over it, as a release freezes it
/// patches/<target>.json     each patch the branch keeps: the record as stored and its status
/// records/<nsid>/<rkey>.json every other record of the repo: the rows a package keeps in its space, its upstream
/// ```
///
/// A patch's status is the one the package record keeps ([`KeptPatches`]),
/// found by the compile or write that derived it, so the projection
/// resolves nothing and needs no type registry. The layers above the
/// branch's (the user's home, the user's space for someone else's package, the session)
/// live in stores of their own and are read by the runtime laying them,
/// never by a projection of the package.
///
/// Read with the store verbs every store has, and mirrored into a directory
/// by `beet store-sync`, which is the checkout a reviewer runs `diff -r` over:
/// the uri is `projection:` before any package uri, a source directory's
/// compiled form among them,
/// `projection:at:space/did:web:localhost/org.beet.space.package/beetmania?pds=fs:examples/beetmania/.beet/pds`.
///
/// Every write refuses: an author changes the package's sources and compiles,
/// so a write here could only mean writing compiled output back.
///
/// The record is read once, on first use, and held, as a [`PdsStore`] holds
/// its files: a projection is of one version.
#[derive(Clone, Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct PackageProjection {
	pds: Pds,
	name: PackageName,
	variant: PackageVariant,
	/// The folder this view is scoped to within the projection.
	subfolder: FwdPath,
	/// The record once read, shared by every view of one projection.
	record: Arc<RwLock<Option<ProjectedRecord>>>,
}

/// What a [`PackageProjection`] reads off its package record and repo.
#[derive(Debug, Clone)]
struct ProjectedRecord {
	/// The record as the protocol's json writes it, maps sorted.
	value: Value,
	files: FileIndex,
	/// Each kept patch by the path it projects at.
	patches: BTreeMap<FwdPath, KeptPatch>,
	/// Every other record of the repo by the path it projects at.
	records: BTreeMap<FwdPath, AtUri>,
}

impl core::fmt::Debug for PackageProjection {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("PackageProjection")
			.field("pds", &self.pds)
			.field("package", &self.name)
			.field("variant", &self.variant)
			.finish()
	}
}

impl PackageProjection {
	/// The provider id.
	pub const ID: &'static str = "projection";
	/// The package record, as json.
	pub const PACKAGE: FwdPath = fwd_path!("package.json");
	/// Every file of the package by its path, as json: its folders flat.
	pub const INDEX: FwdPath = fwd_path!("index.json");
	/// The folder every file of the branch is under.
	pub const FILES: FwdPath = fwd_path!("files");
	/// The folder every document's scene is under.
	pub const SCENES: FwdPath = fwd_path!("scenes");
	/// The folder every document's resolved scene is under.
	pub const RESOLVED: FwdPath = fwd_path!("resolved");
	/// The folder every kept patch is under, by target.
	pub const PATCHES: FwdPath = fwd_path!("patches");
	/// The folder every other record of the repo is under.
	pub const RECORDS: FwdPath = fwd_path!("records");
	/// The collections of the compiled package itself, projected by path
	/// rather than as records.
	const COMPILED: [Nsid; 5] = [
		SceneRecord::COLLECTION,
		FolderRecord::COLLECTION,
		PackageRecord::COLLECTION,
		BranchRecord::COLLECTION,
		ReleaseRecord::COLLECTION,
	];

	/// The package `name` at its `variant` in the repo `pds` is scoped to.
	pub fn new(pds: Pds, name: PackageName, variant: PackageVariant) -> Self {
		Self {
			pds,
			name,
			variant,
			subfolder: default(),
			record: default(),
		}
	}

	/// The projection of the package a package uri names, reached as a
	/// [`PdsStore`] of it is.
	///
	/// ## Errors
	/// Errors as [`PdsStore::from_uri`] does.
	#[cfg(feature = "std")]
	pub fn from_uri(uri: &PackageUri) -> Result<Self> {
		let store = PdsStore::from_uri(uri)?;
		Self::new(
			store.pds().clone(),
			store.name().clone(),
			store.variant().clone(),
		)
		.xok()
	}

	/// The collection the package record is in: a branch compiled, or a
	/// release.
	fn collection(&self) -> Nsid {
		match self.variant.is_release() {
			true => ReleaseRecord::COLLECTION,
			false => PackageRecord::COLLECTION,
		}
	}

	/// The package record this projects.
	pub fn record_uri(&self) -> AtUri {
		self.pds
			.uri(&self.collection(), &self.variant.rkey(&self.name))
	}

	/// The record as read, reading it on first use.
	async fn record(&self) -> Result<ProjectedRecord> {
		if let Some(record) = self.record.read().unwrap().clone() {
			return record.xok();
		}
		let rkey = self.variant.rkey(&self.name);
		let entry = self
			.pds
			.get_record(&self.collection(), &rkey)
			.await?
			.ok_or_else(|| {
				bevyhow!(
					"{} holds no `{}` at `{rkey}`: compile it, or release it",
					self.pds.describe(),
					self.collection()
				)
			})?;
		let mut value = Value::from(entry.value);
		let body = EntityBodyRecord::try_from(value.clone())?;
		value.sort_maps();
		let kept = body.try_get::<KeptPatches>()?.unwrap_or_default();
		let mut patches = BTreeMap::new();
		for kept in kept.0 {
			let path = Self::PATCHES.join(&FwdPath::new(format!(
				"{}.json",
				kept.read()?.target()
			))?);
			patches.insert(path, kept);
		}
		let records = self.records(&patches).await?;
		let record = ProjectedRecord {
			value,
			files: FolderStore::new(self.pds.clone()).files_of(&body).await?,
			patches,
			records,
		};
		*self.record.write().unwrap() = Some(record.clone());
		record.xok()
	}

	/// Every record of a space's repo outside the compiled package and
	/// the kept `patches`, by the path it projects at: none for the public
	/// repo, which lists no records across collections.
	async fn records(
		&self,
		patches: &BTreeMap<FwdPath, KeptPatch>,
	) -> Result<BTreeMap<FwdPath, AtUri>> {
		if !matches!(self.pds.scope(), RepoScope::Space { .. }) {
			return Ok(default());
		}
		let kept = patches
			.values()
			.map(|kept| kept.record.uri.rkey())
			.collect::<HashSet<_>>();
		let mut records = BTreeMap::new();
		for record in self.pds.list_refs().await? {
			let (collection, rkey) =
				(record.uri.collection(), record.uri.rkey());
			if Self::COMPILED.contains(collection)
				|| (collection == &PatchRecord::COLLECTION
					&& kept.contains(rkey))
			{
				continue;
			}
			let path = Self::RECORDS
				.join(&FwdPath::new(format!(
					"{collection}/{}.json",
					EmulatorPds::name_of(rkey)
				))?);
			records.insert(path, record.uri);
		}
		records.xok()
	}

	/// Every path this projects, within the projection.
	async fn paths(&self) -> Result<Vec<FwdPath>> {
		let record = self.record().await?;
		let mut paths = vec![Self::PACKAGE, Self::INDEX];
		paths.extend(record.files.paths().map(|path| Self::FILES.join(path)));
		for (path, _) in record.files.scenes() {
			let file = FwdPath::new(format!("{path}.json"))?;
			paths.push(Self::SCENES.join(&file));
			paths.push(Self::RESOLVED.join(&file));
		}
		paths.extend(record.patches.keys().cloned());
		paths.extend(record.records.keys().cloned());
		paths.sort();
		paths.xok()
	}

	/// The bytes at `path` within the projection, `None` where it projects
	/// nothing.
	async fn read(&self, path: &FwdPath) -> Result<Option<Bytes>> {
		let record = self.record().await?;
		if path == &Self::PACKAGE {
			return Self::json(record.value).xsome().xok();
		}
		if path == &Self::INDEX {
			let mut index = Value::from_serde(&record.files.0)?;
			index.sort_maps();
			return Self::json(index).xsome().xok();
		}
		if let Some(file) = path.strip_prefix(&Self::FILES) {
			let Some(blob) = record.files.blob(&file) else {
				return Ok(None);
			};
			return self.blob(&blob.cid).await?.xsome().xok();
		}
		if let Some(kept) = record.patches.get(path) {
			return Self::patch(kept).xsome().xok();
		}
		if let Some(uri) = record.records.get(path) {
			return self.stored(uri).await?.xsome().xok();
		}
		// a document's scene, as compiled or as resolved
		let (scene, resolved) = match (
			path.strip_prefix(&Self::SCENES),
			path.strip_prefix(&Self::RESOLVED),
		) {
			(Some(scene), _) => (scene, false),
			(_, Some(scene)) => (scene, true),
			_ => return Ok(None),
		};
		let Some(document) = scene
			.as_str()
			.strip_suffix(".json")
			.map(FwdPath::new)
			.transpose()?
		else {
			return Ok(None);
		};
		let Some(scene) = record.files.scene(&document) else {
			return Ok(None);
		};
		match resolved {
			true => self.scene(&scene.clone().resolved()).await,
			false => self.scene(scene).await,
		}?
		.xsome()
		.xok()
	}

	/// A kept patch as json: the record as stored, its status beside it.
	fn patch(kept: &KeptPatch) -> Bytes {
		let mut value = kept.patch.clone();
		if let Value::Map(map) = &mut value {
			map.remove("$type");
			map.insert("status", kept.status.to_string());
		}
		value.sort_maps();
		Self::json(value)
	}

	/// The record at `uri` as json.
	async fn stored(&self, uri: &AtUri) -> Result<Bytes> {
		let entry = self
			.pds
			.get_record(uri.collection(), uri.rkey())
			.await?
			.ok_or_else(|| {
				bevyhow!("{} holds no record `{uri}`", self.pds.describe())
			})?;
		let mut value = Value::from(entry.value);
		value.sort_maps();
		Self::json(value).xok()
	}

	/// The blob `cid` names in the repo.
	async fn blob(&self, cid: &Cid) -> Result<Bytes> {
		self.pds.get_blob(cid).await?.ok_or_else(|| {
			bevyhow!("{} holds no blob {cid}", self.pds.describe())
		})
	}

	/// The scene `scene` names as json: its scene record as `meta` and its
	/// body as `body`.
	async fn scene(&self, scene: &SceneRef) -> Result<Bytes> {
		let rkey = scene.record.rkey();
		let entry = self
			.pds
			.get_record(&SceneRecord::COLLECTION, &rkey)
			.await?
			.ok_or_else(|| {
				bevyhow!(
					"{} holds no scene record `{rkey}`",
					self.pds.describe()
				)
			})?;
		let meta = Value::from(entry.value);
		let bytes = self.blob(&scene.record.body).await?;
		let body = MediaType::Postcard.deserialize::<SceneBody>(&bytes)?;
		let mut scene = Map::default();
		scene.insert("meta", meta);
		scene.insert("body", Value::from_serde(&body)?);
		let mut scene = Value::Map(scene);
		scene.sort_maps();
		Self::json(scene).xok()
	}

	/// `value` as pretty json, one trailing newline, so a mirrored file
	/// diffs line by line.
	fn json(value: Value) -> Bytes {
		let mut json = value.to_json_pretty();
		json.push('\n');
		Bytes::from(json)
	}

	/// `path` within the projection, this view's folder joined.
	fn resolve(&self, path: &FwdPath) -> FwdPath { self.subfolder.join(path) }

	/// The error a path the projection holds nothing at reads as: a 404, as
	/// every backend answers one.
	fn not_found(&self, path: &FwdPath) -> BevyError {
		HttpError::new(
			StatusCode::NOT_FOUND,
			format!(
				"the projection of `{}` holds no `{path}`",
				self.record_uri()
			),
		)
		.into()
	}

	/// The refusal of every write.
	fn refuse_write(&self, path: &FwdPath) -> BevyError {
		bevyhow!(
			"the projection of `{}` is read only: change the package's \
			 sources and compile, rather than write `{path}`",
			self.record_uri()
		)
	}
}

impl StoreBackend for PackageProjection {
	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		format!("{}:{}", Self::ID, self.record_uri())
	}

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			this.pds
				.get_record(&this.collection(), &this.variant.rkey(&this.name))
				.await?
				.is_some()
				.xok()
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write(&default());
		Box::pin(async move { Err(refusal) })
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write(&default());
		Box::pin(async move { Err(refusal) })
	}
}

impl BlobProvider for PackageProjection {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subfolder: self.subfolder.join(&path),
			..self.clone()
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subfolder: default(),
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr { self.describe().into() }

	fn subfolder(&self) -> FwdPath { self.subfolder.clone() }

	fn insert(&self, path: &FwdPath, _body: Bytes) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write(path);
		Box::pin(async move { Err(refusal) })
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let this = self.clone();
		Box::pin(async move {
			this.paths()
				.await?
				.into_iter()
				.filter_map(|path| match this.subfolder.is_empty() {
					true => Some(path),
					false => path
						.strip_prefix(&this.subfolder)
						.filter(|path| !path.is_empty()),
				})
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			this.read(&this.resolve(&path))
				.await?
				.ok_or_else(|| this.not_found(&path))
		})
	}

	fn insert_from(
		&self,
		path: &FwdPath,
		_source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write(path);
		Box::pin(async move { Err(refusal) })
	}

	/// Cut from the whole file: a document is written out to be read.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		let get = self.get(path);
		Box::pin(async move { WholeFiles::cut(&get.await?, range).xok() })
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		let path = self.resolve(path);
		Box::pin(async move { this.paths().await?.contains(&path).xok() })
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write(path);
		Box::pin(async move { Err(refusal) })
	}

	/// None: the projection is read through its package's repo, never a
	/// public url of its own.
	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		Box::pin(async { Ok(None) })
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The uri of the package `todos` in an emulated repo kept in the
	/// in-memory store `store`.
	fn uri(store: &str) -> StoreUri {
		StoreUri::parse(&format!(
			"projection:at:space/did:web:localhost/org.beet.space.package/todos?pds=memory://{store}"
		))
		.unwrap()
	}

	/// The package `todos` compiled by hand into the repo [`uri`] names: one
	/// file, `notes.txt`, and one document, `main.bsx`, whose scene holds a
	/// named root. Answers its projection and the scene body's blob.
	async fn todos(store: &str) -> (BlobStore, BlobRef) {
		let StoreUri::Projection(package) = uri(store) else {
			unreachable!()
		};
		let pds = PdsStore::from_uri(&package).unwrap().pds().clone();
		pds.create_space().await.unwrap();
		let name = PackageName::parse("todos").unwrap();
		let notes = pds
			.upload_blob(b"beets".to_vec(), MediaType::Text)
			.await
			.unwrap();
		let mut root = Map::default();
		root.insert(DefId::of::<Name>().as_str(), "todos");
		let body = SceneBody::root(EntityBody::from(root));
		let body_blob = pds
			.upload_blob(
				MediaType::Postcard.serialize(&body).unwrap(),
				MediaType::Postcard,
			)
			.await
			.unwrap();
		let scene = EntityBodyRecord::new(SceneRecord::COLLECTION)
			.with(&Provenance::default())
			.unwrap()
			.with(&body_blob)
			.unwrap();
		let scene = pds
			.put(&SceneRecord::accept(scene).unwrap().rkeyed())
			.await
			.unwrap();
		let source = pds
			.upload_blob(b"<p>todos</p>".to_vec(), MediaType::Bsx)
			.await
			.unwrap();
		let mut files = FileIndex::from_iter([
			(fwd_path!("notes.txt"), notes),
			(fwd_path!("main.bsx"), source),
		]);
		files.0.get_mut(&fwd_path!("main.bsx")).unwrap().scene =
			Some(SceneRef {
				record: SceneKey::of(&scene).unwrap(),
				meta: default(),
				heads: default(),
				patched: None,
			});
		let root = FolderStore::new(pds.clone())
			.write_files(files)
			.await
			.unwrap()
			.unwrap();
		let branch = Branch::new(name.clone(), BranchName::MAIN);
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
		(BlobStore::from_uri(&uri(store)).unwrap(), body_blob)
	}

	/// Every root lists by path, never by cid.
	#[beet_core::test]
	async fn lists_each_root_by_path() {
		let (projection, _) = todos("projection-lists").await;
		projection.list().await.unwrap().xpect_eq(vec![
			fwd_path!("files/main.bsx"),
			fwd_path!("files/notes.txt"),
			fwd_path!("index.json"),
			fwd_path!("package.json"),
			fwd_path!("resolved/main.bsx.json"),
			fwd_path!("scenes/main.bsx.json"),
		]);
	}

	/// A kept patch lists by its target with its status, the package
	/// record's copy, and every other record of the repo by collection and
	/// key, the branch's own patch records not twice.
	#[beet_core::test]
	async fn lists_kept_patches_and_records() {
		let StoreUri::Projection(package) = uri("projection-patches") else {
			unreachable!()
		};
		let pds = PdsStore::from_uri(&package).unwrap().pds().clone();
		todos("projection-patches").await;
		let patch = PatchRecord::parse(
			"main.bsx#0/org.beet.ui#theme",
			PatchOp::Set(value!({ "hue": 300 })),
		)
		.unwrap()
		.with_branch(BranchName::MAIN);
		let value = Value::from_serde(&patch).unwrap();
		let stored = pds
			.put_record(
				&PatchRecord::COLLECTION,
				Rkeyed::new(
					patch.rkey(),
					AtprotoValue::try_from(value.clone()).unwrap(),
				),
			)
			.await
			.unwrap();
		pds.put_record(
			&nsid!("org.beet.todos.item"),
			Rkeyed::new(
				Rkey::parse("beets").unwrap(),
				AtprotoValue::try_from(value!({ "done": false })).unwrap(),
			),
		)
		.await
		.unwrap();
		// the record keeping the patch, as a compile writes it
		let rkey = PackageVariant::Branch(BranchName::MAIN)
			.rkey(&PackageName::parse("todos").unwrap());
		let mut body = EntityBodyRecord::try_from(Value::from(
			pds.get_record(&PackageRecord::COLLECTION, &rkey)
				.await
				.unwrap()
				.unwrap()
				.value,
		))
		.unwrap();
		body.insert(&KeptPatches(vec![KeptPatch {
			record: stored,
			patch: value,
			status: KeptStatus::orphaned("the entity `0` is gone"),
		}]))
		.unwrap();
		pds.put(&PackageRecord::accept(body).unwrap().rkeyed())
			.await
			.unwrap();

		let projection =
			BlobStore::from_uri(&uri("projection-patches")).unwrap();
		let listed = projection.list().await.unwrap();
		listed
			.contains(&fwd_path!("patches/main.bsx#0/org.beet.ui#theme.json"))
			.xpect_true();
		listed
			.contains(&fwd_path!("records/org.beet.todos.item/beets.json"))
			.xpect_true();
		listed
			.iter()
			.any(|path| path.as_str().starts_with("records/org.beet.patch/"))
			.xpect_false();
		let text = |path: FwdPath| {
			let projection = projection.clone();
			async move {
				String::from_utf8(projection.get(&path).await.unwrap().to_vec())
					.unwrap()
			}
		};
		text(fwd_path!("patches/main.bsx#0/org.beet.ui#theme.json"))
			.await
			.xpect_contains(r#""hue": 300"#)
			.xpect_contains("orphaned, the entity `0` is gone");
		text(fwd_path!("records/org.beet.todos.item/beets.json"))
			.await
			.xpect_contains(r#""done": false"#);
	}

	/// A file reads as written, the package record as json, and the index
	/// names every file by path, its folders flat.
	#[beet_core::test]
	async fn reads_files_and_the_package_record() {
		let (projection, _) = todos("projection-reads").await;
		projection
			.get(&fwd_path!("files/notes.txt"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"beets".to_vec());
		let text = async |path: FwdPath| {
			let bytes = projection.get(&path).await.unwrap();
			String::from_utf8(bytes.to_vec()).unwrap()
		};
		text(fwd_path!("package.json"))
			.await
			.xpect_contains("org.beet.core#rootFolder");
		text(fwd_path!("index.json"))
			.await
			.xpect_contains("\"main.bsx\"")
			.xpect_contains("\"notes.txt\"");
	}

	/// A scene's json parses back to a body of the cid its scene record
	/// names, so the text form loses nothing.
	#[beet_core::test]
	async fn a_scene_parses_back_to_its_body() {
		let (projection, body_blob) = todos("projection-scene").await;
		let json = projection
			.get(&fwd_path!("scenes/main.bsx.json"))
			.await
			.unwrap();
		let parsed = Value::parse_json(core::str::from_utf8(&json).unwrap())
			.unwrap()
			.as_map()
			.unwrap()
			.get("body")
			.unwrap()
			.clone()
			.into_serde::<SceneBody>()
			.unwrap();
		Cid::new(Cid::RAW, &MediaType::Postcard.serialize(&parsed).unwrap())
			.xpect_eq(body_blob.cid);
	}

	/// Every write refuses.
	#[beet_core::test]
	async fn refuses_writes() {
		let (projection, _) = todos("projection-writes").await;
		projection
			.insert(&fwd_path!("files/notes.txt"), "rutabaga")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("read only");
		projection
			.remove(&fwd_path!("package.json"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("read only");
	}

	/// A projection uri round trips, and names the store it builds.
	#[beet_core::test]
	fn parses_its_uri() {
		let parsed = uri("projection-uri");
		StoreUri::parse(&parsed.to_string())
			.unwrap()
			.xpect_eq(parsed.clone());
		BlobStore::from_uri(&parsed)
			.unwrap()
			.describe()
			.xpect_starts_with("projection:");
	}

	/// `store-sync` mirrors a projection into a directory whose files are
	/// the projection's paths.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn mirrors_into_a_directory() {
		let (projection, _) = todos("projection-mirror").await;
		let dir = TempDir::new().unwrap();
		let dest =
			StoreUri::parse(&format!("fs:{}", dir.as_ref().display())).unwrap();
		StoreMirror::new(
			SyncEnd::from_uri(&uri("projection-mirror")).unwrap(),
			SyncEnd::from_uri(&dest).unwrap(),
		)
		.run()
		.await
		.unwrap();
		let mut mirrored =
			BlobStore::from_uri(&dest).unwrap().list().await.unwrap();
		mirrored.sort();
		mirrored.xpect_eq(projection.list().await.unwrap());
		fs_ext::read_to_string(dir.as_ref().join("files/notes.txt"))
			.unwrap()
			.xpect_eq("beets");
	}
}
