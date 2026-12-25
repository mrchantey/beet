//! [`RepoEvent`]: what a host tells the network of an account.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// One message of `com.atproto.sync.subscribeRepos` before its host numbers
/// it: a repo's commit, or a change to the account itself. Kept in the
/// account's partition by the write that caused it, so none is ever owed and
/// forgotten.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoEvent {
	/// The message's type within the lexicon, ie `#commit`.
	pub kind: SmolStr,
	/// Its body, without the `seq` and `time` its host gives it.
	pub body: AtprotoValue,
}

/// A commit as an event carries it.
pub struct CommitEvent<'a> {
	/// The commit.
	pub commit: &'a RepoCommit,
	/// The commit before it, `None` for a repo's first.
	pub previous: Option<(Tid, Cid)>,
	/// Every record changed.
	pub changes: &'a [(String, Option<Cid>, Option<Cid>)],
	/// The commit, the tree's proof of each change and each record written.
	pub blocks: Vec<(Cid, Bytes)>,
}

impl RepoEvent {
	/// A repo's commit.
	pub const COMMIT: &'static str = "#commit";
	/// A repo's state with no account of how it came to it, ie an import.
	pub const SYNC: &'static str = "#sync";
	/// The account's did document or handle may have changed.
	pub const IDENTITY: &'static str = "#identity";
	/// The account's status at this host changed.
	pub const ACCOUNT: &'static str = "#account";
	/// The most bytes of blocks one commit's event carries.
	pub const MAX_BLOCKS: usize = 2_000_000;

	/// The event of a commit.
	///
	/// ## Errors
	/// Errors when it is past [`MAX_BLOCKS`](Self::MAX_BLOCKS), which no
	/// reader of the network takes.
	pub fn commit(event: CommitEvent) -> Result<Self> {
		let (cid, _) = event.commit.block()?;
		let blocks = RepoCar::write(&cid, event.blocks)?;
		if blocks.len() > Self::MAX_BLOCKS {
			bevybail!(
				"one commit carries at most {} bytes to the network and this \
				 is {}: write it in smaller batches",
				Self::MAX_BLOCKS,
				blocks.len()
			);
		}
		let link = |cid: &Cid| value!({ "$link": (cid.as_str()) });
		let ops = event
			.changes
			.iter()
			.map(|(path, prev, cid)| {
				let mut op = value!({
					"action": (match (prev, cid) {
						(None, _) => "create",
						(Some(_), Some(_)) => "update",
						(Some(_), None) => "delete",
					}),
					"path": (path.as_str()),
					"cid": (cid.as_ref().map(link).unwrap_or(Value::Null)),
				});
				if let (Value::Map(op), Some(prev)) = (&mut op, prev) {
					op.insert("prev", link(prev));
				}
				op
			})
			.collect::<Vec<_>>();
		let mut body = value!({
			"repo": (event.commit.did.as_str()),
			"commit": (link(&cid)),
			"rev": (event.commit.rev.to_string()),
			"since": (event
				.previous
				.as_ref()
				.map(|(rev, _)| Value::from(rev.to_string()))
				.unwrap_or(Value::Null)),
			"blocks": (Value::Bytes(blocks)),
			"ops": (Value::List(ops)),
			// each required by the lexicon and none meaning anything now
			"blobs": [],
			"rebase": false,
			"tooBig": false,
		});
		if let (Value::Map(body), Some((_, data))) = (&mut body, event.previous)
		{
			body.insert("prevData", link(&data));
		}
		Self::new(Self::COMMIT, body)
	}

	/// The event of a repo whose state is `commit`, however it came to it.
	pub fn sync(commit: &RepoCommit) -> Result<Self> {
		let (cid, block) = commit.block()?;
		Self::new(
			Self::SYNC,
			value!({
				"did": (commit.did.as_str()),
				"rev": (commit.rev.to_string()),
				"blocks": (Value::Bytes(RepoCar::write(
					&cid,
					[(cid.clone(), Bytes::from(block))],
				)?)),
			}),
		)
	}

	/// The event of a did document or handle that may have changed.
	pub fn identity(did: &Did, handle: Option<&str>) -> Result<Self> {
		let mut body = value!({ "did": (did.as_str()) });
		if let (Value::Map(body), Some(handle)) = (&mut body, handle) {
			body.insert("handle", Value::from(handle));
		}
		Self::new(Self::IDENTITY, body)
	}

	/// The event of an account's status at this host.
	pub fn account(did: &Did, status: AccountStatus) -> Result<Self> {
		let mut body = value!({
			"did": (did.as_str()),
			"active": (status.is_active()),
		});
		if let (Value::Map(body), Some(reason)) = (&mut body, status.reason()) {
			body.insert("status", Value::from(reason));
		}
		Self::new(Self::ACCOUNT, body)
	}

	fn new(kind: &'static str, body: Value) -> Result<Self> {
		Self {
			kind: kind.into(),
			body: AtprotoValue::try_from(body)?,
		}
		.xok()
	}

	/// The account it is of.
	pub fn did(&self) -> Result<Did> {
		let body = self.body.clone().decode();
		match self.kind.as_str() {
			Self::COMMIT => body["repo"].as_str(),
			_ => body["did"].as_str(),
		}?
		.xmap(Did::parse)
	}

	/// The websocket message it is once its host numbers it `seq`: a DAG-CBOR
	/// header naming its kind, then its body.
	pub fn frame(&self, seq: u64, time: Timestamp) -> Result<Vec<u8>> {
		let mut frame = Self::header(value!({
			"op": 1,
			"t": (self.kind.as_str()),
		}))?;
		let mut body = self.body.clone().into_wire();
		if let Value::Map(body) = &mut body {
			body.insert("seq", Value::from(seq));
			body.insert("time", Value::from(time.format_iso8601()));
		}
		frame.extend(
			MediaType::DagCbor.serialize(&AtprotoValue::from_wire(body)?)?,
		);
		frame.xok()
	}

	/// The message telling a reader something of its subscription.
	pub fn info_frame(name: &str, message: &str) -> Result<Vec<u8>> {
		let mut frame = Self::header(value!({ "op": 1, "t": "#info" }))?;
		frame.extend(MediaType::DagCbor.serialize(&AtprotoValue::try_from(
			value!({ "name": name, "message": message }),
		)?)?);
		frame.xok()
	}

	/// The message ending a subscription a reader cannot be served.
	pub fn error_frame(error: &str, message: &str) -> Result<Vec<u8>> {
		let mut frame = Self::header(value!({ "op": (-1) }))?;
		frame.extend(MediaType::DagCbor.serialize(&AtprotoValue::try_from(
			value!({ "error": error, "message": message }),
		)?)?);
		frame.xok()
	}

	fn header(value: Value) -> Result<Vec<u8>> {
		MediaType::DagCbor.serialize(&AtprotoValue::try_from(value)?)
	}
}
