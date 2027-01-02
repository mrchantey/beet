//! [`FolderBackup`]: a [`DocFolder`] kept in the space of its package's
//! backups, and the operator's verbs over it.
use crate::prelude::*;
use crate::store::document::doc_folder::FolderState;
use beet_core::prelude::*;

/// On a [`DocFolder`] once it is open: what backs it up to the space of its
/// package's backups ([`BackupSpaces`]) every so often ([`DocFolder::backup`]),
/// for as long as the runtime runs. Each run then sweeps the blobs its
/// documents no longer name ([`TableDocStore::sweep`]), so only the store the
/// latest backup is of ever removes any, and a folder backed up nowhere keeps
/// them all.
///
/// None is made where somebody the folder refuses would read it
/// ([`BackupReaders`]), which is asked before each: the runtime says so as the
/// folder opens, as [`BackupNowVerb`] and `beet check` do. One made earlier
/// still restores a lost store where the folder asks for one, and stays where
/// it is until [`BackupRemoveVerb`] removes it. So a folder asking for no backup
/// has this too, where it has a space one may be in.
///
/// A store opened empty where the folder has a backup, ie on the machine
/// taking a lost one's place, begins from it, before anything reads or writes
/// there.
///
/// ## A backup in the package's space
/// A folder backed up before backups had a space of their own has one in its
/// package's. Its next run makes the new space and a whole backup there, reads
/// that back, and only then removes the earlier one, so each step cut short
/// leaves one that restores the folder, and the next run goes on from it.
///
/// Where the account is refused the new space ([`BackupSpaceRefused`]) the
/// folder goes on being backed up where it is, if nobody it refuses reads it
/// there, and no folder begins to be.
#[derive(Debug, Clone, Component)]
pub struct FolderBackup {
	/// The backup in the space of the package's backups.
	backup: TableBackup,
	/// The one in the package's space, from before.
	earlier: TableBackup,
	documents: TableDocStore,
	readers: BackupReaders,
	every: Duration,
}

/// What a [`FolderBackup`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderBackupReport {
	/// What was backed up.
	pub tables: TableBackupReport,
	/// Why it is in the package's space still, `None` where it is not.
	pub refused: Option<BackupSpaceRefused>,
	/// Why an earlier one there is not removed, `None` where there is none.
	pub left: Option<String>,
}

/// What an operator has done to the backups a folder has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackupOp {
	/// [`TableBackup::adopt`].
	GiveUp,
	/// [`TableBackup::remove`].
	Remove,
}

impl core::fmt::Display for BackupOp {
	/// What a backup it was done to is.
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::GiveUp => "given up",
			Self::Remove => "removed",
		}
		.fmt(f)
	}
}

impl FolderBackup {
	/// How long a runtime has been up before it backs anything up, so one
	/// answering a single command never does.
	const SETTLED: Duration = Duration::from_secs(60);
	/// The longest wait after a backup that failed.
	const RETRY: Duration = Duration::from_secs(60 * 60);

	/// The backup of `folder`, whose documents are `documents`: `None` where
	/// this runtime has no space of the package's to write to.
	pub(super) async fn new(
		entity: &AsyncEntity,
		folder: &DocFolder,
		documents: &TableDocStore,
	) -> Result<Option<Self>> {
		if documents.tables().is_records_only() {
			return Ok(None);
		}
		let asked = folder.clone();
		let (name, readers) = entity
			.with_state::<(AncestorQuery<&LinkedRepo>, PdsQuery), _>(
				move |entity, (repos, accounts)| -> Result<_> {
					(
						repos.get(entity).ok().map(|repo| repo.name().clone()),
						BackupReaders::of(entity, &asked, &repos, &accounts)?,
					)
						.xok()
				},
			)
			.await??;
		let Some(readers) = readers else {
			// a tree no package compiled to has no space to want
			if let Some(name) = name
				&& !folder.backup.is_zero()
			{
				warn!(
					"the folder `{}` of `{name}` is not backed up: nothing \
					 here may write to the package's spaces, ie an \
					 `<AtprotoAccount/>` above it",
					folder.path
				);
			}
			return Ok(None);
		};
		let (backups, package) =
			(readers.spaces().backups(), readers.spaces().package());
		let kept_in = |space: &Pds| {
			TableBackup::of_documents(
				documents,
				space.clone(),
				readers.folder().clone(),
			)
		};
		Self {
			backup: kept_in(backups).with_earlier(package.clone()),
			earlier: kept_in(package),
			documents: documents.clone(),
			readers,
			every: folder.backup,
		}
		.xsome()
		.xok()
	}

	/// The folder backed up.
	pub fn folder(&self) -> &BackupOf { self.backup.folder() }

	/// Whether the folder asks to be backed up.
	pub(super) fn is_kept(&self) -> bool { self.readers.is_kept() }

	/// Whether a [`begin`](Self::begin) of an earlier run was cut short.
	pub(super) async fn is_beginning(&self) -> Result<bool> {
		(self.backup.is_restoring().await?
			|| self.earlier.is_restoring().await?)
			.xok()
	}

	/// Bring the latest backup into the folder's new store, answering whether
	/// there is one.
	///
	/// ## Errors
	/// Errors where there may be one and it cannot be had, ie for an account
	/// signed in before a runtime asked for the space backups are kept in, or as
	/// a role that may not use it: a folder opened without it would go on from
	/// nothing.
	pub(super) async fn begin(&self) -> Result<bool> {
		let restored = Backoff::default()
			.with_max_attempts(5)
			.retry_async(|_| async {
				match self.restore().await {
					// what it says changes with no wait
					Err(err) if Self::is_refused(&err) => Ok(Err(err)),
					restored => restored.map(Ok),
				}
			})
			.await
			.flatten()
			.map_err(|err| {
				bevyhow!(
					"the folder `{}` has a new store, and whether a backup is \
					 to be restored there cannot be told: {err}",
					self.folder().path
				)
			})?;
		if let Some(report) = &restored {
			info!(
				"restored the folder `{}` from its backup: {} rows, {} blobs",
				self.folder().path,
				report.rows,
				report.blobs
			);
			self.warn_missing(&report.missing);
		}
		restored.is_some().xok()
	}

	/// Restore the latest backup, `None` where there is none: one begun before
	/// is finished from where it began.
	///
	/// ## Errors
	/// Errors with a [`BackupSpaceRefused`] where the account may not be told
	/// whether there is one, unless an earlier one is in the package's.
	async fn restore(&self) -> Result<Option<TableRestoreReport>> {
		if self.earlier.is_restoring().await?
			&& let Some(report) = Self::restore_from(&self.earlier).await?
		{
			return report.xsome().xok();
		}
		let refused = match Self::restore_from(&self.backup).await {
			Ok(Some(report)) => {
				self.earlier.end_restoring().await?;
				return report.xsome().xok();
			}
			Ok(None) => return Self::restore_from(&self.earlier).await,
			Err(err)
				if Pds::is_unallowed(&err)
					&& !self.backup.is_restoring().await? =>
			{
				err
			}
			Err(err) => return Err(err),
		};
		let refused = self.readers.space_refused(refused).await?;
		if refused.earlier.is_none() {
			return Err(refused.into());
		}
		let Some(report) = Self::restore_from(&self.earlier).await? else {
			return Err(refused.into());
		};
		warn!(
			"the folder `{}` has a new store, restored from an earlier backup, \
			 and may have a later one: {refused}",
			self.folder().path
		);
		report.xsome().xok()
	}

	/// Restore `backup`, `None` where it or its space is not there.
	async fn restore_from(
		backup: &TableBackup,
	) -> Result<Option<TableRestoreReport>> {
		match backup.pds().get_space().await? {
			Some(_) => backup.restore().await,
			None => Ok(None),
		}
	}

	/// Back the folder up now, the space of its package's backups made where
	/// there is none, then remove the blobs no document of it has named for a
	/// week.
	///
	/// ## Errors
	/// Errors as [`BackupReaders::check`] does, having sent nothing, and as
	/// [`TableBackup::run`] does, having removed nothing. A backup stands
	/// whether or not the sweep after it does, or the removal of an earlier
	/// one.
	pub async fn run(&self) -> Result<FolderBackupReport> {
		let made = async {
			self.make_space().await?;
			self.back_up().await
		};
		let report = match made.await {
			Ok(report) => report,
			Err(err) => {
				let refused = self.space_refused(err).await?;
				if !refused.goes_on {
					return Err(refused.into());
				}
				warn!("{refused}");
				FolderBackupReport {
					tables: self.earlier.run().await?,
					refused: refused.xsome(),
					left: None,
				}
			}
		};
		self.warn_missing(&report.tables.missing);
		let path = &self.folder().path;
		match self.documents.sweep().await {
			Ok(Some(swept)) => debug!(
				"swept {} blobs of `{path}`, {} more unnamed",
				swept.removed.len(),
				swept.unnamed
			),
			Ok(None) => {}
			Err(err) => {
				warn!("the blobs of the folder `{path}` were not swept: {err}")
			}
		}
		report.xok()
	}

	/// What to say of `err` where it is the account refused the space of the
	/// backups: one begun there goes on nowhere else.
	///
	/// ## Errors
	/// Errors with `err` where it is anything else.
	async fn space_refused(
		&self,
		err: BevyError,
	) -> Result<BackupSpaceRefused> {
		let mut refused = match err.downcast_ref::<BackupSpaceRefused>() {
			Some(refused) => refused.clone(),
			None if Pds::is_unallowed(&err) => {
				self.readers.space_refused(err).await?
			}
			None => return Err(err),
		};
		refused.goes_on &= !match Self::is_in(&self.backup).await {
			// as this store remembers, where it may not ask
			Err(err) if Pds::is_unallowed(&err) => {
				self.backup.is_begun().await?
			}
			is_in => is_in?,
		};
		refused.xok()
	}

	/// Hold the next backup to what the folder says, and make its space where
	/// there is none.
	async fn make_space(&self) -> Result {
		self.readers.check_next().await?;
		self.backup.pds().create_package_space().await?;
		OK
	}

	/// Back the folder up to the space of its own, then remove the earlier
	/// backup in its package's.
	async fn back_up(&self) -> Result<FolderBackupReport> {
		let mut backup = self.backup.clone();
		let (has_earlier, left) = match Self::is_in(&self.earlier).await {
			// an account let use its backups' space alone backs up there
			Err(err) if Pds::is_unallowed(&err) => {
				let left = format!(
					"whether the folder `{}` has an earlier backup in its \
					 package's space cannot be told: {err}",
					self.folder().path
				);
				// the first there may be of a store that went its own way
				if !self.backup.is_begun().await? {
					warn!("{left}");
				}
				backup = backup.with_earlier(None::<Pds>);
				(false, Some(left))
			}
			has_earlier => (has_earlier?, None),
		};
		// what another store made there is no more this one's to replace here
		if has_earlier && !Self::is_in(&self.backup).await? {
			self.earlier.assert_own().await?;
		}
		let mut report = FolderBackupReport {
			tables: backup.run().await?,
			refused: None,
			left,
		};
		if has_earlier {
			let path = &self.folder().path;
			match self.retire_earlier().await {
				Ok(Some(earlier)) => info!(
					"the backup of the folder `{path}` is in a space of its \
					 own, read back whole, and the earlier one at \
					 `{earlier}` is removed"
				),
				Ok(None) => {}
				// another process of the runtime's was first
				Err(err) if RecordConflict::of(&err).is_some() => {}
				Err(err) => {
					let left = format!(
						"the earlier backup of the folder `{path}` in its \
						 package's space is not removed: {err}"
					);
					warn!("{left}");
					report.left = Some(left);
				}
			}
		}
		report.xok()
	}

	/// Remove the earlier backup, once the one in the space of its own is read
	/// back whole.
	async fn retire_earlier(&self) -> Result<Option<AtUri>> {
		self.earlier.assert_own().await?;
		self.backup.read_back().await?;
		self.earlier.retire().await
	}

	/// Whether there is a record of `backup`, one being removed included.
	async fn is_in(backup: &TableBackup) -> Result<bool> {
		if backup.pds().get_space().await?.is_none() {
			return Ok(false);
		}
		backup
			.pds()
			.get_record(&BackupRecord::COLLECTION, &backup.folder().rkey())
			.await?
			.is_some()
			.xok()
	}

	/// Have `op` done to each backup the folder has, a line for each, going on
	/// past one in a space the account is refused.
	///
	/// ## Errors
	/// Errors where it may not be done to one, and where the account is refused
	/// the space of each there may be: where it is refused one alone, a line
	/// says so.
	async fn apply(&self, op: BackupOp) -> Result<Vec<String>> {
		let path = &self.folder().path;
		let (mut lines, mut refused) = (Vec::new(), Vec::new());
		for backup in [&self.earlier, &self.backup] {
			match Self::apply_to(backup, op).await {
				Ok(line) => lines.extend(line),
				Err(err) if Pds::is_unallowed(&err) => refused.push(format!(
					"a backup of `{path}` at `{}`, if there is one, is not \
					 {op}: {err}",
					backup.uri()
				)),
				Err(err) if lines.is_empty() && refused.is_empty() => {
					return Err(err);
				}
				Err(err) => {
					lines.extend(refused);
					lines.push(err.to_string());
					bevybail!("{}", lines.join("\n"));
				}
			}
		}
		if lines.is_empty() && !refused.is_empty() {
			bevybail!("{}", refused.join("\n"));
		}
		lines.extend(refused);
		if lines.is_empty() {
			lines.push(format!("`{path}` has no backup to be {op}"));
		}
		lines.xok()
	}

	/// Have `op` done to `backup`, `None` where there is none.
	async fn apply_to(
		backup: &TableBackup,
		op: BackupOp,
	) -> Result<Option<String>> {
		if !Self::is_in(backup).await? {
			return Ok(None);
		}
		let path = &backup.folder().path;
		match op {
			BackupOp::GiveUp => {
				backup.adopt().await?;
				format!(
					"gave up the backup of `{path}` at `{}`: the next one \
					 replaces it, and `backup/remove` removes it",
					backup.uri()
				)
				.xsome()
			}
			BackupOp::Remove => backup.remove().await?.map(|removed| {
				format!("removed the backup of `{path}` at `{removed}`")
			}),
		}
		.xok()
	}

	/// Say which blobs the folder is without, if any.
	fn warn_missing(&self, missing: &[Cid]) {
		if missing.is_empty() {
			return;
		}
		warn!(
			"the backup of the folder `{}` is without {} blobs its documents \
			 name and no store this account may read holds: {}",
			self.folder().path,
			missing.len(),
			missing
				.iter()
				.map(Cid::as_str)
				.collect::<Vec<_>>()
				.join(", ")
		);
	}

	/// Say where somebody the folder refuses would read a backup of it, or
	/// where the account is refused the space it is kept in, answering whether
	/// none is made for it. Where that cannot be told, the backup it fails says
	/// so.
	pub(super) async fn warn_refused(&self) -> bool {
		let Err(err) = self.readers.check().await else {
			return false;
		};
		let err = match self.space_refused(err).await {
			Ok(refused) => refused.into(),
			Err(err) if err.downcast_ref::<BackupRefused>().is_some() => err,
			Err(_) => return false,
		};
		warn!("{err}");
		Self::is_refused(&err)
	}

	/// Whether `err` is of a folder that goes without a backup until somebody
	/// changes what it says, or who signs in for it.
	fn is_refused(err: &BevyError) -> bool {
		err.downcast_ref::<BackupRefused>()
			.is_some_and(|refused| refused.fate == RefusedBackupFate::NotMade)
			|| err
				.downcast_ref::<BackupSpaceRefused>()
				.is_some_and(|refused| !refused.goes_on)
	}

	/// Back the folder up each time it is due, until dropped, the first
	/// waited for whole where one was just `refused`.
	pub(super) async fn keep(self, refused: bool) {
		let mut wait = match refused {
			true => self.every,
			false => self.due().await,
		};
		loop {
			// no work of its own, so nothing settling waits it out
			AsyncSpawner::idle(time_ext::sleep(wait)).await;
			wait = match self.run().await {
				Ok(report) => {
					debug!("backed up `{}`: {report:?}", self.folder().path);
					self.every
				}
				// another process of the runtime's was first
				Err(err) if RecordConflict::of(&err).is_some() => self.every,
				Err(err) if Self::is_refused(&err) => {
					warn!("{err}");
					self.every
				}
				Err(err) => {
					warn!(
						"the folder `{}` was not backed up, its last backup \
						 as it was: {err}",
						self.folder().path
					);
					self.every.min(Self::RETRY)
				}
			};
		}
	}

	/// How long until the next backup, by when the last was taken: as soon as
	/// it settles for one yet to be made in a space of its own.
	async fn due(&self) -> Duration {
		let settled = Self::SETTLED.min(self.every);
		let latest = match self.backup.pds().get_space().await {
			Ok(Some(_)) => &self.backup,
			Ok(None) => return settled,
			Err(_) => &self.earlier,
		};
		let taken = BackedUpTables::open(latest.pds(), latest.folder())
			.await
			.ok()
			.flatten()
			.and_then(|backup| backup.taken());
		let Some(taken) = taken else {
			return settled;
		};
		let due = (taken + self.every).millis() - Timestamp::now().millis();
		Duration::from_millis(due.max(0) as u64).max(settled)
	}
}

/// The copy of a [`DocFolder`] that the release a runtime runs from keeps
/// ([`FrozenFolders`]): what the folder begins with for whoever runs somebody
/// else's package, whose store goes its own way from there.
pub(super) struct FrozenCopy {
	/// The backup the copy is a version of, in the release's repo.
	backup: TableBackup,
	/// The root of its files.
	root: Cid,
}

impl FrozenCopy {
	/// The copy of `folder`, whose documents are `documents`, `None` where the
	/// package read keeps none.
	pub(super) async fn new(
		entity: &AsyncEntity,
		folder: &DocFolder,
		documents: &TableDocStore,
	) -> Result<Option<Self>> {
		if documents.tables().is_records_only() {
			return Ok(None);
		}
		let path = folder.path.clone();
		entity
			.with_state::<AncestorQuery<&LinkedRepo>, _>(
				move |entity, repos| {
					let repo = repos.get(entity).ok()?;
					let root = repo.frozen(&path)?.clone();
					(
						repo.pds().clone(),
						BackupOf::new(repo.name().clone(), path),
						root,
					)
						.xsome()
				},
			)
			.await?
			.map(|(pds, of, root)| Self {
				backup: TableBackup::of_documents(documents, pds, of),
				root,
			})
			.xok()
	}

	/// Whether a [`begin`](Self::begin) of an earlier run was cut short.
	pub(super) async fn is_beginning(&self) -> Result<bool> {
		self.backup.is_restoring().await
	}

	/// Bring the copy into the folder's new store.
	pub(super) async fn begin(&self) -> Result {
		let report = self.backup.restore_at(&self.root).await?;
		info!(
			"began the folder `{}` with the copy its release keeps: {} rows, \
			 {} blobs, {} missing",
			self.backup.folder().path,
			report.rows,
			report.blobs,
			report.missing.len()
		);
		OK
	}
}

/// `<BackupVerbs/>`: an operator's verbs over the backups of their package's
/// folders ([`DocFolder::backup`]), authored beneath a route of their command
/// line and never in a url space anybody reaches:
///
/// ```bsx
/// <Route path="backup"><BackupVerbs/></Route>
/// ```
///
/// ```sh
/// beet backup/now                     # back every folder up now
/// beet backup/adopt --folder=threads  # give up a backup of another store
/// beet backup/remove --folder=threads # remove the backup of a folder
/// ```
#[template]
pub fn BackupVerbs() -> impl Bundle {
	children![
		(PathPartial::new("now"), BackupNowVerb),
		(PathPartial::new("adopt"), BackupAdoptVerb),
		(PathPartial::new("remove"), BackupRemoveVerb),
	]
}

/// Back up each folder with a store of its own, or the one named, answering
/// what each sent, and of one with a backup in its package's space still, why.
/// One that is not open, whose backup somebody it refuses would read
/// ([`BackupReaders`]), or whose account is refused the space it is kept in,
/// fails this once the rest are backed up.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BackupNowVerb(
	/// The folder, every one unless named.
	#[param]
	folder: Option<FwdPath>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let mut lines = Vec::new();
	let (backups, mut shut) =
		FolderBackup::declared(&cx.caller, folder, true).await?;
	for backup in backups {
		let path = &backup.folder().path;
		let report = match backup.run().await {
			Err(err) if FolderBackup::is_refused(&err) => {
				shut.push(format!("{path}: {err}"));
				continue;
			}
			report => report?,
		};
		let tables = &report.tables;
		// one that sent again what the repo lost is no news of nothing
		let is_unchanged = tables.is_unchanged && tables.sent_bytes == 0;
		lines.push(match is_unchanged {
			true => format!("{path}: unchanged"),
			false => format!(
				"{path}: {} rows, {} files and {} blobs sent, {} bytes",
				tables.rows,
				tables.sent_files,
				tables.sent_blobs,
				tables.sent_bytes
			),
		});
		lines.extend(report.refused.map(|refused| refused.to_string()));
		lines.extend(report.left);
	}
	if !shut.is_empty() {
		lines.extend(shut);
		bevybail!("{}", lines.join("\n"));
	}
	Response::ok_text(lines.join("\n")).xok()
}

/// Give up the backup a folder has from another store, so this one's next
/// replaces it, or [`BackupRemoveVerb`] removes it. What it holds and this store
/// does not is then lost: to have it back instead, start the runtime with an
/// empty store.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BackupAdoptVerb(
	/// The folder.
	#[param]
	folder: FwdPath,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (backups, shut) =
		FolderBackup::declared(&cx.caller, Some(folder.clone()), false).await?;
	if !shut.is_empty() {
		bevybail!("{}", shut.join("\n"));
	}
	let mut lines = Vec::new();
	for backup in backups {
		lines.extend(backup.apply(BackupOp::GiveUp).await?);
	}
	Response::ok_text(lines.join("\n")).xok()
}

/// Remove the backup of a folder wherever it is kept, with every file and blob
/// nothing else there keeps, refused where the folder's store lacks what it
/// holds and has not given it up ([`BackupAdoptVerb`]): its store is as it was,
/// and a release made with `--freeze` keeps its copy. A folder asking for a
/// backup is given another when one is next due, so the one removed for good is
/// that of a folder that says `backup="0s"`, or that somebody it refuses would
/// read ([`BackupReaders`]).
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BackupRemoveVerb(
	/// The folder.
	#[param]
	folder: FwdPath,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (backups, shut) =
		FolderBackup::declared(&cx.caller, Some(folder.clone()), false).await?;
	if !shut.is_empty() {
		bevybail!("{}", shut.join("\n"));
	}
	let mut lines = Vec::new();
	for backup in backups {
		lines.extend(backup.apply(BackupOp::Remove).await?);
	}
	Response::ok_text(lines.join("\n")).xok()
}

impl FolderBackup {
	/// The backups of the package `verb` is of, or the one of `folder`, once
	/// each has opened, and a line for each of them that could not be: of
	/// those asking to be backed up alone where `is_kept`.
	async fn declared(
		verb: &AsyncEntity,
		folder: Option<FwdPath>,
		is_kept: bool,
	) -> Result<(Vec<Self>, Vec<String>)> {
		// every folder has opened, or could not be, once this answers
		DocStoreQuery::resolve(verb).await?;
		let (found, shut) = verb
			.with_state::<(
				OwnPackageQuery,
				Query<(Entity, &DocFolder, &FolderState, Option<&Self>)>,
			), _>(move |verb, (packages, folders)| {
				let package = packages.package_root(verb).ok();
				let (mut found, mut shut) = (Vec::new(), Vec::new());
				for (entity, declared, state, backup) in &folders {
					if packages.package_root(entity).ok() != package
						|| folder
							.as_ref()
							.is_some_and(|folder| folder != &declared.path)
					{
						continue;
					}
					match state {
						FolderState::Shut(reason) => shut.push(format!(
							"{}: could not be opened: {reason}",
							declared.path
						)),
						_ => found.extend(
							backup
								.filter(|backup| !is_kept || backup.is_kept())
								.cloned(),
						),
					}
				}
				(found, shut)
			})
			.await?;
		if found.is_empty() && shut.is_empty() {
			bevybail!(
				"no folder here is backed up: declare one, ie `<DocFolder \
				 path=\"threads\" .. backup=\"1d\"/>`, in a package whose \
				 spaces this runtime may write to"
			);
		}
		(found, shut).xok()
	}
}

#[cfg(test)]
mod test {
	use super::FolderState;
	use crate::prelude::*;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;
	use beet_action::prelude::*;
	use beet_core::prelude::*;

	const SEED: FwdPath = fwd_path!("threads/lobby/index.md");
	const BESIDE: FwdPath = fwd_path!("index.md");
	const POST: FwdPath = fwd_path!("threads/lobby/posts/1.md");
	const LONG: FwdPath = fwd_path!("threads/lobby/posts/2.md");

	/// A package authoring [`SEED`], read from `pds`, run on `machine` and
	/// backed up `every` so often.
	async fn package(
		pds: &Pds,
		machine: &(TableStore, BlobStore),
		every: Duration,
	) -> (World, Entity) {
		package_of(pds, machine, DocFolder {
			path: fwd_path!("threads"),
			backup: every,
			..default()
		})
		.await
	}

	/// A folder read by `read`, backed up daily.
	fn read_by(read: &str) -> DocFolder {
		DocFolder {
			path: fwd_path!("threads"),
			read: Some(read.into()),
			..default()
		}
	}

	/// [`package`], its `folder` kept on `machine`.
	async fn package_of(
		pds: &Pds,
		machine: &(TableStore, BlobStore),
		folder: DocFolder,
	) -> (World, Entity) {
		let authored = DocStore::new(TableDocStore::temp());
		authored.create(&SEED, words("hello")).await.unwrap();
		authored.create(&BESIDE, words("a page")).await.unwrap();
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let root = world
			.spawn((
				PackageStore::root(BlobStore::temp()),
				LinkedRepo::new(
					pds.clone(),
					PackageName::parse("todos").unwrap(),
				),
				authored,
			))
			.id();
		let tables = world.spawn((ChildOf(root), machine.clone())).id();
		world.spawn((ChildOf(root), DocFolder {
			store: Some(tables),
			partition: DocPartition::Child,
			..folder
		}));
		(world, root)
	}

	/// [`package_of`] once its folder is open: its documents and what backs it
	/// up.
	async fn opened(
		pds: &Pds,
		machine: &(TableStore, BlobStore),
		folder: DocFolder,
	) -> (World, Entity, DocStore, FolderBackup) {
		let (mut world, root) = package_of(pds, machine, folder).await;
		let documents = world
			.run_async_local_then(async move |world: AsyncWorld| {
				DocStoreQuery::resolve(&world.entity(root)).await
			})
			.await
			.unwrap();
		if let Some(FolderState::Shut(reason)) =
			world.query_once::<&FolderState>().first()
		{
			panic!("the folder is shut: {reason}");
		}
		let backup = world.query_once::<&FolderBackup>()[0].clone();
		(world, root, documents, backup)
	}

	/// What [`BackupNowVerb`] answers in `world`.
	async fn back_up(world: &mut World, root: Entity) -> Result<String> {
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(world, now, "now").await
	}

	/// The repo of a group whose package space is read by its members.
	async fn of_group(repo: &BlobStore) -> Pds {
		let pds = local_in(repo.clone());
		pds.group_members(pds.did())
			.unwrap()
			.create_space()
			.await
			.unwrap();
		pds.package_space("todos")
			.unwrap()
			.create_package_space()
			.await
			.unwrap();
		pds
	}

	/// The files of `repo` holding `text` in a space of `type`.
	async fn holding(
		repo: &BlobStore,
		r#type: &Nsid,
		text: &str,
	) -> Vec<FwdPath> {
		let mut found = Vec::new();
		for path in repo.list().await.unwrap() {
			if path.as_str().contains(r#type.as_str())
				&& String::from_utf8_lossy(&repo.get(&path).await.unwrap())
					.contains(text)
			{
				found.push(path);
			}
		}
		found
	}

	/// Whether the space of the package's backups in `repo` holds `text`, and
	/// whether the package's own does.
	async fn holds(repo: &BlobStore, text: &str) -> (bool, bool) {
		let holds =
			async |r#type: Nsid| !holding(repo, &r#type, text).await.is_empty();
		(
			holds(SpaceRef::BACKUP).await,
			holds(SpaceRef::PACKAGE).await,
		)
	}

	/// A document kept in its row, and one too long for it.
	async fn plant(documents: &DocStore) {
		documents.set(&POST, words("a periwinkle")).await.unwrap();
		documents
			.set(&LONG, words("foxglove ".repeat(20_000)))
			.await
			.unwrap();
	}

	/// The tables and files a machine keeps, empty.
	fn machine() -> (TableStore, BlobStore) {
		(
			TableStore::new(InMemoryTableStore::new()),
			BlobStore::temp(),
		)
	}

	/// This runtime's own store, as a source directory keeps it.
	fn local() -> Pds { local_in(BlobStore::temp()) }

	fn local_in(store: BlobStore) -> Pds {
		let did = Did::parse(LinkedRepo::LOCAL_DID).unwrap();
		Pds::new(EmulatorPds::new(did, store))
	}

	fn folder() -> BackupOf {
		BackupOf::new(
			PackageName::parse("todos").unwrap(),
			fwd_path!("threads"),
		)
	}

	/// Whether the lobby of the latest backup in `pds` holds so many
	/// `documents`.
	async fn backed_up(pds: &Pds, documents: usize) -> bool {
		let space = pds.backup_space("todos").unwrap();
		let Ok(Some(backup)) = BackedUpTables::open(&space, &folder()).await
		else {
			return false;
		};
		let lobby = PartitionId::parse("lobby").unwrap();
		let tables = backup.partition(Some(&lobby)).await.unwrap();
		TableStore::new(tables)
			.scan(DocumentRecord::COLLECTION.as_str(), Scan::default())
			.await
			.is_ok_and(|page| page.rows.len() == documents)
	}

	/// A folder is seeded, backed up as it runs, and on another machine is
	/// what it was and not what it was authored with.
	#[beet_core::test]
	async fn a_lost_folder_comes_back() {
		let pds = local();
		let often = Duration::from_millis(20);
		let (mut world, root) = package(&pds, &machine(), often).await;
		let space = pds.clone();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.get::<Words>(&SEED).await?.xpect_some();
				documents.create(&POST, words("w".repeat(90_000))).await?;
				documents.remove(&SEED).await?;
				while !backed_up(&space, 1).await {
					time_ext::sleep_millis(5).await;
				}
				OK
			})
			.await
			.unwrap();
		drop(world);

		let (mut world, root) = package(&pds, &machine(), often).await;
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.get::<()>(&SEED).await?.xpect_none();
				documents
					.get::<Words>(&POST)
					.await?
					.unwrap()
					.0
					.len()
					.xpect_eq(90_000);
				OK
			})
			.await
			.unwrap();
	}

	/// A folder whose backup cannot be read stays shut, neither seeded nor
	/// begun empty: whatever was written there next would part from it. What is
	/// beside it is read as ever.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_unreadable_backup_opens_nothing() {
		let repo = BlobStore::temp();
		let daily = DocFolder::default().backup;
		let (mut world, root) =
			package(&local_in(repo.clone()), &machine(), daily).await;
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(&mut world, now, "now").await.unwrap();
		for path in repo.list().await.unwrap() {
			if path.as_str().contains(BackupRecord::COLLECTION.as_str()) {
				repo.insert(&path, "not a record").await.unwrap();
			}
		}

		let lost = machine();
		let (mut world, root) = package(&local_in(repo), &lost, daily).await;
		world
			.run_async_local_then(async move |world: AsyncWorld| {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.get::<Words>(&BESIDE).await?.xpect_some();
				documents.get::<Words>(&SEED).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`threads` could not be opened");
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(&mut world, now, "now")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("threads: could not be opened");
		TableDocStore::new(lost.0, DocBlobs::Store(BlobStore::temp()))
			.xmap(DocStore::new)
			.root()
			.wants_seed()
			.await
			.unwrap()
			.xpect_true();
	}

	/// A folder whose restore was cut short stays shut, and opens whole once
	/// the rest of its backup is had: never on the part that came.
	/// Whoever runs somebody else's release begins its folder with the copy it
	/// keeps, one cut short finished by the next run, and goes their own way:
	/// a later release's copy brings nothing.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_release_begins_its_folder() {
		let repo = BlobStore::temp();
		let name = PackageName::parse("todos").unwrap();
		let author = Did::parse("did:web:author.test").unwrap();
		let pds = Pds::new(EmulatorPds::new(author, repo.clone()))
			.package_space("todos")
			.unwrap();
		pds.create_package_space().await.unwrap();
		// the author's folder, what they first wrote there removed since
		let released_docs =
			TableDocStore::temp().with_partition(DocPartition::Child);
		let documents = DocStore::new(released_docs.clone());
		// as a folder is once opened, so nothing authored is brought in again
		documents
			.root()
			.set_seeded(SeededMark {
				seed: "authored".into(),
			})
			.await
			.unwrap();
		let attic = fwd_path!("attic/index.md");
		documents.create(&attic, words("the attic")).await.unwrap();
		let backup = TableBackup::of_documents(
			&released_docs,
			pds.clone(),
			BackupOf::new(name.clone(), fwd_path!("threads")),
		);
		let copy = async || {
			backup.run().await.unwrap();
			BackedUpTables::open(&pds, backup.folder())
				.await
				.unwrap()
				.unwrap()
				.root()
				.unwrap()
				.clone()
		};
		let post = fwd_path!("lobby/posts/1.md");
		documents.create(&post, words("a post")).await.unwrap();
		let released = copy().await;
		let late = fwd_path!("lobby/posts/2.md");
		documents.create(&late, words("a late one")).await.unwrap();
		let since = copy().await;

		let machine = machine();
		let open = async |root: Cid| {
			let (mut world, package) = package(&pds, &machine, default()).await;
			world.entity_mut(package).insert(
				LinkedRepo::new(pds.clone(), name.clone()).with_frozen(
					FrozenFolders([(fwd_path!("threads"), root)].into()),
				),
			);
			world
				.run_async_local_then(async move |world: AsyncWorld| {
					let documents =
						DocStoreQuery::resolve(&world.entity(package)).await?;
					let mut found = Vec::new();
					for path in [
						SEED,
						fwd_path!("threads/attic/index.md"),
						POST,
						fwd_path!("threads/lobby/posts/2.md"),
					] {
						found.push(documents.get::<()>(&path).await?.is_some());
					}
					found.xok::<BevyError>()
				})
				.await
		};
		// the lobby's rows as released are out of reach
		let mut lost = Vec::new();
		for path in repo.list().await.unwrap() {
			let bytes = repo.get(&path).await.unwrap();
			let text = String::from_utf8_lossy(&bytes);
			if text.contains("a post") && !text.contains("a late one") {
				repo.remove(&path).await.unwrap();
				lost.push((path, bytes));
			}
		}
		lost.len().xpect_eq(1);
		open(released.clone())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`threads` could not be opened");
		for (path, bytes) in lost {
			repo.insert(&path, bytes).await.unwrap();
		}
		for root in [released, since] {
			open(root)
				.await
				.unwrap()
				.xpect_eq(vec![false, true, true, false]);
		}
	}

	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_restore_cut_short_is_finished() {
		let repo = BlobStore::temp();
		let daily = DocFolder::default().backup;
		let attic = fwd_path!("threads/attic/index.md");
		let (mut world, root) =
			package(&local_in(repo.clone()), &machine(), daily).await;
		let path = attic.clone();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.create(&path, words("kept in the attic")).await?;
				documents.remove(&SEED).await?;
				documents.create(&POST, words("a post")).await?;
				OK
			})
			.await
			.unwrap();
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		answer(&mut world, now, "now").await.unwrap();
		drop(world);

		// what holds the lobby is out of reach
		let mut lost = Vec::new();
		for path in repo.list().await.unwrap() {
			let bytes = repo.get(&path).await.unwrap();
			if String::from_utf8_lossy(&bytes).contains("a post") {
				repo.remove(&path).await.unwrap();
				lost.push((path, bytes));
			}
		}
		lost.len().xpect_eq(1);
		let part = machine();
		let open = async |pds: Pds| {
			let (mut world, root) = package(&pds, &part, daily).await;
			let attic = attic.clone();
			world
				.run_async_local_then(async move |world: AsyncWorld| {
					let documents =
						DocStoreQuery::resolve(&world.entity(root)).await?;
					(
						documents.get::<()>(&SEED).await?.is_some(),
						documents.get::<()>(&attic).await?.is_some(),
						documents.get::<()>(&POST).await?.is_some(),
					)
						.xok::<BevyError>()
				})
				.await
		};
		open(local_in(repo.clone()))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`threads` could not be opened");
		for (path, bytes) in lost {
			repo.insert(&path, bytes).await.unwrap();
		}
		open(local_in(repo))
			.await
			.unwrap()
			.xpect_eq((false, true, true));
	}

	/// The verbs back a folder up now, and give up another store's backup.
	#[beet_core::test]
	async fn the_verbs_answer_an_operator() {
		let pds = local();
		let daily = DocFolder::default().backup;
		let first = machine();
		let (mut world, root) = package(&pds, &first, daily).await;
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				for text in ["a", "b"] {
					documents.set(&POST, words(text.repeat(90_000))).await?;
				}
				OK
			})
			.await
			.unwrap();
		answer(&mut world, now, "now")
			.await
			.unwrap()
			.xpect_starts_with("threads: ");
		answer(&mut world, now, "now")
			.await
			.unwrap()
			.xpect_eq("threads: unchanged");
		// each run sweeps what the folder's documents no longer name
		first
			.0
			.partition(DocKey::partition("lobby").unwrap())
			.unwrap()
			.tables()
			.await
			.unwrap()
			.iter()
			.any(|table| table == "unnamed_blobs")
			.xpect_true();
		answer(&mut world, now, "now?folder=notes")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no folder here is backed up");

		// a store that went its own way before it ever saw the backup
		let other = machine();
		DocStore::new(
			TableDocStore::new(
				other.0.clone(),
				DocBlobs::Store(BlobStore::temp()),
			)
			.with_partition(DocPartition::Child),
		)
		.root()
		.set_seeded(SeededMark {
			seed: "other".into(),
		})
		.await
		.unwrap();
		let (mut world, root) = package(&pds, &other, daily).await;
		let now = world.spawn((ChildOf(root), BackupNowVerb)).id();
		let adopt = world.spawn((ChildOf(root), BackupAdoptVerb)).id();
		let refused = answer(&mut world, now, "now").await.unwrap_err();
		refused.downcast_ref::<BackupUnrelated>().xpect_some();
		answer(&mut world, adopt, "adopt?folder=threads")
			.await
			.unwrap();
		answer(&mut world, now, "now").await.unwrap();
	}

	/// A group's folder is backed up whoever it says reads it, with nothing else
	/// written, and a lost store comes back from that.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_groups_folder_is_backed_up_whatever_it_says() {
		for read in [None, Some("nobody"), Some("role:admin")] {
			let repo = BlobStore::temp();
			let pds = of_group(&repo).await;
			let folder = DocFolder {
				read: read.map(Into::into),
				..read_by("")
			};
			let (mut world, root, documents, _) =
				opened(&pds, &machine(), folder.clone()).await;
			plant(&documents).await;
			back_up(&mut world, root).await.unwrap();
			holds(&repo, "a periwinkle").await.xpect_eq((true, false));
			holds(&repo, "foxglove").await.xpect_eq((true, false));

			let (_world, _, documents, _) =
				opened(&pds, &machine(), folder).await;
			for path in [POST, LONG] {
				documents.get::<Words>(&path).await.unwrap().xpect_some();
			}
		}
	}

	/// The runtime says a folder goes without a backup as it opens, and names
	/// one made earlier though the folder wants none.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_runtime_says_so_as_it_opens() {
		let (pds, machine) = (of_group(&BlobStore::temp()).await, machine());
		let opening = async |folder: DocFolder| {
			let log = TestLog::new();
			// a path no test logged beside this one has
			let (mut world, root) = package_of(&pds, &machine, DocFolder {
				path: fwd_path!("porch"),
				..folder
			})
			.await;
			// what the folder's opening asks is settled after it
			back_up(&mut world, root).await.ok();
			TemplatePending::settle_owned(&mut world).await;
			log.text()
		};
		opening(read_by("nobody"))
			.await
			.as_str()
			.xnot()
			.xpect_contains("`porch`");
		// the space is let in to since
		let mut policy = GroupPolicy::backup();
		policy.set_grant(RoleGrant::new(RoleId::MEMBER).with_read(true));
		pds.backup_space("todos")
			.unwrap()
			.update_space(SpacePolicy::of_group(&policy))
			.await
			.unwrap();
		opening(read_by("nobody"))
			.await
			.as_str()
			.xpect_contains("WARN")
			.xpect_contains("`porch` is not backed up")
			.xpect_contains("An earlier one is there");
		opening(DocFolder {
			backup: default(),
			..read_by("nobody")
		})
		.await
		.xpect_contains("an earlier backup of the folder `porch`");
	}

	/// The backup a folder has in its package's space moves to the space of its
	/// own as it is next backed up, a blob the store has lost since with it.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_earlier_backup_moves() {
		let repo = BlobStore::temp();
		let (pds, kept) = (of_group(&repo).await, machine());
		let (mut world, root, documents, backup) =
			opened(&pds, &kept, read_by("nobody")).await;
		plant(&documents).await;
		backup.earlier.run().await.unwrap();
		holds(&repo, "a periwinkle").await.xpect_eq((false, true));
		holds(&repo, "foxglove").await.xpect_eq((false, true));
		backup
			.readers
			.check()
			.await
			.unwrap_err()
			.to_string()
			.as_str()
			.xpect_contains("an earlier backup of the folder `threads`")
			.xpect_contains("beet backup/now");

		for path in kept.1.list().await.unwrap() {
			kept.1.remove(&path).await.unwrap();
		}
		back_up(&mut world, root).await.unwrap();
		holds(&repo, "a periwinkle").await.xpect_eq((true, false));
		holds(&repo, "foxglove").await.xpect_eq((true, false));
		back_up(&mut world, root)
			.await
			.unwrap()
			.xpect_eq("threads: unchanged");
		backup.readers.check().await.unwrap();

		let (_world, _, documents, _) =
			opened(&pds, &machine(), read_by("nobody")).await;
		for path in [POST, LONG] {
			documents.get::<Words>(&path).await.unwrap().xpect_some();
		}
	}

	/// The earlier backup stays until the one in the space of its own is there
	/// whole, whatever the move was cut short at, and the next run ends it.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_move_cut_short_is_finished() {
		let repo = BlobStore::temp();
		let (pds, kept) = (of_group(&repo).await, machine());
		let (mut world, root, documents, backup) =
			opened(&pds, &kept, read_by("nobody")).await;
		plant(&documents).await;
		backup.earlier.run().await.unwrap();
		let late = fwd_path!("threads/lobby/posts/3.md");
		documents.set(&late, words("a late one")).await.unwrap();

		// stopped once the space was made, then once the new one was written,
		// where a lost store begins from the later of the two
		backup.backup.pds().create_package_space().await.unwrap();
		backup.backup.run().await.unwrap();
		let (_world, _, documents, _) =
			opened(&pds, &machine(), read_by("nobody")).await;
		documents.get::<Words>(&late).await.unwrap().xpect_some();

		// a part of it lost is sent again, the earlier one there until it is
		for path in holding(&repo, &SpaceRef::BACKUP, "foxglove").await {
			repo.remove(&path).await.unwrap();
		}
		back_up(&mut world, root)
			.await
			.unwrap()
			.xpect_contains("is not removed");
		holds(&repo, "foxglove").await.xpect_eq((false, true));
		back_up(&mut world, root)
			.await
			.unwrap()
			.as_str()
			.xpect_contains("1 blobs sent")
			.xnot()
			.xpect_contains("is not removed");
		holds(&repo, "foxglove").await.xpect_eq((true, false));
		holds(&repo, "a periwinkle").await.xpect_eq((true, false));
		let (_world, _, documents, _) =
			opened(&pds, &machine(), read_by("nobody")).await;
		for path in [POST, LONG, late] {
			documents.get::<Words>(&path).await.unwrap().xpect_some();
		}
	}

	/// A store the earlier backup is not of begins no other beside it, until an
	/// operator gives that one up.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn another_stores_earlier_backup_is_not_replaced() {
		let repo = BlobStore::temp();
		let pds = of_group(&repo).await;
		// one that went its own way before there was a backup to begin from
		let other = machine();
		let (mut world, root, ..) =
			opened(&pds, &other, read_by("nobody")).await;
		let (_world, _, documents, backup) =
			opened(&pds, &machine(), read_by("nobody")).await;
		plant(&documents).await;
		backup.earlier.run().await.unwrap();

		back_up(&mut world, root)
			.await
			.unwrap_err()
			.downcast_ref::<BackupUnrelated>()
			.xpect_some();
		backed_up(&pds, 1).await.xpect_false();
		holds(&repo, "a periwinkle").await.xpect_eq((false, true));
		let adopt = world.spawn((ChildOf(root), BackupAdoptVerb)).id();
		answer(&mut world, adopt, "adopt?folder=threads")
			.await
			.unwrap();
		back_up(&mut world, root).await.unwrap();
		backed_up(&pds, 1).await.xpect_true();
		holds(&repo, "a periwinkle").await.xpect_eq((false, false));
	}

	/// A backup in the package's space restores a lost store though the folder
	/// refuses whoever reads it there, and an operator removes each there is.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn an_earlier_backup_restores_and_is_removed() {
		let repo = BlobStore::temp();
		let pds = of_group(&repo).await;
		let (_world, _, documents, backup) =
			opened(&pds, &machine(), read_by("nobody")).await;
		plant(&documents).await;
		backup.earlier.run().await.unwrap();

		let second = machine();
		let (_world, _, documents, backup) =
			opened(&pds, &second, read_by("nobody")).await;
		documents.get::<Words>(&POST).await.unwrap().xpect_some();
		backup.backup.pds().create_package_space().await.unwrap();
		backup.backup.run().await.unwrap();

		let unkept = DocFolder {
			backup: default(),
			..read_by("nobody")
		};
		// a store that may lack what it holds removes nothing
		let (mut world, root, ..) =
			opened(&pds, &machine(), unkept.clone()).await;
		let remove = world.spawn((ChildOf(root), BackupRemoveVerb)).id();
		answer(&mut world, remove, "remove?folder=threads")
			.await
			.unwrap_err()
			.downcast_ref::<BackupUnrelated>()
			.xpect_some();

		let (mut world, root, ..) = opened(&pds, &second, unkept).await;
		let remove = world.spawn((ChildOf(root), BackupRemoveVerb)).id();
		answer(&mut world, remove, "remove?folder=threads")
			.await
			.unwrap()
			.as_str()
			.xpect_contains("removed the backup of `threads`")
			.xpect_contains(SpaceRef::PACKAGE.as_str())
			.xpect_contains(SpaceRef::BACKUP.as_str());
		holds(&repo, "a periwinkle").await.xpect_eq((false, false));
		holds(&repo, "foxglove").await.xpect_eq((false, false));
		answer(&mut world, remove, "remove?folder=threads")
			.await
			.unwrap()
			.xpect_contains("no backup to be removed");
	}

	/// A group's backups on a server: an account signed in before a runtime
	/// asked for their space goes on where it was and begins none, signing in
	/// again moves them, and nobody but an admin reads them there.
	#[cfg(all(
		feature = "pds_host",
		feature = "server",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_groups_backups_are_its_admins() {
		let did = |did: &str| Did::parse(did).unwrap();
		let ada = did("did:plc:adaadaadaadaadaadaadaada");
		let bob = did("did:plc:bobbobbobbobbobbobbobbob");
		let garden = did("did:plc:gardengardengardengarden");
		let host = TestPds::spawn(ada.clone()).await;
		host.add_account(&bob).await;
		host.add_group(&garden, &ada).await.unwrap();
		let roster = GroupRoster::new(host.repo(&garden).await);
		roster.admit(&bob, vec![RoleId::MEMBER]).await.unwrap();
		let held =
			BackupSpaces::of(&host.repo(&garden).await, "todos").unwrap();
		let places = async || {
			let there = async |space: &Pds| {
				BackupSpaces::backup_in(space, &folder())
					.await
					.unwrap()
					.is_some()
			};
			(there(held.backups()).await, there(held.package()).await)
		};
		let scope = AtprotoOAuth::SCOPE
			.split_whitespace()
			.filter(|scope| !scope.contains(SpaceRef::BACKUP.as_str()))
			.collect::<Vec<_>>()
			.join(" ");
		let (before, _) = host.pds(&host.login_for(&garden, &scope).await);

		// none begins where it may not be, nor does a new store that may have
		// one
		let kept = machine();
		let (mut shut, shut_root) =
			package_of(&before, &kept, read_by("members")).await;
		back_up(&mut shut, shut_root)
			.await
			.unwrap_err()
			.to_string()
			.as_str()
			.xpect_contains("cannot be told")
			.xpect_contains("beet atproto/login");
		opened(&before, &kept, DocFolder {
			backup: default(),
			..read_by("members")
		})
		.await;
		let (mut world, root, documents, backup) =
			opened(&before, &kept, read_by("members")).await;
		plant(&documents).await;
		back_up(&mut world, root)
			.await
			.unwrap_err()
			.to_string()
			.as_str()
			.xpect_contains("`threads` is not backed up")
			.xpect_contains(garden.as_str())
			.xpect_contains("beet atproto/login");
		places().await.xpect_eq((false, false));

		// one there already goes on, as long as nobody the folder refuses
		// reads it
		backup.earlier.pds().create_package_space().await.unwrap();
		backup.earlier.run().await.unwrap();
		documents.set(&POST, words("a violet")).await.unwrap();
		back_up(&mut world, root)
			.await
			.unwrap()
			.as_str()
			.xpect_contains("rows, 1 files")
			.xpect_contains("is backed up at")
			.xpect_contains("beet atproto/login");
		places().await.xpect_eq((false, true));
		let (mut shut, shut_root, ..) =
			opened(&before, &kept, read_by("nobody")).await;
		back_up(&mut shut, shut_root)
			.await
			.unwrap_err()
			.to_string()
			.as_str()
			.xpect_contains("`threads` is not backed up")
			.xpect_contains("whoever holds `member`");
		let (_lost, _, documents, _) =
			opened(&before, &machine(), read_by("members")).await;
		documents
			.get::<Words>(&POST)
			.await
			.unwrap()
			.unwrap()
			.0
			.xpect_eq("a violet");

		let (signed_in, _) = host.pds(&host.login_as(&garden).await);
		let (mut world, root, ..) =
			opened(&signed_in, &kept, read_by("nobody")).await;
		back_up(&mut world, root)
			.await
			.unwrap()
			.xnot()
			.xpect_contains("is backed up at");
		places().await.xpect_eq((true, false));

		// an account let use the backups' space alone backs up there, naming a
		// blob it lost, and is told of the package's
		let scope = AtprotoOAuth::SCOPE
			.split_whitespace()
			.filter(|scope| !scope.contains(SpaceRef::PACKAGE.as_str()))
			.collect::<Vec<_>>()
			.join(" ");
		let (alone, _) = host.pds(&host.login_for(&garden, &scope).await);
		let (mut world, root, documents, backup) =
			opened(&alone, &kept, read_by("nobody")).await;
		documents
			.set(&LONG, words("marigold ".repeat(20_000)))
			.await
			.unwrap();
		for path in kept.1.list().await.unwrap() {
			kept.1.remove(&path).await.unwrap();
		}
		let report = backup.run().await.unwrap();
		report.tables.missing.len().xpect_eq(1);
		report.left.unwrap().xpect_contains("cannot be told");
		for (verb, says) in [
			(world.spawn((ChildOf(root), BackupAdoptVerb)).id(), [
				"gave up the backup of `threads`",
				"is not given up",
			]),
			(world.spawn((ChildOf(root), BackupRemoveVerb)).id(), [
				"removed the backup of `threads`",
				"is not removed",
			]),
		] {
			answer(&mut world, verb, "?folder=threads")
				.await
				.unwrap()
				.as_str()
				.xpect_contains(says[0])
				.xpect_contains(says[1]);
		}
		places().await.xpect_eq((false, false));
		documents
			.set(&LONG, words("foxglove ".repeat(20_000)))
			.await
			.unwrap();
		backup.run().await.unwrap();
		places().await.xpect_eq((true, false));

		// a member reads the package and no backup of it, nor does a role that
		// releases it, acting as the group
		let (member, _) = host.pds(&host.login_as(&bob).await);
		let releasing = RoleId::parse("releasing").unwrap();
		let members = held.package().group_members(&garden).unwrap();
		let role = releasing.rkey();
		let grant = async |permissions: Vec<SmolStr>| {
			members
				.put(&Rkeyed::new(role.clone(), RoleRecord {
					permissions,
					..default()
				}))
				.await
				.unwrap();
		};
		grant(vec![GroupPolicy::RELEASE.into()]).await;
		roster
			.admit(&bob, vec![RoleId::MEMBER, releasing])
			.await
			.unwrap();
		host.approve_as(&garden, &bob);
		let (releaser, _) = host.pds(&host.login_as(&garden).await);
		for (reader, reads) in
			[(&signed_in, true), (&member, false), (&releaser, false)]
		{
			let read = async |space: &Pds| {
				let space = space.scope().space_ref().unwrap().clone();
				reader
					.scoped(RepoScope::space(space, garden.clone()))
					.unwrap()
					.list_records(&BackupRecord::COLLECTION)
					.await
			};
			read(held.package()).await.unwrap().xpect_empty();
			read(held.backups())
				.await
				.is_ok_and(|backups| backups.len() == 1)
				.xpect_eq(reads);
		}

		// nor does that role's new store begin as if there were none
		let (mut world, root) =
			package_of(&releaser, &machine(), read_by("nobody")).await;
		back_up(&mut world, root)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot be told");

		// let in to read it, the role restores it and is told it writes none
		let reading = format!(
			"space:{}?skey=*&collection=*&action=read",
			SpaceRef::BACKUP
		);
		grant(vec![GroupPolicy::RELEASE.into(), reading.into()]).await;
		let (releaser, _) = host.pds(&host.login_as(&garden).await);
		let (mut world, root, documents, _) =
			opened(&releaser, &machine(), read_by("role:releasing")).await;
		documents.get::<Words>(&POST).await.unwrap().xpect_some();
		documents.set(&POST, words("a crocus")).await.unwrap();
		back_up(&mut world, root)
			.await
			.unwrap_err()
			.to_string()
			.as_str()
			.xpect_contains("`threads` is not backed up")
			.xpect_contains(SpaceRef::BACKUP.as_str());
	}

	/// What `verb` answers a request for `path`.
	async fn answer(
		world: &mut World,
		verb: Entity,
		path: &str,
	) -> Result<String> {
		world
			.entity_mut(verb)
			.call::<Request, Response>(Request::post(path))
			.await?
			.text()
			.await
	}
}
