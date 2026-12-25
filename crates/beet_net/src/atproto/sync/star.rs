//! STAR, DASL's streamable archive (`dasl.ing/star.html`), and the two
//! profiles a space speaks in it.
use crate::prelude::*;
use beet_core::prelude::*;

/// A STAR archive's framing: the magic `2A 6C 01 00`, a varint length then a
/// DRISL metadata map naming its profile in `$type`, then pairs each behind
/// a `0x01` control byte as two varint length prefixed byte strings, then a
/// single `0x00` and nothing after it. Every varint is minimal and at most 9
/// bytes, and any parse error is fatal for the archive.
///
/// The framing is ordered, not sorted: a profile ([`RepoArchive`],
/// [`SpaceMetaArchive`]) says what its keys and values mean and in what order
/// they come. Its media type is [`MediaType::Star`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let meta = AtprotoValue::try_from(value!({ "$type": "example" })).unwrap();
/// let archive = Star::write(&meta, [(b"key".as_slice(), b"value".as_slice())]).unwrap();
/// let mut reader = StarReader::new(&archive, StarLimits::default()).unwrap();
/// reader.meta().clone().xpect_eq(meta);
/// reader.next().unwrap().unwrap().key.xpect_eq(b"key".as_slice());
/// reader.next().xpect_none();
/// ```
pub struct Star;

impl Star {
	/// The four bytes every archive opens with.
	pub const MAGIC: [u8; 4] = [0x2a, 0x6c, 0x01, 0x00];
	/// The control byte before each pair.
	const PAIR: u8 = 0x01;
	/// The control byte ending the archive.
	const END: u8 = 0x00;
	/// The longest varint a length may take.
	const MAX_VARINT: usize = 9;

	/// The archive of `meta` then `pairs`, in the order given. `meta` must
	/// name its profile in a string `$type`.
	pub fn write<Key: AsRef<[u8]>, Val: AsRef<[u8]>>(
		meta: &AtprotoValue,
		pairs: impl IntoIterator<Item = (Key, Val)>,
	) -> Result<Vec<u8>> {
		if meta["$type"].as_str().is_err() {
			bevybail!("a STAR archive's metadata names its profile in `$type`");
		}
		let mut out = Self::MAGIC.to_vec();
		Self::frame(&MediaType::DagCbor.serialize(meta)?, &mut out);
		for (key, value) in pairs {
			out.push(Self::PAIR);
			Self::frame(key.as_ref(), &mut out);
			Self::frame(value.as_ref(), &mut out);
		}
		out.push(Self::END);
		out.xok()
	}

	fn frame(bytes: &[u8], out: &mut Vec<u8>) {
		let mut length = bytes.len() as u64;
		while length >= 0x80 {
			out.push((length as u8 & 0x7f) | 0x80);
			length >>= 7;
		}
		out.push(length as u8);
		out.extend_from_slice(bytes);
	}
}

/// The most a reader buffers for each frame, checked before a frame is read
/// so an oversized one is refused rather than held. Unlimited by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarLimits {
	/// The metadata's encoded length.
	pub meta: usize,
	/// A key's length.
	pub key: usize,
	/// A value's length.
	pub value: usize,
}

impl Default for StarLimits {
	fn default() -> Self {
		Self {
			meta: usize::MAX,
			key: usize::MAX,
			value: usize::MAX,
		}
	}
}

/// One pair of an archive, borrowed from its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarPair<'a> {
	/// The key's bytes.
	pub key: &'a [u8],
	/// The value's bytes.
	pub value: &'a [u8],
}

/// Reads a STAR archive: the magic and the metadata eagerly on
/// [`new`](Self::new), the pairs lazily as an [`Iterator`], so a profile
/// folds each pair as it comes. The metadata must be a map in the atproto
/// data model naming a string `$type`, in canonical DRISL (it must re-encode
/// to the bytes read). The first error ends the iteration, and the archive
/// is well formed only once the iterator has answered `None`.
pub struct StarReader<'a> {
	bytes: &'a [u8],
	position: usize,
	meta: AtprotoValue,
	limits: StarLimits,
	done: bool,
}

impl<'a> StarReader<'a> {
	/// Open `bytes`, refusing a missing magic, a malformed or oversized
	/// metadata frame, or metadata that is not a canonical map with a `$type`.
	pub fn new(bytes: &'a [u8], limits: StarLimits) -> Result<Self> {
		if bytes.len() < Star::MAGIC.len() || bytes[..4] != Star::MAGIC {
			bevybail!("not a STAR archive: the magic bytes are missing");
		}
		let mut reader = Self {
			bytes,
			position: Star::MAGIC.len(),
			meta: default(),
			limits,
			done: false,
		};
		let meta = reader.frame(limits.meta)?;
		let value = MediaType::DagCbor
			.deserialize::<AtprotoValue>(meta)
			.map_err(|err| bevyhow!("a STAR archive's metadata: {err}"))?;
		if !matches!(&*value, Value::Map(_)) || value["$type"].as_str().is_err()
		{
			bevybail!("a STAR archive's metadata must be a map with a `$type`");
		}
		if MediaType::DagCbor.serialize(&value)? != meta {
			bevybail!("a STAR archive's metadata is not canonical DRISL");
		}
		reader.meta = value;
		reader.xok()
	}

	/// The archive's metadata.
	pub fn meta(&self) -> &AtprotoValue { &self.meta }

	/// The metadata's profile, its `$type`.
	pub fn profile(&self) -> &str {
		self.meta["$type"].as_str().unwrap_or_default()
	}

	fn byte(&mut self) -> Result<u8> {
		let Some(byte) = self.bytes.get(self.position) else {
			bevybail!("a STAR archive ended early");
		};
		self.position += 1;
		Ok(*byte)
	}

	/// A minimal varint of at most nine bytes.
	fn varint(&mut self) -> Result<u64> {
		let mut value = 0u64;
		for index in 0..Star::MAX_VARINT {
			let byte = self.byte()?;
			value |= ((byte & 0x7f) as u64) << (7 * index);
			if byte < 0x80 {
				if byte == 0 && index > 0 {
					bevybail!("a STAR varint is not minimal");
				}
				return value.xok();
			}
		}
		bevybail!("a STAR varint is longer than {} bytes", Star::MAX_VARINT)
	}

	/// One length prefixed frame, refused over `limit`.
	fn frame(&mut self, limit: usize) -> Result<&'a [u8]> {
		let length = self.varint()?;
		if length > limit as u64 {
			bevybail!(
				"a STAR frame of {length} bytes is over its limit of {limit}"
			);
		}
		let length = length as usize;
		let Some(frame) = self.bytes.get(self.position..self.position + length)
		else {
			bevybail!("a STAR archive ended inside a frame");
		};
		self.position += length;
		Ok(frame)
	}

	fn pair(&mut self) -> Result<Option<StarPair<'a>>> {
		match self.byte()? {
			Star::END => {
				if self.position != self.bytes.len() {
					bevybail!("a STAR archive has bytes after its end");
				}
				Ok(None)
			}
			Star::PAIR => {
				let key = self.frame(self.limits.key)?;
				let value = self.frame(self.limits.value)?;
				Ok(Some(StarPair { key, value }))
			}
			control => bevybail!("a STAR control byte is {control:#04x}"),
		}
	}
}

impl<'a> Iterator for StarReader<'a> {
	type Item = Result<StarPair<'a>>;

	fn next(&mut self) -> Option<Self::Item> {
		if self.done {
			return None;
		}
		let next = self.pair();
		if !matches!(next, Ok(Some(_))) {
			self.done = true;
		}
		next.transpose()
	}
}

/// One record of a repo archive: its path, the cid of its bytes and its body.
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveRecord {
	/// The record's collection.
	pub collection: Nsid,
	/// The record's key.
	pub rkey: Rkey,
	/// The cid of its canonical DRISL.
	pub cid: Cid,
	/// Its body.
	pub value: AtprotoValue,
}

impl ArchiveRecord {
	/// The record `value` at `collection` and `rkey`.
	pub fn new(collection: Nsid, rkey: Rkey, value: AtprotoValue) -> Self {
		Self {
			cid: value.cid(),
			collection,
			rkey,
			value,
		}
	}

	/// The record's path, `{collection}/{rkey}`, its archive key.
	pub fn path(&self) -> String {
		RepoArchive::path(&self.collection, &self.rkey)
	}
}

/// The `atproto-space-repo` profile (proposal 0016, "Repo serialization"):
/// what `getRepo` answers. The metadata is the repo's commit beneath
/// `$type`, the keys its record paths `{collection}/{rkey}` in strict
/// bytewise order with no duplicates, the values the records' canonical
/// DRISL; blobs are excluded.
///
/// [`read`](Self::read) checks the metadata against the repo and space asked
/// for and folds every record into a running [`LtHash`], accepting the
/// archive only when the digest is the commit's: a record missing, added,
/// altered or out of order refuses it whole. The commit's own authenticity
/// is its MAC's business ([`SpaceMac`]), which the syncer checks against the
/// commit this answers.
pub struct RepoArchive;

impl RepoArchive {
	/// The profile's `$type`.
	pub const TYPE: &'static str = "atproto-space-repo";
	/// The profile's limits: 64 KiB of metadata, 4 KiB keys, 1 MiB values.
	pub const LIMITS: StarLimits = StarLimits {
		meta: 64 * 1024,
		key: 4 * 1024,
		value: Pds::MAX_RECORD_SIZE,
	};

	/// A record's path, `{collection}/{rkey}`: its archive key, and the
	/// bytewise order a repo's records are listed and archived in.
	pub fn path(collection: &Nsid, rkey: &Rkey) -> String {
		format!("{collection}/{rkey}")
	}

	/// The archive of the repo at `commit` holding `records`, which must be
	/// in strict path order.
	pub fn write(
		commit: &SpaceCommit,
		records: &[ArchiveRecord],
	) -> Result<Vec<u8>> {
		let pairs = records
			.iter()
			.map(|record| {
				(record.path(), MediaType::DagCbor.serialize(&record.value))
			})
			.collect::<Vec<_>>();
		for pair in pairs.windows(2) {
			if pair[0].0.as_bytes() >= pair[1].0.as_bytes() {
				bevybail!(
					"a repo archive's records are out of order at {}",
					pair[1].0
				);
			}
		}
		Star::write(
			&commit.value_with(Some(Self::TYPE)),
			pairs
				.into_iter()
				.map(|(path, bytes)| bytes.map(|bytes| (path, bytes)))
				.collect::<Result<Vec<_>>>()?,
		)
	}

	/// The commit the archive `bytes` says it is of, read before anything of
	/// it is verified.
	pub fn commit_of(bytes: &[u8]) -> Result<SpaceCommit> {
		let reader = StarReader::new(bytes, Self::LIMITS)?;
		if reader.profile() != Self::TYPE {
			bevybail!(
				"a repo archive's profile is `{}`, not `{}`",
				reader.profile(),
				Self::TYPE
			);
		}
		SpaceCommit::from_value(&reader.meta().clone().decode())
	}

	/// Read and verify the archive of `repo` in `space`, answering its commit
	/// and every record, refused whole on any error (see the type docs).
	pub fn read(
		bytes: &[u8],
		repo: &Did,
		space: &SpaceRef,
	) -> Result<(SpaceCommit, Vec<ArchiveRecord>)> {
		let mut reader = StarReader::new(bytes, Self::LIMITS)?;
		if reader.profile() != Self::TYPE {
			bevybail!(
				"a repo archive's profile is `{}`, not `{}`",
				reader.profile(),
				Self::TYPE
			);
		}
		let commit = SpaceCommit::from_value(&reader.meta().clone().decode())?;
		commit.check(repo, space)?;
		let mut hash = LtHash::default();
		let mut records = Vec::new();
		let mut previous: Option<&[u8]> = None;
		for pair in reader.by_ref() {
			let pair = pair?;
			if previous.is_some_and(|previous| pair.key <= previous) {
				bevybail!(
					"a repo archive's records are duplicated or out of order at `{}`",
					String::from_utf8_lossy(pair.key)
				);
			}
			previous = Some(pair.key);
			let record = Self::record(pair)?;
			hash.add(&LtHash::element(
				&record.collection,
				&record.rkey,
				&record.cid,
			));
			records.push(record);
		}
		if hash.digest() != commit.data {
			bevybail!(
				"a repo archive's records do not digest to its commit at {}: a \
				 record is missing, added or altered",
				commit.rev
			);
		}
		(commit, records).xok()
	}

	/// One pair as a record: a valid path, a canonical map.
	fn record(pair: StarPair) -> Result<ArchiveRecord> {
		let path = core::str::from_utf8(pair.key).map_err(|_| {
			bevyhow!("a repo archive's record path is not utf-8")
		})?;
		let Some((collection, rkey)) = path.split_once('/') else {
			bevybail!(
				"a repo archive's record path `{path}` is not `collection/rkey`"
			);
		};
		let value = MediaType::DagCbor
			.deserialize::<AtprotoValue>(pair.value)
			.map_err(|err| bevyhow!("the record at `{path}`: {err}"))?;
		if !matches!(&*value, Value::Map(_)) {
			bevybail!("the record at `{path}` is not a map");
		}
		// the cid is over the bytes as sent, and the copy re-encodes them, so
		// a non-canonical record would land under another cid
		if MediaType::DagCbor.serialize(&value)? != pair.value {
			bevybail!("the record at `{path}` is not canonical DRISL");
		}
		ArchiveRecord {
			collection: Nsid::parse(collection)?,
			rkey: Rkey::parse(rkey)?,
			cid: Cid::new(Cid::DAG_CBOR, pair.value),
			value,
		}
		.xok()
	}
}

/// A repo of the writer set as a space's host tracks it: its latest
/// revision and digest as last reported, and the space revision that
/// recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriterState {
	/// The writer's repo.
	pub repo: Did,
	/// The repo's revision.
	pub repo_rev: Tid,
	/// The repo's digest at that revision.
	pub data: [u8; 32],
	/// The space revision that recorded it, `None` where the call does not
	/// carry it (`listWriters`).
	pub space_rev: Option<Tid>,
}

/// The `atproto-space-meta` profile: an authority's space as it migrates
/// between hosts. Metadata `{$type, ver: 1, space}`, then three sections in
/// order, each in strict key order: `policy`, the policy's own state keys,
/// and `writer/{did}` for each repo of the writer set.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceMetaArchive {
	/// The space.
	pub space: SpaceRef,
	/// Its policy.
	pub policy: SpacePolicy,
	/// The policy's state, by key, ie a memberspace's members.
	pub policy_state: Vec<(SmolStr, AtprotoValue)>,
	/// The writer set.
	pub writers: Vec<WriterState>,
}

impl SpaceMetaArchive {
	/// The profile's `$type`.
	pub const TYPE: &'static str = "atproto-space-meta";
	/// The profile's version.
	pub const VERSION: u64 = 1;
	const POLICY: &'static str = "policy";
	const WRITER: &'static str = "writer/";

	/// The archive's bytes.
	pub fn write(&self) -> Result<Vec<u8>> {
		let meta = AtprotoValue::from_wire(value!({
			"$type": (Self::TYPE),
			"ver": (Self::VERSION),
			"space": (self.space.to_string()),
		}))?;
		let mut state = self
			.policy_state
			.iter()
			.map(|(key, value)| (key.to_string(), value.clone()))
			.collect::<Vec<_>>();
		state.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
		let mut writers = self
			.writers
			.iter()
			.map(|writer| {
				(
					format!("{}{}", Self::WRITER, writer.repo),
					Self::writer_value(writer),
				)
			})
			.collect::<Vec<_>>();
		writers
			.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
		let pairs = core::iter::once((
			Self::POLICY.to_string(),
			self.policy.value().clone(),
		))
		.chain(state)
		.chain(writers)
		.map(|(key, value)| {
			MediaType::DagCbor
				.serialize(&value)
				.map(|bytes| (key, bytes))
		})
		.collect::<Result<Vec<_>>>()?;
		Star::write(&meta, pairs)
	}

	fn writer_value(writer: &WriterState) -> AtprotoValue {
		use base64::Engine;
		let mut value = value!({
			"repoRev": (writer.repo_rev.to_string()),
			"data": {
				"$bytes": (base64::engine::general_purpose::STANDARD_NO_PAD
					.encode(writer.data))
			},
		});
		if let Some(space_rev) = writer.space_rev {
			value
				.insert("spaceRev", space_rev.to_string())
				.unwrap_or_else(|_| unreachable!("a map takes a key"));
		}
		AtprotoValue::from_wire(value)
			.unwrap_or_else(|_| unreachable!("a writer is in the data model"))
	}

	/// Read an archive, refusing a missing policy, a section out of place, or
	/// a key duplicated or out of order within its section.
	pub fn read(bytes: &[u8]) -> Result<Self> {
		let mut reader = StarReader::new(bytes, RepoArchive::LIMITS)?;
		let meta = reader.meta().clone().decode();
		if reader.profile() != Self::TYPE {
			bevybail!(
				"a space meta archive's profile is `{}`",
				reader.profile()
			);
		}
		if !matches!(meta["ver"], Value::Uint(Self::VERSION) | Value::Int(1)) {
			bevybail!("unsupported space meta archive version");
		}
		let space = SpaceRef::parse(meta["space"].as_str()?)?;
		let mut policy = None;
		let mut policy_state = Vec::new();
		let mut writers = Vec::new();
		let mut section = 0;
		let mut previous: Option<&[u8]> = None;
		for pair in reader.by_ref() {
			let pair = pair?;
			let key = core::str::from_utf8(pair.key)?;
			let key_section = match key {
				Self::POLICY => 0,
				key if key.starts_with(Self::WRITER) => 2,
				_ => 1,
			};
			if key_section < section {
				bevybail!(
					"a space meta archive's section is out of order at `{key}`"
				);
			}
			if key_section > section {
				section = key_section;
				previous = None;
			}
			if previous.is_some_and(|previous| pair.key <= previous) {
				bevybail!(
					"a space meta archive's key `{key}` is duplicated or out of order"
				);
			}
			previous = Some(pair.key);
			let value =
				MediaType::DagCbor.deserialize::<AtprotoValue>(pair.value)?;
			if !matches!(&*value, Value::Map(_)) {
				bevybail!("the value at `{key}` is not a map");
			}
			match key_section {
				0 => policy = Some(SpacePolicy::new(value)?),
				1 => policy_state.push((SmolStr::new(key), value)),
				_ => {
					let fields = value.decode();
					let data = fields["data"].as_bytes()?;
					writers.push(WriterState {
						repo: Did::parse(&key[Self::WRITER.len()..])?,
						repo_rev: Tid::parse(fields["repoRev"].as_str()?)?,
						data: data.try_into().map_err(|_| {
							bevyhow!("a writer's `data` is 32 bytes")
						})?,
						space_rev: fields["spaceRev"]
							.as_str()
							.ok()
							.map(Tid::parse)
							.transpose()?,
					});
				}
			}
		}
		Self {
			space,
			policy: policy.ok_or_else(|| {
				bevyhow!("a space meta archive holds no policy")
			})?,
			policy_state,
			writers,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::super::fixtures;
	use super::*;

	/// Every one of STAR's valid fixtures reads to its decoded metadata and
	/// pairs, and writes back to its bytes.
	#[beet_core::test]
	fn reads_every_valid_fixture() {
		for fixture in fixtures::star_valid().as_list().unwrap() {
			let comment = fixture["comment"].as_str().unwrap();
			let bytes = fixtures::unhex(fixture["star_hex"].as_str().unwrap());
			let mut reader = StarReader::new(&bytes, StarLimits::default())
				.unwrap_or_else(|err| panic!("{comment}: {err}"));
			let meta =
				AtprotoValue::from_wire(fixture["decoded"]["meta"].clone())
					.unwrap();
			reader.meta().clone().xpect_eq(meta.clone());
			let pairs = reader
				.by_ref()
				.collect::<Result<Vec<_>>>()
				.unwrap_or_else(|err| panic!("{comment}: {err}"));
			let expected = fixture["decoded"]["pairs"]
				.as_list()
				.unwrap()
				.iter()
				.map(|pair| {
					(
						fixtures::unhex(pair["key_hex"].as_str().unwrap()),
						fixtures::unhex(pair["value_hex"].as_str().unwrap()),
					)
				})
				.collect::<Vec<_>>();
			pairs
				.iter()
				.map(|pair| (pair.key.to_vec(), pair.value.to_vec()))
				.collect::<Vec<_>>()
				.xpect_eq(expected.clone());
			Star::write(&meta, expected).unwrap().xpect_eq(bytes);
		}
	}

	/// Every one of STAR's invalid fixtures is refused, at the metadata or
	/// before the iterator ends.
	#[beet_core::test]
	fn refuses_every_invalid_fixture() {
		for fixture in fixtures::star_invalid().as_list().unwrap() {
			let comment = fixture["comment"].as_str().unwrap();
			let bytes = fixtures::unhex(fixture["star_hex"].as_str().unwrap());
			let refused = match StarReader::new(&bytes, StarLimits::default()) {
				Err(_) => true,
				Ok(reader) => reader.collect::<Result<Vec<_>>>().is_err(),
			};
			if !refused {
				panic!("accepted an invalid archive: {comment}");
			}
		}
	}

	fn reference() -> (SpaceCommit, Vec<ArchiveRecord>, Vec<u8>) {
		let vectors = fixtures::vectors();
		let repo = &vectors["repo"];
		let mut commit = repo["commit"].clone();
		commit
			.insert(
				"data",
				Value::Bytes(fixtures::unhex(commit["data"].as_str().unwrap())),
			)
			.unwrap();
		let records = repo["records"]
			.as_list()
			.unwrap()
			.iter()
			.map(|record| {
				let (collection, rkey) =
					record["path"].as_str().unwrap().split_once('/').unwrap();
				ArchiveRecord::new(
					Nsid::parse(collection).unwrap(),
					Rkey::parse(rkey).unwrap(),
					AtprotoValue::from_wire(record["json"].clone()).unwrap(),
				)
			})
			.collect();
		(
			SpaceCommit::from_value(&commit).unwrap(),
			records,
			fixtures::unhex(repo["star"].as_str().unwrap()),
		)
	}

	/// The reference repo's archive is written byte for byte, and read back
	/// verified against its commit; each record's bytes, cid and set hash
	/// element are the reference's.
	#[beet_core::test]
	fn writes_the_reference_archive() {
		let (commit, records, star) = reference();
		for (record, vector) in records
			.iter()
			.zip(fixtures::vectors()["repo"]["records"].as_list().unwrap())
		{
			MediaType::DagCbor
				.serialize(&record.value)
				.unwrap()
				.xpect_eq(fixtures::unhex(vector["cbor"].as_str().unwrap()));
			record
				.cid
				.as_str()
				.xpect_eq(vector["cid"].as_str().unwrap());
			LtHash::element(&record.collection, &record.rkey, &record.cid)
				.xpect_eq(vector["element"].as_str().unwrap().to_string());
		}
		RepoArchive::write(&commit, &records)
			.unwrap()
			.xpect_eq(star.clone());
		let (read, read_records) =
			RepoArchive::read(&star, &commit.repo, &commit.space).unwrap();
		read.xpect_eq(commit.clone());
		read_records.xpect_eq(records);
		fixtures::unhex(
			fixtures::vectors()["repo"]["starMetaCbor"]
				.as_str()
				.unwrap(),
		)
		.xpect_eq(
			MediaType::DagCbor
				.serialize(&commit.value_with(Some(RepoArchive::TYPE)))
				.unwrap(),
		);
	}

	/// A record missing, records out of order, or another repo's archive is
	/// refused.
	#[beet_core::test]
	fn refuses_a_broken_archive() {
		let (commit, records, star) = reference();
		let missing =
			Star::write(&commit.value_with(Some(RepoArchive::TYPE)), [(
				records[0].path(),
				MediaType::DagCbor.serialize(&records[0].value).unwrap(),
			)])
			.unwrap();
		RepoArchive::read(&missing, &commit.repo, &commit.space)
			.unwrap_err()
			.to_string()
			.xpect_contains("do not digest");
		let reversed = Star::write(
			&commit.value_with(Some(RepoArchive::TYPE)),
			records.iter().rev().map(|record| {
				(
					record.path(),
					MediaType::DagCbor.serialize(&record.value).unwrap(),
				)
			}),
		)
		.unwrap();
		RepoArchive::read(&reversed, &commit.repo, &commit.space)
			.unwrap_err()
			.to_string()
			.xpect_contains("out of order");
		RepoArchive::write(
			&commit,
			&records.iter().rev().cloned().collect::<Vec<_>>(),
		)
		.unwrap_err();
		RepoArchive::read(
			&star,
			&Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
			&commit.space,
		)
		.unwrap_err();
	}

	/// A space meta archive round trips, sections and keys in order.
	#[beet_core::test]
	fn round_trips_a_space_meta_archive() {
		let (commit, ..) = reference();
		let archive = SpaceMetaArchive {
			space: commit.space.clone(),
			policy: SpacePolicy::member(false),
			policy_state: vec![
				SpaceMember::writer(
					Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
				)
				.to_state()
				.unwrap(),
			],
			writers: vec![WriterState {
				repo: commit.repo.clone(),
				repo_rev: commit.rev,
				data: commit.data,
				space_rev: Some(commit.rev),
			}],
		};
		SpaceMetaArchive::read(&archive.write().unwrap())
			.unwrap()
			.xpect_eq(archive);
	}
}
