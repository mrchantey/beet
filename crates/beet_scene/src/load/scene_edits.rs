//! [`LinkedPackage::write_edit`], [`LinkedPackage::write_patches`] and
//! [`LinkedPackage::discard_patches`]: an edited scene written as the patches
//! it needs over the scene its source compiles to, kept on the branch until
//! discarded, and
//! [`LinkedPackage::patch_report`], what each makes of its scene.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

/// What [`LinkedPackage::write_edit`] left a document showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenEdit {
	/// The content id the document now shows ([`LoadedPackage::scene`]).
	pub shown: Cid,
	/// What the document showed without the edit, where it had moved since the
	/// edit's base, so it shows more than the scene the editor sent.
	pub merged_over: Option<SceneBody>,
	/// Why each change left out of a merged edit no longer applied.
	pub dropped: Vec<SmolStr>,
}

impl LinkedPackage {
	/// Write `edited`, the document at `path` as edited, as the patches it
	/// needs over the scene its source compiles to:
	/// patch records on this branch in the package's space, each made
	/// against that scene, the source never written. Every patch the edit
	/// spells is put where it says something new, every one it no longer
	/// spells that applied is deleted, and one that did not apply (orphaned
	/// or shadowed) is kept untouched, so a patch is never dropped by an
	/// edit that could not see it. An entity the edit adds is keyed as no
	/// release mints, its parent's key, `/+` and a [`Tid`]
	/// ([`ScenePatch::insert_key`]), as the scene editor keys one; one
	/// under any other key, an edit made as text, is keyed so as it is
	/// written ([`SceneDiff::insert_keys`]).
	///
	/// Then everything the package record derives from its scenes is derived
	/// again over the patched scenes, as a compile derives it: the load sets
	/// reaching the document, the package meta, the document's frontmatter
	/// and what the patches raise ([`CompileWarning`]), each instance they
	/// leave failing among them, written whatever the check finds. The
	/// record is written only as it was read: where another write moved it
	/// since, everything is derived again from what that write left. Answers
	/// the content id the document now shows ([`LoadedPackage::scene`]).
	///
	/// Every runtime reading the package hears the change as any store
	/// change, and reloads the instances not already showing the edit.
	///
	/// `edited` replaces whatever the document showed. An edit made from a
	/// scene another may have moved since is [`write_edit`](Self::write_edit)'s.
	///
	/// ## Errors
	/// Errors for a release, which is never patched in place, when `path` is
	/// no document of the package, and when the edit makes a change no patch
	/// spells (ie an entity keyed as a release mints).
	pub async fn write_patches(
		&self,
		parsers: &DocParsers,
		path: &FwdPath,
		edited: &SceneBody,
	) -> Result<Cid> {
		self.write_scene(parsers, path, None, edited)
			.await?
			.shown
			.xok()
	}

	/// Write the changes `edited` makes to `base`, the document at `path` as
	/// its editor last knew it, shown as `seen`, as
	/// [`write_patches`](Self::write_patches) writes a whole scene. Where
	/// another edit or a compile moved the document since, the changes are laid
	/// over what it shows now, so an edit the editor never saw is kept, the
	/// later winning where both change one field. A change that no longer
	/// applies there is left out and listed ([`WrittenEdit::dropped`]).
	///
	/// ## Errors
	/// Errors as [`write_patches`](Self::write_patches) does.
	pub async fn write_edit(
		&self,
		parsers: &DocParsers,
		path: &FwdPath,
		(base, seen): (&SceneBody, &Cid),
		edited: &SceneBody,
	) -> Result<WrittenEdit> {
		self.write_scene(parsers, path, Some((base, seen)), edited)
			.await
	}

	/// Write `edited` whole, or where a `base` is given and the document has
	/// moved from it, the changes made to that base.
	async fn write_scene(
		&self,
		parsers: &DocParsers,
		path: &FwdPath,
		base: Option<(&SceneBody, &Cid)>,
		edited: &SceneBody,
	) -> Result<WrittenEdit> {
		let _holding = self.loader().pds().hold().await?;
		let record = BranchRecordEdit::read(self).await?;
		let compiled = record.scene(path)?;
		let body = self.scene_body(&record.files, path).await?;
		let pds = self.loader().pds();
		let mut patches = BranchPatches::read(pds, &record.branch).await?;
		let held = patches.of(path).to_vec();

		// which held patches applied over the compiled scene: those the edit
		// saw, and may rewrite or delete
		let applying = held
			.iter()
			.filter_map(|stored| {
				stored.scene_patch().ok().map(|patch| (stored, patch))
			})
			.collect::<Vec<_>>();
		let moved_from = base
			.filter(|(_, seen)| {
				**seen != patches.shown(path, &compiled.record.body)
			})
			.map(|(base, _)| base);
		let (applied, merged) = {
			let registry = parsers.types().read();
			let schemas = SchemaRegistry::default();
			let layer =
				applying.iter().map(|(_, patch)| patch.clone()).collect();
			let resolved = ResolvedScene::resolve(
				body.clone(),
				&[layer],
				SchemaResolver::new(&schemas, &registry),
			);
			let applied = applying
				.iter()
				.zip(resolved.statuses()[0].iter())
				.filter(|(_, status)| **status == PatchStatus::Applied)
				.map(|((stored, _), _)| stored.record().uri.rkey().clone())
				.collect::<HashSet<_>>();
			let merged = moved_from.map(|base| {
				let (merged, dropped) = Self::merge_edit(
					path,
					base,
					edited,
					resolved.body(),
					SchemaResolver::new(&schemas, &registry),
				);
				(merged, (dropped, resolved.body().clone()))
			});
			(applied, merged)
		};
		let (merged, left) = merged.unzip();
		let (dropped, merged_over) = left.unzip();

		// the patches the edit spells over the compiled scene, an entity it
		// adds keyed as an insert keys one
		let edited = SceneDiff::insert_keys(
			&body,
			merged.unwrap_or_else(|| edited.clone()),
		);
		let diff = SceneDiff::new(&body, &edited).patches(path.as_str());
		if !diff.unspellable.is_empty() {
			bevybail!(
				"`{path}` holds changes no patch spells: {}",
				diff.unspellable
					.iter()
					.map(|(change, reason)| format!("{change} ({reason})"))
					.collect::<Vec<_>>()
					.join("; ")
			);
		}
		// each write, beside the patch it puts, `None` for a delete
		let mut writes = Vec::<(RecordWrite, Option<PatchRecord>)>::new();
		let mut spelled = HashSet::<Rkey>::default();
		for patch in diff.patches {
			let patch = PatchRecord::from(patch)
				.with_made_against(pds.scene_ref(&compiled.record))
				.with_branch(record.branch.clone());
			let rkey = patch.rkey();
			spelled.insert(rkey.clone());
			let held =
				held.iter().find(|held| held.record().uri.rkey() == &rkey);
			// one saying the same keeps the scene it was made against
			if held.is_some_and(|held| {
				held.patch().target() == patch.target()
					&& held.patch().op() == patch.op()
			}) {
				continue;
			}
			writes.push((
				Self::patch_write(&patch, held.is_some())?,
				Some(patch),
			));
		}
		for rkey in applied.iter().filter(|rkey| !spelled.contains(*rkey)) {
			let write = RecordWrite::Delete {
				collection: PatchRecord::COLLECTION,
				rkey: rkey.clone(),
			};
			writes.push((write, None));
		}
		let wrote = !writes.is_empty();
		// applied, then kept in the patches read, so they are listed once
		for batch in RecordWrite::batches_by(writes, |(write, _)| write) {
			let written = pds
				.apply_writes(
					batch.iter().map(|(write, _)| write.clone()).collect(),
				)
				.await?;
			for (version, (write, patch)) in written.into_iter().zip(batch) {
				match (version, patch) {
					(Some(version), Some(patch)) => {
						patches.insert(StoredPatch::new(version, patch))?
					}
					_ => patches.remove(write.rkey()),
				}
			}
		}

		if wrote {
			record
				.settle(self, parsers, &mut patches, &[path.clone()])
				.await?;
		}
		let shown = patches.shown(path, &compiled.record.body);
		info!(
			"`{path}` written as {} patches, shown as {shown}, in {}",
			patches.of(path).len(),
			pds.describe()
		);
		WrittenEdit {
			shown,
			merged_over,
			dropped: dropped.unwrap_or_default(),
		}
		.xok()
	}

	/// The changes `edited` makes to `base`, laid over `shown`, the document at
	/// `path` as it now stands, beside why each one left out does not apply
	/// there.
	fn merge_edit(
		path: &FwdPath,
		base: &SceneBody,
		edited: &SceneBody,
		shown: &SceneBody,
		resolver: SchemaResolver,
	) -> (SceneBody, Vec<SmolStr>) {
		let edited = SceneDiff::insert_keys(base, edited.clone());
		let changes = SceneDiff::new(base, &edited).patches(path.as_str());
		let resolved = ResolvedScene::resolve(
			shown.clone(),
			core::slice::from_ref(&changes.patches),
			resolver,
		);
		let unapplied =
			resolved.unapplied().filter_map(|(_, index, status)| {
				match (status, changes.patches[index].op()) {
					// placed last, or already gone as it asks
					(PatchStatus::Orphaned(Orphan::Sibling(_)), _)
					| (_, PatchOp::Remove) => None,
					(status, _) => {
						Some(KeptStatus::from(status.clone()).to_string())
					}
				}
			});
		let dropped = changes
			.unspellable
			.iter()
			.map(|(change, reason)| format!("{change} ({reason})"))
			.chain(unapplied)
			.map(SmolStr::from)
			.collect();
		(resolved.body().clone(), dropped)
	}

	/// The scene body `files` names at `path`, the scene its source
	/// compiles to, fetched through the loader.
	async fn scene_body(
		&self,
		files: &FileIndex,
		path: &FwdPath,
	) -> Result<SceneBody> {
		let scene = files.scene(path).ok_or_else(|| {
			bevyhow!("`{path}` is no document of the package")
		})?;
		let (bytes, _) = self.loader().blob(&scene.record.body, path).await?;
		MediaType::Postcard
			.deserialize::<SceneBody>(&bytes)
			.map_err(|err| bevyhow!("`{path}`: {err}"))
	}

	/// Write `patch` on this branch at its target, as the scene editor
	/// writes one: made against the scene its document
	/// compiles to, a set merged over the set already held there as an
	/// editor's second change to one component is, then everything the
	/// package record derives from its scenes derived again. Answers the
	/// patch as the record now keeps it.
	///
	/// A patch that would not apply is refused rather than kept, so an
	/// address that reaches nothing is never written as an orphan. It is
	/// written only over the version it was merged with: where another write
	/// moved that since, it is merged with what that write left, so neither
	/// is lost.
	///
	/// ## Errors
	/// Errors for a release, when the target names no document of the
	/// package, and when the patch would be orphaned or shadowed.
	pub async fn put_patch(
		&self,
		parsers: &DocParsers,
		patch: PatchRecord,
	) -> Result<KeptPatch> {
		let _holding = self.loader().pds().hold().await?;
		for attempt in 1.. {
			match self.try_put_patch(parsers, &patch).await {
				Err(err)
					if RecordConflict::of(&err).is_some()
						&& attempt < BranchRecordEdit::MAX_ATTEMPTS => {}
				put => return put,
			}
		}
		unreachable!("the last attempt answers")
	}

	/// [`put_patch`](Self::put_patch) once.
	///
	/// ## Errors
	/// Errors as [`put_patch`](Self::put_patch) does, and with a
	/// [`RecordConflict`] where another write moved the patch since it was
	/// read.
	async fn try_put_patch(
		&self,
		parsers: &DocParsers,
		patch: &PatchRecord,
	) -> Result<KeptPatch> {
		let record = BranchRecordEdit::read(self).await?;
		let pds = self.loader().pds();
		let mut patches = BranchPatches::read(pds, &record.branch).await?;
		let document = BranchPatches::document_of(patch.target())?;
		let compiled = record.scene(&document)?;
		let branch = Some(record.branch.clone());
		let rkey = PatchRecord::rkey_of(patch.target(), &branch);
		let held = patches
			.of(&document)
			.iter()
			.find(|stored| stored.record().uri.rkey() == &rkey)
			.cloned();
		let op = match (held.as_ref().map(|held| held.patch().op()), patch.op())
		{
			(Some(PatchOp::Set(held)), PatchOp::Set(over)) => {
				let mut merged = held.clone();
				merged.merge(over.clone());
				PatchOp::Set(merged)
			}
			(_, op) => op.clone(),
		};
		let patch = PatchRecord::new(patch.target().clone(), op)
			.with_made_against(pds.scene_ref(&compiled.record))
			.with_branch(record.branch.clone());

		// what it would make of its scene beside the branch's others
		let bodies = match ScenePatch::steps_entered(patch.target()) {
			0 => BTreeMap::from([(
				document.clone(),
				self.scene_body(&record.files, &document).await?,
			)]),
			_ => self.scene_bodies(&record.files).await?,
		};
		let mut trial = patches.clone();
		trial.insert(StoredPatch::new(
			StrongRef::new(
				pds.uri(&PatchRecord::COLLECTION, &rkey),
				Cid::raw(b"unwritten"),
			),
			patch.clone(),
		))?;
		let status = {
			let registry = parsers.types().read();
			let schemas = SchemaRegistry::default();
			PatchedScenes::status_of(
				&trial,
				&patch,
				SchemaResolver::new(&schemas, &registry),
				&|path| bodies.get(path),
			)?
		};
		if status != PatchStatus::Applied {
			bevybail!(
				"the patch at `{}` would not apply, so it is not written: {}",
				patch.target(),
				KeptStatus::from(status)
			);
		}

		let version = pds
			.put_record_if(
				&PatchRecord::COLLECTION,
				Self::patch_body(&patch)?,
				Precondition::over(
					held.as_ref().map(|held| &held.record().cid),
				),
			)
			.await?;
		patches.insert(StoredPatch::new(version, patch))?;
		record
			.settle(self, parsers, &mut patches, &[document])
			.await?
			.0
			.into_iter()
			.find(|kept| kept.record.uri.rkey() == &rkey)
			.ok_or_else(|| bevyhow!("the patch at `{rkey}` was not kept"))
	}

	/// The write putting `patch` at its key, an update where `exists`.
	///
	/// ## Errors
	/// Errors when the patch does not serialize as a record.
	fn patch_write(patch: &PatchRecord, exists: bool) -> Result<RecordWrite> {
		let record = Self::patch_body(patch)?;
		let collection = PatchRecord::COLLECTION;
		match exists {
			true => RecordWrite::Update { collection, record },
			false => RecordWrite::Create { collection, record },
		}
		.xok()
	}

	/// `patch` as the record its key holds.
	///
	/// ## Errors
	/// Errors when the patch does not serialize as a record.
	fn patch_body(patch: &PatchRecord) -> Result<Rkeyed<AtprotoValue>> {
		Rkeyed::new(
			patch.rkey(),
			AtprotoValue::try_from(Value::from_serde(patch)?)?,
		)
		.xok()
	}

	/// Discard the patches at `target`: a scoped address discards the one
	/// patch there, a document's path every patch of that document, so it
	/// shows the scene its source compiles to again. Then everything the
	/// package record derives from its scenes is derived again, as a write
	/// does. Answers how many patches were discarded.
	///
	/// ## Errors
	/// Errors for a release, and when `target` names no patch.
	pub async fn discard_patches(
		&self,
		parsers: &DocParsers,
		target: &str,
	) -> Result<usize> {
		let _holding = self.loader().pds().hold().await?;
		let record = BranchRecordEdit::read(self).await?;
		let pds = self.loader().pds();
		let patches = BranchPatches::read(pds, &record.branch).await?;
		let (document, discarded) = match target.contains('#') {
			true => {
				let target = SceneAddress::parse(target, AddressRoot::Scene)?;
				let document = BranchPatches::document_of(&target)?;
				let discarded = patches
					.of(&document)
					.iter()
					.filter(|stored| stored.patch().target() == &target)
					.cloned()
					.collect::<Vec<_>>();
				(document, discarded)
			}
			false => {
				let document = FwdPath::new(target)?;
				(document.clone(), patches.of(&document).to_vec())
			}
		};
		if discarded.is_empty() {
			bevybail!("`{target}` holds no patch to discard");
		}
		for batch in RecordWrite::batches(discarded.iter().map(|stored| {
			RecordWrite::Delete {
				collection: PatchRecord::COLLECTION,
				rkey: stored.record().uri.rkey().clone(),
			}
		})) {
			pds.apply_writes(batch).await?;
		}
		let mut patches = patches;
		for stored in &discarded {
			patches.remove(stored.record().uri.rkey());
		}
		record
			.settle(self, parsers, &mut patches, &[document.clone()])
			.await?;
		debug!(
			"{} patches to `{document}` discarded in {}",
			discarded.len(),
			pds.describe()
		);
		discarded.len().xok()
	}

	/// Adopt every patch the user's space keeps for this package into its branch,
	/// its author taking a user's patches as their own:
	/// each written again under the branch, made against the scene its
	/// document compiles to now, then discarded from the user's space, so every
	/// scene shows the same and the next release resolves them in. An
	/// inline record's patch is its user's record and stays. Answers how
	/// many were adopted.
	///
	/// ## Errors
	/// Errors for a release, and when a patch targets no document of the
	/// package.
	pub async fn adopt_patches(
		&self,
		parsers: &DocParsers,
		records: &Records,
	) -> Result<usize> {
		let _holding = self.loader().pds().hold().await?;
		let record = BranchRecordEdit::read(self).await?;
		let pds = self.loader().pds();
		let mut patches = BranchPatches::read(pds, &record.branch).await?;
		let held = records.patches().await?;
		let inline = Record::inline_def();
		// every scene, where a value patch may be an inline record's row
		let bodies = match held.iter().any(|held| {
			held.layer() == Layer::User
				&& held.patch().target().def() == Some(&inline)
		}) {
			true => self.scene_bodies(&record.files).await?,
			false => default(),
		};
		let mut adopting = Vec::new();
		{
			let registry = parsers.types().read();
			let schemas = SchemaRegistry::default();
			let resolver = SchemaResolver::new(&schemas, &registry);
			for held in held {
				let target = held.patch().target();
				if held.layer() != Layer::User {
					continue;
				}
				// an inline record's row stays, as does a value patch whose
				// entity is gone, which may yet be one
				if target.def() == Some(&inline) {
					let row = match PatchedScenes::reached(
						&patches,
						target,
						resolver,
						&|path| bodies.get(path),
					)? {
						Ok((_, shown)) => target
							.entity()
							.is_none_or(|key| Record::is_row_at(&shown, key)),
						Err(_) => true,
					};
					if row {
						continue;
					}
				}
				adopting.push(held);
			}
		}
		if adopting.is_empty() {
			return 0.xok();
		}
		let mut documents = Vec::<FwdPath>::new();
		let mut writes = Vec::new();
		for held in &adopting {
			let document = BranchPatches::document_of(held.patch().target())?;
			let patch = held
				.patch()
				.clone()
				.with_made_against(
					pds.scene_ref(&record.scene(&document)?.record),
				)
				.with_branch(record.branch.clone());
			let rkey = patch.rkey();
			let exists = patches
				.of(&document)
				.iter()
				.any(|stored| stored.record().uri.rkey() == &rkey);
			writes.push((Self::patch_write(&patch, exists)?, patch));
			if !documents.contains(&document) {
				documents.push(document);
			}
		}
		for batch in RecordWrite::batches_by(writes, |(write, _)| write) {
			let written = pds
				.apply_writes(
					batch.iter().map(|(write, _)| write.clone()).collect(),
				)
				.await?;
			for (version, (_, patch)) in written.into_iter().zip(batch) {
				if let Some(version) = version {
					patches.insert(StoredPatch::new(version, patch))?;
				}
			}
		}
		record
			.settle(self, parsers, &mut patches, &documents)
			.await?;
		let below_session = records.clone().without_session();
		for held in &adopting {
			below_session.remove_patch(held.patch().target()).await?;
		}
		debug!(
			"{} patches adopted from the user's space into {}",
			adopting.len(),
			pds.describe()
		);
		adopting.len().xok()
	}

	/// What each patch this branch keeps makes of the scene its document
	/// compiles to now, by document and key, as the package record's last
	/// derivation found it ([`KeptPatches`]): its status, one entering an
	/// instance resolved with the document that instance shows.
	///
	/// ## Errors
	/// Errors for a release, which keeps no patches, and when the record
	/// does not read.
	pub async fn patch_report(&self) -> Result<Vec<PatchReport>> {
		let record = BranchRecordEdit::read(self).await?;
		record
			.body
			.try_get::<KeptPatches>()?
			.unwrap_or_default()
			.0
			.into_iter()
			.map(|kept| {
				let patch = kept.read()?;
				let document = BranchPatches::document_of(patch.target())?;
				PatchReport {
					resolved_against: record
						.files
						.scene(&document)
						.map(|scene| record.pds.scene_ref(&scene.record)),
					document,
					stored: StoredPatch::new(kept.record, patch),
					status: kept.status,
				}
				.xok()
			})
			.collect()
	}

	/// The compiled body of every document of `files`, which a patch
	/// entering an instance may reach.
	///
	/// ## Errors
	/// Errors when a scene does not fetch.
	pub(crate) async fn scene_bodies(
		&self,
		files: &FileIndex,
	) -> Result<BTreeMap<FwdPath, SceneBody>> {
		async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			files.scenes().map(async |(path, _)| {
				(path.clone(), self.scene_body(files, path).await?)
					.xok::<BevyError>()
			}),
		)
		.await?
		.into_iter()
		.collect::<BTreeMap<_, _>>()
		.xok()
	}
}

/// One patch a branch keeps, as [`LinkedPackage::patch_report`] finds it.
#[derive(Debug, Clone)]
pub struct PatchReport {
	/// The document it patches.
	pub document: FwdPath,
	/// The record as read.
	pub stored: StoredPatch,
	/// What resolve made of it, over its document or, for one entering an
	/// instance, the document that instance shows.
	pub status: KeptStatus,
	/// The scene its document compiles to now, which it is resolved
	/// against, `None` where the document is gone.
	pub resolved_against: Option<StrongRef>,
}

impl PatchReport {
	/// Whether the source changed under it: the scene it was made against
	/// is not the one its document compiles to now.
	pub fn moved(&self) -> bool {
		match (self.stored.patch().made_against(), &self.resolved_against) {
			(Some(made), Some(now)) => made.uri.rkey() != now.uri.rkey(),
			_ => false,
		}
	}
}

impl core::fmt::Display for PatchReport {
	/// The target, the op as the record writes it, the status and both
	/// scenes by body cid, ie `main.bsx#0/p.0/org.beet.core#text {"set":
	/// "Hi"} applied, made against bafk.., resolved against bafk..`.
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let patch = self.stored.patch();
		write!(
			f,
			"{} {}",
			patch.target(),
			patch.op_value().to_json_string()
		)?;
		write!(f, " {}", self.status)?;
		if let Some(made) = patch.made_against() {
			write!(f, ", made against {}", made.uri.rkey())?;
		}
		if let Some(now) = &self.resolved_against {
			write!(f, ", resolved against {}", now.uri.rkey())?;
		}
		if self.moved() {
			write!(f, ", the source changed under it")?;
		}
		Ok(())
	}
}

/// The package record of a branch read for a rewrite: its body changed in
/// place, then written only if nothing moved it since the read.
struct BranchRecordEdit {
	pds: Pds,
	folders: FolderStore,
	/// The branch the record is of, which its patches name.
	branch: BranchName,
	/// The version read, the write's precondition.
	read: StrongRef,
	body: EntityBodyRecord,
	/// The tree as it was read.
	tree: FolderTree,
	/// Every file, a document's scene and load set moved as it is derived.
	files: FileIndex,
}

impl BranchRecordEdit {
	/// The package record of `linked`'s branch as it now stands, an earlier
	/// write in it.
	async fn read(linked: &LinkedPackage) -> Result<Self> {
		let package = linked.package();
		let name = &package.package().name;
		let PackageVariant::Branch(branch) = package.variant() else {
			bevybail!(
				"`{}` is a release, which is never patched in place: edit \
				 its branch",
				package.record().uri
			);
		};
		let pds = linked.loader().pds().clone();
		let rkey = package.variant().rkey(name);
		let folders = linked.loader().folders().clone();
		let found = folders
			.read(&PackageRecord::COLLECTION, &rkey)
			.await?
			.ok_or_else(|| bevyhow!("`{}` is gone", package.record().uri))?;
		Self {
			pds,
			folders,
			branch: branch.clone(),
			read: found.record,
			body: found.body,
			files: found.tree.files.clone(),
			tree: found.tree,
		}
		.xok()
	}

	/// How many times a rewrite another write beat is derived again: each
	/// time, another write landed.
	const MAX_ATTEMPTS: usize = 16;

	/// Derive the record again over `patches`, already written, each of
	/// `touched` a document they moved, and write it, answering the patches
	/// it keeps. Where another write moved the record since it was read,
	/// both the record and the patches are read again and it is derived from
	/// those, so neither write is lost.
	async fn settle(
		mut self,
		linked: &LinkedPackage,
		parsers: &DocParsers,
		patches: &mut BranchPatches,
		touched: &[FwdPath],
	) -> Result<KeptPatches> {
		for attempt in 1.. {
			for document in touched {
				self.derive(linked, parsers, patches, document).await?;
			}
			let kept = self.body.try_get::<KeptPatches>()?.unwrap_or_default();
			match self.write().await {
				Ok(()) => return kept.xok(),
				Err(err)
					if RecordConflict::of(&err).is_some()
						&& attempt < Self::MAX_ATTEMPTS =>
				{
					self = Self::read(linked).await?;
					*patches =
						BranchPatches::read(&self.pds, &self.branch).await?;
				}
				Err(err) => return Err(err),
			}
		}
		unreachable!("the last attempt answers")
	}

	/// The scene the package names at `path`, what its source compiles to.
	fn scene(&self, path: &FwdPath) -> Result<SceneRef> {
		self.files
			.scene(path)
			.cloned()
			.ok_or_else(|| bevyhow!("`{path}` is no document of the package"))
	}

	/// Derive again everything the record derives from its scenes, with
	/// `patches` laid over them, as a compile derives it: each patched
	/// scene resolved and written beside it, the load sets
	/// reaching `touched`, the package meta, `touched`'s frontmatter, and
	/// what the patches raise, replacing what earlier patches raised and
	/// keeping the compile's own warnings. Each warning is logged.
	async fn derive(
		&mut self,
		linked: &LinkedPackage,
		parsers: &DocParsers,
		patches: &BranchPatches,
		touched: &FwdPath,
	) -> Result {
		let mut set = self.scene_set(linked.loader()).await?;
		let patched_paths = patches
			.documents()
			.map(|(path, _)| path.clone())
			.filter(|path| self.files.scene(path).is_some())
			.collect::<Vec<_>>();
		// the compiled scene of every patched document and every reader
		let readers = set.patched_readers(&patched_paths);
		let mut bodies = BTreeMap::new();
		for path in patched_paths.iter().chain(readers.iter()) {
			if !bodies.contains_key(path) {
				bodies.insert(
					path.clone(),
					linked.scene_body(&self.files, path).await?,
				);
			}
		}
		if patches.enters_instances() {
			bodies.extend(linked.scene_bodies(&self.files).await?);
		}
		let compiled = patched_paths
			.iter()
			.map(|path| {
				(
					path.clone(),
					(set.records[path].clone(), bodies[path].clone()),
				)
			})
			.collect::<BTreeMap<_, _>>();
		let patched = PatchedScenes::resolve(
			parsers, &self.pds, patches, &compiled, &bodies,
		)?;
		patched.apply_to(&mut set);

		// each patched scene resolved, written beside it
		let mut resolved = patched.write(&self.pds).await?;
		for (path, file) in self.files.0.iter_mut() {
			let Some(scene) = &mut file.scene else {
				continue;
			};
			scene.patched = resolved.remove(path);
			if path == touched
				&& let Some(record) = set.records.get(path)
			{
				scene.meta = SceneMetaHoist::frontmatter(
					&parsers.types().read(),
					parsers.def_ids(),
					record,
				);
			}
		}
		self.relink_load_sets(&set, touched)?;
		let sources = compiled
			.into_iter()
			.filter(|(path, _)| patched.records.contains_key(path))
			.map(|(path, (record, _))| (path, record))
			.collect();
		let derived = self.derive_package_meta(
			parsers.types(),
			&mut set,
			linked,
			sources,
		);

		// what the patches raise, each failing instance among them
		let read = readers
			.into_iter()
			.map(|path| {
				let body = patched
					.bodies
					.get(&path)
					.cloned()
					.unwrap_or_else(|| bodies[&path].clone());
				(path, body)
			})
			.collect::<BTreeMap<_, _>>();
		let mut warnings = patched.warnings.clone();
		warnings.extend(set.patch_diagnostics(
			parsers,
			&patched_paths,
			&read,
		)?);
		match derived {
			Ok(refused) => warnings.extend(refused),
			Err(err) => warnings.push(CompileWarning::UnhoistedPatches {
				document: touched.clone(),
				reason: err.to_string().into(),
			}),
		}
		PatchedScenes::log(&warnings);
		let mut kept = self
			.body
			.try_get::<CompileWarnings>()?
			.unwrap_or_default()
			.0
			.into_iter()
			.filter(|warning| !warning.is_of_patches())
			.collect::<Vec<_>>();
		kept.extend(warnings);
		match kept.is_empty() {
			true => {
				self.body.remove(&CompileWarnings::DEF);
			}
			false => self.body.insert(&CompileWarnings(kept))?,
		}
		match patched.kept.0.is_empty() {
			true => {
				self.body.remove(&KeptPatches::DEF);
			}
			false => self.body.insert(&patched.kept)?,
		}
		Ok(())
	}

	/// Every scene record the record names, with the package's files.
	async fn scene_set(&self, loader: &PackageLoader) -> Result<SceneSet> {
		// every record in parallel, a round trip as a load set's is
		let reads = self.files.scenes().map(async |(document, scene)| {
			let record = loader.scenes().get(&scene.record).await?;
			(document.clone(), record.body().clone()).xok::<BevyError>()
		});
		let records = async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			reads,
		)
		.await?
		.into_iter()
		.collect::<BTreeMap<_, _>>();
		loader.scenes().retain(&self.files);
		SceneSet {
			records,
			files: self.files.clone(),
			dependency_sets: default(),
			dependencies: default(),
			schema_defs: self.body.try_get()?.unwrap_or_default(),
		}
		.xok()
	}

	/// Follow each load set reaching the document at `path` through its
	/// imports as its patches leave them, keeping what this package's scenes do not
	/// name (a dependency's), which only a compile resolves.
	fn relink_load_sets(&mut self, set: &SceneSet, path: &FwdPath) -> Result {
		let cid = self.scene(path)?.record.body;
		let reaching = self
			.files
			.0
			.iter()
			.filter(|(_, file)| {
				file.load
					.as_ref()
					.is_some_and(|load_set| load_set.scenes.contains(&cid))
			})
			.map(|(root, _)| root.clone())
			.collect::<Vec<_>>();
		let relinked = set.load_sets(&reaching)?;
		let own = self
			.files
			.scenes()
			.map(|(_, scene)| scene.record.body.clone())
			.collect::<HashSet<_>>();
		for (root, mut next) in relinked {
			let Some(file) = self.files.0.get_mut(&root) else {
				continue;
			};
			if let Some(previous) = file.load.take() {
				for scene in previous.scenes {
					if !own.contains(&scene) && !next.scenes.contains(&scene) {
						next.scenes.push(scene);
					}
				}
			}
			file.load = Some(next);
		}
		Ok(())
	}

	/// Derive every [`PackageMeta`] again over `set`, the scenes as the
	/// patches leave them, each dependency's document in reach read through
	/// `linked`, replacing what the record held: what a compile derives, so
	/// an edit moves it as a compile would. Answers a warning of each patched
	/// document it leaves out, whose source's record `sources` holds
	/// ([`SceneSet::package_meta`]).
	///
	/// ## Errors
	/// Errors where the sources alone are refused, the record untouched.
	fn derive_package_meta(
		&mut self,
		types: &AppTypeRegistry,
		set: &mut SceneSet,
		linked: &LinkedPackage,
		sources: BTreeMap<FwdPath, EntityBodyRecord>,
	) -> Result<Vec<CompileWarning>> {
		let documents = self
			.files
			.scenes()
			.map(|(path, _)| path.clone())
			.collect::<Vec<_>>();
		let targets = set
			.records
			.values()
			.chain(sources.values())
			.filter_map(|record| SceneSet::named_documents(record).ok())
			.flatten()
			.filter(|target| !set.records.contains_key(target))
			.collect::<alloc::collections::BTreeSet<_>>();
		for target in targets {
			let Ok((owner, local)) =
				linked.locate(&DocPath::from(target.clone()))
			else {
				continue;
			};
			if owner.key() == linked.key() {
				continue;
			}
			let (file, _) = owner.package().scene(&local)?;
			set.dependencies.insert(target, DependencyDocument {
				file,
				package: alloc::sync::Arc::new(owner.package().body().clone()),
			});
		}
		let (derived, refused) =
			set.package_meta(types, &documents, sources)?;
		let registry = types.read();
		for (registration, _) in registry.iter_with_data::<ReflectPackageMeta>()
		{
			if let Some(lexicon) = registration.data::<ReflectLexiconDef>() {
				self.body.remove(lexicon.def());
			}
		}
		for (nsid, value) in derived.components() {
			self.body.insert_value(nsid.clone(), value.clone());
		}
		refused.xok()
	}

	/// Write the record and the folders above each file it moved, if nothing
	/// moved the record since the read.
	async fn write(self) -> Result {
		let edit = self
			.folders
			.edit(
				self.tree.root.as_ref(),
				self.tree.files.edits_to(&self.files),
			)
			.await?;
		self.folders
			.swap::<PackageRecord>(
				self.body,
				&edit,
				Precondition::Matches(self.read.cid),
			)
			.await?;
		Ok(())
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An edit written through a replica of a published package lands in the
	/// replica's local half as patches, and a fresh replica over the same halves
	/// reads them back over the published scene, which is untouched: a
	/// browser's edits surviving its reload.
	#[beet_core::test]
	async fn an_edit_through_a_replica_reads_back() {
		let world = (AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
		let upstream = BlobStore::temp();
		for (path, text) in [
			("Card.bsx", "<i>one</i>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		] {
			upstream
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let compiler = PackageCompiler::new(
			DocParsers::of(&world).clone(),
			PackageLoader::local_pds(&upstream),
		);
		let report = compiler
			.compile(&upstream, &fwd_path!("main.bsx"))
			.await
			.unwrap();
		let name = report.package.name.clone();
		let local = BlobStore::temp();
		let replica = || {
			BlobStore::new(StoreReplica::new(local.clone(), upstream.clone()))
		};
		let open = async |store: BlobStore| {
			LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&store)
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		};
		let card = DocPath::from(fwd_path!("Card.bsx"));
		let linked = open(replica()).await;
		let original = linked.package().scene(&card).unwrap().1;
		let body = DocParsers::of(&world)
			.body(&MediaBytes::new_bsx("<i>two</i>"))
			.unwrap();
		let edited = linked
			.write_patches(
				&DocParsers::of(&world),
				&fwd_path!("Card.bsx"),
				&body,
			)
			.await
			.unwrap();
		edited.xpect_not_eq(original.clone());
		open(replica())
			.await
			.package()
			.scene(&card)
			.unwrap()
			.1
			.xpect_eq(edited);
		open(upstream.clone())
			.await
			.package()
			.scene(&card)
			.unwrap()
			.1
			.xpect_eq(original);
	}

	/// An edit in a browser's replica is kept across a source change on the
	/// server: the server's compile moves the published package, and the
	/// tab's compile of the replica lays the edit's patches over it, saying the
	/// source moved under them.
	#[beet_core::test]
	async fn an_edit_through_a_replica_survives_an_upstream_compile() {
		let world = (AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
		let parsers = DocParsers::of(&world).clone();
		let upstream = BlobStore::temp();
		for (path, text) in [
			("Card.bsx", "<i>one</i>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		] {
			upstream
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let main = fwd_path!("main.bsx");
		let card = fwd_path!("Card.bsx");
		let server = PackageCompiler::new(
			parsers.clone(),
			PackageLoader::local_pds(&upstream),
		);
		let name = server.compile(&upstream, &main).await.unwrap().package.name;
		let local = BlobStore::temp();
		let replica = || {
			BlobStore::new(StoreReplica::new(local.clone(), upstream.clone()))
		};
		let open = async |store: BlobStore| {
			LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&store)
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		};
		let body = parsers.body(&MediaBytes::new_bsx("<i>two</i>")).unwrap();
		let edited = open(replica())
			.await
			.write_patches(&parsers, &card, &body)
			.await
			.unwrap();

		upstream
			.insert(&card, "<i>three</i>".to_string())
			.await
			.unwrap();
		server.compile(&upstream, &main).await.unwrap();
		let published = open(upstream.clone())
			.await
			.package()
			.scene(&DocPath::from(card.clone()))
			.unwrap()
			.1;
		published.xpect_not_eq(edited.clone());
		PackageCompiler::new(parsers, PackageLoader::local_pds(&replica()))
			.compile(&replica(), &main)
			.await
			.unwrap();
		let tab = open(replica()).await;
		tab.package()
			.files()
			.scene(&card)
			.unwrap()
			.record
			.body
			.clone()
			.xpect_eq(published.clone());
		let shown =
			tab.package().scene(&DocPath::from(card.clone())).unwrap().1;
		shown.xpect_not_eq(edited);
		shown.xpect_not_eq(published.clone());
		tab.package()
			.body()
			.get::<CompileWarnings>()
			.unwrap()
			.0
			.iter()
			.any(|warning| {
				matches!(warning, CompileWarning::MovedPatch { compiled, .. }
					if *compiled == published)
			})
			.xpect_true();
	}

	/// An edit moves what a package meta derives, as a compile would: a page
	/// edited to read the request declares it, with no compile between.
	#[beet_core::test]
	async fn an_edit_moves_the_package_meta() {
		let world = (
			AsyncPlugin,
			RecordPlugin,
			SceneStorePlugin,
			|app: &mut App| {
				app.register_type::<RequestProps>()
					.register_type::<RequestInstances>()
					.register_type::<RequestInputs>();
			},
		)
			.into_world();
		let parsers = DocParsers::of(&world).clone();
		let store = BlobStore::temp();
		for (path, text) in [
			(
				"Card.bsx",
				r#"<StringField name="title"/><h2>{$prop:title}</h2>"#,
			),
			(
				"page.bsx",
				r#"<Instance document="./Card" props={title:"Hi"}/>"#,
			),
			("main.bsx", "<Entity/>"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let name = PackageCompiler::new(
			parsers.clone(),
			PackageLoader::local_pds(&store),
		)
		.compile(&store, &fwd_path!("main.bsx"))
		.await
		.unwrap()
		.package
		.name;
		let open = async || {
			LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&store)
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		};
		let inputs = |linked: &LinkedPackage| {
			linked.package().body().try_get::<RequestInputs>().unwrap()
		};
		inputs(&open().await).xpect_none();
		let body = parsers
			.body(&MediaBytes::new_bsx(
				// an editor's body holds its references completed
				r#"<Instance document="Card.bsx" props={title:"Hi"} {RequestProps}/>"#,
			))
			.unwrap();
		open()
			.await
			.write_patches(&parsers, &fwd_path!("page.bsx"), &body)
			.await
			.unwrap();
		inputs(&open().await)
			.unwrap()
			.get(&fwd_path!("page.bsx"))
			.unwrap()
			.fields
			.iter()
			.map(|field| field.key.as_str().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["title".to_string()]);
	}

	/// A patch of one frontmatter field moves what a listing reads of the
	/// document, across a compile of its text too, and never the text.
	#[beet_core::test]
	async fn a_patched_field_moves_the_listing_alone() {
		const TEXT: &str =
			"+++\ntitle = \"Seeds\"\ndescription = \"Spring\"\n+++\n\nsow";
		let todos =
			Todos::new(&[("main.bsx", "<Entity/>"), ("note.md", TEXT)]).await;
		let path = fwd_path!("note.md");
		let listed = async || {
			let meta = todos
				.open()
				.await
				.package()
				.files()
				.scene(&path)
				.unwrap()
				.meta
				.get(DefId::of::<DocMeta>().as_str())
				.unwrap()
				.clone()
				.into_serde::<DocMeta>()
				.unwrap();
			(meta.title.unwrap(), meta.description.unwrap())
		};
		let pair = |title: &str, description: &str| {
			(title.to_string(), description.to_string())
		};
		listed().await.xpect_eq(pair("Seeds", "Spring"));

		let mut edited = todos.compiled("note.md").await;
		set_field(&mut edited, "title", "Bulbs");
		todos.write("note.md", &edited).await;
		listed().await.xpect_eq(pair("Bulbs", "Spring"));
		todos
			.source
			.get(&path)
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(TEXT.as_bytes().to_vec());

		// the author goes on writing beneath it
		todos
			.compile("note.md", &TEXT.replace("Spring", "Autumn"))
			.await;
		listed().await.xpect_eq(pair("Bulbs", "Autumn"));
	}

	/// Set `field` of the [`DocMeta`] at `body`'s root to `text`.
	fn set_field(body: &mut SceneBody, field: &str, text: &str) {
		let root = SceneMetaHoist::root(body).unwrap().clone();
		let Some(Value::Map(meta)) =
			body.entities[&root].get_mut(DefId::of::<DocMeta>().as_str())
		else {
			panic!("the root declares no metadata");
		};
		meta.insert(field, Value::str(text));
	}

	/// A package compiled from `documents` in a source store, and a way to
	/// open its main branch as it now stands.
	struct Todos {
		world: World,
		source: BlobStore,
		compiler: PackageCompiler,
		name: PackageName,
	}

	impl Todos {
		async fn new(documents: &[(&str, &str)]) -> Self {
			let world =
				(AsyncPlugin, RecordPlugin, SceneStorePlugin).into_world();
			let source = BlobStore::temp();
			for (path, text) in documents {
				source
					.insert(&FwdPath::new(*path).unwrap(), text.to_string())
					.await
					.unwrap();
			}
			let compiler = PackageCompiler::new(
				DocParsers::of(&world).clone(),
				PackageLoader::local_pds(&source),
			);
			let name = compiler
				.compile(&source, &fwd_path!("main.bsx"))
				.await
				.unwrap()
				.package
				.name;
			Self {
				world,
				source,
				compiler,
				name,
			}
		}

		fn parsers(&self) -> DocParsers { DocParsers::of(&self.world).clone() }

		fn space(&self) -> Pds {
			PackageLoader::local_pds(&self.source)
				.package_space(self.name.as_str())
				.unwrap()
		}

		async fn open(&self) -> LinkedPackage {
			LinkedPackage::open(
				PackageLoader::new(self.space()),
				&self.name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		}

		/// Write `text` at `path` and compile again.
		async fn compile(&self, path: &str, text: &str) {
			self.source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
			self.compiler
				.compile(&self.source, &fwd_path!("main.bsx"))
				.await
				.unwrap();
		}

		/// The scene `path` compiles to.
		async fn compiled(&self, path: &str) -> SceneBody {
			let path = FwdPath::new(path).unwrap();
			self.open()
				.await
				.scene_body(self.open().await.package().files(), &path)
				.await
				.unwrap()
		}

		/// The scene `path` shows, its branch's patches laid over it.
		async fn shown(&self, path: &str) -> SceneBody {
			let compiled = self.compiled(path).await;
			let layer = self
				.open()
				.await
				.package()
				.patches()
				.layer(&FwdPath::new(path).unwrap());
			ResolvedScene::resolve(compiled, &[layer], default())
				.body()
				.clone()
		}

		async fn write(&self, path: &str, body: &SceneBody) -> Cid {
			self.open()
				.await
				.write_patches(
					&self.parsers(),
					&FwdPath::new(path).unwrap(),
					body,
				)
				.await
				.unwrap()
		}

		async fn report(&self) -> Vec<PatchReport> {
			self.open().await.patch_report().await.unwrap()
		}

		async fn warnings(&self) -> Vec<String> {
			self.compile_warnings()
				.await
				.iter()
				.map(ToString::to_string)
				.collect()
		}

		async fn compile_warnings(&self) -> Vec<CompileWarning> {
			self.open()
				.await
				.package()
				.body()
				.try_get::<CompileWarnings>()
				.unwrap()
				.unwrap_or_default()
				.0
		}

		/// Keep `patch` on the main branch written straight to the
		/// package's space, as one arriving by sync is, then compile again
		/// so the record keeps it.
		async fn put_patch(&self, patch: PatchRecord) {
			let patch = patch.with_branch(BranchName::MAIN);
			self.space()
				.apply_writes(vec![RecordWrite::Create {
					collection: PatchRecord::COLLECTION,
					record: Rkeyed::new(
						patch.rkey(),
						AtprotoValue::try_from(
							Value::from_serde(&patch).unwrap(),
						)
						.unwrap(),
					),
				}])
				.await
				.unwrap();
			self.compiler
				.compile(&self.source, &fwd_path!("main.bsx"))
				.await
				.unwrap();
		}

		/// Release the branch as its record stands.
		async fn release(&self) -> ReleaseReport {
			let record = self
				.space()
				.get_record(
					&PackageRecord::COLLECTION,
					&PackageVariant::Branch(BranchName::MAIN).rkey(&self.name),
				)
				.await
				.unwrap()
				.unwrap()
				.strong_ref();
			PackageReleaser::new(
				default(),
				PackageLoader::local_pds(&self.source),
			)
			.release(&record)
			.await
			.unwrap()
		}
	}

	/// The scoped address of the component holding `text` in `path`'s
	/// scene `body`.
	fn text_target(body: &SceneBody, path: &str, text: &str) -> SceneAddress {
		let key = text_key(body, text);
		let def = body.entities[&key]
			.iter()
			.find(|(_, value)| *value == &Value::str(text))
			.map(|(def, _)| DefId::parse(def).unwrap())
			.unwrap();
		SceneAddress::of_component(def)
			.with_place([key])
			.with_scene(DocPath::parse(path).unwrap())
	}

	/// The key of the entity holding `text`.
	fn text_key(body: &SceneBody, text: &str) -> EntityKey {
		body.entities
			.iter()
			.find(|(_, components)| {
				components.values().any(|value| value == &Value::str(text))
			})
			.map(|(key, _)| key.clone())
			.unwrap()
	}

	/// Replace the text `from` with `to` in `body`.
	fn set_text(body: &mut SceneBody, from: &str, to: &str) {
		let key = text_key(body, from);
		for value in body.entities[&key].values_mut() {
			if value == &Value::str(from) {
				*value = Value::str(to);
			}
		}
	}

	/// An edit adding an attribute, to an element that stood or to one it adds,
	/// is kept and shown as written.
	///
	/// REGRESSION: an added attribute named no parent, so no edit holding one
	/// was kept.
	#[beet_core::test]
	async fn keeps_an_added_attribute() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p></main>")]).await;
		let edited = todos
			.parsers()
			.body(&MediaBytes::new_bsx(
				r#"<main><p class="lead">one</p><a href="/b" class="next">two</a></main>"#,
			))
			.unwrap();
		let attributes = |body: &SceneBody| {
			body.entities
				.values()
				.filter_map(|components| {
					let attribute = components.get_typed::<Attribute>().ok()?;
					let value = components.get_typed::<Value>().unwrap();
					let element = components
						.get(DefId::of::<AttributeOf>().as_str())
						.ok()
						.and_then(EntityKey::of_reference)
						.unwrap();
					components
						.contains(DefId::of::<ChildOf>().as_str())
						.xpect_false();
					let element =
						body.entities[&element].get_typed::<Element>().unwrap();
					Some(format!(
						"{}.{}={value}",
						element.tag(),
						attribute.as_str()
					))
				})
				.collect::<BTreeSet<_>>()
		};
		todos.write("main.bsx", &edited).await;
		todos
			.shown("main.bsx")
			.await
			.xmap(|shown| attributes(&shown))
			.xpect_eq(
				["a.class=next", "a.href=/b", "p.class=lead"]
					.map(ToString::to_string)
					.into_iter()
					.collect(),
			);
	}

	/// Each of the four ops an editor makes is written as its own
	/// patch, and the patches resolve to the edit, a resource set among
	/// them, the document showing it under a cid of its own.
	#[beet_core::test]
	async fn writes_each_op_as_a_patch() {
		let todos = Todos::new(&[(
			"main.bsx",
			"<main><p>one</p><ul><li>a</li><li>b</li></ul><b>gone</b></main>",
		)])
		.await;
		let compiled = todos.compiled("main.bsx").await;
		let mut edited = compiled.clone();
		let child_of = DefId::of::<ChildOf>();
		let parent = |key: &EntityKey| {
			compiled.entities[key]
				.get(child_of.as_str())
				.ok()
				.and_then(EntityKey::of_reference)
				.unwrap()
		};
		// set: the paragraph's text
		set_text(&mut edited, "one", "two");
		// remove: the bold element and its text
		let gone = parent(&text_key(&compiled, "gone"));
		edited.entities.shift_remove(&text_key(&compiled, "gone"));
		edited.entities.shift_remove(&gone);
		// move: the second item before the first
		let (a, b) = (
			parent(&text_key(&compiled, "a")),
			parent(&text_key(&compiled, "b")),
		);
		let index_a = edited.entities.get_index_of(&a).unwrap();
		let index_b = edited.entities.get_index_of(&b).unwrap();
		edited.entities.move_index(index_b, index_a);
		// insert: an entity under the list
		let list = parent(&a);
		edited.entities.insert(
			ScenePatch::insert_key(&list),
			EntityBody::from(Map::new([(child_of.as_str(), list.reference())])),
		);
		// a resource set with no place
		edited
			.resources
			.insert("org.beet.test#score", Value::from(3u64));

		let shown = todos.write("main.bsx", &edited).await;
		shown.xpect_not_eq(
			todos
				.open()
				.await
				.package()
				.files()
				.scene(&fwd_path!("main.bsx"))
				.unwrap()
				.record
				.body
				.clone(),
		);
		todos
			.open()
			.await
			.package()
			.scene(&DocPath::parse("main.bsx").unwrap())
			.unwrap()
			.1
			.xpect_eq(shown.clone());
		let report = todos.report().await;
		let kinds = report
			.iter()
			.map(|report| match report.stored.patch().op() {
				PatchOp::Set(_) => "set",
				PatchOp::Remove => "remove",
				PatchOp::Insert { .. } => "insert",
				PatchOp::Move { .. } => "move",
			})
			.collect::<BTreeSet<_>>();
		kinds.xpect_eq(
			["insert", "move", "remove", "set"].into_iter().collect(),
		);
		report
			.iter()
			.all(|report| report.status == KeptStatus::APPLIED)
			.xpect_true();
		SceneDiff::new(&todos.shown("main.bsx").await, &edited)
			.is_empty()
			.xpect_true();
		// writing the same edit again writes nothing
		let space = todos.space();
		let before = space.latest_commit().await.unwrap();
		todos.write("main.bsx", &edited).await.xpect_eq(shown);
		space.latest_commit().await.unwrap().xpect_eq(before);
	}

	/// A patch whose entity a source change removes is orphaned, kept and
	/// warned of, and applies again once a later source restores it; a
	/// later write of another change keeps it, as it could not see it.
	#[beet_core::test]
	async fn an_orphan_is_kept_until_its_target_returns() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p><b>x</b></main>")])
				.await;
		let mut edited = todos.compiled("main.bsx").await;
		set_text(&mut edited, "one", "two");
		todos.write("main.bsx", &edited).await;

		todos.compile("main.bsx", "<main><b>x</b></main>").await;
		todos
			.warnings()
			.await
			.join("\n")
			.xpect_contains("is orphaned, the entity");
		let report = todos.report().await;
		report.len().xpect_eq(1);
		report[0].status.state.xpect_eq(KeptState::Orphaned);
		report[0]
			.to_string()
			.xpect_contains("orphaned")
			.xpect_contains("made against")
			.xpect_contains("resolved against")
			.xpect_contains("the source changed under it");

		// an edit the orphan was invisible to keeps it
		let mut edited = todos.compiled("main.bsx").await;
		set_text(&mut edited, "x", "y");
		todos.write("main.bsx", &edited).await;
		todos.report().await.len().xpect_eq(2);

		todos
			.compile("main.bsx", "<main><p>three</p><b>x</b></main>")
			.await;
		todos
			.warnings()
			.await
			.join("\n")
			.xnot()
			.xpect_contains("orphaned");
		let shown = todos.shown("main.bsx").await;
		text_key(&shown, "two");
		text_key(&shown, "y");
	}

	/// A set under an entity its own layer removes is shadowed: listed by
	/// the report, never warned of.
	#[beet_core::test]
	async fn a_shadowed_patch_is_listed_not_warned() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p></main>")]).await;
		let compiled = todos.compiled("main.bsx").await;
		let text = text_key(&compiled, "one");
		let space = todos.space();
		let scene = todos.space().scene_ref(
			&todos
				.open()
				.await
				.package()
				.files()
				.scene(&fwd_path!("main.bsx"))
				.unwrap()
				.record,
		);
		let def = compiled.entities[&text]
			.iter()
			.find(|(_, value)| *value == &Value::str("one"))
			.map(|(key, _)| key.clone())
			.unwrap();
		for patch in [
			PatchRecord::parse(
				&format!("main.bsx#{text}/{def}"),
				PatchOp::Set(Value::str("two")),
			),
			PatchRecord::parse(&format!("main.bsx#{text}"), PatchOp::Remove),
		] {
			let patch = patch
				.unwrap()
				.with_made_against(scene.clone())
				.with_branch(BranchName::MAIN);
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
		todos.compile("main.bsx", "<main><p>one</p></main>").await;
		let mut statuses = todos
			.report()
			.await
			.into_iter()
			.map(|report| report.status)
			.collect::<Vec<_>>();
		statuses.sort_by_key(|status| format!("{status:?}"));
		statuses.xpect_eq(vec![KeptStatus::APPLIED, KeptStatus::SHADOWED]);
		todos.warnings().await.xpect_empty();
	}

	/// A discard by target removes that patch alone, one by path every
	/// patch of the document, which then shows what its source compiles to.
	#[beet_core::test]
	async fn discards_by_target_or_document() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p><b>x</b></main>")])
				.await;
		let compiled = todos.compiled("main.bsx").await;
		let mut edited = compiled.clone();
		for text in ["one", "x"] {
			set_text(&mut edited, text, &format!("{text}!"));
		}
		todos.write("main.bsx", &edited).await;
		let target =
			todos.report().await[0].stored.patch().target().to_string();
		let discard = async |target: &str| {
			todos
				.open()
				.await
				.discard_patches(&todos.parsers(), target)
				.await
		};
		discard(&target).await.unwrap().xpect_eq(1);
		todos.report().await.len().xpect_eq(1);
		discard("main.bsx").await.unwrap().xpect_eq(1);
		discard("main.bsx")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("holds no patch");
		SceneDiff::new(&todos.shown("main.bsx").await, &compiled)
			.is_empty()
			.xpect_true();
	}

	/// A user's patch adopted into the branch is its author's, made
	/// against the scene its document compiles to and gone from the user's space,
	/// and the document shows the same.
	#[beet_core::test]
	async fn adopts_a_users_patch_into_the_branch() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p></main>")]).await;
		let compiled = todos.compiled("main.bsx").await;
		let user = Records::user(TableStore::new(InMemoryTableStore::new()));
		user.put_patch(PatchRecord::new(
			text_target(&compiled, "main.bsx", "one"),
			PatchOp::Set(Value::str("one!")),
		))
		.await
		.unwrap();
		todos
			.open()
			.await
			.adopt_patches(&todos.parsers(), &user)
			.await
			.unwrap()
			.xpect_eq(1);
		user.patches().await.unwrap().xpect_empty();
		let report = todos.report().await;
		report.len().xpect_eq(1);
		report[0].status.clone().xpect_eq(KeptStatus::APPLIED);
		report[0].moved().xpect_false();
		let mut edited = compiled;
		set_text(&mut edited, "one", "one!");
		SceneDiff::new(&todos.shown("main.bsx").await, &edited)
			.is_empty()
			.xpect_true();
	}

	/// An author's patch entering an instance is resolved with the document
	/// it shows, and shadowed once a patch removes the instance.
	#[beet_core::test]
	async fn reports_a_patch_entering_an_instance() {
		let todos = Todos::new(&[
			("Card.bsx", "<section><p>one</p></section>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		])
		.await;
		let card = todos.compiled("Card.bsx").await;
		let inner = text_target(&card, "Card.bsx", "one");
		let instance = EntityKey::parse("0/Instance.0").unwrap();
		let mut place = vec![instance.clone()];
		place.extend(inner.place().iter().cloned());
		let entering = SceneAddress::of_component(inner.def().unwrap().clone())
			.with_place(place)
			.with_scene(DocPath::parse("main.bsx").unwrap());
		todos
			.put_patch(PatchRecord::new(
				entering.clone(),
				PatchOp::Set(Value::str("one!")),
			))
			.await;
		let status = async || {
			todos
				.report()
				.await
				.into_iter()
				.find(|report| report.stored.patch().target() == &entering)
				.unwrap()
				.status
		};
		status().await.xpect_eq(KeptStatus::APPLIED);

		todos
			.put_patch(PatchRecord::new(
				SceneAddress::of_place([instance])
					.with_scene(DocPath::parse("main.bsx").unwrap()),
				PatchOp::Remove,
			))
			.await;
		status().await.xpect_eq(KeptStatus::SHADOWED);
	}

	/// A release keeps whole an author's patch entering an instance, which
	/// no frozen scene can hold, and a runtime reading the release lays it
	/// alone, every other patch resolved into its scenes.
	#[beet_core::test]
	async fn a_release_keeps_a_patch_entering_an_instance() {
		let todos = Todos::new(&[
			("Card.bsx", "<section><p>one</p></section>"),
			(
				"main.bsx",
				r#"<main><b>x</b><Instance document="./Card"/></main>"#,
			),
		])
		.await;
		let card = todos.compiled("Card.bsx").await;
		let inner = text_target(&card, "Card.bsx", "one");
		let mut place = vec![EntityKey::parse("0/Instance.0").unwrap()];
		place.extend(inner.place().iter().cloned());
		let entering = SceneAddress::of_component(inner.def().unwrap().clone())
			.with_place(place)
			.with_scene(DocPath::parse("main.bsx").unwrap());
		todos
			.put_patch(PatchRecord::new(
				entering.clone(),
				PatchOp::Set(Value::str("one!")),
			))
			.await;
		let mut edited = todos.compiled("main.bsx").await;
		set_text(&mut edited, "x", "y");
		todos.write("main.bsx", &edited).await;

		let released = todos.release().await;
		let version = todos
			.space()
			.get::<ReleaseRecord>(released.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<Package>()
			.unwrap()
			.version;
		let release = PackageLoader::new(todos.space())
			.read(&todos.name, &PackageVariant::Version(version))
			.await
			.unwrap();
		release
			.body()
			.get::<KeptPatches>()
			.unwrap()
			.0
			.len()
			.xpect_eq(2);
		let main = fwd_path!("main.bsx");
		let kept = release.patches().of(&main);
		kept.len().xpect_eq(1);
		kept[0].patch().target().clone().xpect_eq(entering);
		release.patches().layer(&main).xpect_empty();
	}

	/// One patch put at its target as the editor writes one: kept and
	/// shown, a second put at the target replacing it, and one reaching
	/// nothing refused unwritten.
	#[beet_core::test]
	async fn puts_one_patch() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p></main>")]).await;
		let target =
			text_target(&todos.compiled("main.bsx").await, "main.bsx", "one");
		let parsers = todos.parsers();
		for text in ["two", "three"] {
			let kept = todos
				.open()
				.await
				.put_patch(
					&parsers,
					PatchRecord::new(
						target.clone(),
						PatchOp::Set(Value::str(text)),
					),
				)
				.await
				.unwrap();
			kept.status.xpect_eq(KeptStatus::APPLIED);
			text_key(&todos.shown("main.bsx").await, text);
		}
		todos.report().await.len().xpect_eq(1);
		let gone = SceneAddress::parse(
			"main.bsx#0/gone.0/org.beet.core#value",
			AddressRoot::Scene,
		)
		.unwrap();
		todos
			.open()
			.await
			.put_patch(
				&parsers,
				PatchRecord::new(gone, PatchOp::Set(Value::str("x"))),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("would not apply");
		todos.report().await.len().xpect_eq(1);
	}

	/// Two patches put at once at one target are both kept, whichever record
	/// the first waits to write as the second lands.
	#[beet_core::test]
	async fn two_patches_at_once_both_land() {
		for collection in [PatchRecord::COLLECTION, PackageRecord::COLLECTION] {
			let todos =
				Todos::new(&[("main.bsx", "<main><p>one</p></main>")]).await;
			let parsers = todos.parsers();
			let patch = |field: &str| {
				PatchRecord::new(
					SceneAddress::parse(
						"main.bsx#0/p.0/org.beet.core#name",
						AddressRoot::Scene,
					)
					.unwrap(),
					PatchOp::Set(Value::from(Map::new([(
						field,
						Value::str(field),
					)]))),
				)
			};
			todos
				.open()
				.await
				.put_patch(&parsers, patch("held"))
				.await
				.unwrap();
			let (gated, gate) = todos.space().gated(collection);
			let first = LinkedPackage::open(
				PackageLoader::new(gated),
				&todos.name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap();
			let second = todos.open().await;
			let (first, second) =
				beet_core::exports::futures_lite::future::zip(
					first.put_patch(&parsers, patch("first")),
					async {
						gate.arrived().await;
						let put =
							second.put_patch(&parsers, patch("second")).await;
						gate.open();
						put
					},
				)
				.await;
			first.unwrap();
			second.unwrap();
			let linked = todos.open().await;
			let kept = linked
				.package()
				.body()
				.try_get::<KeptPatches>()
				.unwrap()
				.unwrap()
				.0;
			let patches = todos
				.space()
				.list_records(&PatchRecord::COLLECTION)
				.await
				.unwrap();
			let shown = format!("{:?}", patches[0].value);
			for field in ["held", "first", "second"] {
				shown.as_str().xpect_contains(field);
			}
			// the package's own record names the patch as it now is
			kept.iter()
				.map(|kept| kept.record.clone())
				.collect::<Vec<_>>()
				.xpect_eq(
					patches
						.iter()
						.map(RecordEntry::strong_ref)
						.collect::<Vec<_>>(),
				);
		}
	}

	/// An edit made as text, its added entity keyed by its structure, is
	/// written as an insert keyed as a device mints one, which survives the
	/// author adding a sibling under the next authored key.
	#[beet_core::test]
	async fn an_edit_made_as_text_inserts() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p></main>")]).await;
		let body = todos
			.parsers()
			.body(&MediaBytes::new_bsx("<main><p>one</p><p>two</p></main>"))
			.unwrap();
		todos.write("main.bsx", &body).await;
		let report = todos.report().await;
		report
			.iter()
			.filter(|report| {
				matches!(report.stored.patch().op(), PatchOp::Insert { .. })
					&& ScenePatch::is_inserted(
						report.stored.patch().target().entity().unwrap(),
					)
			})
			.count()
			.xpect_eq(2);
		text_key(&todos.shown("main.bsx").await, "two");
		// the author's next compile adds a sibling under the next authored
		// key, which never takes the insert's
		todos
			.compile("main.bsx", "<main><p>one</p><p>three</p></main>")
			.await;
		let shown = todos.shown("main.bsx").await;
		text_key(&shown, "two");
		text_key(&shown, "three");
		todos
			.report()
			.await
			.iter()
			.all(|report| report.status == KeptStatus::APPLIED)
			.xpect_true();
	}

	/// A release holds each document as its branch's patches resolve it,
	/// its scene record naming the compiled scene and each patch, the
	/// patches staying on the branch, and releasing again changes nothing.
	#[beet_core::test]
	async fn a_release_holds_the_resolved_scene() {
		let todos =
			Todos::new(&[("main.bsx", "<main><p>one</p><b>x</b></main>")])
				.await;
		let path = fwd_path!("main.bsx");
		let mut edited = todos.compiled("main.bsx").await;
		set_text(&mut edited, "one", "two");
		set_text(&mut edited, "x", "y");
		todos.write("main.bsx", &edited).await;

		let first = todos.release().await;
		let space = todos.space();
		let release = space
			.get::<ReleaseRecord>(first.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value;
		let files = FolderStore::new(space.clone())
			.files_of(release.body())
			.await
			.unwrap();
		let scene = files.scene(&path).unwrap();
		scene.patched.xpect_none();
		// the released scene is the edit
		SceneDiff::new(
			&todos.open().await.scene_body(&files, &path).await.unwrap(),
			&edited,
		)
		.is_empty()
		.xpect_true();
		// its provenance names the compiled scene, then each patch
		let compiled = todos
			.open()
			.await
			.package()
			.files()
			.scene(&path)
			.unwrap()
			.clone();
		compiled
			.patched
			.clone()
			.xpect_eq(Some(scene.record.clone()));
		let sources = space
			.get::<SceneRecord>(&scene.record.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<Provenance>()
			.unwrap()
			.sources;
		sources.len().xpect_eq(3);
		sources[0].clone().xpect_eq(ProvenanceSource::Record(
			space.scene_ref(&compiled.record),
		));
		sources[1..]
			.iter()
			.all(|source| {
				matches!(
					source,
					ProvenanceSource::Record(record)
						if record.uri.collection() == &PatchRecord::COLLECTION
				)
			})
			.xpect_true();
		// the patches stay on the branch
		todos.report().await.len().xpect_eq(2);
		todos.release().await.is_noop().xpect_true();
	}

	/// The warnings a compile raises of the patch `target` and `op` put on
	/// `main.bsx` compiled from `source`, then of it once `main.bsx`
	/// compiles from `moved`: each a moved patch's target, or a counted
	/// step a moved patch reaches by.
	async fn moved_warnings(
		source: &str,
		moved: &str,
		target: &str,
		op: PatchOp,
	) -> [Vec<SmolStr>; 2] {
		let todos = Todos::new(&[("main.bsx", source)]).await;
		todos
			.open()
			.await
			.put_patch(
				&todos.parsers(),
				PatchRecord::parse(target, op).unwrap(),
			)
			.await
			.unwrap();
		let warned = async || {
			todos
				.compile_warnings()
				.await
				.into_iter()
				.filter_map(|warning| match warning {
					CompileWarning::MovedPatch { target, .. } => Some(target),
					CompileWarning::PositionalPatch { step, .. } => Some(step),
					_ => None,
				})
				.collect::<Vec<_>>()
		};
		let before = warned().await;
		todos.compile("main.bsx", moved).await;
		[before, warned().await]
	}

	/// A patch reaching its entity by a counted key is named once its
	/// source moves, since the paragraph written above renumbers `p.1`
	/// onto the old `p.0`, and not while its source stands still.
	#[beet_core::test]
	async fn a_moved_patch_through_a_counted_key_is_named() {
		let [before, after] = moved_warnings(
			"<main><p>a</p><p>b</p></main>",
			"<main><p>new</p><p>a</p><p>b</p></main>",
			"main.bsx#0/p.1",
			PatchOp::Remove,
		)
		.await;
		before.xpect_empty();
		after.xpect_eq(vec![
			SmolStr::new("main.bsx#0/p.1"),
			SmolStr::new("p.1"),
		]);
	}

	/// A `bx:ref` name survives a renumbering, so a moved patch through
	/// one is only moved.
	#[beet_core::test]
	async fn a_moved_patch_through_a_name_is_only_moved() {
		let [_, after] = moved_warnings(
			r#"<main><p>a</p><p bx:ref="second">b</p></main>"#,
			r#"<main><p>new</p><p>a</p><p bx:ref="second">b</p></main>"#,
			"main.bsx#second",
			PatchOp::Remove,
		)
		.await;
		after.xpect_eq(vec![SmolStr::new("main.bsx#second")]);
	}

	/// An insert is named by the counted sibling it follows.
	#[beet_core::test]
	async fn a_moved_insert_after_a_counted_sibling_is_named() {
		let inserted = ScenePatch::insert_key(&EntityKey::ROOT);
		let [_, after] = moved_warnings(
			r#"<main><p>a</p><p bx:ref="second">b</p></main>"#,
			r#"<main><p>new</p><p>a</p><p bx:ref="second">b</p></main>"#,
			&format!("main.bsx#{inserted}"),
			PatchOp::Insert {
				after: Some(EntityKey::parse("0/p.0").unwrap()),
				components: EntityBody::from(Map::new([(
					DefId::of::<ChildOf>().as_str(),
					EntityKey::ROOT.reference(),
				)])),
			},
		)
		.await;
		after.xpect_eq(vec![
			SmolStr::new(format!("main.bsx#{inserted}")),
			SmolStr::new("p.0"),
		]);
	}
}
