//! [`BlobVerify`]: two blob stores compared object for object, read only.
use crate::prelude::*;
use beet_core::prelude::*;

/// Compares the objects of two [`BlobStore`]s by size and MD5 digest,
/// writing nothing: the evidence a copy made by [`BlobSync`] landed byte for
/// byte, ie the cold analytics archives moved between buckets. A side whose
/// listing answers no digest (an S3 multipart object) is read and digested
/// here, so every object in the report has both.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let source = BlobStore::new(InMemoryBlobStore::new());
/// let dest = BlobStore::new(InMemoryBlobStore::new());
/// source.insert(&fwd_path!("events/2026-01-01.db"), "rows").await?;
/// let verify = BlobVerify::new(source.clone(), dest.clone());
/// verify.run().await?.agrees().xpect_false();
/// BlobSync::new(source, dest).run().await?;
/// verify.run().await?.agrees().xpect_true();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct BlobVerify {
	/// The store compared against.
	#[set_with(skip)]
	source: BlobStore,
	/// The store checked.
	#[set_with(skip)]
	dest: BlobStore,
	/// The paths compared, every one when empty.
	filter: GlobFilter,
}

/// What a [`BlobVerify`] found, one artifact a deletion gate reads.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct BlobVerifyReport {
	/// The source described.
	pub source: String,
	/// The destination described.
	pub dest: String,
	/// Every object either side holds, by path.
	pub objects: Vec<BlobAgreement>,
}

/// One path of a [`BlobVerifyReport`] on each side.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct BlobAgreement {
	/// The object's path.
	pub path: FwdPath,
	/// Its size and digest in the source, `None` when absent.
	pub source: Option<BlobStat>,
	/// Its size and digest in the destination, `None` when absent.
	pub dest: Option<BlobStat>,
}

impl BlobVerify {
	/// Compare every object of `dest` with `source`.
	pub fn new(source: BlobStore, dest: BlobStore) -> Self {
		Self {
			source,
			dest,
			filter: default(),
		}
	}

	/// Compare the stores, see [`BlobVerify`].
	pub async fn run(&self) -> Result<BlobVerifyReport> {
		let source = self.stats(&self.source).await?;
		let mut dest = self.stats(&self.dest).await?;
		let mut objects = source
			.into_iter()
			.map(|(path, stat)| BlobAgreement {
				dest: dest.remove(&path),
				source: Some(stat),
				path,
			})
			.collect::<Vec<_>>();
		objects.extend(dest.into_iter().map(|(path, stat)| BlobAgreement {
			path,
			source: None,
			dest: Some(stat),
		}));
		objects.sort_by(|left, right| left.path.cmp(&right.path));
		BlobVerifyReport {
			source: self.source.describe(),
			dest: self.dest.describe(),
			objects,
		}
		.xok()
	}

	/// The stats of `store` this verify covers, each with its digest.
	async fn stats(
		&self,
		store: &BlobStore,
	) -> Result<HashMap<FwdPath, BlobStat>> {
		let mut stats = HashMap::default();
		for (path, stat) in store.list_stats().await? {
			if !self.filter.is_empty() && !self.filter.passes(path.as_str()) {
				continue;
			}
			let stat = match stat.md5 {
				Some(_) => stat,
				None => BlobStat::of(&store.get(&path).await?),
			};
			stats.insert(path, stat);
		}
		stats.xok()
	}
}

impl BlobVerifyReport {
	/// Whether every object is on both sides with one size and digest.
	pub fn agrees(&self) -> bool {
		self.objects.iter().all(BlobAgreement::agrees)
	}
}

impl BlobAgreement {
	/// Whether both sides hold this path with one size and digest.
	pub fn agrees(&self) -> bool {
		matches!((&self.source, &self.dest), (Some(source), Some(dest)) if source.matches(dest))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A missing, a changed and an extra object each named, and the filter
	/// leaving out what it refuses.
	#[beet_core::test]
	async fn names_every_disagreement() {
		let source = BlobStore::new(InMemoryBlobStore::new());
		let dest = BlobStore::new(InMemoryBlobStore::new());
		for (store, path, body) in [
			(&source, "events/same.db", "a"),
			(&dest, "events/same.db", "a"),
			(&source, "events/changed.db", "a"),
			(&dest, "events/changed.db", "b"),
			(&source, "events/missing.db", "a"),
			(&dest, "events/extra.db", "a"),
			(&source, "other/ignored.db", "a"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), body)
				.await
				.unwrap();
		}
		let report = BlobVerify::new(source, dest)
			.with_filter(GlobFilter::default().with_include("events/*"))
			.run()
			.await
			.unwrap();
		report.agrees().xpect_false();
		report
			.objects
			.iter()
			.map(|object| (object.path.to_string(), object.agrees()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("events/changed.db".to_string(), false),
				("events/extra.db".to_string(), false),
				("events/missing.db".to_string(), false),
				("events/same.db".to_string(), true),
			]);
	}
}
