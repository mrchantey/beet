//! What a space adds to a repo: its policy, and the batch a repo writes in
//! one step.
use crate::prelude::*;
use beet_core::prelude::*;

/// A space's policy: who reads it and who writes it, an object naming its
/// lexicon in `$type`. Every PDS implements the three baseline policies;
/// a package's space is [`personal`](Self::personal), its authority the one
/// reader and writer, until collaborators migrate it to a memberspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpacePolicy(AtprotoValue);

impl SpacePolicy {
	/// Only the authority and the apps it grants read or write.
	pub const PERSONAL: Nsid = nsid!("com.atproto.personalspace.policy");

	/// The personalspace policy, which holds no state.
	pub fn personal() -> Self {
		Self(
			value!({ "$type": (Self::PERSONAL.as_str()) })
				.try_into()
				.unwrap_or_else(|_| unreachable!("a string map seals")),
		)
	}

	/// The authority, its members and the apps it allows read and write,
	/// the members listed on its host.
	pub const MEMBER: Nsid = nsid!("com.atproto.memberspace.policy");

	/// The memberspace policy, read by anyone when `public_read`, which
	/// issues a credential to any requester.
	pub fn member(public_read: bool) -> Self {
		Self(
			value!({ "$type": (Self::MEMBER.as_str()), "publicRead": public_read })
				.try_into()
				.unwrap_or_else(|_| unreachable!("a string map seals")),
		)
	}

	/// Whether the policy lets anyone read, a memberspace's `publicRead`.
	pub fn public_read(&self) -> bool {
		self.0["publicRead"].as_bool().unwrap_or(false)
	}

	/// The policy `value` declares, refused when it names no `$type`.
	pub fn new(value: AtprotoValue) -> Result<Self> {
		let policy = Self(value);
		policy.r#type()?;
		policy.xok()
	}

	/// The policy's lexicon, its `$type`.
	pub fn r#type(&self) -> Result<Nsid> {
		let value = self.0.clone().decode();
		let Ok(r#type) = value["$type"].as_str() else {
			bevybail!("a space policy names its lexicon in `$type`");
		};
		Nsid::parse(r#type)
	}

	/// The policy as the protocol carries it.
	pub fn value(&self) -> &AtprotoValue { &self.0 }
}

/// One member of a memberspace as its host lists it: whether they read the
/// space and whether they write their own repo within it
/// ([`Pds::put_members`]). A member is never more than this: the authority
/// alone lists members, and a package's branches by member are their repos
/// within its space.
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct SpaceMember {
	/// The member.
	pub did: Did,
	/// Whether they read every repo in the space.
	pub read: bool,
	/// Whether they write their own repo in the space.
	pub write: bool,
}

impl SpaceMember {
	/// `did`, reading and writing: a collaborator on a package.
	pub fn writer(did: Did) -> Self {
		Self {
			did,
			read: true,
			write: true,
		}
	}
}

/// One write of a batch a repo applies in one step, all or none
/// ([`Pds::apply_writes`]).
#[derive(Debug, Clone, PartialEq)]
pub enum RecordWrite {
	/// Write a record where none is, refused over one.
	Create {
		/// The record's collection.
		collection: Nsid,
		/// The body and its rkey.
		record: Rkeyed<AtprotoValue>,
	},
	/// Replace a record, refused where none is.
	Update {
		/// The record's collection.
		collection: Nsid,
		/// The body and its rkey.
		record: Rkeyed<AtprotoValue>,
	},
	/// Delete a record.
	Delete {
		/// The record's collection.
		collection: Nsid,
		/// Its key.
		rkey: Rkey,
	},
}

impl RecordWrite {
	/// The collection written.
	pub fn collection(&self) -> &Nsid {
		match self {
			Self::Create { collection, .. }
			| Self::Update { collection, .. }
			| Self::Delete { collection, .. } => collection,
		}
	}

	/// The rkey written.
	pub fn rkey(&self) -> &Rkey {
		match self {
			Self::Create { record, .. } | Self::Update { record, .. } => {
				record.rkey()
			}
			Self::Delete { rkey, .. } => rkey,
		}
	}

	/// The record written, `None` for a delete.
	pub fn into_record(self) -> Option<Rkeyed<AtprotoValue>> {
		match self {
			Self::Create { record, .. } | Self::Update { record, .. } => {
				Some(record)
			}
			Self::Delete { .. } => None,
		}
	}

	/// The bytes this write takes in a request, as json.
	pub(crate) fn body_size(&self) -> usize {
		match self {
			Self::Create { record, .. } | Self::Update { record, .. } => {
				Pds::body_size(record)
			}
			Self::Delete { .. } => Pds::WRITE_ENVELOPE,
		}
	}

	/// `writes` in as few batches as a repo takes them in, in order: each
	/// within [`Pds::MAX_WRITES`] and [`Pds::MAX_BODY_SIZE`].
	pub fn batches(writes: impl IntoIterator<Item = Self>) -> Vec<Vec<Self>> {
		Self::batches_by(writes, |write| write)
	}

	/// [`batches`](Self::batches) of anything holding a `write`.
	pub fn batches_by<T>(
		items: impl IntoIterator<Item = T>,
		write: impl Fn(&T) -> &Self,
	) -> Vec<Vec<T>> {
		let mut batches = Vec::<Vec<T>>::new();
		let mut size = 0;
		for item in items {
			let added = write(&item).body_size();
			size += added;
			match batches.last_mut() {
				Some(batch)
					if batch.len() < Pds::MAX_WRITES
						&& size <= Pds::MAX_BODY_SIZE =>
				{
					batch.push(item)
				}
				_ => {
					size = added;
					batches.push(vec![item]);
				}
			}
		}
		batches
	}

	/// The condition the record at the rkey must meet, `found` the cid
	/// there: absent for a create, present for an update.
	pub(crate) fn check(&self, uri: &AtUri, found: Option<&Cid>) -> Result {
		match (self, found) {
			(Self::Create { .. }, Some(_)) => {
				RecordConflict::check(&Precondition::Absent, uri, found)
			}
			(Self::Update { .. }, None) => {
				bevybail!("cannot update {uri}: there is no record there")
			}
			_ => OK,
		}
	}
}

/// One conformance suite for every provider: the same cases over an
/// [`EmulatorPds`] scope and over `XrpcPds` against the mock PDS, so a
/// caller cannot tell the two apart.
#[cfg(test)]
pub(crate) mod suite {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn collection() -> Nsid { nsid!("com.example.note") }

	fn note(key: &str, value: Value) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(Rkey::parse(key).unwrap(), value.try_into().unwrap())
	}

	/// Every case over the account whose public repo is `public`.
	pub async fn run(public: &Pds) {
		let space = public.package_space("todos").unwrap();
		// a write to the authority's own space before it exists is refused
		space
			.put_record(&collection(), note("a", value!({})))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("SpaceNotFound");
		space.get_space().await.unwrap().xpect_none();
		// created, then created again: present, never refused
		space.create_space().await.unwrap().xpect_true();
		space.create_space().await.unwrap().xpect_false();
		space
			.get_space()
			.await
			.unwrap()
			.unwrap()
			.r#type()
			.unwrap()
			.xpect_eq(SpacePolicy::PERSONAL);
		public
			.packages()
			.await
			.unwrap()
			.xpect_eq(vec![Rkey::parse("todos").unwrap()]);

		// written, read back and listed past a page, in rkey order
		let written = space
			.put_record(&collection(), note("a", value!({ "n": 1 })))
			.await
			.unwrap();
		written.uri.scope().xpect_eq(space.scope().clone());
		space
			.get_record(&collection(), &Rkey::parse("a").unwrap())
			.await
			.unwrap()
			.unwrap()
			.strong_ref()
			.xpect_eq(written.clone());
		let batch = (0..105)
			.map(|index| RecordWrite::Create {
				collection: collection(),
				record: note(&format!("b{index:03}"), value!({ "n": index })),
			})
			.collect::<Vec<_>>();
		space.apply_writes(batch).await.unwrap().len().xpect_eq(105);
		let listed = space.list_records(&collection()).await.unwrap();
		listed.len().xpect_eq(106);
		listed
			.windows(2)
			.all(|pair| pair[0].rkey() < pair[1].rkey())
			.xpect_true();

		// a create over a record refused naming what is there, a stale swap
		// refused, a current one written
		let refused = space
			.put_record_if(
				&collection(),
				note("a", value!({ "n": 2 })),
				Precondition::Absent,
			)
			.await
			.unwrap_err();
		RecordConflict::of(&refused)
			.unwrap()
			.found
			.clone()
			.xpect_eq(Some(written.cid.clone()));
		let swapped = space
			.put_record_if(
				&collection(),
				note("a", value!({ "n": 3 })),
				Precondition::Matches(written.cid.clone()),
			)
			.await
			.unwrap();
		space
			.put_record_if(
				&collection(),
				note("a", value!({ "n": 4 })),
				Precondition::Matches(written.cid.clone()),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(swapped.cid.as_str());

		// a batch is all or none: a create over a record refuses the lot
		space
			.apply_writes(vec![
				RecordWrite::Create {
					collection: collection(),
					record: note("c", value!({})),
				},
				RecordWrite::Create {
					collection: collection(),
					record: note("a", value!({})),
				},
			])
			.await
			.unwrap_err();
		space
			.get_record(&collection(), &Rkey::parse("c").unwrap())
			.await
			.unwrap()
			.xpect_none();
		space
			.apply_writes(vec![RecordWrite::Update {
				collection: collection(),
				record: note("missing", value!({})),
			}])
			.await
			.unwrap_err();

		// a blob a space record references is the space's, never public
		let blob = space.upload_blob("private", MediaType::Png).await.unwrap();
		space
			.put_record(
				&collection(),
				note(
					"img",
					value!({ "image": (Value::from_serde(&blob).unwrap()) }),
				),
			)
			.await
			.unwrap();
		space
			.get_blob(&blob.cid)
			.await
			.unwrap()
			.unwrap()
			.as_ref()
			.xpect_eq(b"private".as_slice());
		space
			.list_blobs()
			.await
			.unwrap()
			.contains(&blob.cid)
			.xpect_true();
		public.get_blob(&blob.cid).await.unwrap().xpect_none();

		commits(&space).await;
		members(&space).await;

		// emptied, then deleted, refusing every write after
		space.clear_records().await.unwrap();
		space
			.list_records(&collection())
			.await
			.unwrap()
			.xpect_empty();
		space.delete_space().await.unwrap();
		space
			.put_record(&collection(), note("z", value!({})))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("SpaceNotFound");
		public.packages().await.unwrap().xpect_empty();

		// the public repo was never touched, and refuses a space's verbs
		public
			.list_records(&collection())
			.await
			.unwrap()
			.xpect_empty();
		public.clear_records().await.unwrap_err();
		public.create_space().await.unwrap_err();
	}

	/// A personalspace lists no members; migrated to a memberspace, its
	/// authority lists, reads back and removes them.
	async fn members(space: &Pds) {
		if space.is_dry_run() {
			return;
		}
		let member = SpaceMember::writer(
			Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
		);
		space
			.put_members(vec![member.clone()])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("PolicyMismatch");
		space
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		space.put_members(vec![member.clone()]).await.unwrap();
		space
			.list_members()
			.await
			.unwrap()
			.xpect_eq(vec![member.clone()]);
		space.remove_members(vec![member.did]).await.unwrap();
		space.list_members().await.unwrap().xpect_empty();
		space.update_space(SpacePolicy::personal()).await.unwrap();
	}

	/// The commit digests every record, the log folds to it from empty and
	/// from any revision, and the archive holds every record; a dry run
	/// that wrote keeps no commit, and says so.
	async fn commits(space: &Pds) {
		if space.is_dry_run() {
			space
				.latest_commit()
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("keeps no commit");
			return;
		}
		let commit = space.latest_commit().await.unwrap().unwrap();
		commit.repo.clone().xpect_eq(space.did().clone());
		let refs = space.list_refs().await.unwrap();
		refs.len().xpect_eq(107);
		let mut hash = LtHash::default();
		for reference in &refs {
			hash.add(&LtHash::element(
				reference.uri.collection(),
				reference.uri.rkey(),
				&reference.cid,
			));
		}
		hash.digest().xpect_eq(commit.data);
		let log = space.list_repo_ops(None).await.unwrap();
		log.commit.clone().xpect_eq(commit.clone());
		let mut folded = LtHash::default();
		for op in &log.ops {
			op.apply_to(&mut folded);
		}
		folded.digest().xpect_eq(commit.data);
		// a batch shares one revision, and the log after the one before the
		// last holds the last write alone
		let revs = log.ops.iter().map(|op| op.rev).collect::<Vec<_>>();
		revs.windows(2).all(|pair| pair[0] <= pair[1]).xpect_true();
		let before = revs.iter().rev().find(|rev| **rev < commit.rev).copied();
		let last = space.list_repo_ops(before).await.unwrap();
		last.ops.len().xpect_eq(1);
		last.ops[0].rkey.as_str().xpect_eq("img");
		last.ops[0].value.clone().xpect_some();
		let (archived, records) = space.get_repo().await.unwrap().unwrap();
		archived.xpect_eq(commit);
		records.len().xpect_eq(refs.len());
		RepoArchive::write(&archived, &records).unwrap();
	}

	#[beet_core::test]
	async fn over_the_emulator() { run(&Pds::temp()).await; }

	#[beet_core::test]
	async fn over_a_dry_run() { run(&Pds::temp().dry()).await; }
}
