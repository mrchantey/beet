//! A space repo's commit and the operations that move it.
use crate::prelude::*;
use base64::Engine;
use beet_core::prelude::*;

/// What a space repo is at one revision (`com.atproto.space.defs#commit`):
/// the author, the space, the revision and the digest of the repo's
/// [`LtHash`]. It carries no signature: the repo host authenticates it to
/// each syncer with a MAC ([`SpaceMac`]), and a syncer trusts a copy whose
/// set hash digests to `data`, never a list of operations it was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceCommit {
	/// The commit format's version, [`VERSION`](Self::VERSION).
	pub ver: u64,
	/// The author whose repo this is.
	pub repo: Did,
	/// The space the repo is within.
	pub space: SpaceRef,
	/// The revision, a TID that only moves forward.
	pub rev: Tid,
	/// The SHA-256 of the repo's set hash.
	pub data: [u8; 32],
}

impl SpaceCommit {
	/// The one commit version the protocol defines.
	pub const VERSION: u64 = 1;

	/// The commit of `repo` in `space` at `rev`, its digest `hash`'s.
	pub fn new(repo: Did, space: SpaceRef, rev: Tid, hash: &LtHash) -> Self {
		Self {
			ver: Self::VERSION,
			repo,
			space,
			rev,
			data: hash.digest(),
		}
	}

	/// The commit as the protocol carries it, `data` a byte string
	/// (`{"$bytes": ..}` on the json wire, a CBOR byte string in DRISL).
	pub fn to_value(&self) -> AtprotoValue { self.value_with(None) }

	/// The commit's fields beneath `$type`, the STAR repo profile's metadata.
	pub(crate) fn value_with(&self, r#type: Option<&str>) -> AtprotoValue {
		let mut value = value!({
			"ver": (self.ver),
			"repo": (self.repo.as_str()),
			"space": (self.space.to_string()),
			"rev": (self.rev.to_string()),
			"data": {
				"$bytes": (base64::engine::general_purpose::STANDARD_NO_PAD
					.encode(self.data))
			},
		});
		if let Some(r#type) = r#type {
			value
				.insert("$type", r#type)
				.unwrap_or_else(|_| unreachable!("a map takes a key"));
		}
		AtprotoValue::from_wire(value)
			.unwrap_or_else(|_| unreachable!("a commit is in the data model"))
	}

	/// The commit `value` holds, refusing a missing field, a version but
	/// [`VERSION`](Self::VERSION) or a digest that is not 32 bytes.
	pub fn from_value(value: &Value) -> Result<Self> {
		let field = |name: &str| -> Result<&str> {
			value[name].as_str().map_err(|_| {
				bevyhow!("a space commit's `{name}` must be a string")
			})
		};
		let ver = match &value["ver"] {
			Value::Uint(ver) => *ver,
			Value::Int(ver) if *ver >= 0 => *ver as u64,
			other => bevybail!("a space commit's `ver` is {other:?}"),
		};
		if ver != Self::VERSION {
			bevybail!("unsupported space commit version {ver}");
		}
		let data = Self::bytes(&value["data"])?;
		Self {
			ver,
			repo: Did::parse(field("repo")?)?,
			space: SpaceRef::parse(field("space")?)?,
			rev: Tid::parse(field("rev")?)?,
			data: data.as_slice().try_into().map_err(|_| {
				bevyhow!(
					"a space commit's `data` is 32 bytes, found {}",
					data.len()
				)
			})?,
		}
		.xok()
	}

	/// A byte string as either form carries it: decoded, or `{"$bytes": ..}`
	/// as the json wire writes it.
	pub(crate) fn bytes(value: &Value) -> Result<Vec<u8>> {
		match value {
			Value::Bytes(bytes) => bytes.clone(),
			Value::Map(_) => AtprotoValue::from_wire(value.clone())?
				.decode()
				.as_bytes()?
				.to_vec(),
			other => {
				bevybail!("expected a byte string, found {}", other.kind())
			}
		}
		.xok()
	}

	/// Refuse this commit unless it is of `repo` in `space`: a host
	/// answering another repo's commit, however well MAC'd, answers nothing
	/// asked of it.
	pub fn check(&self, repo: &Did, space: &SpaceRef) -> Result {
		if &self.repo != repo {
			bevybail!(
				"the commit is of {}, not the repo {repo} asked for",
				self.repo
			);
		}
		if &self.space != space {
			bevybail!(
				"the commit is in `{}`, not the space `{space}` asked for",
				self.space
			);
		}
		OK
	}
}

/// One entry of a repo's operation log (`listRepoOps`): what was at a path
/// before (`prev`, `None` for a create) and what is there after (`cid`,
/// `None` for a delete), at the revision that wrote it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoOp {
	/// The revision that wrote it; one batch shares one.
	pub rev: Tid,
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub rkey: Rkey,
	/// The record after, `None` for a delete.
	#[serde(default)]
	pub cid: Option<Cid>,
	/// The record before, `None` for a create.
	#[serde(default)]
	pub prev: Option<Cid>,
	/// The record's current value, inlined unless asked to exclude it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub value: Option<AtprotoValue>,
}

impl RepoOp {
	/// Fold this op into `hash`.
	pub fn apply_to(&self, hash: &mut LtHash) {
		hash.apply(
			&self.collection,
			&self.rkey,
			self.prev.as_ref(),
			self.cid.as_ref(),
		);
	}
}

/// A page of the operation log after some revision, oldest first, and the
/// commit the repo was at when it was answered.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoOps {
	/// The operations, ascending by revision.
	pub ops: Vec<RepoOp>,
	/// The repo's current commit.
	pub commit: SpaceCommit,
}

#[cfg(test)]
mod test {
	use super::*;

	/// The reference commit, through the data model and back.
	#[beet_core::test]
	fn reads_the_reference_commit() {
		let vectors = super::super::fixtures::vectors();
		let commit = &vectors["repo"]["commit"];
		let mut wire = commit.clone();
		let data =
			super::super::fixtures::unhex(commit["data"].as_str().unwrap());
		wire.insert("data", Value::Bytes(data.clone())).unwrap();
		let parsed = SpaceCommit::from_value(&wire).unwrap();
		parsed.rev.to_string().xpect_eq("3mwcj3b6uak2f");
		parsed.data.to_vec().xpect_eq(data);
		SpaceCommit::from_value(&parsed.to_value().decode())
			.unwrap()
			.xpect_eq(parsed.clone());
		parsed.check(&parsed.repo, &parsed.space).unwrap();
		parsed
			.check(
				&Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
				&parsed.space,
			)
			.unwrap_err();
	}
}
