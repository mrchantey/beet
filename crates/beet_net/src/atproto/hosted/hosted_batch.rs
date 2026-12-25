//! [`HostedBatch`]: one write of a [`HostedPds`], landing whole or not at all.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use bytes::Bytes;

/// One record as a write finds it and leaves it.
#[derive(Debug, Clone)]
pub(super) struct RecordDelta {
	pub collection: Nsid,
	pub rkey: Rkey,
	pub previous: Option<AtprotoValue>,
	pub value: Option<AtprotoValue>,
}

impl RecordDelta {
	pub fn cids(&self) -> (Option<Cid>, Option<Cid>) {
		(
			self.previous.as_ref().map(AtprotoValue::cid),
			self.value.as_ref().map(AtprotoValue::cid),
		)
	}
}

/// How the network hears of a commit.
pub(super) enum Announce {
	/// Each record changed, with the proof of it.
	Changes,
	/// The repo's new state alone, for one replaced whole.
	Whole,
}

/// The rows one write leaves, landing together and only over the account it
/// was read from.
pub(super) struct HostedBatch<'a> {
	pds: &'a HostedPds,
	pub account: Option<(HostedAccount, Precondition)>,
	/// Each space the batch changes, by path, as it leaves it.
	spaces: BTreeMap<SmolStr, HostedSpace>,
	/// What the batch does to each of the account's own repos in a space, by
	/// path, committed once as it lands.
	changes: BTreeMap<SmolStr, (HostedPds, Vec<RecordDelta>)>,
	/// A revision the public repo's next must follow too, an import's.
	pub after: Option<Tid>,
	writes: Vec<TableWrite>,
}

impl<'a> HostedBatch<'a> {
	pub fn new(pds: &'a HostedPds) -> Self {
		Self {
			pds,
			account: None,
			spaces: default(),
			changes: default(),
			after: None,
			writes: Vec::new(),
		}
	}

	pub fn account_mut(&mut self) -> Result<&mut HostedAccount> {
		self.account
			.as_mut()
			.map(|(account, _)| account)
			.ok_or_else(|| bevyhow!("a write holds the account it is to"))
	}

	/// Spend `points` of what the account may write.
	pub fn spend(&mut self, points: u64) -> Result {
		let limits = self.pds.limits();
		let account = self.account_mut()?;
		account.spent.write(
			account.limits.as_ref().unwrap_or(limits),
			points,
			Timestamp::now(),
		)
	}

	/// Spend one of the account's imports, each bringing any number of rows.
	pub fn spend_import(&mut self) -> Result {
		let limits = self.pds.limits();
		let account = self.account_mut()?;
		account
			.spent
			.import(account.limits.as_ref().unwrap_or(limits), Timestamp::now())
	}

	/// Count the room `value` takes in place of `previous`.
	pub fn weigh<T: Serialize>(
		&mut self,
		previous: Option<&T>,
		value: Option<&T>,
	) -> Result {
		let size = |value: Option<&T>| -> Result<u64> {
			value.map_or(Ok(0), |value| {
				Ok(MediaType::DagCbor.serialize(value)?.len() as u64)
			})
		};
		let (previous, value) = (size(previous)?, size(value)?);
		let limits = self.pds.limits();
		let account = self.account_mut()?;
		account.spent.release(previous);
		match value > previous {
			true => account
				.spent
				.take(account.limits.as_ref().unwrap_or(limits), value),
			// less room is never refused, whatever the limit became
			false => account.spent.take(&PdsLimits::NONE, value),
		}
	}

	pub fn put<T: TableStoreRow>(&mut self, row: T) -> Result {
		self.writes.push(
			self.pds
				.rows
				.table::<T>()
				.put_write(row, Precondition::Any)?,
		);
		OK
	}

	pub fn remove<T: TableStoreRow>(&mut self, key: impl Into<TableKey>) {
		self.remove_if::<T>(key, Precondition::Any);
	}

	/// Remove the row at `key` only where `precondition` holds of it as the
	/// batch lands.
	pub fn remove_if<T: TableStoreRow>(
		&mut self,
		key: impl Into<TableKey>,
		precondition: Precondition,
	) {
		self.writes
			.push(self.pds.rows.table::<T>().remove_write(key, precondition));
	}

	/// Write each record of `repo`, and what files it references.
	pub fn records(&mut self, repo: &str, deltas: &[RecordDelta]) -> Result {
		for delta in deltas {
			self.weigh(delta.previous.as_ref(), delta.value.as_ref())?;
			let record = format!("{}/{}", delta.collection, delta.rkey);
			let path = SmolStr::from(format!("{repo}/{record}"));
			let previous = delta
				.previous
				.as_ref()
				.map(RepoDuties::blob_cids)
				.unwrap_or_default();
			let value = delta
				.value
				.as_ref()
				.map(RepoDuties::blob_cids)
				.unwrap_or_default();
			for cid in previous.difference(&value) {
				self.remove::<HostedBlobUse>(format!("{repo}/{cid}/{record}"));
			}
			for cid in value.difference(&previous) {
				self.put(HostedBlobUse {
					path: format!("{repo}/{cid}/{record}").into(),
					cid: cid.clone(),
				})?;
			}
			match &delta.value {
				Some(value) => self.put(HostedRecord {
					path,
					value: value.clone(),
				})?,
				None => self.remove::<HostedRecord>(path),
			}
		}
		OK
	}

	/// Sign the public repo's tree with `deltas` made, and owe the network
	/// the commit, answering its cid and revision.
	pub async fn commit_public(
		&mut self,
		deltas: &[RecordDelta],
		announce: Announce,
	) -> Result<(Cid, Tid)> {
		let pds = self.pds;
		let Some(HostedRepo {
			rev,
			head: RepoHead::Tree { commit, data },
			..
		}) = pds.repo_row(HostedRepo::PUBLIC).await?
		else {
			return Err(pds.missing_repo());
		};
		let changes = deltas
			.iter()
			.map(|delta| {
				let (previous, value) = delta.cids();
				(
					RepoTree::path(&delta.collection, &delta.rkey),
					previous,
					value,
				)
			})
			.filter(|(_, previous, value)| previous != value)
			.collect::<Vec<_>>();
		let write = RepoTree::new(Some(&data))?
			.write(
				&changes
					.iter()
					.map(|(path, _, value)| (path.clone(), value.clone()))
					.collect::<Vec<_>>(),
				|cids| pds.blocks(cids),
			)
			.await;
		let write = match write {
			Ok(write) => write,
			Err(err) => {
				self.check_current().await?;
				return Err(err);
			}
		};
		let signed = RepoCommit::sign(
			pds.did.clone(),
			Tid::after(self.after.map_or(rev, |after| rev.max(after))),
			write.root.clone(),
			&pds.key,
		)?;
		let (head, block) = signed.block()?;

		let event = match announce {
			Announce::Changes => {
				let mut blocks =
					vec![(head.clone(), Bytes::from(block.clone()))];
				blocks.extend(write.proof);
				for delta in deltas {
					if let Some(value) = &delta.value {
						blocks.push((
							value.cid(),
							MediaType::DagCbor.serialize(value)?.into(),
						));
					}
				}
				RepoEvent::commit(CommitEvent {
					commit: &signed,
					previous: Some((rev, data)),
					changes: &changes,
					blocks,
				})?
			}
			Announce::Whole => RepoEvent::sync(&signed)?,
		};
		self.remove::<HostedBlock>(commit.as_str());
		for cid in write.retired {
			self.remove::<HostedBlock>(cid.as_str());
		}
		for (cid, bytes) in write.blocks {
			self.put(HostedBlock {
				cid,
				bytes: Value::Bytes(bytes.to_vec()),
			})?;
		}
		self.head(&signed, head.clone(), block)?;
		self.owe(event)?;
		(head, signed.rev).xok()
	}

	/// The first commit of a repo with no record.
	pub fn commit_empty(&mut self, commit: &RepoCommit) -> Result {
		let (head, block) = commit.block()?;
		self.head(commit, head.clone(), block.clone())?;
		// the empty tree's one block, which its root names
		let empty = RepoTree::empty_block()?;
		self.put(HostedBlock {
			cid: commit.data.clone(),
			bytes: Value::Bytes(empty.to_vec()),
		})?;
		self.owe(RepoEvent::commit(CommitEvent {
			commit,
			previous: None,
			changes: &[],
			blocks: vec![(head, block.into()), (commit.data.clone(), empty)],
		})?)
	}

	/// Make `commit` the public repo's latest.
	fn head(
		&mut self,
		commit: &RepoCommit,
		cid: Cid,
		block: Vec<u8>,
	) -> Result {
		self.put(HostedBlock {
			cid: cid.clone(),
			bytes: Value::Bytes(block),
		})?;
		self.put(HostedRepo {
			repo: HostedRepo::PUBLIC.into(),
			rev: commit.rev,
			head: RepoHead::Tree {
				commit: cid,
				data: commit.data.clone(),
			},
		})
	}

	/// Change `scope`'s repo, one of the account's own in a space, by
	/// `deltas`, at the one revision the batch leaves it at.
	pub fn change_space(
		&mut self,
		scope: &HostedPds,
		deltas: impl IntoIterator<Item = RecordDelta>,
	) {
		self.changes
			.entry(HostedRepo::path_of(&scope.scope))
			.or_insert_with(|| (scope.clone(), Vec::new()))
			.1
			.extend(deltas.into_iter().filter(|delta| {
				let (previous, value) = delta.cids();
				previous != value
			}));
	}

	/// Fold `deltas` into `scope`'s hash at one new revision, and log them.
	async fn commit_space(
		&mut self,
		scope: &HostedPds,
		deltas: &[RecordDelta],
	) -> Result {
		let repo = HostedRepo::path_of(&scope.scope);
		let state = scope
			.repo_row(&repo)
			.await?
			.map(|row| row.hash())
			.transpose()?;
		let changes = deltas
			.iter()
			.map(|delta| {
				let (prev, cid) = delta.cids();
				RepoChange {
					collection: delta.collection.clone(),
					rkey: delta.rkey.clone(),
					prev,
					cid,
				}
			})
			.collect();
		let Some((rev, hash, ops)) = RepoDuties::fold(state, changes) else {
			return OK;
		};
		for (index, op) in ops.into_iter().enumerate() {
			self.put(HostedOp {
				path: format!("{repo}/{rev}/{index:06}").into(),
				op,
			})?;
		}
		self.tell_authority(scope, rev, &hash).await?;
		self.put(HostedRepo {
			repo,
			rev,
			head: RepoHead::Hash {
				state: Value::Bytes(hash.to_bytes()),
			},
		})
	}

	/// Leave the space of `scope`, its authority's repo there, as `row`,
	/// holding what the policy publishes to the space's readers: itself, or
	/// nothing.
	pub async fn put_space(
		&mut self,
		scope: &HostedPds,
		row: HostedSpace,
	) -> Result {
		let (collection, rkey) = (SpacePolicyRecord::COLLECTION, Rkey::SELF);
		let delta = RecordDelta {
			previous: scope.value(&collection, &rkey).await?,
			value: row.published_policy()?,
			collection,
			rkey,
		};
		self.change_space(scope, [delta]);
		self.spaces.insert(HostedSpace::path_of(&row.space), row);
		OK
	}

	/// `space` as the batch leaves it so far.
	async fn space(&mut self, space: &SpaceRef) -> Result<&mut HostedSpace> {
		let path = HostedSpace::path_of(space);
		if !self.spaces.contains_key(&path) {
			let Some(row) = self.pds.space_row(space).await? else {
				return Err(RepoDuties::space_not_found(space));
			};
			self.spaces.insert(path.clone(), row);
		}
		self.spaces
			.get_mut(&path)
			.ok_or_else(|| RepoDuties::space_not_found(space))
	}

	/// Tell the space of `scope` of its repo at `rev`: here and now where
	/// the account created it, else owed to the host of whoever did.
	pub async fn tell_authority(
		&mut self,
		scope: &HostedPds,
		rev: Tid,
		hash: &LtHash,
	) -> Result {
		let space = scope.scoped_space("tell a space of a write")?.clone();
		let writer = WriterState {
			repo: scope.scope.repo(&scope.did).clone(),
			repo_rev: rev,
			data: hash.digest(),
			space_rev: None,
		};
		match space.authority == scope.did {
			true => {
				self.note_writer(&space, writer).await?;
				OK
			}
			false => self.put(OwedUpdate::new(&space, &writer)),
		}
	}

	/// Owe the network `event`, after every one owed before it. What an
	/// account not active writes is no news: its activation says where its
	/// repo then stands.
	pub fn owe(&mut self, event: RepoEvent) -> Result {
		let account = self.account_mut()?;
		if !account.status.is_active()
			&& matches!(
				event.kind.as_str(),
				RepoEvent::COMMIT | RepoEvent::SYNC
			) {
			return OK;
		}
		let id = account.next_owed();
		self.put(OwedEvent { id, event })
	}

	/// Record `writer`'s repo at a new revision of `space`, one the account
	/// created, and owe each registered syncer the news; `false` where it is
	/// no newer than what is recorded.
	pub async fn note_writer(
		&mut self,
		space: &SpaceRef,
		writer: WriterState,
	) -> Result<bool> {
		self.space(space).await?;
		let held = self
			.pds
			.rows
			.table::<HostedWriter>()
			.get(HostedWriter::path_of(space, &writer.repo).as_str())
			.await?;
		if held.is_some_and(|held| held.rev >= writer.repo_rev) {
			return Ok(false);
		}
		// who is taken down is kept, to be let back as they then are
		if self.pds.is_taken_down_in(space, &writer.repo).await? {
			let space_rev = self.space(space).await?.rev;
			self.put(HostedWriter::new(space, &WriterState {
				space_rev,
				..writer
			}))?;
			return Ok(true);
		}
		self.tell_writer(space, writer).await?;
		Ok(true)
	}

	/// Have `writer`'s repo as it is told to `space`'s syncers, at a new
	/// revision.
	async fn tell_writer(
		&mut self,
		space: &SpaceRef,
		writer: WriterState,
	) -> Result {
		let row = self.space(space).await?;
		let prev_space_rev = row.rev;
		let space_rev = row.next_rev();
		let writer = WriterState {
			space_rev: Some(space_rev),
			..writer
		};
		self.put(HostedWriter::new(space, &writer))?;
		self.notify(space, space_rev, SpaceNotice::RepoWrite {
			writer,
			prev_space_rev,
		})
		.await
	}

	/// Tell `space`'s syncers that `repo`, where it is in the writer set, is
	/// taken down there from now, or restored as it is now.
	pub async fn tell_taken_down(
		&mut self,
		space: &SpaceRef,
		repo: &Did,
		is_taken_down_in: bool,
	) -> Result {
		let Some(held) = self
			.pds
			.rows
			.table::<HostedWriter>()
			.get(HostedWriter::path_of(space, repo).as_str())
			.await?
		else {
			return OK;
		};
		match is_taken_down_in {
			true => self.tell_removed(space, repo).await,
			false => self.tell_writer(space, held.state()?).await,
		}
	}

	/// Tell `space`'s syncers at a new revision that `repo` is not in it.
	async fn tell_removed(&mut self, space: &SpaceRef, repo: &Did) -> Result {
		let row = self.space(space).await?;
		let prev_space_rev = row.rev;
		let space_rev = row.next_rev();
		self.notify(space, space_rev, SpaceNotice::RepoRemoved {
			repo: repo.clone(),
			space_rev,
			prev_space_rev,
		})
		.await
	}

	/// Take `repo` out of `space`'s writer set at a new revision, telling
	/// its syncers; `false` where it was not in it.
	pub async fn drop_writer(
		&mut self,
		space: &SpaceRef,
		repo: &Did,
	) -> Result<bool> {
		self.space(space).await?;
		let path = HostedWriter::path_of(space, repo);
		if !self
			.pds
			.rows
			.table::<HostedWriter>()
			.exists(path.as_str())
			.await?
		{
			return Ok(false);
		}
		self.remove::<HostedWriter>(path);
		self.tell_removed(space, repo).await?;
		Ok(true)
	}

	/// Owe `notice` to each syncer registered for `space`. One whose
	/// credential has lapsed is owed the news of that instead, once.
	async fn notify(
		&mut self,
		space: &SpaceRef,
		space_rev: Tid,
		notice: SpaceNotice,
	) -> Result {
		let now = Timestamp::now();
		for mut registration in self.pds.registrations(space).await? {
			if registration.expiry > now {
				self.owe_notice(&registration, &notice)?;
			} else if !registration.lapsed {
				self.owe_notice(
					&registration,
					&SpaceNotice::RegistrationExpired { space_rev },
				)?;
				registration.lapsed = true;
				self.put(registration)?;
			}
		}
		OK
	}

	/// Owe `notice` to `registration`'s syncer.
	pub fn owe_notice(
		&mut self,
		registration: &HostedRegistration,
		notice: &SpaceNotice,
	) -> Result {
		let id = self.account_mut()?.next_owed();
		self.put(OwedNotice::new(id, registration, notice))
	}

	/// A [`TableError::Conflict`] when the account was written since it was
	/// read, as [`land`](Self::land) would answer: what was read of its tree
	/// is then of two moments, and a block of it may be gone.
	async fn check_current(&self) -> Result {
		let Some((_, precondition)) = &self.account else {
			return OK;
		};
		let table = self.pds.rows.table::<HostedAccount>();
		let found = table
			.get_with_cid(HostedAccount::KEY)
			.await?
			.map(|(_, cid)| cid);
		if precondition.holds(found.as_ref()) {
			return OK;
		}
		Err(TableError::Conflict {
			table: table.spec().name.clone(),
			key: HostedAccount::KEY.into(),
			expected: precondition.clone(),
			found,
		}
		.into())
	}

	/// Land every row, or none: a [`TableError::Conflict`] when the account
	/// was written since it was read. A batch with nothing to say writes
	/// nothing.
	pub async fn land(mut self) -> Result {
		for (repo, (scope, deltas)) in core::mem::take(&mut self.changes) {
			self.records(&repo, &deltas)?;
			self.commit_space(&scope, &deltas).await?;
		}
		let Some((mut account, precondition)) = self.account.take() else {
			bevybail!("a write holds the account it is to");
		};
		account.writes += 1;
		for space in core::mem::take(&mut self.spaces).into_values() {
			self.put(space)?;
		}
		self.writes.push(
			self.pds
				.rows
				.table::<HostedAccount>()
				.put_write(account, precondition)?,
		);
		self.pds.rows.apply(self.writes).await
	}
}
