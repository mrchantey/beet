//! [`BranchPatches`]: an author's patches on one branch, read from its
//! package's space.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Every patch an author keeps on one branch, read from the package's space
/// by the document each targets (design items 146 and 155): what the scene
/// editor wrote there, laid over each scene the branch compiled to as it
/// loads, and resolved into a release's scenes.
///
/// A branch's package record names the scenes its sources compile to, so a
/// document's [shown](Self::shown) scene is its compiled scene with these
/// laid over it, a content id of both.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct BranchPatches {
	/// Each document's patches, in key order.
	documents: BTreeMap<FwdPath, Vec<StoredPatch>>,
}

/// One patch as its layer keeps it: the record and the version read.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct StoredPatch {
	/// The record's address and its cid as read.
	record: StrongRef,
	/// The record.
	patch: PatchRecord,
}

impl StoredPatch {
	/// The patch `patch` as read at `record`.
	pub fn new(record: StrongRef, patch: PatchRecord) -> Self {
		Self { record, patch }
	}

	/// The patch resolve lays over its document's body.
	///
	/// ## Errors
	/// Errors as [`ScenePatch::new`] refuses the target, ie one entering the
	/// document an instance shows.
	pub fn scene_patch(&self) -> Result<ScenePatch> {
		ScenePatch::try_from(self.patch.clone())
	}
}

impl BranchPatches {
	/// Every patch of `branch` in `space`, a package's space.
	///
	/// ## Errors
	/// Errors when the space cannot be listed, a record is no patch, or one
	/// is held at a key its target does not digest to.
	pub async fn read(space: &Pds, branch: &BranchName) -> Result<Self> {
		let mut patches = Self::default();
		for entry in space.list_records(&PatchRecord::COLLECTION).await? {
			let record = entry.strong_ref();
			let patch =
				PatchRecord::read(record.uri.rkey(), entry.value.decode())
					.map_err(|err| bevyhow!("`{}`: {err}", record.uri))?;
			if patch.branch().as_ref() != Some(branch) {
				continue;
			}
			patches.insert(StoredPatch::new(record, patch))?;
		}
		patches.xok()
	}

	/// The patches a release keeps of its branch's beyond its resolved
	/// scenes: each of `kept` entering an instance, which resolve cannot lay
	/// into the scene it is rooted in, so the release holds it whole and
	/// every runtime showing the release lays it over the instance's
	/// document (design item 155).
	///
	/// ## Errors
	/// Errors when a kept patch does not read.
	pub fn frozen(kept: &KeptPatches) -> Result<Self> {
		let mut patches = Self::default();
		for kept in &kept.0 {
			let patch = kept.read()?;
			if ScenePatch::steps_entered(patch.target()) > 0 {
				patches.insert(StoredPatch::new(kept.record.clone(), patch))?;
			}
		}
		patches.xok()
	}

	/// Keep `patch` beside its document's others, replacing one at its key.
	///
	/// ## Errors
	/// Errors when its target names no document.
	pub fn insert(&mut self, patch: StoredPatch) -> Result {
		let document = Self::document_of(patch.patch.target())?;
		let patches = self.documents.entry(document).or_default();
		patches
			.retain(|held| held.record.uri.rkey() != patch.record.uri.rkey());
		patches.push(patch);
		patches.sort_by(|a, b| a.record.uri.rkey().cmp(b.record.uri.rkey()));
		Ok(())
	}

	/// Drop the patch held at `rkey`, and its document once it has no other.
	pub fn remove(&mut self, rkey: &Rkey) {
		for patches in self.documents.values_mut() {
			patches.retain(|held| held.record.uri.rkey() != rkey);
		}
		self.documents.retain(|_, patches| !patches.is_empty());
	}

	/// The document a patch at `target` is of.
	///
	/// ## Errors
	/// Errors when `target` names no document.
	pub fn document_of(target: &SceneAddress) -> Result<FwdPath> {
		target
			.scene()
			.as_ref()
			.ok_or_else(|| bevyhow!("the patch at `{target}` names no scene"))?
			.fwd_path()
	}

	/// Whether no document is patched.
	pub fn is_empty(&self) -> bool { self.documents.is_empty() }

	/// Whether any patch enters an instance, so resolving it reads the
	/// document that instance shows.
	pub fn enters_instances(&self) -> bool {
		self.documents.values().flatten().any(|stored| {
			ScenePatch::steps_entered(stored.patch().target()) > 0
		})
	}

	/// Each patched document and its patches.
	pub fn documents(
		&self,
	) -> impl Iterator<Item = (&FwdPath, &[StoredPatch])> {
		self.documents
			.iter()
			.map(|(path, patches)| (path, patches.as_slice()))
	}

	/// The patches of the document at `path`.
	pub fn of(&self, path: &FwdPath) -> &[StoredPatch] {
		self.documents.get(path).map_or(&[], Vec::as_slice)
	}

	/// The layer resolve lays over the scene of `path`: each patch reaching
	/// its body, in key order. One entering the document an instance shows
	/// resolves with that document, and is left out.
	pub fn layer(&self, path: &FwdPath) -> Vec<ScenePatch> {
		self.of(path)
			.iter()
			.filter_map(|stored| stored.scene_patch().ok())
			.collect()
	}

	/// The content id of what the document at `path` shows, `scene` its
	/// compiled body's cid: `scene` itself where nothing patches it.
	pub fn shown(&self, path: &FwdPath, scene: &Cid) -> Cid {
		ResolveCache::shown(scene, &[self.layer(path)])
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn hue(branch: &str, hue: u32) -> PatchRecord {
		PatchRecord::parse(
			"main.bsx#org.beet.ui#theme",
			PatchOp::Set(value!({ "hue": hue })),
		)
		.unwrap()
		.with_branch(BranchName::parse(branch).unwrap())
	}

	/// A branch reads its own patches alone, and what it shows moves with
	/// them.
	#[beet_core::test]
	async fn reads_a_branchs_own_patches() {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		for patch in [hue("main", 300), hue("draft", 200)] {
			space
				.put_record(
					&PatchRecord::COLLECTION,
					Rkeyed::new(
						patch.rkey(),
						AtprotoValue::try_from(
							Value::from_serde(&patch).unwrap(),
						)
						.unwrap(),
					),
				)
				.await
				.unwrap();
		}
		let main = BranchPatches::read(&space, &BranchName::MAIN)
			.await
			.unwrap();
		let path = fwd_path!("main.bsx");
		main.of(&path).len().xpect_eq(1);
		main.of(&path)[0].patch().clone().xpect_eq(hue("main", 300));
		let scene = Cid::raw(b"the scene");
		main.shown(&path, &scene).xpect_not_eq(scene.clone());
		BranchPatches::default()
			.shown(&path, &scene)
			.xpect_eq(scene);
	}
}
