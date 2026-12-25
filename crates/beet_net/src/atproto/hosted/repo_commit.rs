//! [`RepoCommit`]: the signed root of a public repo.
use crate::prelude::*;
use beet_core::prelude::*;

/// A commit of a public repo, version 3: the root of its tree at a revision,
/// signed by the account's `#atproto` key. What a relay verifies a repo by.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoCommit {
	/// The account whose repo it is.
	pub did: Did,
	/// Its revision, later than every one before it.
	pub rev: Tid,
	/// The root of its tree.
	pub data: Cid,
	/// The 64 byte `r || s` over the commit without it.
	pub signature: Vec<u8>,
}

impl RepoCommit {
	/// The only version of the format there is.
	const VERSION: u64 = 3;

	/// The commit of the tree rooted at `data`, signed with `key`.
	pub fn sign(did: Did, rev: Tid, data: Cid, key: &Es256Key) -> Result<Self> {
		let mut commit = Self {
			did,
			rev,
			data,
			signature: Vec::new(),
		};
		commit.signature = key.sign(&commit.encode(None)?).to_vec();
		commit.xok()
	}

	/// Verify the signature against the account's key.
	pub fn verify(&self, key: &AccountKey) -> Result {
		key.verify(&self.encode(None)?, &self.signature)
			.map_err(|err| {
				bevyhow!(
					"the commit of {} at {} does not verify: {err}",
					self.did,
					self.rev
				)
			})
	}

	/// The commit as the block a repo stores, and its cid.
	pub fn block(&self) -> Result<(Cid, Vec<u8>)> {
		let bytes = self.encode(Some(&self.signature))?;
		(Cid::new(Cid::DAG_CBOR, &bytes), bytes).xok()
	}

	/// Read a commit's block.
	pub fn parse(block: &[u8]) -> Result<Self> {
		let value = MediaType::DagCbor
			.deserialize::<AtprotoValue>(block)?
			.decode();
		let version = value["version"].as_u64()?;
		if version != Self::VERSION {
			bevybail!(
				"a repo commit is version {}, given {version}",
				Self::VERSION
			);
		}
		Self {
			did: Did::parse(value["did"].as_str()?)?,
			rev: Tid::parse(value["rev"].as_str()?)?,
			data: Cid::parse(value["data"]["$link"].as_str()?)?,
			signature: value["sig"].as_bytes()?.to_vec(),
		}
		.xok()
	}

	/// The canonical DAG-CBOR, unsigned when `signature` is `None`.
	fn encode(&self, signature: Option<&[u8]>) -> Result<Vec<u8>> {
		let mut value = value!({
			"did": (self.did.as_str()),
			"version": (Self::VERSION),
			"data": { "$link": (self.data.as_str()) },
			"rev": (self.rev.to_string()),
			"prev": null,
		});
		if let (Value::Map(map), Some(signature)) = (&mut value, signature) {
			map.insert("sig", Value::Bytes(signature.to_vec()));
		}
		MediaType::DagCbor.serialize(&AtprotoValue::try_from(value)?)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn round_trips_and_verifies() {
		let key = Es256Key::generate().unwrap();
		let public = AccountKey::P256(key.public_key());
		let commit = RepoCommit::sign(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			Tid::now(),
			Cid::new(Cid::DAG_CBOR, b"root"),
			&key,
		)
		.unwrap();
		let (cid, block) = commit.block().unwrap();
		cid.codec().xpect_eq(Cid::DAG_CBOR);
		RepoCommit::parse(&block).unwrap().xpect_eq(commit.clone());
		commit.verify(&public).unwrap();
		// another key, and a moved root under the same signature
		commit
			.verify(&AccountKey::P256(
				Es256Key::generate().unwrap().public_key(),
			))
			.unwrap_err();
		RepoCommit {
			data: Cid::new(Cid::DAG_CBOR, b"other"),
			..commit
		}
		.verify(&public)
		.unwrap_err()
		.to_string()
		.xpect_contains("does not verify");
	}
}
