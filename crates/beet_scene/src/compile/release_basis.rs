//! [`ReleaseBasis`]: why a release takes the version it does.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a package is to its newest release, which its version follows from
/// ([`version`](Self::version)).
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let version = |text: &str| Version::parse(text).unwrap();
/// let basis = ReleaseBasis::Changed {
/// 	newest: version("0.2.3"),
/// 	changes: SurfaceDiff(vec![SurfaceChange {
/// 		level: ReleaseLevel::Break,
/// 		subject: "`Card.bsx`".into(),
/// 		change: "is no longer exported".into(),
/// 	}]),
/// };
/// // a declared version is a floor
/// basis.version(&version("0.1.0")).xpect_eq(version("0.3.0"));
/// basis.version(&version("1.0.0")).xpect_eq(version("1.0.0"));
/// basis
/// 	.to_string()
/// 	.xpect_eq("a break from 0.2.3\n  break: `Card.bsx` is no longer exported\n");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReleaseBasis {
	/// No release came before it.
	First,
	/// Its content is the newest release's, so it is that release.
	Unchanged {
		/// The newest release's version.
		newest: Version,
	},
	/// Its content differs from the newest release's.
	Changed {
		/// The newest release's version, one with no prerelease.
		newest: Version,
		/// Each change to what a dependent relies on, none for a fix.
		changes: SurfaceDiff,
	},
}

impl ReleaseBasis {
	/// What `body`, a package record's or a release's holding `files`, its
	/// scenes in `repo`, is to `newest`, the newest release and the repo holding it. A
	/// newest release that does not read is a break saying so, since nothing
	/// shows the two compatible.
	///
	/// ## Errors
	/// Errors when either repo cannot be read, or `body` does not read.
	pub async fn of(
		repo: &Pds,
		body: &EntityBodyRecord,
		files: &FileIndex,
		newest: Option<(&Pds, &RecordEntry)>,
	) -> Result<Self> {
		PackageContent::of(body, files)?;
		let Some((newest_repo, entry)) = newest else {
			return Self::First.xok();
		};
		let newest = PackageReleaser::version_of(entry)?;
		let before = match EntityBodyRecord::try_from(entry.value.clone()) {
			Ok(before) => Self::released(newest_repo, before).await?,
			Err(why) => Err(why),
		};
		match before {
			Ok((before, released)) => {
				Self::between(
					newest,
					(newest_repo, &before, &released),
					(repo, body, files),
				)
				.await
			}
			Err(why) => Self::unreadable(newest, why).xok(),
		}
	}

	/// What `after` is to `before`, the release at `newest`, each a body, its
	/// files and the repo holding its scenes. A release naming no root folder
	/// holds nothing to compare with, so it is a break saying so.
	///
	/// ## Errors
	/// Errors when either repo cannot be read, either body does not read, or
	/// a scene `after` names does not.
	pub async fn between(
		newest: Version,
		(before_repo, before, files_before): (
			&Pds,
			&EntityBodyRecord,
			&FileIndex,
		),
		(after_repo, after, files_after): (&Pds, &EntityBodyRecord, &FileIndex),
	) -> Result<Self> {
		if before.try_get::<RootFolder>()?.is_none() {
			return Self::unreadable(
				newest,
				bevyhow!("it names no root folder"),
			)
			.xok();
		}
		if PackageContent::of(before, files_before)?
			== PackageContent::of(after, files_after)?
		{
			return Self::Unchanged { newest }.xok();
		}
		match PackageSurface::read(before_repo, before, files_before).await? {
			Ok(before) => {
				let after =
					PackageSurface::read(after_repo, after, files_after)
						.await??;
				Self::Changed {
					newest,
					changes: SurfaceDiff::between(&before, &after).await,
				}
			}
			Err(why) => Self::unreadable(newest, why),
		}
		.xok()
	}

	/// A break from `newest`, which does not read for the reason `why`.
	fn unreadable(newest: Version, why: BevyError) -> Self {
		Self::Changed {
			newest,
			changes: SurfaceDiff::unreadable(why),
		}
	}

	/// The release `body` in `repo` and its files; the inner error says why
	/// one that can be reached does not read.
	///
	/// ## Errors
	/// Errors when `repo` cannot be read.
	async fn released(
		repo: &Pds,
		body: EntityBodyRecord,
	) -> Result<Result<(EntityBodyRecord, FileIndex)>> {
		if let Err(why) = body.try_get::<RootFolder>() {
			return Err(why).xok();
		}
		let files = match FolderStore::new(repo.clone()).files_of(&body).await {
			Ok(files) => files,
			Err(why) if why.is::<FolderMissing>() => return Err(why).xok(),
			Err(why) => return Err(why),
		};
		PackageContent::of(&body, &files)
			.map(|_| (body, files))
			.xok()
	}

	/// The version a release takes, `declared` a floor: the newest release's
	/// next for the level of what changed, or `declared` where that is
	/// higher, and the newest release's own where nothing changed.
	pub fn version(&self, declared: &Version) -> Version {
		match self {
			Self::First => declared.clone(),
			Self::Unchanged { newest } => newest.clone(),
			Self::Changed { newest, changes } => {
				newest.next(changes.level()).max(declared.clone())
			}
		}
	}
}

impl ReleaseBasis {
	/// Each change to what a dependent relies on, none where nothing they
	/// name changed.
	pub fn changes(&self) -> &[SurfaceChange] {
		match self {
			Self::First | Self::Unchanged { .. } => &[],
			Self::Changed { changes, .. } => &changes.0,
		}
	}

	/// The release a caret requirement on it leaves this one out of: the
	/// newest, where this breaks from it. None at `0.0.z`, whose caret range
	/// holds that one version alone, a fix left out as a break is.
	pub fn breaks_from(&self) -> Option<&Version> {
		match self {
			Self::Changed { newest, changes }
				if changes.level() == ReleaseLevel::Break
					&& (newest.major() > 0 || newest.minor() > 0) =>
			{
				Some(newest)
			}
			_ => None,
		}
	}

	/// What it is in a few words, ie `an addition to 0.2.3`.
	pub fn summary(&self) -> String {
		match self {
			Self::First => "the first release".into(),
			Self::Unchanged { newest } => format!("unchanged from {newest}"),
			Self::Changed { newest, changes } => match changes.level() {
				ReleaseLevel::Fix => format!("a fix to {newest}"),
				ReleaseLevel::Addition => format!("an addition to {newest}"),
				ReleaseLevel::Break => format!("a break from {newest}"),
			},
		}
	}
}

/// The [`summary`](ReleaseBasis::summary), then each change indented.
impl core::fmt::Display for ReleaseBasis {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		writeln!(f, "{}", self.summary())?;
		for change in self.changes() {
			writeln!(f, "  {change}")?;
		}
		Ok(())
	}
}

/// The release a package would be, made now, and why: what `beet check` and
/// `beet diff` answer before `beet release` makes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NextRelease {
	/// The package.
	pub package: PackageName,
	/// The version it would take, the newest release's own where nothing
	/// changed.
	pub version: Version,
	/// What the version follows from.
	pub basis: ReleaseBasis,
}

/// One line, ie `widgets@0.3.0, a break from 0.2.3`.
impl core::fmt::Display for NextRelease {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(
			f,
			"{}@{}, {}",
			self.package,
			self.version,
			self.basis.summary()
		)
	}
}
