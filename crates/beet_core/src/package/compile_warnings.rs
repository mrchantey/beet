//! [`CompileWarnings`]: what a compile found that it could not make right,
//! kept on the package record for `beet check` to report.
use crate::prelude::*;

/// `org.beet.core#compileWarnings`, on a package record: each thing the
/// compile that wrote it found wrong but compiled anyway, so `beet check`
/// reports it rather than the compile leaving it out in silence. Absent on
/// a record with none.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct CompileWarnings(pub Vec<CompileWarning>);

/// One thing a compile found wrong but compiled anyway.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum CompileWarning {
	/// A runtime the package declares whose build is not under `runtime/`,
	/// so its files are left out of the package and nothing serves or runs
	/// it.
	UnbuiltRuntime {
		/// The runtime declared.
		runtime: Runtime,
		/// Its build's files the package does not hold.
		missing: Vec<FwdPath>,
	},
	/// The committed pins file the compile could not write, so a clone
	/// resolves the dependencies it names again.
	UnwrittenPins {
		/// The pins file, ie `derived/dependencies.json`.
		path: FwdPath,
		/// Why the write failed.
		reason: SmolStr,
	},
	/// A patch the author keeps on the branch made against a scene its
	/// document no longer compiles to: the source changed under it, and it
	/// stays laid over the new scene until discarded.
	MovedPatch {
		/// The patch's target, its scoped address.
		target: SmolStr,
		/// The body cid of the scene it was made against.
		made_against: Cid,
		/// The body cid of the scene its document compiles to now.
		compiled: Cid,
	},
	/// A [`MovedPatch`](Self::MovedPatch) reaching its entity through a key
	/// markup counted, so the source change can have renumbered it and the
	/// patch now lands on a neighbor: inserting a `<Route>` above `Route.1`
	/// makes the old `Route.1` the new `Route.2`.
	PositionalPatch {
		/// The patch's target, its scoped address.
		target: SmolStr,
		/// The first counted step it reaches by
		/// ([`PatchRecord::positional_step`]), ie `Route.1`.
		step: SmolStr,
		/// The body cid of the scene it was made against.
		made_against: Cid,
		/// The body cid of the scene its document compiles to now.
		compiled: Cid,
	},
	/// A patch resolve could not lay over its scene as written, its target
	/// gone from the scene its document compiles to: kept on the branch,
	/// applying again once the target returns.
	OrphanedPatch {
		/// The patch's target, its scoped address.
		target: SmolStr,
		/// What the scene no longer has.
		orphan: SmolStr,
		/// The body cid of the scene it is resolved against, `None` where
		/// its document is gone.
		compiled: Option<Cid>,
	},
	/// A patched document whose meta is refused as its patches leave it, ie a
	/// field read before it is declared or a host its site does not allow: the
	/// package keeps the meta its source compiles to.
	UnhoistedPatches {
		/// The patched document.
		document: FwdPath,
		/// Why its meta was refused.
		reason: SmolStr,
	},
	/// A key a seed's record holds that its collection's fields do not
	/// declare, ie of a field since removed or renamed: kept in the seed and
	/// read by nothing.
	UndeclaredSeedKey {
		/// The seed file.
		seed: FwdPath,
		/// The seed's record, by its key.
		record: SmolStr,
		/// The key's path in the record.
		key: SmolStr,
	},
	/// A collection of the package's whose records only some may read, seeded
	/// from a file of the package: anyone reads that file as they read any of
	/// the package's, so its first records are public though the collection
	/// is not.
	PublicSeed {
		/// The collection, by name.
		collection: SmolStr,
		/// The seed file, public as the package is.
		seed: FwdPath,
	},
	/// A collection of the package's anyone with an account changes, which
	/// reads as the author's own people and is anybody at all.
	SignedInWrites {
		/// The collection, by name.
		collection: SmolStr,
		/// Each verb granted to `signed-in`, ie `create`.
		verbs: Vec<SmolStr>,
	},
	/// A document that failed to compile, another scene standing in for it
	/// while every other document serves as written.
	FailedDocument {
		/// The document.
		document: FwdPath,
		/// Why it failed, placed where it was written.
		reason: SmolStr,
		/// What its package lists in its place.
		stand_in: StandIn,
	},
	/// An instance the schemas refuse as a branch's patches leave them, of a
	/// patched document or made by one, written whatever the check finds,
	/// since renaming a field and its instances takes several patches.
	FailingInstance {
		/// The patched document.
		document: FwdPath,
		/// The refusal, naming the instance and its field.
		message: SmolStr,
	},
}

/// What a package lists in place of a document that failed to compile.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub enum StandIn {
	/// A page saying why it failed, no version of it having compiled.
	Refusal,
	/// The scene its last good version compiled to, as it was then.
	LastGood,
	/// The page saying why it failed, the package being refused with its last
	/// good version among its other documents. That version is kept here, to
	/// stand once the package takes it.
	SetAside {
		/// The scene its last good version compiled to.
		scene: SceneRef,
	},
}

impl CompileWarnings {
	/// Each document that failed to compile and why, whether or not its last
	/// good version stands in for it.
	pub fn failed_documents(
		&self,
	) -> impl Iterator<Item = (&FwdPath, &SmolStr)> {
		self.0.iter().filter_map(|warning| match warning {
			CompileWarning::FailedDocument {
				document, reason, ..
			} => Some((document, reason)),
			_ => None,
		})
	}

	/// Why the document at `path` failed to compile and what stands in for
	/// it, `None` where it compiled.
	pub fn failed_document(
		&self,
		path: &FwdPath,
	) -> Option<(&SmolStr, &StandIn)> {
		self.0.iter().find_map(|warning| match warning {
			CompileWarning::FailedDocument {
				document,
				reason,
				stand_in,
			} if document == path => Some((reason, stand_in)),
			_ => None,
		})
	}
}

impl CompileWarning {
	/// Whether a branch's patches raised this warning, so the next derivation
	/// over them replaces it.
	pub fn is_of_patches(&self) -> bool {
		matches!(
			self,
			Self::MovedPatch { .. }
				| Self::PositionalPatch { .. }
				| Self::OrphanedPatch { .. }
				| Self::UnhoistedPatches { .. }
				| Self::FailingInstance { .. }
		)
	}
}

impl core::fmt::Display for CompileWarning {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::UnbuiltRuntime { runtime, missing } => write!(
				f,
				"the runtime `{}` for `{}` is declared but not built, its \
				 files missing ({}): `beet build-runtimes` builds it",
				runtime.name,
				runtime.platform,
				missing
					.iter()
					.map(|path| format!("`{path}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
			Self::UnwrittenPins { path, reason } => write!(
				f,
				"the dependency pins `{path}` are stale, the compile could \
				 not write them ({reason}): a clone resolves its dependencies \
				 again"
			),
			Self::MovedPatch {
				target,
				made_against,
				compiled,
			} => write!(
				f,
				"the source changed under the patch at `{target}`: it was \
				 made against {made_against}, its document now compiles to \
				 {compiled}; discard it to take the source (`beet \
				 edits/discard`)"
			),
			Self::PositionalPatch {
				target,
				step,
				made_against,
				compiled,
			} => write!(
				f,
				"the patch at `{target}` reaches its entity through the \
				 counted key `{step}`, which the source change from \
				 {made_against} to {compiled} can have renumbered onto a \
				 sibling: name the entity with `bx:ref` where its document is \
				 a `.bsx`, else discard the patch (`beet edits/discard`) and \
				 make it again"
			),
			Self::OrphanedPatch {
				target,
				orphan,
				compiled,
			} => {
				write!(f, "the patch at `{target}` is orphaned, {orphan}")?;
				if let Some(compiled) = compiled {
					write!(f, " in {compiled}")?;
				}
				write!(
					f,
					": it is kept, and applies again once its target returns"
				)
			}
			Self::UnhoistedPatches { document, reason } => write!(
				f,
				"{document}: {reason}, so the package keeps the meta its \
				 source compiles to"
			),
			Self::UndeclaredSeedKey { seed, record, key } => write!(
				f,
				"the seed `{seed}` holds `{key}` in `{record}`, which its \
				 fields do not declare, so nothing reads it: remove it, or \
				 declare the field again"
			),
			Self::PublicSeed { collection, seed } => write!(
				f,
				"the collection `{collection}` is seeded from `{seed}`, a file \
				 of the package anyone reads whether or not they may read the \
				 collection, so its first records are public: for records only \
				 some may read, leave the seed out and give the collection its \
				 first records once it runs, as the package's operator"
			),
			Self::SignedInWrites { collection, verbs } => write!(
				f,
				"the collection `{collection}` grants {} to `signed-in`, which \
				 is anybody, since anybody can make an account: grant `members` \
				 to keep it to who you let in",
				verbs
					.iter()
					.map(|verb| format!("`{verb}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
			Self::FailedDocument {
				document,
				reason,
				stand_in,
			} => write!(
				f,
				"`{document}` does not compile, {}: {reason}",
				match stand_in {
					StandIn::LastGood => "its last version that did stands",
					StandIn::Refusal => "its page shows why",
					StandIn::SetAside { .. } =>
						"its page shows why, the package refusing its last \
						 version that did",
				}
			),
			Self::FailingInstance { message, .. } => write!(f, "{message}"),
		}
	}
}
