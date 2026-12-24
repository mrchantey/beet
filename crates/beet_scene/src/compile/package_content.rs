//! [`PackageContent`]: what one commit determines of a package record or
//! release, so two compiles of it compare equal on any machine.
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a package record or release holds that its sources alone determine,
/// so two compiles of one commit, on any machine, compare equal: each file,
/// each document's scene and each load set by path with its cid, and every
/// other component by def id.
///
/// Set aside is what records when and where it compiled: the record's own
/// [`Provenance`], its [`SourceBranch`] (a branch record carries its own
/// `created`), the [`SourceCommit`], the package's version, which a
/// release picks, and the folders holding its files, compared as the files
/// they hold. A scene compares as it is shown, resolved
/// ([`SceneRef::resolved`]): its record's cid, its metadata and its heads,
/// never its uri, so a branch and the release frozen from it compare equal,
/// as does a release copied into the public repo to the space's, while a
/// compile laying none of the patches a release was resolved with differs
/// by each scene they patched. A dependency's pin compares alike, by the
/// release it names and its cid, never the repo it was read from.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let content = |created: Timestamp| {
/// 	let body = EntityBodyRecord::new(PackageRecord::COLLECTION)
/// 		.with(&Provenance {
/// 			created,
/// 			..default()
/// 		})
/// 		.unwrap()
/// 		.with(&Package::implicit("todos"))
/// 		.unwrap();
/// 	PackageContent::of(&body, &FileIndex::default()).unwrap()
/// };
/// content(Timestamp::now())
/// 	.differences(&content(Timestamp::default()))
/// 	.xpect_empty();
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct PackageContent {
	/// Each file's blob cid, by path.
	files: BTreeMap<FwdPath, Cid>,
	/// Each document's scene, by path.
	scenes: BTreeMap<FwdPath, SceneContent>,
	/// Each document's load set's cid, by path.
	load_sets: BTreeMap<FwdPath, Cid>,
	/// Every other component, by def id.
	components: BTreeMap<DefId, AtprotoValue>,
}

/// A scene as [`PackageContent`] compares it.
#[derive(Debug, Clone, PartialEq)]
struct SceneContent {
	/// The shown scene record's cid, which a compile with no wall clock in
	/// it makes the same everywhere.
	record: Cid,
	/// The document's metadata.
	meta: Map,
	/// The heads of the Automerge document it compiled from.
	heads: Vec<ChangeHash>,
}

impl PackageContent {
	/// The content of `body`, a package record's or a release's in `repo`,
	/// its tree read there.
	///
	/// ## Errors
	/// Errors when a folder does not read, or a component as its type.
	pub async fn read(repo: &Pds, body: &EntityBodyRecord) -> Result<Self> {
		Self::of(body, &FolderStore::new(repo.clone()).files_of(body).await?)
	}

	/// The content of `body`, a package record's or a release's, whose tree
	/// holds `files`.
	///
	/// ## Errors
	/// Errors when a component fails to read as its type.
	pub fn of(body: &EntityBodyRecord, files: &FileIndex) -> Result<Self> {
		let mut body = body.clone();
		for def in [
			Provenance::DEF,
			SourceBranch::DEF,
			SourceCommit::DEF,
			RootFolder::DEF,
			DroppedFolders::DEF,
		] {
			body.remove(&def);
		}
		if let Some(package) = body.try_get::<Package>()? {
			body.insert(&Package {
				version: Version::IMPLICIT,
				..package
			})?;
		}
		if let Some(mut dependencies) = body.try_get::<Dependencies>()? {
			for pin in dependencies
				.0
				.values_mut()
				.filter_map(|dependency| dependency.resolved.as_mut())
			{
				let uri = &pin.record.uri;
				pin.record.uri = AtUri::new(
					uri.did().clone(),
					uri.collection().clone(),
					uri.rkey().clone(),
				);
			}
			body.insert(&dependencies)?;
		}
		// each document and load set as it shows them, as a release holds them
		let files = files.clone().resolved();
		let scenes = files
			.scenes()
			.map(|(path, scene)| {
				(path.clone(), SceneContent {
					record: scene.record.cid.clone(),
					meta: scene.meta.clone(),
					heads: scene.heads.clone(),
				})
			})
			.collect();
		let load_sets = files
			.0
			.iter()
			.filter_map(|(path, file)| Some((path, file.load.as_ref()?)))
			.map(|(path, set)| {
				Value::from_serde(set)?
					.dag_cbor_cid()?
					.xmap(|cid| (path.clone(), cid))
					.xok()
			})
			.collect::<Result<_>>()?;
		let files = files
			.blobs()
			.map(|(path, blob)| (path.clone(), blob.cid.clone()))
			.collect();
		Self {
			files,
			scenes,
			load_sets,
			components: body
				.components()
				.map(|(def, value)| (def.clone(), value.clone()))
				.collect(),
		}
		.xok()
	}

	/// Each way `other` differs from this, files, scenes, load sets then
	/// components, each in order; empty when the two are one content.
	pub fn differences(&self, other: &Self) -> Vec<ContentDifference> {
		let mut differences = Vec::new();
		for path in Self::keys(&self.files, &other.files) {
			let (before, after) = (self.files.get(path), other.files.get(path));
			if before != after {
				differences.push(ContentDifference::File {
					path: path.clone(),
					before: before.cloned(),
					after: after.cloned(),
				});
			}
		}
		for path in Self::keys(&self.scenes, &other.scenes) {
			let (before, after) =
				(self.scenes.get(path), other.scenes.get(path));
			if before != after {
				differences.push(ContentDifference::Scene {
					path: path.clone(),
					before: before.map(|scene| scene.record.clone()),
					after: after.map(|scene| scene.record.clone()),
				});
			}
		}
		for path in Self::keys(&self.load_sets, &other.load_sets) {
			let (before, after) =
				(self.load_sets.get(path), other.load_sets.get(path));
			if before != after {
				differences.push(ContentDifference::LoadSet {
					path: path.clone(),
					before: before.cloned(),
					after: after.cloned(),
				});
			}
		}
		for def in Self::keys(&self.components, &other.components) {
			if self.components.get(def) != other.components.get(def) {
				differences.push(ContentDifference::Component(def.clone()));
			}
		}
		differences
	}

	/// Every key of `before` and `after`, in order, once.
	fn keys<'a, K: Ord, V>(
		before: &'a BTreeMap<K, V>,
		after: &'a BTreeMap<K, V>,
	) -> impl Iterator<Item = &'a K> {
		before
			.keys()
			.chain(after.keys())
			.collect::<BTreeSet<_>>()
			.into_iter()
	}
}

/// One way two [`PackageContent`]s differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentDifference {
	/// A file added, removed or changed, its blob's cid on each side.
	File {
		/// The file's path in the package.
		path: FwdPath,
		/// Its cid in the first, `None` where it is absent.
		before: Option<Cid>,
		/// Its cid in the second, `None` where it is absent.
		after: Option<Cid>,
	},
	/// A document's scene added, removed or changed, its record's cid on
	/// each side; a scene whose record matches but whose metadata or heads
	/// moved names one cid twice.
	Scene {
		/// The document's path in the package.
		path: FwdPath,
		/// Its scene record's cid in the first.
		before: Option<Cid>,
		/// Its scene record's cid in the second.
		after: Option<Cid>,
	},
	/// A document's load set added, removed or changed, its cid on each
	/// side.
	LoadSet {
		/// The document's path in the package.
		path: FwdPath,
		/// Its cid in the first.
		before: Option<Cid>,
		/// Its cid in the second.
		after: Option<Cid>,
	},
	/// A component added, removed or changed, by def id.
	Component(DefId),
}

/// One line, ie `file runtime/beet-site/browser/main.wasm: bafk.. -> bafk..`.
impl core::fmt::Display for ContentDifference {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let cid = |cid: &Option<Cid>| match cid {
			Some(cid) => cid.to_string(),
			None => "absent".to_string(),
		};
		match self {
			Self::File {
				path,
				before,
				after,
			} => write!(f, "file {path}: {} -> {}", cid(before), cid(after)),
			Self::Scene {
				path,
				before,
				after,
			} => write!(f, "scene {path}: {} -> {}", cid(before), cid(after)),
			Self::LoadSet {
				path,
				before,
				after,
			} => {
				write!(f, "load set {path}: {} -> {}", cid(before), cid(after))
			}
			Self::Component(def) => write!(f, "component {def} changed"),
		}
	}
}
