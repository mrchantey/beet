//! [`BackupReaders`]: a folder's backup held to who the folder says reads it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Who would read the backup of a [`DocFolder`], held to what the folder says.
///
/// A backup is kept in its package's space, which knows nothing of the
/// folder's `read`: whoever the space lets in reads all of it
/// ([`Pds::package_readers`]). So a backup is made only where each of them is
/// somebody the folder's `read` lets read it or its `backup_read` lets read
/// the backup, asked each time, since a space's policy changes. In a person's
/// own space that is always so, and in a group's, as one is made, where
/// `read` is `anyone`, `signed-in`, `members` or `role:member`.
///
/// A group's admins act as the group, so are the package itself to it, and
/// none of whom a folder refuses.
///
/// Where a package keeps the list of its members itself ([`PackageMember`])
/// the folder's `members` and roles are of that list, and say nothing of the
/// space's. Those of `backup_read` are the space's always.
#[derive(Debug, Clone)]
pub struct BackupReaders {
	/// The folder.
	folder: BackupOf,
	/// Its package's space, where a backup of it is kept.
	space: Pds,
	/// Who reads the folder, as far as the space knows them.
	folder_readers: DocReaders,
	/// Who reads its backup beside them.
	backup_readers: DocReaders,
	/// Whether it asks to be backed up, rather than has been.
	is_kept: bool,
}

/// A folder is not backed up, or an earlier backup of it is there still,
/// since the package's space lets in somebody the folder refuses.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub struct BackupRefused {
	/// The folder.
	pub folder: FwdPath,
	/// The package's space.
	pub space: SpaceRef,
	/// Who reads it that the folder refuses.
	pub readers: Vec<PackageReader>,
	/// The backup already there, which they read.
	pub earlier: Option<AtUri>,
	/// Whether the folder asks for a backup, and goes without.
	pub is_kept: bool,
}

impl BackupRefused {
	/// The `backup_read` that lets all of them read a backup.
	fn word(&self) -> &'static str {
		match self.readers.iter().any(|reader| {
			matches!(reader, PackageReader::Anyone | PackageReader::Unknown(_))
		}) {
			true => "anyone",
			false => "members",
		}
	}
}

impl core::fmt::Display for BackupRefused {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let (folder, readers) =
			(&self.folder, PackageReader::name_all(&self.readers));
		if self.is_kept {
			write!(
				f,
				"the folder `{folder}` is not backed up: a backup in `{}` is \
				 read by {readers}, and the folder's `read` lets them read \
				 nothing. Write who may read its backup, ie `<DocFolder \
				 path=\"{folder}\" backup_read=\"{}\"/>`, or `backup=\"0s\"` \
				 for none made or restored",
				self.space,
				self.word()
			)?;
		}
		let Some(earlier) = &self.earlier else {
			return Ok(());
		};
		match self.is_kept {
			true => write!(f, ". An earlier one is there, read by them still")?,
			false => write!(
				f,
				"an earlier backup of the folder `{folder}` is read by \
				 {readers}, and the folder's `read` lets them read nothing"
			)?,
		}
		write!(
			f,
			": `{earlier}`, which `beet backup/remove --folder={folder}` \
			 removes, run where the package holds the `<BackupVerbs/>`"
		)
	}
}

impl BackupReaders {
	/// Who would read the backup of `folder`, declared at `entity`, `None`
	/// where no package compiled to its tree, or this runtime has no space of
	/// the package's to write to.
	///
	/// ## Errors
	/// Errors where the folder's own words do not parse, and where the account
	/// declared above it has no PDS.
	pub(super) fn of(
		entity: Entity,
		folder: &DocFolder,
		repos: &AncestorQuery<&LinkedRepo>,
		accounts: &PdsQuery,
	) -> Result<Option<Self>> {
		let Ok(repo) = repos.get(entity) else {
			return Ok(None);
		};
		let account = match accounts.declared(entity) {
			// a broken account is nothing to a folder that wants no backup
			Err(_) if folder.backup.is_zero() => return Ok(None),
			account => account?,
		};
		let Some(space) = repo
			.writable_space(account.as_ref())?
			.filter(Pds::keeps_spaces)
		else {
			return Ok(None);
		};
		let readers = folder.readers()?;
		Self {
			folder: BackupOf::new(repo.name().clone(), folder.path.clone()),
			space,
			folder_readers: match repo.lists_members() {
				true => readers.without_members(),
				false => readers,
			},
			backup_readers: folder.backup_readers()?,
			is_kept: !folder.backup.is_zero(),
		}
		.xsome()
		.xok()
	}

	/// Those of every folder of the package rooted at `root` that has a space
	/// to be backed up to, one kept in an account's own records left out as
	/// its own backup.
	///
	/// ## Errors
	/// Errors as a folder's own do.
	pub async fn of_package(
		world: &AsyncWorld,
		root: Entity,
	) -> Result<Vec<Self>> {
		world
			.with_state::<(
				OwnPackageQuery,
				Query<(Entity, &DocFolder)>,
				Query<&TableStore>,
				AncestorQuery<&LinkedRepo>,
				PdsQuery,
			), _>(move |(packages, folders, tables, repos, accounts)| {
				let package = packages.package_root(root).ok();
				folders
					.iter()
					.filter(|(entity, _)| {
						package.is_some()
							&& packages.package_root(*entity).ok() == package
					})
					.filter(|(_, folder)| {
						!folder
							.store
							.and_then(|store| tables.get(store).ok())
							.is_some_and(TableStore::is_records_only)
					})
					.filter_map(|(entity, folder)| {
						Self::of(entity, folder, &repos, &accounts).transpose()
					})
					.collect()
			})
			.await
	}

	/// The folder.
	pub fn folder(&self) -> &BackupOf { &self.folder }

	/// The package's space, where a backup of it is kept.
	pub fn space(&self) -> &Pds { &self.space }

	/// Whether the folder asks to be backed up.
	pub fn is_kept(&self) -> bool { self.is_kept }

	/// Hold a backup of the folder to what it says, as its package's space is
	/// now.
	///
	/// ## Errors
	/// Errors with a [`BackupRefused`] where the space lets in somebody the
	/// folder refuses, for a folder asking for no backup only where an earlier
	/// one is there, and as [`Pds::package_readers`] does where that cannot be
	/// told.
	pub async fn check(&self) -> Result {
		// what takes in anyone needs nobody asked
		if self.folder_readers.refuse(&PackageReader::Anyone)
			&& self.backup_readers.refuse(&PackageReader::Anyone)
		{
			let refused = self.refused().await?;
			if !refused.is_empty() {
				let earlier = self.earlier().await?;
				if self.is_kept || earlier.is_some() {
					return Err(BackupRefused {
						folder: self.folder.path.clone(),
						space: self.space.space_of("keep a backup")?.clone(),
						readers: refused,
						earlier,
						is_kept: self.is_kept,
					}
					.into());
				}
			}
		}
		OK
	}

	/// Who the space lets in that neither the folder nor its `backup_read`
	/// does.
	async fn refused(&self) -> Result<Vec<PackageReader>> {
		let path = &self.folder.path;
		let untold = |err: BevyError| {
			bevyhow!(
				"who would read a backup of the folder `{path}` cannot be \
				 told: {err}"
			)
		};
		let readers = self.space.policy_readers().await.map_err(untold)?;
		// where every role is let in none need be asked for, which an account
		// that only releases may not
		let readers = match self.folder_readers.take_in_accounts()
			|| self.backup_readers.take_in_accounts()
			|| self.backup_readers.take_in_members()
		{
			true => readers,
			false => self.space.package_readers().await.map_err(|err| {
				bevyhow!(
					"{}. Where whoever the package's space lets in may read \
					 it, say so: `<DocFolder path=\"{path}\" \
					 backup_read=\"members\"/>`",
					untold(err)
				)
			})?,
		};
		readers
			.into_iter()
			.filter(|reader| {
				self.folder_readers.refuse(reader)
					&& self.backup_readers.refuse(&reader.clone().let_in())
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The backup already in the space, `None` where there is none.
	async fn earlier(&self) -> Result<Option<AtUri>> {
		if self.space.space_policy().await?.is_none() {
			return Ok(None);
		}
		let rkey = self.folder.rkey();
		self.space
			.get_record(&BackupRecord::COLLECTION, &rkey)
			.await?
			.map(|_| self.space.uri(&BackupRecord::COLLECTION, &rkey))
			.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A package's space under `policy`.
	async fn space(policy: SpacePolicy) -> Pds {
		let account = Pds::temp();
		account
			.group_members(account.did())
			.unwrap()
			.create_space()
			.await
			.unwrap();
		let space = account.package_space("todos").unwrap();
		space.create_space_under(policy).await.unwrap();
		space
	}

	/// The space of a group's package whose `role`, where there is one, is
	/// granted that too.
	async fn of_group(grant: Option<RoleGrant>) -> Pds {
		let mut policy = GroupPolicy::package();
		if let Some(grant) = grant {
			policy.set_grant(grant);
		}
		space(SpacePolicy::of_group(&policy)).await
	}

	fn moderator() -> RoleGrant {
		RoleGrant::new(RoleId::parse("moderator").unwrap())
	}

	/// Those of a folder in `space` saying `read`, and `backup_read` of its
	/// backup, each nothing where empty.
	fn readers(space: &Pds, read: &str, backup_read: &str) -> BackupReaders {
		let word = |word: &str| (!word.is_empty()).then(|| word.into());
		let folder = DocFolder {
			path: fwd_path!("threads"),
			read: word(read),
			backup_read: word(backup_read),
			..default()
		};
		BackupReaders {
			folder: BackupOf::new(
				PackageName::parse("todos").unwrap(),
				folder.path.clone(),
			),
			space: space.clone(),
			folder_readers: folder.readers().unwrap(),
			backup_readers: folder.backup_readers().unwrap(),
			is_kept: true,
		}
	}

	async fn is_kept(readers: BackupReaders) -> bool {
		match readers.check().await {
			Ok(()) => true,
			Err(err) => {
				err.downcast_ref::<BackupRefused>().xpect_some();
				false
			}
		}
	}

	/// For each word a folder says and each kind of space, a backup is made
	/// only where nobody it refuses reads it.
	#[beet_core::test]
	async fn no_backup_is_read_by_whom_the_folder_refuses() {
		let words = [
			"",
			"nobody",
			"role:admin",
			"role:moderator",
			"role:member",
			"role:member, role:moderator",
			"members",
			"signed-in",
			"anyone",
		];
		for (space, kept) in [
			(space(SpacePolicy::personal()).await, words.to_vec()),
			(of_group(None).await, words[4..].to_vec()),
			(space(SpacePolicy::member(false)).await, words[4..].to_vec()),
			(
				of_group(Some(moderator().with_read(true))).await,
				words[5..].to_vec(),
			),
			(space(SpacePolicy::member(true)).await, vec!["anyone"]),
			(
				space(SpacePolicy::of_group(&GroupPolicy {
					public_read: true,
					..GroupPolicy::package()
				}))
				.await,
				vec!["anyone"],
			),
		] {
			let mut found = Vec::new();
			for word in words {
				if is_kept(readers(&space, word, "")).await {
					found.push(word);
				}
			}
			found.xpect_eq(kept);
		}
	}

	/// What a folder says of its backup's readers adds to who reads the
	/// folder, its members everybody the space lets in, however they read it.
	#[beet_core::test]
	async fn an_author_says_who_reads_a_backup() {
		let club = of_group(None).await;
		for (word, kept) in [
			("nobody", false),
			("role:moderator", false),
			("role:member", true),
			("members", true),
		] {
			is_kept(readers(&club, "nobody", word)).await.xpect_eq(kept);
		}
		// whoever releases reads it acting as the group, and is no member
		let releasing = moderator()
			.with_permissions(vec![GroupPolicy::RELEASE.into()])
			.xmap(Some)
			.xmap(of_group)
			.await;
		is_kept(readers(&releasing, "members", ""))
			.await
			.xpect_false();
		is_kept(readers(&releasing, "members", "role:moderator"))
			.await
			.xpect_true();
		is_kept(readers(&releasing, "", "members"))
			.await
			.xpect_true();
		// a policy is the space's to change
		let space = of_group(None).await;
		let members = readers(&space, "members", "");
		members.check().await.unwrap();
		let mut policy = GroupPolicy::package();
		policy.public_read = true;
		space
			.update_space(SpacePolicy::of_group(&policy))
			.await
			.unwrap();
		members
			.check()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is read by anyone")
			.xpect_contains(r#"backup_read="anyone""#);
	}

	/// The members a package lists itself are none of its space's, and what
	/// it says of a backup's readers is of the space.
	#[beet_core::test]
	async fn a_package_listing_its_members_speaks_of_no_space() {
		let space = of_group(None).await;
		let listing = |read: &str, backup_read: &str| {
			let readers = readers(&space, read, backup_read);
			BackupReaders {
				folder_readers: readers.folder_readers.without_members(),
				..readers
			}
		};
		is_kept(listing("members", "")).await.xpect_false();
		is_kept(listing("signed-in", "")).await.xpect_true();
		is_kept(listing("members", "members")).await.xpect_true();
	}

	/// A folder wanting no backup hears of one made earlier, and of nothing
	/// else.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn names_an_earlier_backup() {
		let space = of_group(None).await;
		let kept = readers(&space, "nobody", "");
		let unkept = BackupReaders {
			is_kept: false,
			..kept.clone()
		};
		let refusal = async |readers: &BackupReaders| {
			readers
				.check()
				.await
				.unwrap_err()
				.downcast_ref::<BackupRefused>()
				.unwrap()
				.clone()
		};
		unkept.check().await.unwrap();
		refusal(&kept).await.earlier.xpect_none();

		TableBackup::of_documents(
			&TableDocStore::temp(),
			space.clone(),
			kept.folder.clone(),
		)
		.run()
		.await
		.unwrap();
		for readers in [&kept, &unkept] {
			refusal(readers)
				.await
				.to_string()
				.as_str()
				.xpect_contains(
					&space
						.uri(&BackupRecord::COLLECTION, &kept.folder.rkey())
						.to_string(),
				)
				.xpect_contains("backup/remove --folder=threads");
		}
	}
}
