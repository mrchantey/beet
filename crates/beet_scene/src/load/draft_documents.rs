//! [`DraftDocuments`]: the documents of a package its author is still
//! writing, which its production leaves out.
#[cfg(feature = "compile")]
use crate::prelude::*;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
#[cfg(feature = "compile")]
use beet_net::prelude::*;

/// The [`draft`](DocMeta::draft) documents a package's production leaves
/// out, a release holding none of them and a production launch's mount
/// answering none: each document's file, its scene and the blobs only drafts
/// hold. None where the package shows its drafts there ([`DraftPolicy`]).
///
/// A file a draft shows, ie an image, is a file of its own and no part of it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DraftDocuments {
	/// Each draft's path.
	paths: BTreeSet<FwdPath>,
	/// The blobs they alone hold.
	blobs: HashSet<Cid>,
}

impl DraftDocuments {
	/// The drafts `files` list of the package `body` is the record of.
	///
	/// ## Errors
	/// Errors when the record's [`PackageDrafts`] does not read.
	pub fn of(body: &EntityBodyRecord, files: &FileIndex) -> Result<Self> {
		if body
			.try_get::<PackageDrafts>()?
			.is_some_and(|drafts| drafts.in_production)
		{
			return Self::default().xok();
		}
		let mut paths = BTreeSet::new();
		for (path, scene) in files.scenes() {
			if Self::declared(&scene.meta) {
				paths.insert(path.clone());
			}
		}
		let mut blobs = HashSet::default();
		if !paths.is_empty() {
			// what a finished document holds too stays its own
			let blobs_of = |is_draft: bool| {
				files
					.0
					.iter()
					.filter(|(path, _)| paths.contains(*path) == is_draft)
					.flat_map(|(_, file)| Self::blobs_of(file))
					.cloned()
					.collect::<HashSet<_>>()
			};
			let released = blobs_of(false);
			blobs = blobs_of(true);
			blobs.retain(|blob| !released.contains(blob));
		}
		Self { paths, blobs }.xok()
	}

	/// Whether `meta`, a document's metadata by def id, says it is one: the
	/// flag alone, so a [`DocMeta`] another version of beet wrote stops no
	/// package from opening.
	pub(crate) fn declared(meta: &Map) -> bool {
		meta.get(DocMeta::DEF.as_str())
			.and_then(|meta| meta.as_map()?.xok())
			.and_then(|meta| meta.get("draft"))
			.is_ok_and(|draft| *draft == Value::Bool(true))
	}

	/// The blob of `file` and of each scene it shows.
	fn blobs_of(file: &PackageFile) -> impl Iterator<Item = &Cid> {
		let scenes = file.scene.iter().flat_map(|scene| {
			[Some(&scene.record), scene.patched.as_ref()]
				.into_iter()
				.flatten()
				.map(|scene| &scene.body)
		});
		core::iter::once(&file.blob.cid).chain(scenes)
	}

	/// Whether there are none.
	pub fn is_empty(&self) -> bool { self.paths.is_empty() }

	/// Whether the document at `path` is one.
	pub fn contains(&self, path: &FwdPath) -> bool { self.paths.contains(path) }

	/// Each one's path.
	pub fn paths(&self) -> impl Iterator<Item = &FwdPath> { self.paths.iter() }

	/// Whether the blob `cid` is of drafts alone.
	pub fn holds(&self, cid: &Cid) -> bool { self.blobs.contains(cid) }
}

#[cfg(feature = "compile")]
impl DraftDocuments {
	/// Whether the document `bytes`, which does not compile, says it is one.
	/// What does not even parse is taken at its word, `draft = true` or
	/// `draft: true` anywhere in its text, since handing out what is not
	/// finished is the worse mistake.
	pub(crate) fn is_written(parsers: &DocParsers, bytes: &MediaBytes) -> bool {
		if let Ok(body) = parsers.body(bytes) {
			return SceneMetaHoist::components::<DocMeta>(
				&parsers.types().read(),
				parsers.def_ids(),
				&body,
			)
			.is_ok_and(|metas| {
				metas.iter().any(|(key, meta)| {
					meta.draft && SceneMetaHoist::root(&body) == Some(key)
				})
			});
		}
		bytes.as_utf8().is_ok_and(|text| {
			text.split("draft").skip(1).any(|rest| {
				rest.trim_start()
					.strip_prefix(['=', ':'])
					.is_some_and(|rest| rest.trim_start().starts_with("true"))
			})
		})
	}

	/// Take every one out of `files` and of what the package record `body`
	/// says of its documents, as a release of it is.
	///
	/// ## Errors
	/// Errors when a component of `body` does not read.
	pub(crate) fn leave_out(
		&self,
		parsers: &DocParsers,
		body: &mut EntityBodyRecord,
		files: &mut FileIndex,
	) -> Result {
		if self.is_empty() {
			return OK;
		}
		files.0.retain(|path, _| !self.contains(path));

		// what each plugin's package meta says of one
		for registration in parsers.types().read().iter() {
			if let Some(meta) = registration.data::<ReflectPackageMeta>() {
				meta.leave_out(body, &self.paths)?;
			}
		}

		// its patches, and what the compile found wrong with it
		let is_target = |target: &SceneAddress| {
			BranchPatches::document_of(target)
				.is_ok_and(|document| self.contains(&document))
		};
		if let Some(kept) = body.try_get::<KeptPatches>()? {
			let mut released = Vec::new();
			for patch in kept.0 {
				if !is_target(patch.read()?.target()) {
					released.push(patch);
				}
			}
			let is_empty = released.is_empty();
			Self::put_back(body, &KeptPatches(released), is_empty)?;
		}
		if let Some(mut warnings) = body.try_get::<CompileWarnings>()? {
			warnings.0.retain(|warning| match warning {
				CompileWarning::UnhoistedPatches { document, .. }
				| CompileWarning::FailedDocument { document, .. }
				| CompileWarning::FailingInstance { document, .. } => {
					!self.contains(document)
				}
				CompileWarning::MovedPatch { target, .. }
				| CompileWarning::PositionalPatch { target, .. }
				| CompileWarning::OrphanedPatch { target, .. } => {
					!SceneAddress::parse(target, AddressRoot::Scene)
						.is_ok_and(|target| is_target(&target))
				}
				_ => true,
			});
			Self::put_back(body, &warnings, warnings.0.is_empty())?;
		}
		if let Some(mut missing) = body.try_get::<MissingDerivedFiles>()? {
			missing.0.retain(|document, _| !self.contains(document));
			Self::put_back(body, &missing, missing.0.is_empty())?;
		}
		OK
	}

	/// Put `value` back on `body`, which holds none of it once it is empty.
	fn put_back<T: LexiconDef + serde::Serialize>(
		body: &mut EntityBodyRecord,
		value: &T,
		is_empty: bool,
	) -> Result {
		match is_empty {
			true => {
				body.remove(&T::DEF);
				OK
			}
			false => body.insert(value),
		}
	}

	/// Refuse a package one of whose `files` names a draft, which a release
	/// has no copy of for it, each document's scene read from `space`.
	///
	/// ## Errors
	/// Errors naming each document and the draft it names, and when a scene
	/// does not read.
	pub(crate) async fn refuse_named(
		&self,
		space: &Pds,
		package: &PackageName,
		entry: &FwdPath,
		files: &FileIndex,
	) -> Result {
		if self.is_empty() {
			return OK;
		}
		if self.contains(entry) {
			bevybail!(
				"`{entry}` is the entry of `{package}` and a draft, which a \
				 release leaves out: remove `draft = true` from it"
			);
		}
		let scenes = files
			.scenes()
			.filter(|(path, _)| !self.contains(path))
			.map(async |(path, scene)| {
				let scene = scene.clone().resolved();
				let record = space
					.get_record(&SceneRecord::COLLECTION, &scene.record.rkey())
					.await?
					.ok_or_else(|| {
						bevyhow!("`{package}` holds no scene of `{path}`")
					})?;
				let named = SceneSet::named_documents(
					&EntityBodyRecord::try_from(record.value)?,
				)?;
				named
					.iter()
					.flat_map(|named| files.completions(named))
					.filter(|named| self.contains(named))
					.map(|named| format!("- `{path}` names `{named}`"))
					.collect::<Vec<_>>()
					.xok::<BevyError>()
			});
		let named = async_ext::try_join_all_bounded(Self::IN_FLIGHT, scenes)
			.await?
			.concat();
		if named.is_empty() {
			return OK;
		}
		bevybail!(
			"a release of `{package}` leaves its drafts out, and these it \
			 holds are made with one:\n{}\nRemove `draft = true` from each, or \
			 what names it",
			named.join("\n")
		)
	}

	/// How many scenes are read at once.
	const IN_FLIGHT: usize = 16;
}
