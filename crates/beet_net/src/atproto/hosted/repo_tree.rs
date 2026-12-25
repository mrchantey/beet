//! [`RepoTree`]: the merkle search tree a public repo's commit signs.
use alloc::borrow::Cow;
use beet_core::prelude::*;
use bytes::Bytes;
use shrike::cbor::Cid as TreeCid;
use shrike::mst::BlockSource;
use shrike::mst::DetachedTree;
use shrike::mst::MstError;

/// The tree of a public repo, every record's cid keyed `<collection>/<rkey>`,
/// loaded a block at a time from wherever its blocks are kept. A write reads
/// the few blocks on the paths it changes, however large the repo.
pub struct RepoTree {
	tree: DetachedTree,
	/// Every block read or made so far.
	held: HeldBlocks,
}

/// The blocks of a tree at hand.
#[derive(Default)]
struct HeldBlocks(HashMap<TreeCid, Bytes>);

impl BlockSource for HeldBlocks {
	fn read_block(
		&self,
		cid: &TreeCid,
	) -> Result<Option<Cow<'_, [u8]>>, MstError> {
		Ok(self.0.get(cid).map(|block| Cow::Borrowed(block.as_ref())))
	}
}

/// What writing a tree leaves its store to do, and a reader to verify by.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeWrite {
	/// The new root.
	pub root: Cid,
	/// The blocks to store.
	pub blocks: Vec<(Cid, Bytes)>,
	/// The blocks the tree no longer holds.
	pub retired: Vec<Cid>,
	/// The blocks proving each path changed, without the rest of the tree.
	pub proof: Vec<(Cid, Bytes)>,
}

impl RepoTree {
	/// The most rounds of reads a tree this deep could need: a tree holds
	/// four times the records for each level.
	const MAX_ROUNDS: usize = 128;

	/// The tree rooted at `root`, an empty one for `None`.
	pub fn new(root: Option<&Cid>) -> Result<Self> {
		Self {
			tree: match root {
				Some(root) => DetachedTree::load(Self::to_tree(root)?),
				None => DetachedTree::new(),
			},
			held: default(),
		}
		.xok()
	}

	/// The key a record is held at.
	pub fn path(collection: &Nsid, rkey: &Rkey) -> String {
		format!("{collection}/{rkey}")
	}

	/// Read every block that setting `puts` and removing `removes` touches,
	/// a level of the tree a round.
	async fn load<Fut>(
		&mut self,
		puts: &[&str],
		removes: &[&str],
		read: impl Fn(Vec<Cid>) -> Fut,
	) -> Result
	where
		Fut: Future<Output = Result<Vec<Bytes>>>,
	{
		for _ in 0..Self::MAX_ROUNDS {
			let mut lacks =
				self.tree.missing_blocks(&self.held, puts.iter().copied())?;
			lacks.extend(self.tree.missing_blocks_for_remove(
				&self.held,
				removes.iter().copied(),
			)?);
			lacks.sort_unstable();
			lacks.dedup();
			if lacks.is_empty() {
				return OK;
			}
			let blocks =
				read(lacks.iter().map(Self::of_tree).collect()).await?;
			self.hold(lacks, blocks)?;
		}
		bevybail!(
			"the tree still lacks blocks after {} rounds",
			Self::MAX_ROUNDS
		)
	}

	/// The blocks proving what is at `path`, or that nothing is.
	pub async fn prove<Fut>(
		mut self,
		path: &str,
		read: impl Fn(Vec<Cid>) -> Fut,
	) -> Result<Vec<(Cid, Bytes)>>
	where
		Fut: Future<Output = Result<Vec<Bytes>>>,
	{
		self.load(&[path], &[], read).await?;
		self.proof([path])
	}

	fn proof<'a>(
		&mut self,
		paths: impl IntoIterator<Item = &'a str>,
	) -> Result<Vec<(Cid, Bytes)>> {
		self.tree
			.covering_proof(&self.held, paths)?
			.into_iter()
			.map(|cid| match self.held.0.get(&cid) {
				Some(block) => (Self::of_tree(&cid), block.clone()).xok(),
				None => bevybail!("the proof names a block never read: {cid}"),
			})
			.collect()
	}

	/// Set each path to its cid, or remove it for `None`, reading the blocks
	/// it lacks through `read`, called once a round with all of them.
	pub async fn write<Fut>(
		mut self,
		changes: &[(String, Option<Cid>)],
		read: impl Fn(Vec<Cid>) -> Fut,
	) -> Result<TreeWrite>
	where
		Fut: Future<Output = Result<Vec<Bytes>>>,
	{
		let paths = || changes.iter().map(|(path, _)| path.as_str());
		let split = |put: bool| {
			changes
				.iter()
				.filter(|(_, cid)| cid.is_some() == put)
				.map(|(path, _)| path.as_str())
				.collect::<Vec<_>>()
		};
		self.load(&split(true), &split(false), read).await?;

		for (path, cid) in changes {
			match cid {
				Some(cid) => {
					self.tree.insert(
						&self.held,
						path.clone(),
						Self::to_tree(cid)?,
					)?;
				}
				None => {
					self.tree.remove(&self.held, path)?;
				}
			}
		}
		let flushed = self.tree.flush()?;
		self.held.0.extend(
			flushed
				.new_blocks
				.iter()
				.map(|(cid, block)| (*cid, Bytes::copy_from_slice(block))),
		);
		let proof = self.proof(paths())?;
		TreeWrite {
			root: Self::of_tree(&flushed.root),
			blocks: flushed
				.new_blocks
				.into_iter()
				.map(|(cid, block)| (Self::of_tree(&cid), block.into()))
				.collect(),
			retired: flushed.retired.iter().map(Self::of_tree).collect(),
			proof,
		}
		.xok()
	}

	/// Every path and its cid in the tree rooted at `root`, in path order, its
	/// own blocks among `blocks`.
	pub fn entries(
		root: &Cid,
		blocks: impl IntoIterator<Item = (Cid, Bytes)>,
	) -> Result<Vec<(String, Cid)>> {
		let held = blocks
			.into_iter()
			.map(|(cid, block)| (Self::to_tree(&cid)?, block).xok())
			.collect::<Result<HashMap<_, _>>>()?
			.xmap(HeldBlocks);
		DetachedTree::load(Self::to_tree(root)?)
			.entries(&held)?
			.into_iter()
			.map(|(path, cid)| (path, Self::of_tree(&cid)))
			.collect::<Vec<_>>()
			.xok()
	}

	/// Every path and its cid in the tree rooted at `root`, in path order,
	/// and the cids of the tree's own blocks, all of it in `blocks`.
	///
	/// ## Errors
	/// Errors when a block is missing or the tree is not the canonical one of
	/// its paths, so two hosts never disagree on a root.
	pub fn read_whole(
		root: &Cid,
		blocks: &HashMap<Cid, Bytes>,
	) -> Result<(Vec<(String, Cid)>, HashSet<Cid>)> {
		let held = blocks
			.iter()
			.map(|(cid, block)| (Self::to_tree(cid)?, block.clone()).xok())
			.collect::<Result<HashMap<_, _>>>()?
			.xmap(HeldBlocks);
		let entries =
			DetachedTree::load(Self::to_tree(root)?).entries(&held)?;
		// the same paths built from nothing, which only the canonical tree
		// answers the root of
		let mut rebuilt = DetachedTree::new();
		for (path, cid) in &entries {
			rebuilt.insert(&held, path.clone(), *cid)?;
		}
		let rebuilt = rebuilt.flush()?;
		if Self::of_tree(&rebuilt.root) != *root {
			bevybail!(
				"the tree at {root} is not the canonical one of its records, \
				 which is at {}",
				Self::of_tree(&rebuilt.root)
			);
		}
		(
			entries
				.into_iter()
				.map(|(path, cid)| (path, Self::of_tree(&cid)))
				.collect(),
			rebuilt
				.new_blocks
				.iter()
				.map(|(cid, _)| Self::of_tree(cid))
				.collect(),
		)
			.xok()
	}

	/// The one block of a tree holding nothing.
	pub(super) fn empty_block() -> Result<Bytes> {
		DetachedTree::new()
			.flush()?
			.new_blocks
			.pop()
			.map(|(_, block)| block.into())
			.ok_or_else(|| bevyhow!("an empty tree is one block"))
	}

	/// Keep `blocks`, the answer to a read of `cids`, refusing one that is
	/// not what its cid names.
	fn hold(&mut self, cids: Vec<TreeCid>, blocks: Vec<Bytes>) -> Result {
		if cids.len() != blocks.len() {
			bevybail!(
				"asked for {} blocks of a tree and read {}",
				cids.len(),
				blocks.len()
			);
		}
		for (cid, block) in cids.into_iter().zip(blocks) {
			if TreeCid::compute(cid.codec(), &block) != cid {
				bevybail!("the block at {cid} does not hash to its cid");
			}
			self.held.0.insert(cid, block);
		}
		OK
	}

	/// `cid` as the tree's own type.
	pub(super) fn to_tree(cid: &Cid) -> Result<TreeCid> {
		TreeCid::from_bytes(&cid.to_binary()?)?.xok()
	}

	/// The cid of the tree's own type.
	pub(super) fn of_tree(cid: &TreeCid) -> Cid {
		Cid::from_binary(&cid.to_bytes())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bytes::Bytes;
	use core::cell::RefCell;

	/// A tree's blocks, each write landed.
	#[derive(Default)]
	struct Blocks {
		held: HashMap<Cid, Bytes>,
		root: Option<Cid>,
		/// The blocks read by the last write.
		read: RefCell<usize>,
	}

	impl Blocks {
		async fn write(
			&mut self,
			changes: &[(String, Option<Cid>)],
		) -> TreeWrite {
			*self.read.borrow_mut() = 0;
			let write = RepoTree::new(self.root.as_ref())
				.unwrap()
				.write(changes, |cids| {
					*self.read.borrow_mut() += cids.len();
					let blocks = cids
						.iter()
						.map(|cid| self.held[cid].clone())
						.collect::<Vec<_>>();
					async move { blocks.xok() }
				})
				.await
				.unwrap();
			for cid in &write.retired {
				self.held.remove(cid).unwrap();
			}
			self.held.extend(write.blocks.iter().cloned());
			self.root = Some(write.root.clone());
			write
		}
	}

	fn cid(index: usize) -> Cid {
		Cid::new(Cid::DAG_CBOR, index.to_string().as_bytes())
	}

	fn put(index: usize) -> (String, Option<Cid>) {
		(format!("com.example.note/k{index:05}"), Some(cid(index)))
	}

	#[beet_core::test]
	async fn the_tree_is_its_records_alone() {
		// written at once, or one at a time with some removed again
		let mut whole = Blocks::default();
		whole.write(&(0..200).map(put).collect::<Vec<_>>()).await;
		let mut grown = Blocks::default();
		for index in 0..220 {
			grown.write(&[put(index)]).await;
		}
		grown
			.write(
				&(200..220)
					.map(|index| (put(index).0, None))
					.collect::<Vec<_>>(),
			)
			.await;
		grown.root.xpect_eq(whole.root.clone());
		// and nothing is left over: the same blocks, no more
		grown.held.len().xpect_eq(whole.held.len());

		let root = whole.root.unwrap();
		let (entries, nodes) =
			RepoTree::read_whole(&root, &whole.held).unwrap();
		entries.len().xpect_eq(200);
		entries[7].1.clone().xpect_eq(cid(7));
		nodes.len().xpect_eq(whole.held.len());
		// a block missing is an error, never a shorter repo
		let mut torn = whole.held.clone();
		let missing = torn.keys().find(|cid| **cid != root).cloned().unwrap();
		torn.remove(&missing);
		RepoTree::read_whole(&root, &torn).unwrap_err();
	}

	#[beet_core::test]
	async fn a_write_reads_its_paths_alone() {
		let mut blocks = Blocks::default();
		blocks.write(&(0..5000).map(put).collect::<Vec<_>>()).await;
		let total = blocks.held.len();
		let write = blocks.write(&[put(2500), put(9999)]).await;
		(total > 1000).xpect_true();
		(blocks.read.into_inner() < 40).xpect_true();
		(write.proof.len() < 40).xpect_true();
	}

	#[beet_core::test]
	async fn refuses_an_altered_block() {
		let mut blocks = Blocks::default();
		blocks.write(&(0..50).map(put).collect::<Vec<_>>()).await;
		RepoTree::new(blocks.root.as_ref())
			.unwrap()
			.write(&[put(7)], |cids| async move {
				cids.iter()
					.map(|_| Bytes::from_static(b"altered"))
					.collect::<Vec<_>>()
					.xok()
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("does not hash");
	}
}
