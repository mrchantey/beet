//! [`BackupReaders`]: a folder's backup held to who the folder says reads it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Who would read the backup of a [`DocFolder`], held to what the folder says.
///
/// A backup is kept in a space of its package's backups ([`BackupSpaces`]),
/// which knows nothing of the folder's `read`: whoever that space lets in reads
/// all of it ([`Pds::package_readers`]). It is made letting in nobody, and its
/// policy and its group's roles change, so a backup is made only where each of
/// them is somebody the folder's `read` lets read it, asked each time.
///
/// A group's admins act as the group, so are the package itself to it, and
/// none of whom a folder refuses.
///
/// Where a package keeps the list of its members itself ([`PackageMember`])
/// the folder's `members` and roles are of that list, and say nothing of the
/// space's.
#[derive(Debug, Clone)]
pub struct BackupReaders {
	/// The folder.
	folder: BackupOf,
	/// Where its backup is kept, and was before.
	spaces: BackupSpaces,
	/// Who reads the folder, as far as a space knows them.
	folder_readers: DocReaders,
	/// Whether it asks to be backed up, rather than has been.
	is_kept: bool,
}

/// A folder is not backed up, or an earlier backup of it is there still, since
/// the space it is kept in lets in somebody the folder refuses.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub struct BackupRefused {
	/// The folder.
	pub folder: FwdPath,
	/// The space.
	pub space: SpaceRef,
	/// Who reads it that the folder refuses.
	pub readers: Vec<PackageReader>,
	/// The backup already there, which they read.
	pub earlier: Option<AtUri>,
	/// Whether the folder asks for a backup, and goes without.
	pub is_kept: bool,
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
				 nothing. Take them out of that space and of the roles that \
				 read it, name them in `read`, or write `backup=\"0s\"` for \
				 none made or restored",
				self.space,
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

/// The space a package's backups are kept in, refused to the account this
/// runtime is signed in as: signed in before a runtime asked for one, or a role
/// of a group that may not.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub struct BackupSpaceRefused {
	/// The folder.
	pub folder: FwdPath,
	/// The space.
	pub space: SpaceRef,
	/// What its account's server said.
	pub reason: String,
	/// The backup in the package's space, made before backups had one of their
	/// own.
	pub earlier: Option<AtUri>,
	/// Who reads that one that the folder refuses.
	pub readers: Vec<PackageReader>,
	/// Whether the folder goes on being backed up there until they do.
	pub goes_on: bool,
}

impl core::fmt::Display for BackupSpaceRefused {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let folder = &self.folder;
		match (&self.earlier, self.goes_on) {
			(Some(earlier), true) => write!(
				f,
				"the folder `{folder}` is backed up at `{earlier}`, in its \
				 package's space, until `{}` can be made",
				self.space
			)?,
			(Some(earlier), false) => write!(
				f,
				"the folder `{folder}` is not backed up: its backup goes to \
				 `{}`, and the last one stays at `{earlier}`{}, which a lost \
				 store still comes back from",
				self.space,
				match self.readers.is_empty() {
					true => String::new(),
					false => format!(
						", read by {}",
						PackageReader::name_all(&self.readers)
					),
				}
			)?,
			(None, _) => write!(
				f,
				"the folder `{folder}` is not backed up: its backup goes to \
				 `{}`",
				self.space
			)?,
		}
		write!(
			f,
			". `{}` may not use that space yet: {}. Sign it in again with \
			 `beet atproto/login`, a group by one of its admins",
			self.space.authority, self.reason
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
		let Some(spaces) = repo
			.backup_spaces(account.as_ref())?
			.filter(|spaces| spaces.backups().keeps_spaces())
		else {
			return Ok(None);
		};
		let readers = folder.readers()?;
		Self {
			folder: BackupOf::new(repo.name().clone(), folder.path.clone()),
			spaces,
			folder_readers: match repo.lists_members() {
				true => readers.without_members(),
				false => readers,
			},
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

	/// Where its backup is kept, and was before.
	pub fn spaces(&self) -> &BackupSpaces { &self.spaces }

	/// Whether the folder asks to be backed up.
	pub fn is_kept(&self) -> bool { self.is_kept }

	/// Hold a backup of the folder to what it says, as the space it is kept in
	/// is now.
	///
	/// ## Errors
	/// Errors with a [`BackupRefused`] where the space lets in somebody the
	/// folder refuses, for a folder asking for no backup only where an earlier
	/// one is there, or in the package's space. Errors with a
	/// [`BackupSpaceRefused`] where the account may not ask the space, and as
	/// [`Pds::package_readers`] does where who reads it cannot be told.
	pub async fn check(&self) -> Result {
		let backups = self.spaces.backups();
		if !self.is_kept {
			for space in [self.spaces.package(), backups] {
				match self.check_earlier(space).await {
					Err(err) if Pds::is_unallowed(&err) => {}
					checked => checked?,
				}
			}
			return OK;
		}
		if let Err(err) = backups.get_space().await
			&& Pds::is_unallowed(&err)
		{
			return Err(self.space_refused(err).await.into());
		}
		let readers = self.refused_in(backups).await.map_err(|err| {
			bevyhow!(
				"who would read a backup of the folder `{}` cannot be told: \
				 {err}",
				self.folder.path
			)
		})?;
		match readers.is_empty() {
			true => OK,
			false => Err(BackupRefused {
				folder: self.folder.path.clone(),
				space: backups.space_of("keep a backup")?.clone(),
				readers,
				earlier: self.earlier_in(backups).await?,
				is_kept: true,
			}
			.into()),
		}
	}

	/// Hold the backup in `space` of a folder asking for none to what it says.
	async fn check_earlier(&self, space: &Pds) -> Result {
		let Some(earlier) = self.earlier_in(space).await? else {
			return OK;
		};
		let readers = self.refused_in(space).await?;
		match readers.is_empty() {
			true => OK,
			false => Err(BackupRefused {
				folder: self.folder.path.clone(),
				space: space.space_of("keep a backup")?.clone(),
				readers,
				earlier: Some(earlier),
				is_kept: false,
			}
			.into()),
		}
	}

	/// What to say of the backups' own space refused with `err`: the folder
	/// goes on being backed up in its package's where it is already, by somebody
	/// whom it lets read it there.
	pub(super) async fn space_refused(
		&self,
		err: BevyError,
	) -> BackupSpaceRefused {
		let (backups, package) = (self.spaces.backups(), self.spaces.package());
		// one that cannot be told of is none to go on with
		let earlier = BackupSpaces::backup_in(package, &self.folder)
			.await
			.ok()
			.flatten()
			.map(|earlier| earlier.record.uri);
		let readers = self.refused_in(package).await;
		BackupSpaceRefused {
			folder: self.folder.path.clone(),
			space: SpaceRef::clone(
				backups.scope().space_ref().expect("a space's repo"),
			),
			reason: Self::reason(&err),
			goes_on: earlier.is_some()
				&& readers.as_ref().is_ok_and(Vec::is_empty),
			earlier,
			readers: readers.unwrap_or_default(),
		}
	}

	/// Why `err` refuses the account a space, in a few words.
	fn reason(err: &BevyError) -> String {
		#[cfg(feature = "atproto")]
		if XrpcError::is_ungranted(err) {
			return "its sign in asked for none".into();
		}
		err.to_string().trim().into()
	}

	/// Who `space` lets in that the folder does not.
	async fn refused_in(&self, space: &Pds) -> Result<Vec<PackageReader>> {
		// what takes in anyone needs nobody asked
		if !self.folder_readers.refuse(&PackageReader::Anyone) {
			return Vec::new().xok();
		}
		// where every role is let in none need be asked for, which an account
		// that only releases may not
		match self.folder_readers.take_in_accounts() {
			true => space.policy_readers().await?,
			false => space.package_readers().await?,
		}
		.into_iter()
		.filter(|reader| self.folder_readers.refuse(reader))
		.collect::<Vec<_>>()
		.xok()
	}

	/// The backup already in `space`, one half removed included, `None` where
	/// there is none.
	async fn earlier_in(&self, space: &Pds) -> Result<Option<AtUri>> {
		if space.get_space().await?.is_none() {
			return Ok(None);
		}
		let rkey = self.folder.rkey();
		space
			.get_record(&BackupRecord::COLLECTION, &rkey)
			.await?
			.map(|_| space.uri(&BackupRecord::COLLECTION, &rkey))
			.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The spaces of a group's package, that of its backups under `policy`.
	async fn spaces(policy: SpacePolicy) -> BackupSpaces {
		let account = Pds::temp();
		account
			.group_members(account.did())
			.unwrap()
			.create_space()
			.await
			.unwrap();
		let spaces = BackupSpaces::of(&account, "todos").unwrap();
		spaces.backups().create_space_under(policy).await.unwrap();
		spaces
	}

	/// Those whose backups are let in to as `policy` says.
	async fn of_group(policy: &GroupPolicy) -> BackupSpaces {
		spaces(SpacePolicy::of_group(policy)).await
	}

	fn moderator() -> RoleGrant {
		RoleGrant::new(RoleId::parse("moderator").unwrap())
	}

	/// Those of a folder in `spaces` saying `read`, nothing where empty.
	fn readers(spaces: &BackupSpaces, read: &str) -> BackupReaders {
		let folder = DocFolder {
			path: fwd_path!("threads"),
			read: (!read.is_empty()).then(|| read.into()),
			..default()
		};
		BackupReaders {
			folder: BackupOf::new(
				PackageName::parse("todos").unwrap(),
				folder.path.clone(),
			),
			spaces: spaces.clone(),
			folder_readers: folder.readers().unwrap(),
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

	/// For each word a folder says and each policy the space of its backups may
	/// come to have, a backup is made only where nobody it refuses reads it, and
	/// as it is made that is always.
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
		let mut letting_moderators = GroupPolicy::package();
		letting_moderators.set_grant(moderator().with_read(true));
		for (spaces, kept) in [
			(spaces(SpacePolicy::personal()).await, words.to_vec()),
			(of_group(&GroupPolicy::backup()).await, words.to_vec()),
			(of_group(&GroupPolicy::package()).await, words[4..].to_vec()),
			(
				spaces(SpacePolicy::member(false)).await,
				words[4..].to_vec(),
			),
			(of_group(&letting_moderators).await, words[5..].to_vec()),
			(spaces(SpacePolicy::member(true)).await, vec!["anyone"]),
			(
				of_group(&GroupPolicy {
					public_read: true,
					..GroupPolicy::backup()
				})
				.await,
				vec!["anyone"],
			),
		] {
			let mut found = Vec::new();
			for word in words {
				if is_kept(readers(&spaces, word)).await {
					found.push(word);
				}
			}
			found.xpect_eq(kept);
		}
	}

	/// Whoever reads the space acting as the group is no member of it, and a
	/// policy is the space's to change, so each backup asks.
	#[beet_core::test]
	async fn asks_the_space_each_time() {
		let mut reading = GroupPolicy::backup();
		reading.set_grant(moderator().with_permissions(vec![
			"space:org.beet.space.backup?collection=*".into(),
		]));
		let acting = of_group(&reading).await;
		is_kept(readers(&acting, "members")).await.xpect_false();
		is_kept(readers(&acting, "role:moderator"))
			.await
			.xpect_true();

		let spaces = of_group(&GroupPolicy::backup()).await;
		let members = readers(&spaces, "members");
		members.check().await.unwrap();
		spaces
			.backups()
			.update_space(SpacePolicy::of_group(&GroupPolicy {
				public_read: true,
				..GroupPolicy::backup()
			}))
			.await
			.unwrap();
		members
			.check()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is read by anyone");
	}

	/// The members a package lists itself are none of its space's.
	#[beet_core::test]
	async fn a_package_listing_its_members_speaks_of_no_space() {
		let spaces = of_group(&GroupPolicy::package()).await;
		let listing = |read: &str| {
			let readers = readers(&spaces, read);
			BackupReaders {
				folder_readers: readers.folder_readers.without_members(),
				..readers
			}
		};
		is_kept(listing("members")).await.xpect_false();
		is_kept(listing("signed-in")).await.xpect_true();
	}

	/// A folder wanting no backup hears of one made earlier that somebody it
	/// refuses reads, in either space, and of nothing else.
	#[beet_core::test]
	async fn names_an_earlier_backup() {
		let spaces = of_group(&GroupPolicy::backup()).await;
		spaces.package().create_package_space().await.unwrap();
		let unkept = BackupReaders {
			is_kept: false,
			..readers(&spaces, "nobody")
		};
		let back_up = async |space: &Pds| {
			TableBackup::of_documents(
				&TableDocStore::temp(),
				space.clone(),
				unkept.folder.clone(),
			)
			.run()
			.await
			.unwrap();
			space
				.uri(&BackupRecord::COLLECTION, &unkept.folder.rkey())
				.to_string()
		};
		back_up(spaces.backups()).await;
		unkept.check().await.unwrap();
		let earlier = back_up(spaces.package()).await;
		let refused = unkept.check().await.unwrap_err();
		refused.downcast_ref::<BackupRefused>().xpect_some();
		refused
			.to_string()
			.as_str()
			.xpect_contains(&earlier)
			.xpect_contains("whoever holds `member`")
			.xpect_contains("backup/remove --folder=threads");
	}
}
