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
		}
	}
}
