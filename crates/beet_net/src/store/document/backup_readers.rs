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
	/// What becomes of the folder's backup.
	pub fate: RefusedBackupFate,
}

/// What becomes of a folder's backup that somebody the folder refuses would
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedBackupFate {
	/// The folder asks for one, and goes without.
	NotMade,
	/// The folder asks for none, and one made earlier is there until removed.
	Left,
	/// One made earlier in the package's space is there until the folder's next
	/// backup moves it.
	Moved,
}

impl core::fmt::Display for BackupRefused {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let (folder, readers) =
			(&self.folder, PackageReader::name_all(&self.readers));
		let is_made = self.fate != RefusedBackupFate::NotMade;
		if !is_made {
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
		match is_made {
			false => {
				write!(f, ". An earlier one is there, read by them still")?
			}
			true => write!(
				f,
				"an earlier backup of the folder `{folder}` is read by \
				 {readers}, and the folder's `read` lets them read nothing"
			)?,
		}
		match self.fate {
			RefusedBackupFate::Moved => write!(
				f,
				": `{earlier}`, which the folder's next backup is to move out \
				 of that space, at once with `beet backup/now`"
			)?,
			_ => write!(
				f,
				": `{earlier}`, which `beet backup/remove --folder={folder}` \
				 removes"
			)?,
		}
		write!(f, ", run where the package holds the `<BackupVerbs/>`")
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
				 `{}`, and an earlier one stays at `{earlier}`{}, which a lost \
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
		)?;
		match self.goes_on {
			true => Ok(()),
			false => {
				write!(
					f,
					", or write `backup=\"0s\"` for none made or restored"
				)
			}
		}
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

	/// Hold each backup the folder has, and the next of one that asks for any,
	/// to what it says, as the spaces they are kept in are now.
	///
	/// ## Errors
	/// Errors as [`check_next`](Self::check_next) does for a folder that asks to
	/// be backed up, and with a [`BackupRefused`] where an earlier backup is in
	/// a space that lets in somebody the folder refuses.
	pub async fn check(&self) -> Result {
		use RefusedBackupFate::*;
		let (package, backups) = (self.spaces.package(), self.spaces.backups());
		let (earlier, fate) = match self.is_kept {
			true => {
				self.check_next().await?;
				(vec![package], Moved)
			}
			false => (vec![package, backups], Left),
		};
		for space in earlier {
			match self.check_earlier(space, fate).await {
				Err(err) if Pds::is_unallowed(&err) => {}
				checked => checked?,
			}
		}
		OK
	}

	/// Hold the folder's next backup to what it says, as the space it is kept in
	/// is now.
	///
	/// ## Errors
	/// Errors with a [`BackupRefused`] where the space lets in somebody the
	/// folder refuses, with a [`BackupSpaceRefused`] where the account may not
	/// ask who it lets in, and as [`Pds::package_readers`] does where that
	/// cannot be told.
	pub(super) async fn check_next(&self) -> Result {
		let backups = self.spaces.backups();
		let asked = async {
			backups.get_space().await?;
			self.refused_in(backups).await
		};
		let readers = match asked.await {
			Err(err) if Pds::is_unallowed(&err) => {
				return Err(self.space_refused(err).await?.into());
			}
			readers => readers.map_err(|err| {
				bevyhow!(
					"who would read a backup of the folder `{}` cannot be \
					 told: {err}",
					self.folder.path
				)
			})?,
		};
		match readers.is_empty() {
			true => OK,
			false => Err(BackupRefused {
				folder: self.folder.path.clone(),
				space: backups.space_of("keep a backup")?.clone(),
				readers,
				earlier: self.earlier_in(backups).await?,
				fate: RefusedBackupFate::NotMade,
			}
			.into()),
		}
	}

	/// Hold the backup already in `space` to what the folder says, `fate` what
	/// becomes of it.
	async fn check_earlier(
		&self,
		space: &Pds,
		fate: RefusedBackupFate,
	) -> Result {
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
				fate,
			}
			.into()),
		}
	}

	/// What to say of the backups' own space refused with `err`: the folder
	/// goes on being backed up in its package's where it is already, by somebody
	/// whom it lets read it there.
	///
	/// ## Errors
	/// Errors where what the package's space holds cannot be told, unless the
	/// account is refused that too.
	pub(super) async fn space_refused(
		&self,
		err: BevyError,
	) -> Result<BackupSpaceRefused> {
		let (backups, package) = (self.spaces.backups(), self.spaces.package());
		let earlier = match BackupSpaces::backup_in(package, &self.folder).await
		{
			Err(err) if Pds::is_unallowed(&err) => None,
			earlier => earlier?.map(|earlier| earlier.record.uri),
		};
		// one whose readers it may not be told is none to go on with
		let readers = match &earlier {
			Some(_) => match self.refused_in(package).await {
				Err(err) if Pds::is_unallowed(&err) => None,
				readers => readers?.xsome(),
			},
			None => None,
		};
		BackupSpaceRefused {
			folder: self.folder.path.clone(),
			space: backups.space_of("keep a backup")?.clone(),
			reason: Self::reason(&err),
			goes_on: readers.as_ref().is_some_and(Vec::is_empty),
			earlier,
			readers: readers.unwrap_or_default(),
		}
		.xok()
	}

	/// Why `err` refuses the account a space, in a few words.
	fn reason(err: &BevyError) -> String {
		match Pds::is_ungranted(err) {
			true => "its sign in was granted none".into(),
			false => err.to_string().trim().into(),
		}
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
	#[cfg(feature = "sqlite")]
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
