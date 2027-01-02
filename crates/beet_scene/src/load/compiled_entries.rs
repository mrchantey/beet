//! [`CompiledEntries`]: which package each entry of a source directory is.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Which package each entry of a source directory last compiled to, one file
/// an entry holding the package's name, beside the compiled form
/// ([`PDS_FOLDER`](crate::prelude::PackageLoader::PDS_FOLDER)) a runtime with
/// no compiler opens it from.
///
/// The compiled form alone does not say: it holds the space of each path
/// dependency, entered by a document of the same name most often, and of a
/// package renamed since, whose user's edits outlive the rename.
pub struct CompiledEntries;

impl CompiledEntries {
	/// Where a source directory keeps them, by the entry's path.
	pub const FOLDER: FwdPath = fwd_path!(".beet/entries");

	/// The package `entry` of the source directory `source` last compiled to,
	/// `None` where it never compiled.
	///
	/// ## Errors
	/// Errors when the store does not answer or the name does not parse.
	pub async fn read(
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<Option<PackageName>> {
		let path = Self::FOLDER.join(entry);
		let Some(bytes) = source.try_get(&path).await? else {
			return Ok(None);
		};
		PackageName::parse(core::str::from_utf8(&bytes)?)?
			.xsome()
			.xok()
	}

	/// The package each entry of `source` but `entry` last compiled to, where
	/// that entry is still there.
	///
	/// ## Errors
	/// Errors when the store does not answer.
	#[cfg(feature = "compile")]
	pub(crate) async fn others(
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<Vec<PackageName>> {
		let mut others = Vec::new();
		for other in source.with_subfolder(Self::FOLDER).list().await? {
			if &other != entry && source.exists(&other).await? {
				others.extend(Self::read(source, &other).await?);
			}
		}
		others.xok()
	}

	/// Whether `source` keeps that `entry` compiled to `package`.
	#[cfg(feature = "compile")]
	pub(crate) async fn holds(
		source: &BlobStore,
		entry: &FwdPath,
		package: &PackageName,
	) -> bool {
		Self::read(source, entry).await.ok().flatten().as_ref() == Some(package)
	}

	/// Keep that `entry` of `source` compiled to `package`, writing only where
	/// it moved.
	///
	/// ## Errors
	/// Errors when the store refuses the write.
	#[cfg(feature = "compile")]
	pub(crate) async fn record(
		source: &BlobStore,
		entry: &FwdPath,
		package: &PackageName,
	) -> Result {
		if Self::holds(source, entry, package).await {
			return OK;
		}
		source
			.insert(&Self::FOLDER.join(entry), package.as_str().to_string())
			.await
	}
}
