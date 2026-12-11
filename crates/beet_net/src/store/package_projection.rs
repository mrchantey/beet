//! [`PackageProjection`]: a compiled package read as text, by path.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;
use bytes::Bytes;

/// A compiled package read as text, by path and never by cid: a read-only
/// [`BlobProvider`] over the package record of a branch, or a release, in
/// the repo its [`Pds`] is scoped to. A package's compiled form is DAG-CBOR
/// records and postcard blobs named by cid; this is the one way to read it
/// as files an agent greps and a reviewer diffs.
///
/// ```text
/// package.json            the package record, `Scenes`, `Files` and `LoadSets` by path, cids inside
/// files/<path>            each file of the branch, its bytes as written
/// scenes/<path>.json      each document's scene: { "meta": its scene record, "body": its scene body }
/// ```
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
	/// The directory this view is scoped to within the projection.
	subdir: FwdPath,
	/// The record once read, shared by every view of one projection.
	record: Arc<RwLock<Option<ProjectedRecord>>>,
}

/// What a [`PackageProjection`] reads off its package record.
#[derive(Debug, Clone)]
struct ProjectedRecord {
	/// The record as the protocol's json writes it, maps sorted.
	value: Value,
	files: Files,
	scenes: Scenes,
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
	/// The directory every file of the branch is under.
	pub const FILES: FwdPath = fwd_path!("files");
	/// The directory every document's scene is under.
	pub const SCENES: FwdPath = fwd_path!("scenes");

	/// The package `name` at its `variant` in the repo `pds` is scoped to.
	pub fn new(pds: Pds, name: PackageName, variant: PackageVariant) -> Self {
		Self {
			pds,
			name,
			variant,
			subdir: default(),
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
		let record = ProjectedRecord {
			value,
			files: body.try_get::<Files>()?.unwrap_or_default(),
			scenes: body.try_get::<Scenes>()?.unwrap_or_default(),
		};
		*self.record.write().unwrap() = Some(record.clone());
		record.xok()
	}

	/// Every path this projects, within the projection.
	async fn paths(&self) -> Result<Vec<FwdPath>> {
		let record = self.record().await?;
		let mut paths = vec![Self::PACKAGE];
		paths.extend(record.files.0.keys().map(|path| Self::FILES.join(path)));
		for path in record.scenes.0.keys() {
			paths.push(
				Self::SCENES.join(&FwdPath::new(format!("{path}.json"))?),
			);
		}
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
		if let Some(file) = path.strip_prefix(&Self::FILES) {
			let Some(blob) = record.files.0.get(&file) else {
				return Ok(None);
			};
			return self.blob(&blob.cid).await?.xsome().xok();
		}
		let Some(document) = path
			.strip_prefix(&Self::SCENES)
			.and_then(|scene| {
				scene.as_str().strip_suffix(".json").map(FwdPath::new)
			})
			.transpose()?
		else {
			return Ok(None);
		};
		let Some(scene) = record.scenes.0.get(&document) else {
			return Ok(None);
		};
		self.scene(scene).await?.xsome().xok()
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
		let rkey = scene.record.uri.rkey().clone();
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
		let bytes = self.blob(&scene.body_cid()?).await?;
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

	/// `path` within the projection, this view's directory joined.
	fn resolve(&self, path: &FwdPath) -> FwdPath { self.subdir.join(path) }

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

	fn with_subdir(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subdir: self.subdir.join(&path),
			..self.clone()
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subdir: default(),
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr { self.describe().into() }

	fn subdir(&self) -> FwdPath { self.subdir.clone() }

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
				.filter_map(|path| match this.subdir.is_empty() {
					true => Some(path),
					false => path
						.strip_prefix(&this.subdir)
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
		let mut files = Files::default();
		files.0.insert(fwd_path!("notes.txt"), notes);
		let mut scenes = Scenes::default();
		scenes.0.insert(fwd_path!("main.bsx"), SceneRef {
			record: scene,
			meta: default(),
			heads: default(),
			patched: None,
		});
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
			.with(&files)
			.unwrap()
			.with(&scenes)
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
			fwd_path!("files/notes.txt"),
			fwd_path!("package.json"),
			fwd_path!("scenes/main.bsx.json"),
		]);
	}

	/// A file reads as written, and the package record as json naming its
	/// documents by path.
	#[beet_core::test]
	async fn reads_files_and_the_package_record() {
		let (projection, _) = todos("projection-reads").await;
		projection
			.get(&fwd_path!("files/notes.txt"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"beets".to_vec());
		let package = projection.get(&fwd_path!("package.json")).await.unwrap();
		String::from_utf8(package.to_vec())
			.unwrap()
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
