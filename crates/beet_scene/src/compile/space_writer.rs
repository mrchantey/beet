//! Writing a compile into a package's space, each record only where its
//! content moved, and the [`CompileReport`] of what was written.
use super::*;
use crate::prelude::PatchedScenes;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use core::marker::PhantomData;

/// What one [`PackageCompiler::compile`] wrote into the package's space.
#[derive(Debug, Clone)]
pub struct CompileReport {
	/// The package compiled.
	pub package: Package,
	/// The branch compiled.
	pub branch: BranchName,
	/// The branch record as it stands.
	pub branch_record: StrongRef,
	/// The package record as it stands.
	pub package_record: StrongRef,
	/// The commit the sources were compiled from, where git answered.
	pub source_commit: Option<SourceCommit>,
	/// The records created or rewritten, folders among them.
	pub written: Vec<StrongRef>,
	/// The records already holding what this compile would write.
	pub unchanged: Vec<StrongRef>,
	/// The blobs uploaded.
	pub uploaded: Vec<Cid>,
	/// The files packaged though the package's ignore rules leave them out,
	/// a declared runtime's build and what a derivation made: what a
	/// checkout of the commit does not hold.
	pub ignored: Vec<FwdPath>,
	/// The files beside the compiled form a dry run ([`Pds::dry`]) would have
	/// written, ie what the directory last synced: none of a compile that
	/// wrote them.
	pub unkept: Vec<FwdPath>,
	/// What its folder keeps under names no entry there has any more, where
	/// the package itself keeps nothing: of its first compile under its name
	/// alone, by each [`PackageCompiler`].
	pub former: Vec<FormerPackage>,
	/// Each path dependency's own compile.
	pub dependencies: Vec<CompileReport>,
}

impl CompileReport {
	/// Whether what this and its dependencies compiled to was already there,
	/// every record and blob, so nothing was written or, dry, would be.
	pub fn is_unchanged(&self) -> bool {
		self.written.is_empty()
			&& self.uploaded.is_empty()
			&& self.unkept.is_empty()
			&& self.dependencies.iter().all(Self::is_unchanged)
	}

	/// Add the name of the package compiled and of each it depends on by path.
	pub(super) fn push_names(&self, names: &mut Vec<PackageName>) {
		names.push(self.package.name.clone());
		for dependency in &self.dependencies {
			dependency.push_names(names);
		}
	}
}

/// One line per package: its name and branch, then what was written.
impl core::fmt::Display for CompileReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for dependency in &self.dependencies {
			writeln!(f, "{dependency}")?;
		}
		write!(
			f,
			"compiled {}@{} ({}): {} written, {} unchanged, {} blobs uploaded",
			self.package.name,
			self.branch,
			self.package_record.uri,
			self.written.len(),
			self.unchanged.len(),
			self.uploaded.len()
		)
	}
}

/// Writes into one package's space, keeping a tally for the report.
pub(super) struct SpaceWriter {
	space: Pds,
	folders: FolderStore,
	written: Vec<StrongRef>,
	unchanged: Vec<StrongRef>,
	uploaded: Vec<Cid>,
}

/// A branch or package record as a compile found it, which its own write of
/// it is conditional on, `None` within where there was none.
pub(super) struct PreviousRecord<T> {
	found: Option<TreeRecord>,
	files: FileIndex,
	phantom: PhantomData<T>,
}

impl<T> PreviousRecord<T> {
	/// Every file its tree held.
	pub fn files(&self) -> &FileIndex { &self.files }

	/// Its component `C`, `None` where it had none.
	pub fn try_get<C: LexiconDef + DeserializeOwned>(
		&self,
	) -> Result<Option<C>> {
		match &self.found {
			Some(found) => found.body.try_get::<C>(),
			None => Ok(None),
		}
	}
}

impl SpaceWriter {
	/// How many blobs are uploaded at once, a file larger than
	/// [`Body::MAX_BUFFER_SIZE`] on its own, so what an upload holds follows
	/// neither the size of the files nor their number.
	const IN_FLIGHT: usize = 16;

	/// The writer into the space whose `folders` it reads and edits, created first if it does not exist where it
	/// is the authority's own repo, since the authority's space must exist
	/// before its first write; a member's repo is created by its first write.
	pub async fn open(folders: FolderStore) -> Result<Self> {
		let space = folders.pds().clone();
		if let RepoScope::Space {
			space: space_ref,
			author,
		} = space.scope()
			&& author == &space_ref.authority
			&& author == space.did()
		{
			space.create_package_space().await?;
		}
		Self {
			folders,
			space,
			written: default(),
			unchanged: default(),
			uploaded: default(),
		}
		.xok()
	}

	/// The record at `rkey` as it stands, with its tree.
	pub async fn previous<T: EntityCollection>(
		&self,
		rkey: &Rkey,
	) -> Result<PreviousRecord<T>> {
		let mut found = self.folders.read(&T::COLLECTION, rkey).await?;
		PreviousRecord {
			files: found
				.as_mut()
				.map(|found| core::mem::take(&mut found.tree.files))
				.unwrap_or_default(),
			found,
			phantom: PhantomData,
		}
		.xok()
	}

	/// Run each of `uploads`, up to `limit` at once, of blobs that records
	/// about to be written reference.
	async fn upload<Fut>(
		&mut self,
		limit: usize,
		uploads: impl IntoIterator<Item = Fut>,
	) -> Result
	where
		Fut: Future<Output = Result<BlobRef>>,
	{
		let uploaded = async_ext::try_join_all_bounded(limit, uploads).await?;
		self.uploaded
			.extend(uploaded.into_iter().map(|blob| blob.cid));
		OK
	}

	/// Refuse a compile holding a file or a scene larger than the server
	/// takes, before any of it is sent: each file of `source` that `previous`
	/// does not hold at its path, and each scene.
	///
	/// ## Errors
	/// Errors naming every one over the limit
	/// ([`Pds::check_blob_limit`]).
	pub async fn check_sizes(
		&self,
		source: &PackageSource,
		previous: &FileIndex,
		documents: &[Arc<CompiledDocument>],
		patched: &PatchedScenes,
	) -> Result {
		let scenes = documents
			.iter()
			.map(|document| (document.path.as_str(), document.blob_ref()))
			.chain(patched.blobs()?)
			.map(|(path, blob)| (format!("scene of {path}").into(), blob));
		let blobs = Self::moved(source, previous)
			.map(|(path, blob)| (path.as_str().into(), blob.clone()))
			.chain(scenes)
			.collect::<Vec<_>>();
		self.space.check_blob_limit(&blobs).await
	}

	/// Each file of `source` that `previous` does not hold at its path.
	fn moved<'a>(
		source: &'a PackageSource,
		previous: &'a FileIndex,
	) -> impl 'a + Iterator<Item = (&'a FwdPath, &'a BlobRef)> {
		source
			.files
			.blobs()
			.filter(|(path, blob)| previous.blob(path) != Some(*blob))
	}

	/// Upload each file of `source` that `previous` does not hold at its
	/// path.
	pub async fn upload_files(
		&mut self,
		source: &PackageSource,
		previous: &FileIndex,
	) -> Result {
		let space = self.space.clone();
		let (small, large) = Self::moved(source, previous)
			.partition::<Vec<_>, _>(|(_, blob)| {
				blob.size <= Body::MAX_BUFFER_SIZE as u64
			});
		for (limit, files) in [(Self::IN_FLIGHT, small), (1, large)] {
			self.upload(
				limit,
				files
					.into_iter()
					.map(|(path, blob)| source.upload(&space, path, blob)),
			)
			.await?;
		}
		OK
	}

	/// The scene record of each of `documents`, in order, written with its
	/// body's blob where the space holds none of that content: `previous`,
	/// the package as it stood, names most of those it does, and one it does
	/// not name is found as it is written. A scene is keyed by its content
	/// and carries no time, so one already there is this scene, whoever
	/// wrote it.
	pub async fn write_scenes(
		&mut self,
		documents: &[Arc<CompiledDocument>],
		previous: &FileIndex,
	) -> Result<Vec<SceneKey>> {
		let known = previous
			.scenes()
			.map(|(_, scene)| (scene.record.body.clone(), &scene.record))
			.collect::<HashMap<_, _>>();
		let mut keys = HashMap::<Cid, SceneKey>::default();
		let mut records = Vec::new();
		let mut bodies = Vec::new();
		for document in documents {
			let blob = document.blob_ref();
			if keys.contains_key(&blob.cid) {
				continue;
			}
			if let Some(known) = known.get(&blob.cid) {
				self.unchanged.push(self.space.scene_ref(known));
				keys.insert(blob.cid, (*known).clone());
				continue;
			}
			let value = AtprotoValue::from(
				SceneRecord::accept(document.record.clone())?.into_body(),
			);
			keys.insert(blob.cid.clone(), SceneKey {
				body: blob.cid.clone(),
				cid: value.cid(),
			});
			records.push(Rkeyed::new(Rkey::from(&blob.cid), value));
			bodies.push((document.blob.clone(), blob.mime_type));
		}
		let space = self.space.clone();
		self.upload(
			Self::IN_FLIGHT,
			bodies
				.into_iter()
				.map(|(body, media_type)| space.upload_blob(body, media_type)),
		)
		.await?;
		let found = self
			.space
			.create_records(&SceneRecord::COLLECTION, records.clone())
			.await?
			.into_iter()
			.map(|record| record.rkey().clone())
			.collect::<HashSet<_>>();
		for record in records {
			match found.contains(record.rkey()) {
				false => self.written.push(StrongRef::new(
					self.space.uri(&SceneRecord::COLLECTION, record.rkey()),
					record.cid(),
				)),
				true => {
					let existing = self
						.space
						.get_record(&SceneRecord::COLLECTION, record.rkey())
						.await?
						.ok_or_else(|| {
							bevyhow!(
								"the scene `{}` was there as it was written, \
								 and is not now",
								record.rkey()
							)
						})?
						.strong_ref();
					let body = Cid::parse(record.rkey().as_str())?;
					keys.insert(body.clone(), SceneKey {
						body,
						cid: existing.cid.clone(),
					});
					self.unchanged.push(existing);
				}
			}
		}
		documents
			.iter()
			.map(|document| keys[&document.blob_ref().cid].clone())
			.collect::<Vec<_>>()
			.xok()
	}

	/// Write `body` holding `files` as a `T` over `previous`, each folder of
	/// `backings` listed with the store it names, its
	/// [`Provenance`] the one already there where a record is, so a body
	/// whose content did not move is the same record, and left alone: the
	/// package record's `created` is its first compile's. Only the folders
	/// above a file that moved are written.
	///
	/// ## Errors
	/// A [`RecordConflict`] where the record moved since `previous` was read.
	pub async fn write<T: EntityCollection>(
		&mut self,
		previous: PreviousRecord<T>,
		mut body: EntityBodyRecord,
		files: &FileIndex,
		backings: &BTreeMap<FwdPath, FolderBacking>,
	) -> Result<StrongRef> {
		let created = previous
			.try_get::<Provenance>()?
			.map(|provenance| provenance.created);
		body.insert(&Provenance {
			created: created.unwrap_or_else(Timestamp::now),
			..default()
		})?;
		let mut root = None;
		if let Some(found) = &previous.found {
			root = found.tree.root.clone();
			for def in [RootFolder::DEF, DroppedFolders::DEF] {
				if let Some(value) = found.body.get_value(&def) {
					body.insert_value(def, value.clone());
				}
			}
		}
		let edits = previous.files.edits_to(files);
		let backed = match &previous.found {
			Some(found) => found.tree.backings_to(backings),
			None => FolderTree::default().backings_to(backings),
		};
		if let Some(found) = &previous.found
			&& edits.is_empty()
			&& backed.is_empty()
			&& AtprotoValue::from(T::accept(body.clone())?.body().clone()).cid()
				== found.record.cid
		{
			self.unchanged.push(found.record.clone());
			return found.record.clone().xok();
		}
		let edit = self
			.folders
			.edit_backed(root.as_ref(), edits, backed)
			.await?;
		// conditional on what was read, so a concurrent compile is refused
		// rather than overwritten
		let precondition = match previous.found {
			Some(found) => Precondition::Matches(found.record.cid),
			None => Precondition::Absent,
		};
		let written = self.folders.swap::<T>(body, &edit, precondition).await?;
		self.written.extend(edit.written.iter().map(|record| {
			StrongRef::new(
				self.space.uri(&FolderRecord::COLLECTION, record.rkey()),
				record.cid(),
			)
		}));
		self.written.push(written.clone());
		written.xok()
	}

	/// The report of everything written.
	pub fn report(
		self,
		package: Package,
		branch: BranchName,
		branch_record: StrongRef,
		package_record: StrongRef,
		source_commit: Option<SourceCommit>,
		ignored: Vec<FwdPath>,
		unkept: Vec<FwdPath>,
		dependencies: Vec<CompileReport>,
	) -> CompileReport {
		CompileReport {
			package,
			branch,
			branch_record,
			package_record,
			source_commit,
			written: self.written,
			unchanged: self.unchanged,
			uploaded: self.uploaded,
			ignored,
			unkept,
			former: Vec::new(),
			dependencies,
		}
	}
}
