//! [`RepoCar`]: a public repo, or the part of one a commit changed, as the
//! CAR file every atproto host exports and relays verify.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use shrike::car;

/// A public repo read from its CAR archive, every block hashed, its tree the
/// canonical one of its records.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoCar {
	/// The commit the archive is rooted at, its signature unchecked: whose
	/// key signed it is the reader's to know ([`RepoCommit::verify`]).
	pub commit: RepoCommit,
	/// Every record, in path order.
	pub records: Vec<ArchiveRecord>,
}

impl RepoCar {
	/// The media type of an archive.
	pub const MEDIA_TYPE: &'static str = "application/vnd.ipld.car";

	/// The archive of `blocks` rooted at the commit `root`, whose block is
	/// among them.
	pub fn write(
		root: &Cid,
		blocks: impl IntoIterator<Item = (Cid, Bytes)>,
	) -> Result<Vec<u8>> {
		car::write_all(&[RepoTree::to_tree(root)?], &Self::car_blocks(blocks)?)?
			.xok()
	}

	/// `blocks` as they follow others in an archive begun by
	/// [`write`](Self::write).
	pub(super) fn write_more(
		blocks: impl IntoIterator<Item = (Cid, Bytes)>,
	) -> Result<Vec<u8>> {
		let header = car::write_all(&[], &[])?.len();
		car::write_all(&[], &Self::car_blocks(blocks)?)?
			.split_off(header)
			.xok()
	}

	fn car_blocks(
		blocks: impl IntoIterator<Item = (Cid, Bytes)>,
	) -> Result<Vec<car::Block>> {
		blocks
			.into_iter()
			.map(|(cid, data)| {
				car::Block {
					cid: RepoTree::to_tree(&cid)?,
					data: data.into(),
				}
				.xok()
			})
			.collect()
	}

	/// The root and the blocks of an archive, each block hashed.
	pub fn read_blocks(bytes: &[u8]) -> Result<(Cid, HashMap<Cid, Bytes>)> {
		let (roots, blocks) = car::read_all(bytes)?;
		let [root] = roots.as_slice() else {
			bevybail!("a repo's archive has one root, given {}", roots.len());
		};
		let blocks = blocks
			.into_iter()
			.map(|block| {
				let cid = RepoTree::of_tree(&block.cid);
				if Cid::new(cid.codec(), &block.data) != cid {
					bevybail!("the block at {cid} does not hash to its cid");
				}
				(cid, Bytes::from(block.data)).xok()
			})
			.collect::<Result<HashMap<_, _>>>()?;
		(RepoTree::of_tree(root), blocks).xok()
	}

	/// Read a whole repo's archive.
	///
	/// ## Errors
	/// Errors when it holds less than the whole repo, or a tree that is not
	/// the canonical one of its records.
	pub fn read(bytes: &[u8]) -> Result<Self> {
		let (root, blocks) = Self::read_blocks(bytes)?;
		let Some(commit) = blocks.get(&root) else {
			bevybail!("the archive lacks the commit it is rooted at, {root}");
		};
		let commit = RepoCommit::parse(commit)?;
		let (entries, _) = RepoTree::read_whole(&commit.data, &blocks)?;
		let records = entries
			.into_iter()
			.map(|(path, cid)| {
				let Some((collection, rkey)) = path.split_once('/') else {
					bevybail!("`{path}` is no record's path");
				};
				let Some(block) = blocks.get(&cid) else {
					bevybail!("the archive lacks the record at `{path}`");
				};
				let record = ArchiveRecord::new(
					Nsid::parse(collection)?,
					Rkey::parse(rkey)?,
					MediaType::DagCbor.deserialize::<AtprotoValue>(block)?,
				);
				if record.cid != cid {
					bevybail!(
						"the record at `{path}` is not canonical DAG-CBOR, so \
						 it cannot be written back as {cid}"
					);
				}
				record.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		Self { commit, records }.xok()
	}
}
