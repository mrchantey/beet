//! [`RepoExport`]: a public repo's archive, written as it is read.
use crate::prelude::*;
use beet_core::exports::futures_lite::StreamExt;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use bytes::Bytes;

/// An account's public repo as it is read out for another host: its commit and
/// its tree first, held whole, then its records a page at a time, so however
/// much they come to only their cids are held.
///
/// The records are those the commit names. A write landing meanwhile stops it
/// only where it takes a record not yet read, which the reader sees as an
/// archive broken off.
pub(super) struct RepoExport {
	pds: HostedPds,
	root: Cid,
	/// What is read and not yet written, the commit and its tree to begin
	/// with.
	blocks: Vec<(Cid, Bytes)>,
	/// The records still to be read.
	awaited: HashSet<Cid>,
	/// Where the next page of them begins, `None` before anything is written.
	scan: Option<Scan>,
}

/// The repo it names took a record's place before it was read.
#[derive(Debug, thiserror::Error)]
#[error("{0} was written as it was read, ask again")]
struct RepoOvertaken(String);

impl RepoExport {
	/// About how many bytes of records a page is read for.
	const PAGE: usize = 1_000_000;
	/// The most records in a page, however short those before it were, since
	/// each may be of [`Pds::MAX_RECORD_SIZE`], and how many the first asks for.
	const MAX_ROWS: usize = 24;
	const FIRST_ROWS: usize = 8;
	/// How much is read before any of it is sent: a write overtaking a repo of
	/// no more than this is never seen, the reading begun again.
	const HELD: usize = 4_000_000;
	/// How often it is begun again.
	const MAX_READS: usize = 16;

	/// The archive of `pds`'s public repo, sent as it is read past its first
	/// [`HELD`](Self::HELD) bytes.
	///
	/// ## Errors
	/// Errors where the account has no public repo.
	pub async fn body(pds: &HostedPds) -> Result<Body> {
		let mut tries = 0;
		loop {
			tries += 1;
			let mut export = Self::begin(pds).await?;
			match export.first().await {
				Ok((held, true)) => return Body::from(held).xok(),
				Ok((held, false)) => {
					return Body::stream(
						stream::once(Ok(Bytes::from(held)))
							.chain(export.into_stream()),
					)
					.xok();
				}
				Err(err)
					if tries < Self::MAX_READS
						&& err.downcast_ref::<RepoOvertaken>().is_some() => {}
				Err(err) => return Err(err),
			}
		}
	}

	async fn begin(pds: &HostedPds) -> Result<Self> {
		let (root, blocks) = pds.tree_blocks().await?;
		let Some(((_, commit), tree)) =
			blocks.split_first().filter(|((cid, _), _)| *cid == root)
		else {
			bevybail!("{} lacks the commit it is at, {root}", pds.describe());
		};
		let data = RepoCommit::parse(commit)?.data;
		let awaited = RepoTree::entries(&data, tree.iter().cloned())?
			.into_iter()
			.map(|(_, cid)| cid)
			.collect();
		Self {
			pds: pds.clone(),
			root,
			blocks,
			awaited,
			scan: None,
		}
		.xok()
	}

	/// The archive's beginning, and whether it is all of it.
	async fn first(&mut self) -> Result<(Vec<u8>, bool)> {
		let mut held = Vec::new();
		while held.len() < Self::HELD {
			match self.next().await? {
				Some(part) => held.extend(part),
				None => return Ok((held, true)),
			}
		}
		Ok((held, false))
	}

	fn into_stream(self) -> impl MaybeSendStream {
		stream::unfold(Some(self), async |export| {
			let mut export = export?;
			match export.next().await.transpose()? {
				Ok(part) => Some((Ok(part.into()), Some(export))),
				Err(err) => Some((Err(err), None)),
			}
		})
	}

	/// The next part of the archive, `None` after the last.
	async fn next(&mut self) -> Result<Option<Vec<u8>>> {
		let Some(scan) = self.scan.as_mut() else {
			self.scan = Some(
				HostedPds::beneath(HostedRepo::PUBLIC).limit(Self::FIRST_ROWS),
			);
			let blocks = core::mem::take(&mut self.blocks);
			return RepoCar::write(&self.root, blocks)?.xmap(Some).xok();
		};
		while !self.awaited.is_empty() {
			let page = self
				.pds
				.rows()
				.table::<HostedRecord>()
				.scan(scan.clone())
				.await?;
			let count = page.rows.len();
			let mut blocks = Vec::new();
			let mut size = 0;
			for row in page.rows {
				let block =
					Bytes::from(MediaType::DagCbor.serialize(&row.value)?);
				size += block.len();
				let cid = Cid::new(Cid::DAG_CBOR, &block);
				if self.awaited.remove(&cid) {
					blocks.push((cid, block));
				}
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None if self.awaited.is_empty() => {}
				None => {
					return Err(RepoOvertaken(self.pds.describe()).into());
				}
			}
			scan.limit = (count * Self::PAGE / size.max(1))
				.clamp(1, Self::MAX_ROWS)
				.xmap(Some);
			if !blocks.is_empty() {
				return RepoCar::write_more(blocks)?.xmap(Some).xok();
			}
		}
		Ok(None)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// An account keeping `count` records of about `length` bytes.
	async fn account(count: usize, length: usize) -> HostedPds {
		let hosted = HostedPds::temp()
			.await
			.unwrap()
			.with_limits(PdsLimits::NONE);
		let pds = Pds::new(hosted.clone());
		let keys = (0..count).collect::<Vec<_>>();
		for keys in keys.chunks(50) {
			pds.apply_writes(
				keys.iter()
					.map(|key| RecordWrite::Create {
						collection: nsid!("com.example.note"),
						record: note(*key, length),
					})
					.collect(),
			)
			.await
			.unwrap();
		}
		hosted
	}

	fn note(key: usize, length: usize) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(
			Rkey::parse(&format!("k{key:04}")).unwrap(),
			value!({ "key": key, "text": ("a".repeat(length)) })
				.try_into()
				.unwrap(),
		)
	}

	/// One longer than is held is sent in parts, which read as the archive.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn sends_a_long_one_as_it_is_read() {
		let hosted = account(300, 18_000).await;
		let mut body = RepoExport::body(&hosted).await.unwrap();
		let mut archive = Vec::new();
		let mut parts = 0;
		while let Some(part) = body.next().await.unwrap() {
			(part.len() < RepoExport::HELD + 2 * RepoExport::PAGE).xpect_true();
			archive.extend(part);
			parts += 1;
		}
		(parts > 1).xpect_true();
		let read = RepoCar::read(&archive).unwrap();
		read.records.len().xpect_eq(300);
		read.commit
			.verify(&AccountKey::P256(hosted.key().public_key()))
			.unwrap();
	}

	/// A write to a record already sent, or to none of those the commit names,
	/// changes nothing of what is being read. One to a record not yet read
	/// breaks it off.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_write_meanwhile() {
		let hosted = account(300, 18_000).await;
		let pds = Pds::new(hosted.clone());
		let collection = nsid!("com.example.note");
		let mut body = RepoExport::body(&hosted).await.unwrap();
		let mut archive = body.next().await.unwrap().unwrap().to_vec();
		pds.put_record(&collection, note(0, 5)).await.unwrap();
		pds.put_record(&collection, note(900, 5)).await.unwrap();
		while let Some(part) = body.next().await.unwrap() {
			archive.extend(part);
		}
		let read = RepoCar::read(&archive).unwrap();
		read.records.len().xpect_eq(300);

		let mut body = RepoExport::body(&hosted).await.unwrap();
		body.next().await.unwrap();
		pds.put_record(&collection, note(299, 5)).await.unwrap();
		body.into_bytes()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("ask again");
	}
}
