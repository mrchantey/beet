//! [`SceneRecordStore`]: a repo's scene records, each read once.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;

/// The scene records of the repo `pds` is scoped to, each kept once it is
/// read and shared by every clone: a record is named by its content, so an
/// edit of a package reads again only the scenes that changed.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp();
/// let body = pds.upload_blob(b"a scene".to_vec(), MediaType::Postcard).await?;
/// let scene = EntityBodyRecord::new(SceneRecord::COLLECTION)
/// 	.with(&Provenance::default())?
/// 	.with(&body)?;
/// let scene = pds.put(&SceneRecord::accept(scene)?.rkeyed()).await?;
/// SceneRecordStore::new(pds)
/// 	.get(&SceneKey::of(&scene)?)
/// 	.await?
/// 	.body()
/// 	.get::<BlobRef>()?
/// 	.xpect_eq(body);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct SceneRecordStore {
	pds: Pds,
	/// Those read, by cid.
	kept: Arc<RwLock<HashMap<Cid, Arc<SceneRecord>>>>,
	/// Those being fetched, one reader fetching each as the rest wait for it
	/// to be kept.
	fetching: KeyedLocks,
}

impl SceneRecordStore {
	/// The scene records of the repo `pds` is scoped to.
	pub fn new(pds: Pds) -> Self {
		Self {
			pds,
			kept: default(),
			fetching: default(),
		}
	}

	/// The scene record `scene` names.
	///
	/// ## Errors
	/// Errors when the repo holds no such record, or another at its key.
	pub async fn get(&self, scene: &SceneKey) -> Result<Arc<SceneRecord>> {
		let kept = || self.kept.read().unwrap().get(&scene.cid).cloned();
		if let Some(record) = kept() {
			return record.xok();
		}
		let _fetching = self.fetching.lock(scene.cid.as_str()).await;
		if let Some(record) = kept() {
			return record.xok();
		}
		let named = self.pds.scene_ref(scene);
		let found = self
			.pds
			.get::<SceneRecord>(named.uri.rkey())
			.await?
			.ok_or_else(|| bevyhow!("no scene record at `{}`", named.uri))?;
		if found.cid != scene.cid {
			bevybail!(
				"the scene record at `{}` is {}, not the {} its package names",
				named.uri,
				found.cid,
				scene.cid
			);
		}
		let record = Arc::new(found.value);
		self.kept
			.write()
			.unwrap()
			.insert(scene.cid.clone(), record.clone());
		record.xok()
	}

	/// Drop every record kept that `files` does not name, so a server taking
	/// edits holds one package's scenes and not each it ever had.
	pub fn retain(&self, files: &FileIndex) {
		let named = files
			.scenes()
			.map(|(_, scene)| &scene.record.cid)
			.collect::<HashSet<_>>();
		self.kept
			.write()
			.unwrap()
			.retain(|cid, _| named.contains(cid));
	}
}
