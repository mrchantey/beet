//! [`DocSeed`]: the documents a folder is authored with, copied into the store
//! backing it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Gives a folder with a store of its own the documents its package authors
/// beneath the folder's path, ie a conversation written as Markdown, the first
/// time the store is opened and never again: they are the store's from then,
/// written and removed as any other, and what the author changes since reaches
/// only a store not yet opened.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let package = DocStore::new(TableDocStore::temp());
/// let hello = fwd_path!("threads/lobby/hello.md");
/// package.create(&hello, DocumentRecord::default()).await?;
/// let threads = DocStore::new(TableDocStore::temp());
/// let seed = DocSeed::new(package, fwd_path!("threads"), threads.clone());
/// seed.run().await?.xpect_eq(Some(1));
/// threads.remove(&fwd_path!("lobby/hello.md")).await?;
/// seed.run().await?.xpect_none();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct DocSeed {
	package: DocStore,
	folder: FwdPath,
	documents: DocStore,
}

impl DocSeed {
	/// How many documents are copied at once.
	const IN_FLIGHT: usize = 16;

	/// The seed of `documents`, the store backing `folder` rooted there, from
	/// what `package` holds beneath it.
	pub fn new(
		package: DocStore,
		folder: FwdPath,
		documents: DocStore,
	) -> Self {
		Self {
			package,
			folder,
			documents,
		}
	}

	/// Copy each document, answering how many, `None` where the store was
	/// seeded before or takes no seed. One cut short is finished by the next,
	/// what is there already left as it is.
	pub async fn run(&self) -> Result<Option<usize>> {
		let provider = self.documents.root();
		if !provider.wants_seed().await? {
			return Ok(None);
		}
		let authored = self
			.package
			.list_all::<()>(DocScan::beneath(self.folder.clone()))
			.await?;
		let copied = async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			authored.iter().map(|document| self.copy(document.path())),
		)
		.await?;
		provider.set_seeded(Self::mark(&authored)).await?;
		copied
			.into_iter()
			.filter(|copied| *copied)
			.count()
			.xsome()
			.xok()
	}

	/// The mark of having copied `authored`, named by every path and version.
	fn mark(authored: &[LoadedDocument]) -> SeededMark {
		let listed = authored
			.iter()
			.map(|document| format!("{} {}\n", document.path(), document.cid()))
			.collect::<String>();
		SeededMark {
			seed: Cid::raw(listed.as_bytes()).as_str().into(),
		}
	}

	/// Copy the document at `path` of the package, answering whether it was
	/// there to copy and not yet here.
	async fn copy(&self, path: &FwdPath) -> Result<bool> {
		let Some(record) = self.package.get_whole(path).await? else {
			return false.xok();
		};
		// by its path in the package, which is what is asked of it
		let tree = self
			.package
			.clone()
			.with_folder(self.folder.clone(), self.documents.clone());
		match tree.create(path, record).await {
			Ok(_) => true.xok(),
			Err(err) if TableError::is_conflict(&err) => false.xok(),
			Err(err) => Err(err),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;
	use beet_core::prelude::*;

	const LONG: usize = 40_000;

	async fn package() -> DocStore {
		let package = DocStore::new(TableDocStore::temp());
		for (path, text) in [
			(fwd_path!("index.md"), "not beneath it".to_string()),
			(fwd_path!("threads/lobby/index.md"), "the lobby".into()),
			(fwd_path!("threads/lobby/posts/1.md"), "word ".repeat(LONG)),
			(fwd_path!("threads/attic/index.md"), "the attic".into()),
		] {
			package.create(&path, words(text)).await.unwrap();
		}
		package
	}

	/// Every document comes whole, a large one spilling again in the store's
	/// own blobs, and none that was removed comes back.
	#[beet_core::test]
	async fn seeds_a_folder_once() {
		let tables = TableDocStore::temp().with_partition(DocPartition::Child);
		let threads = DocStore::new(tables.clone());
		let seed = DocSeed::new(
			package().await,
			fwd_path!("threads"),
			threads.clone(),
		);
		seed.run().await.unwrap().xpect_eq(Some(3));
		let post = fwd_path!("lobby/posts/1.md");
		let read = threads.get::<Words>(&post).await.unwrap().unwrap();
		read.value().0.len().xpect_eq(5 * LONG);
		let attic = fwd_path!("attic/index.md");
		threads.remove(&attic).await.unwrap();

		// opened again, by a handle of its own
		let threads = DocStore::new(tables);
		DocSeed::new(package().await, fwd_path!("threads"), threads.clone())
			.run()
			.await
			.unwrap()
			.xpect_none();
		threads.get::<()>(&attic).await.unwrap().xpect_none();
	}

	/// One cut short goes on, and what was written since stands.
	#[beet_core::test]
	async fn a_seed_cut_short_goes_on() {
		let faulty = FaultyTableStore::new(InMemoryTableStore::new());
		let threads = DocStore::new(TableDocStore::new(
			TableStore::new(faulty.clone()),
			DocBlobs::Store(BlobStore::temp()),
		));
		let index = fwd_path!("lobby/index.md");
		threads.create(&index, words("written here")).await.unwrap();
		let seed = DocSeed::new(
			package().await,
			fwd_path!("threads"),
			threads.clone(),
		);
		let writing = |fault: Option<TableFault>| {
			for op in [TableOp::Put, TableOp::Apply] {
				faulty.set_fault(op, fault);
			}
		};
		writing(Some(TableFault::Unavailable));
		seed.run().await.unwrap_err();
		writing(None);
		seed.run().await.unwrap().xpect_eq(Some(2));
		threads
			.get::<Words>(&index)
			.await
			.unwrap()
			.unwrap()
			.value()
			.0
			.as_str()
			.xpect_eq("written here");
	}
}
