//! [`PatchedScenes`]: what a branch's patches make of the scenes its sources
//! compile to, which a compile, an editor's write and a release each derive
//! the package meta from.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "compile")]
use bevy_reflect::TypeRegistry;

/// Each patched document of a branch resolved and hoisted again, and what
/// resolve found of each patch (design item 155). The package record names
/// the scenes the sources compile to, and everything else it derives (the
/// load sets, the package meta, each scene's frontmatter) is derived from
/// these, so what a runtime reads off the record agrees with what it shows.
#[derive(Debug, Default)]
pub(crate) struct PatchedScenes {
	/// Each patched document's record, its meta hoisted from the resolved
	/// body and its blob the compiled one, which a load fetches and resolves.
	pub records: BTreeMap<FwdPath, EntityBodyRecord>,
	/// Each patched document's resolved body.
	pub bodies: BTreeMap<FwdPath, SceneBody>,
	/// Each patched document's resolved scene, as a release holds it: the
	/// resolved body's blob and its record, its [`Provenance`] naming the compiled
	/// scene and each patch laid over it.
	resolved: BTreeMap<FwdPath, (Vec<u8>, EntityBodyRecord)>,
	/// What the patches raised: each moved or orphaned patch, a moved one
	/// reaching its entity by a counted key, and a hoist refusing what they
	/// leave.
	pub warnings: Vec<CompileWarning>,
	/// Every patch of the branch and what resolve made of it, which the
	/// package record keeps.
	pub kept: KeptPatches,
}

/// The compiled scene record `record` is in `space`, keyed by the blob it
/// names: the source of what its patches resolve it to.
fn scene_of(space: &Pds, record: &EntityBodyRecord) -> Result<StrongRef> {
	let rkey = Rkey::parse(record.get::<BlobRef>()?.cid.as_str())?;
	let value =
		AtprotoValue::from(SceneRecord::accept(record.clone())?.into_body());
	StrongRef::new(space.uri(&SceneRecord::COLLECTION, &rkey), value.cid())
		.xok()
}

impl PatchedScenes {
	/// Resolve each document `patches` patches over its compiled record and
	/// body in `compiled`, which holds every patched document of the package
	/// in `space`, and find what each patch makes of its scene, one entering
	/// an instance over the document that instance shows, read from
	/// `compiled` or `bodies`, the compiled body of every other document
	/// ([`BranchPatches::enters_instances`] says whether any is needed).
	/// A patch of a document `compiled` lacks is orphaned, its document gone,
	/// as its entity would be.
	///
	/// ## Errors
	/// Errors when a compiled record names no blob or does not read.
	pub fn resolve(
		parsers: &DocParsers,
		space: &Pds,
		patches: &BranchPatches,
		compiled: &BTreeMap<FwdPath, (EntityBodyRecord, SceneBody)>,
		bodies: &BTreeMap<FwdPath, SceneBody>,
	) -> Result<Self> {
		let registry = parsers.types().read();
		let schemas = SchemaRegistry::default();
		let resolver = SchemaResolver::new(&schemas, &registry);
		let hoist = SceneMetaHoist::new(parsers.types(), parsers.def_ids());
		let body_of = |path: &FwdPath| {
			compiled
				.get(path)
				.map(|(_, body)| body)
				.or_else(|| bodies.get(path))
		};
		let mut out = Self::default();
		for (path, stored) in patches.documents() {
			let Some((record, body)) = compiled.get(path) else {
				let orphan =
					SmolStr::from(format!("the document `{path}` is gone"));
				for stored in stored {
					out.keep(stored, KeptStatus::orphaned(orphan.clone()));
					out.warnings.push(CompileWarning::OrphanedPatch {
						target: stored.patch().target().to_string().into(),
						orphan: orphan.clone(),
						compiled: None,
					});
				}
				continue;
			};
			let compiled_cid = record.get::<BlobRef>()?.cid;
			// a patch entering an instance resolves with its document
			let applying = stored
				.iter()
				.filter_map(|stored| {
					stored.scene_patch().ok().map(|patch| (stored, patch))
				})
				.collect::<Vec<_>>();
			let layer = applying
				.iter()
				.map(|(_, patch)| patch.clone())
				.collect::<Vec<_>>();
			let resolved =
				ResolvedScene::resolve(body.clone(), &[layer], resolver);
			let mut statuses = resolved.statuses()[0].iter();
			for stored in stored {
				let status = match stored.scene_patch() {
					Ok(_) => statuses
						.next()
						.cloned()
						.unwrap_or(PatchStatus::Applied)
						.xok(),
					Err(_) => Self::entering_status(
						patches,
						stored.patch(),
						resolver,
						&body_of,
					),
				};
				let target = SmolStr::from(stored.patch().target().to_string());
				if let Some(made_against) = stored.patch().made_against()
					&& made_against.uri.rkey().as_str() != compiled_cid.as_str()
				{
					let made_against =
						Cid::parse(made_against.uri.rkey().as_str())?;
					out.warnings.push(CompileWarning::MovedPatch {
						target: target.clone(),
						made_against: made_against.clone(),
						compiled: compiled_cid.clone(),
					});
					// a moved source can have renumbered a counted key
					if let Some(step) = stored.patch().positional_step() {
						out.warnings.push(CompileWarning::PositionalPatch {
							target: target.clone(),
							step: step.into(),
							made_against,
							compiled: compiled_cid.clone(),
						});
					}
				}
				if let Ok(PatchStatus::Orphaned(orphan)) = &status {
					out.warnings.push(CompileWarning::OrphanedPatch {
						target,
						orphan: orphan.to_string().into(),
						compiled: Some(compiled_cid.clone()),
					});
				}
				let status = match status {
					Ok(status) => status.into(),
					Err(err) => KeptStatus::unresolved(err.to_string()),
				};
				out.keep(stored, status);
			}
			// a document only entering patches reach shows its compiled
			// scene, and nothing of it is derived again
			if applying.is_empty() {
				continue;
			}
			// the meta the resolved body hoists, over the blob a load fetches
			let hoisted = match hoist.record(resolved.body(), path) {
				Ok(mut hoisted) => {
					hoisted.insert(&record.get::<BlobRef>()?)?;
					hoisted
				}
				Err(err) if err.downcast_ref::<SceneMetaError>().is_some() => {
					out.warnings.push(CompileWarning::UnhoistedPatches {
						document: path.clone(),
						reason: err.to_string().into(),
					});
					record.clone()
				}
				Err(err) => return Err(err),
			};
			// the same meta over the resolved body's own blob, naming what
			// it was resolved from
			let blob = MediaType::Postcard.serialize(resolved.body())?;
			let mut scene = hoisted.clone();
			scene.insert(&BlobRef::of(&blob, MediaType::Postcard))?;
			scene.insert(&Provenance::new(
				core::iter::once(scene_of(space, record)?)
					.chain(
						applying
							.iter()
							.map(|(stored, _)| stored.record().clone()),
					)
					.map(ProvenanceSource::Record),
			))?;
			out.resolved.insert(path.clone(), (blob, scene));
			out.records.insert(path.clone(), hoisted);
			out.bodies.insert(path.clone(), resolved.body().clone());
		}
		out.xok()
	}

	/// Keep `stored` as resolve found it.
	fn keep(&mut self, stored: &StoredPatch, status: KeptStatus) {
		self.kept.0.push(KeptPatch {
			record: stored.record().clone(),
			patch: Value::from_serde(stored.patch()).unwrap_or_default(),
			status,
		});
	}

	/// What `record`, one of `patches`, makes of the scene it reaches, each
	/// document's compiled body read by `body_of`: laid with its document's
	/// others, or for one entering an instance over the document that
	/// instance shows.
	///
	/// ## Errors
	/// Errors when its document has no body, or as
	/// [`entering_status`](Self::entering_status) does.
	pub(crate) fn status_of<'a>(
		patches: &BranchPatches,
		record: &PatchRecord,
		resolver: SchemaResolver<'_>,
		body_of: &impl Fn(&FwdPath) -> Option<&'a SceneBody>,
	) -> Result<PatchStatus> {
		if ScenePatch::steps_entered(record.target()) > 0 {
			return Self::entering_status(patches, record, resolver, body_of);
		}
		let document = BranchPatches::document_of(record.target())?;
		let body = body_of(&document).cloned().ok_or_else(|| {
			bevyhow!("`{document}` is no document of the package")
		})?;
		let layer = patches.layer(&document);
		let index = patches
			.of(&document)
			.iter()
			.filter(|stored| stored.scene_patch().is_ok())
			.position(|stored| stored.patch().target() == record.target())
			.ok_or_else(|| {
				bevyhow!("`{}` is no patch of its layer", record.target())
			})?;
		ResolvedScene::resolve(body, &[layer], resolver).statuses()[0]
			.get(index)
			.cloned()
			.unwrap_or(PatchStatus::Applied)
			.xok()
	}

	/// What `record`, entering an instance in the document it is rooted in,
	/// makes of the document the last instance it enters shows, each
	/// document's compiled body read by `body_of`.
	///
	/// ## Errors
	/// Errors as [`reached`](Self::reached) does.
	pub(crate) fn entering_status<'a>(
		patches: &BranchPatches,
		record: &PatchRecord,
		resolver: SchemaResolver<'_>,
		body_of: &impl Fn(&FwdPath) -> Option<&'a SceneBody>,
	) -> Result<PatchStatus> {
		let (document, shown) =
			match Self::reached(patches, record.target(), resolver, body_of)? {
				Ok(reached) => reached,
				Err(status) => return status.xok(),
			};
		let steps = ScenePatch::steps_entered(record.target());
		let patch =
			ScenePatch::entering(record, steps, DocPath::from(document))?;
		ResolvedScene::resolve(shown, &[vec![patch]], resolver).statuses()[0]
			.first()
			.cloned()
			.unwrap_or(PatchStatus::Applied)
			.xok()
	}

	/// The document a patch at `target` reaches and the scene it shows, its
	/// branch's patches laid over it: each scene its place passes through
	/// resolved, and the instance at each step checked
	/// ([`ResolvedScene::instance_at`]), so one removed or gone answers its
	/// status instead. Each document's compiled body is read by `body_of`.
	///
	/// ## Errors
	/// Errors when `target` names no document, or a document it reaches has
	/// no body.
	pub(crate) fn reached<'a>(
		patches: &BranchPatches,
		target: &SceneAddress,
		resolver: SchemaResolver<'_>,
		body_of: &impl Fn(&FwdPath) -> Option<&'a SceneBody>,
	) -> Result<Result<(FwdPath, SceneBody), PatchStatus>> {
		let body = |document: &FwdPath| {
			body_of(document).cloned().ok_or_else(|| {
				bevyhow!("`{document}` is no document of the package")
			})
		};
		let steps = ScenePatch::steps_entered(target);
		let mut document = BranchPatches::document_of(target)?;
		for key in &target.place()[..steps] {
			let compiled = body(&document)?;
			let resolved = ResolvedScene::resolve(
				compiled.clone(),
				&[patches.layer(&document)],
				resolver,
			);
			match resolved.instance_at(&compiled, key) {
				Ok(entered) => document = entered.fwd_path()?,
				Err(status) => return Ok(Err(status)),
			}
		}
		let shown = ResolvedScene::resolve(
			body(&document)?,
			&[patches.layer(&document)],
			resolver,
		)
		.body()
		.clone();
		Ok(Ok((document, shown)))
	}

	/// The body's blob of each patched document's resolved scene, by path.
	#[cfg(feature = "compile")]
	pub fn blobs(&self) -> Result<Vec<(&str, BlobRef)>> {
		self.resolved
			.iter()
			.map(|(path, (_, record))| {
				(path.as_str(), record.get::<BlobRef>()?).xok()
			})
			.collect()
	}

	/// Write each patched document's resolved scene into
	/// `space`, its body's blob and its record keyed by that blob's cid,
	/// where no record holds that content yet: a scene is keyed by its
	/// content, so writing it again writes nothing. Answers each by path.
	///
	/// ## Errors
	/// Errors when a write fails.
	pub async fn write(
		&self,
		space: &Pds,
	) -> Result<BTreeMap<FwdPath, SceneKey>> {
		let mut written = BTreeMap::new();
		for (path, (blob, record)) in &self.resolved {
			let rkey = Rkey::parse(record.get::<BlobRef>()?.cid.as_str())?;
			let existing = space.get::<SceneRecord>(&rkey).await?;
			let scene = match existing {
				Some(existing) => existing.strong_ref(),
				None => {
					space
						.upload_blob(
							bytes::Bytes::from(blob.clone()),
							MediaType::Postcard,
						)
						.await?;
					let value = AtprotoValue::from(
						SceneRecord::accept(record.clone())?.into_body(),
					);
					match space
						.put_record_if(
							&SceneRecord::COLLECTION,
							Rkeyed::new(rkey.clone(), value),
							Precondition::Absent,
						)
						.await
					{
						Ok(scene) => scene,
						Err(err) if RecordConflict::of(&err).is_some() => space
							.get::<SceneRecord>(&rkey)
							.await?
							.ok_or(err)?
							.strong_ref(),
						Err(err) => return Err(err),
					}
				}
			};
			written.insert(path.clone(), SceneKey::of(&scene)?);
		}
		written.xok()
	}

	/// Whether no document is patched.
	#[cfg(feature = "compile")]
	pub fn is_empty(&self) -> bool { self.records.is_empty() }

	/// Lay each patched record over `set`, its compiled one replaced.
	pub fn apply_to(&self, set: &mut SceneSet) {
		for (path, record) in &self.records {
			set.records.insert(path.clone(), record.clone());
		}
	}

	/// The frontmatter of the document at `path` as its patches leave it,
	/// `None` where nothing patches it.
	#[cfg(feature = "compile")]
	pub fn frontmatter(
		&self,
		registry: &TypeRegistry,
		def_ids: &DefIds,
		path: &FwdPath,
	) -> Option<Map> {
		self.records.get(path).map(|record| {
			SceneMetaHoist::frontmatter(registry, def_ids, record)
		})
	}

	/// Log each warning, as a compile logs what it compiled anyway.
	pub fn log(warnings: &[CompileWarning]) {
		for warning in warnings {
			warn!("{warning}");
		}
	}
}
