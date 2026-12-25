//! [`RepoDuties`]: what a PDS checks of a write and keeps of it, the same
//! wherever the repo is laid out.
use crate::prelude::*;
use beet_core::prelude::*;

/// The duties a PDS performs on a write, shared by every provider that is one
/// rather than reaching one: [`EmulatorPds`] over a bucket and `HostedPds`
/// over a partition refuse and keep the same things.
pub(crate) struct RepoDuties;

/// A change one write made at a path, what a commit folds in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RepoChange {
	pub collection: Nsid,
	pub rkey: Rkey,
	/// The version before, `None` for a create.
	pub prev: Option<Cid>,
	/// The version now, `None` for a delete.
	pub cid: Option<Cid>,
}

impl RepoDuties {
	/// Refuse a record too large for a repo, answering the blobs it newly
	/// references, which the caller looks for: a blob the `previous` version
	/// references is held, since a referenced blob is never released, so a
	/// record rewritten over a package's files costs nothing per file.
	pub fn check_record(
		uri: &AtUri,
		record: &AtprotoValue,
		previous: Option<&AtprotoValue>,
	) -> Result<HashSet<Cid>> {
		let size = MediaType::DagCbor.serialize(record)?.len();
		if size > Pds::MAX_RECORD_SIZE {
			bevybail!(
				"{uri} encodes to {size} bytes, over the {} a repo stores",
				Pds::MAX_RECORD_SIZE
			);
		}
		let known = previous.map(Self::blob_cids).unwrap_or_default();
		Self::blob_cids(record)
			.into_iter()
			.filter(|cid| !known.contains(cid))
			.collect::<HashSet<_>>()
			.xok()
	}

	/// The refusal of a record naming a blob the repo does not hold.
	pub fn missing_blob(uri: &AtUri, blob: &Cid) -> BevyError {
		RecordBlobMissing {
			uri: uri.clone(),
			blob: blob.clone(),
		}
		.into()
	}

	/// The refusal of a verb on a space there is none of.
	pub fn space_not_found(space: &SpaceRef) -> BevyError {
		PdsRefusal::new("SpaceNotFound", format!("`{space}` does not exist"))
			.into()
	}

	/// The refusal of a write to the account's own space before it is
	/// created or after it is deleted.
	pub fn space_not_created(space: &SpaceRef) -> BevyError {
		PdsRefusal::new(
			"SpaceNotFound",
			format!(
				"`{space}` does not exist, so its authority cannot write \
				 there: create it first (`Pds::create_space`)"
			),
		)
		.into()
	}

	/// The refusal of a write by an author the space's policy does not let.
	pub fn not_a_writer(space: &SpaceRef, author: &Did) -> BevyError {
		PdsRefusal::forbidden(
			"NotAuthorized",
			format!(
				"`{author}` is no writing member of `{space}`, so the space \
				 takes no write of theirs: its authority lists members \
				 (`Pds::put_members`), or in a group grants a role its writes"
			),
		)
		.into()
	}

	/// The refusal of a hand's write to the policy a space publishes.
	pub fn written_by_host() -> BevyError {
		PdsRefusal::forbidden(
			"NotAuthorized",
			format!(
				"`{}` is written by its host as the space's policy changes \
				 (`Pds::update_space`), never by hand",
				SpacePolicyRecord::COLLECTION
			),
		)
		.into()
	}

	/// The refusal of a member list on a space whose policy keeps none.
	pub fn not_a_memberspace(space: &SpaceRef) -> BevyError {
		PdsRefusal::new(
			"PolicyMismatch",
			format!(
				"`{space}` is no memberspace, so it lists no members: migrate \
				 it first (`SpacePolicy::member`)"
			),
		)
		.into()
	}

	/// Fold `changes` into a space repo's commit at one new revision,
	/// answering it with the ops it logs; `None` when nothing changed, which
	/// moves nothing.
	pub fn fold(
		state: Option<(Tid, LtHash)>,
		changes: Vec<RepoChange>,
	) -> Option<(Tid, LtHash, Vec<RepoOp>)> {
		let (rev, mut hash) = match state {
			Some((rev, hash)) => (Tid::after(rev), hash),
			None => (Tid::now(), LtHash::default()),
		};
		let ops = changes
			.into_iter()
			.filter(|change| change.prev != change.cid)
			.map(|change| RepoOp {
				rev,
				collection: change.collection,
				rkey: change.rkey,
				cid: change.cid,
				prev: change.prev,
				value: None,
			})
			.collect::<Vec<_>>();
		if ops.is_empty() {
			return None;
		}
		for op in &ops {
			op.apply_to(&mut hash);
		}
		Some((rev, hash, ops))
	}

	/// Refuse a space repo whose records do not digest to its commit, as a
	/// reader of its archive would.
	pub fn check_archive(
		describe: impl core::fmt::Display,
		commit: &SpaceCommit,
		records: &[ArchiveRecord],
	) -> Result {
		let mut hash = LtHash::default();
		for record in records {
			hash.add(&LtHash::element(
				&record.collection,
				&record.rkey,
				&record.cid,
			));
		}
		if hash.digest() != commit.data {
			bevybail!(
				"{describe}'s records do not digest to its commit at {}: the \
				 repo was edited beneath its host",
				commit.rev
			);
		}
		OK
	}

	/// The cid of every blob `value` references.
	pub fn blob_cids(value: &AtprotoValue) -> HashSet<Cid> {
		value.blob_refs().into_iter().map(|blob| blob.cid).collect()
	}
}
