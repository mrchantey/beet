//! An account's move between hosts: what a [`HostedPds`] writes out and takes
//! in.
use super::hosted_batch::*;
use super::repo_export::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

impl HostedPds {
	/// The public repo whole, as the archive another host imports.
	pub async fn export(&self) -> Result<Vec<u8>> {
		let bytes = self.export_body().await?.into_bytes_within(usize::MAX);
		bytes.await?.to_vec().xok()
	}

	/// [`export`](Self::export) sent as it is read, whatever the repo comes to
	/// never held whole. It breaks off where a write takes what is yet to be
	/// read, which its reader asks for again.
	pub async fn export_body(&self) -> Result<Body> {
		RepoExport::body(self).await
	}

	/// The cid of the public repo's commit, and every block that is no record,
	/// that commit's first, as a reader of the archive looks for it.
	pub(super) async fn tree_blocks(&self) -> Result<(Cid, Vec<(Cid, Bytes)>)> {
		self.whole(async || {
			let Some(commit) = self.commit().await? else {
				return Err(self.missing_repo());
			};
			let (root, _) = commit.block()?;
			let mut blocks = self
				.rows
				.table::<HostedBlock>()
				.get_all()
				.await?
				.into_iter()
				.map(|block| {
					let bytes = Bytes::copy_from_slice(block.bytes.as_bytes()?);
					(block.cid, bytes).xok()
				})
				.collect::<Result<Vec<_>>>()?;
			blocks.sort_by_key(|(cid, _)| *cid != root);
			(root, blocks).xok()
		})
		.await
	}

	/// Replace the public repo with `archive`'s, signing it anew: what a move
	/// to this host brings. Its files follow ([`missing_blobs`]).
	///
	/// ## Errors
	/// Errors when the archive is another account's or not whole.
	///
	/// [`missing_blobs`]: Self::missing_blobs
	pub async fn import(&self, archive: &[u8]) -> Result {
		self.check_bringer()?;
		let archive = RepoCar::read(archive)?;
		if archive.commit.did != self.did {
			bevybail!(
				"the archive is of {}, never {}",
				archive.commit.did,
				self.did
			);
		}
		let public = self.with_scope(RepoScope::Public);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = public.open().await?;
				batch.spend_import()?;
				let mut held = public
					.records(HostedRepo::PUBLIC)
					.await?
					.into_iter()
					.map(|record| (record.path(), record))
					.collect::<HashMap<_, _>>();
				let mut deltas = Vec::new();
				for record in &archive.records {
					let previous =
						held.remove(&record.path()).map(|held| held.value);
					deltas.push(RecordDelta {
						collection: record.collection.clone(),
						rkey: record.rkey.clone(),
						previous,
						value: Some(record.value.clone()),
					});
				}
				deltas.extend(held.into_values().map(|record| RecordDelta {
					collection: record.collection,
					rkey: record.rkey,
					previous: Some(record.value),
					value: None,
				}));
				batch.after = Some(archive.commit.rev);
				batch.records(HostedRepo::PUBLIC, &deltas)?;
				batch.commit_public(&deltas, Announce::Whole).await?;
				batch.land().await
			})
			.await
	}

	/// The files the account's records reference that were never uploaded
	/// here, each repo's, a space's among them.
	pub async fn missing_blobs(&self) -> Result<Vec<Cid>> {
		let held = self
			.rows
			.table::<HostedBlob>()
			.list()
			.await?
			.into_iter()
			.collect::<HashSet<_>>();
		let mut missing = self
			.rows
			.table::<HostedBlobUse>()
			.get_all()
			.await?
			.into_iter()
			.map(|used| used.cid)
			.filter(|cid| !held.contains(&TableKey::from(cid.as_str())))
			.collect::<Vec<_>>();
		missing.sort();
		missing.dedup();
		missing.xok()
	}

	/// A space the account created whole but for its repos, as the archive
	/// another host imports.
	pub async fn export_space(&self) -> Result<SpaceMetaArchive> {
		self.whole(|| self.export_space_now()).await
	}

	async fn export_space_now(&self) -> Result<SpaceMetaArchive> {
		let space = self.scoped_space("export a space")?.clone();
		let Some(row) = self.space_row(&space).await? else {
			return Err(RepoDuties::space_not_found(&space));
		};
		let policy_state = self
			.members(&space)
			.await?
			.into_iter()
			.map(|member| member.to_state())
			.collect::<Result<Vec<_>>>()?;
		SpaceMetaArchive {
			space,
			policy: row.policy,
			policy_state,
			writers: self.writers().await?,
		}
		.xok()
	}

	/// Take in a space the account created on another host, in place of any
	/// here: its policy, whom it lists and its writer set. Each repo in it
	/// follows on its own ([`import_repo`](Self::import_repo)).
	pub async fn import_space(&self, archive: &SpaceMetaArchive) -> Result {
		self.check_bringer()?;
		let space = self.scoped_space("import a space")?;
		if &archive.space != space || space.authority != self.did {
			return Err(PdsRefusal::new(
				"InvalidSpaceMeta",
				format!("the archive is of {}, never {space}", archive.space),
			)
			.into());
		}
		self.policies().of(&archive.policy)?;
		let path = HostedSpace::path_of(space);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				batch.spend_import()?;
				for member in self.members(space).await? {
					batch.weigh(Some(&member), None)?;
				}
				for key in self.keys::<HostedMember>(&path).await? {
					batch.remove::<HostedMember>(key);
				}
				for key in self.keys::<HostedWriter>(&path).await? {
					batch.remove::<HostedWriter>(key);
				}
				for (key, value) in &archive.policy_state {
					let Some(member) = SpaceMember::of_state(key, value)?
					else {
						bevybail!(
							"the archive of `{space}` holds `{key}`, which is \
							 no member"
						);
					};
					batch.weigh(None, Some(&member))?;
					batch.put(HostedMember {
						space: space.clone(),
						member,
					})?;
				}
				let mut row =
					HostedSpace::new(space.clone(), archive.policy.clone());
				for writer in &archive.writers {
					row.rev = row.rev.max(writer.space_rev);
					batch.put(HostedWriter::new(space, writer))?;
				}
				batch.put(row)?;
				batch.land().await
			})
			.await
	}

	/// Refuse an archive a member brings acting as the group the account is:
	/// it replaces whatever it names whole, past every check of what they may
	/// give, and a group [moves](PdsHost::receive_group) by another way.
	fn check_bringer(&self) -> Result {
		match &self.approver {
			Some(_) => Err(PdsRefusal::forbidden(
				"NotAuthorized",
				"nobody brings an archive as a group: it moves here whole, or \
				 its records are written",
			)
			.into()),
			None => OK,
		}
	}

	/// Refuse `records`, the authority's own of a space the account created,
	/// where they publish a policy the space is not under.
	async fn check_published(&self, records: &[ArchiveRecord]) -> Result {
		if !self.hosts_authority().await? {
			return OK;
		}
		let space = self.scoped_space("import a space's repo")?;
		let policy = self
			.space_row(space)
			.await?
			.map(|row| row.published_policy())
			.transpose()?
			.flatten();
		let other = records.iter().any(|record| {
			record.collection == SpacePolicyRecord::COLLECTION
				&& policy.as_ref() != Some(&record.value)
		});
		match other {
			true => Err(PdsRefusal::new(
				"InvalidRepoFile",
				format!(
					"the archive publishes a policy `{space}` is not under"
				),
			)
			.into()),
			false => OK,
		}
	}

	/// Replace this space repo with `records` at the commit `commit` names,
	/// what a move to this host brings: the same revision and the same
	/// digest, so a reader's copy still follows it.
	///
	/// ## Errors
	/// Errors when the records do not digest to the commit, and where they
	/// tell the space's readers of a policy that is not the space's.
	pub async fn import_repo(
		&self,
		commit: &SpaceCommit,
		records: Vec<ArchiveRecord>,
	) -> Result {
		self.check_bringer()?;
		let space = self.scoped_space("import a space's repo")?.clone();
		commit.check(self.scope.repo(&self.did), &space)?;
		RepoDuties::check_archive(self.describe(), commit, &records)?;
		let repo = HostedRepo::path_of(&self.scope);
		ConflictRetry::default()
			.run(|| async {
				let mut batch = self.open().await?;
				batch.spend_import()?;
				self.check_published(&records).await?;
				let mut held = self
					.records(&repo)
					.await?
					.into_iter()
					.map(|record| (record.path(), record.value))
					.collect::<HashMap<_, _>>();
				let mut hash = LtHash::default();
				let mut deltas = Vec::new();
				for record in &records {
					hash.add(&LtHash::element(
						&record.collection,
						&record.rkey,
						&record.cid,
					));
					deltas.push(RecordDelta {
						collection: record.collection.clone(),
						rkey: record.rkey.clone(),
						previous: held.remove(&record.path()),
						value: Some(record.value.clone()),
					});
				}
				for (path, value) in held {
					let (collection, rkey) = Self::split_path(&path)?;
					deltas.push(RecordDelta {
						collection,
						rkey,
						previous: Some(value),
						value: None,
					});
				}
				batch.records(&repo, &deltas)?;
				// the log before the import is the old host's
				for key in self.keys::<HostedOp>(&repo).await? {
					batch.remove::<HostedOp>(key);
				}
				batch.tell_authority(self, commit.rev, &hash).await?;
				batch.put(HostedRepo {
					repo: repo.clone(),
					rev: commit.rev,
					head: RepoHead::Hash {
						state: Value::Bytes(hash.to_bytes()),
					},
				})?;
				batch.land().await
			})
			.await
	}
}
