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
	/// What `body`, a package record's or a release's with its scenes in
	/// `repo`, is to `newest`, the newest release and the repo holding it. A
	/// newest release that does not read is a break saying so, since nothing
	/// shows the two compatible.
	///
	/// ## Errors
	/// Errors when either repo cannot be read, or `body` does not read.
	pub async fn of(
		repo: &Pds,
		body: &EntityBodyRecord,
		newest: Option<(&Pds, &RecordEntry)>,
	) -> Result<Self> {
		PackageContent::of(body)?;
		let Some((newest_repo, entry)) = newest else {
			return Self::First.xok();
		};
		let newest = PackageReleaser::version_of(entry)?;
		match EntityBodyRecord::try_from(entry.value.clone())
			.and_then(|body| PackageContent::of(&body).map(|_| body))
		{
			Ok(before) => {
				Self::between(newest, (newest_repo, &before), (repo, body))
					.await
			}
			Err(why) => Self::Changed {
				newest,
				changes: SurfaceDiff::unreadable(why),
			}
			.xok(),
		}
	}

	/// What `after` is to `before`, the release at `newest`, each a body and
	/// the repo holding its scenes.
	///
	/// ## Errors
	/// Errors when either repo cannot be read, either body does not read, or
	/// a scene `after` names does not.
	pub async fn between(
		newest: Version,
		(before_repo, before): (&Pds, &EntityBodyRecord),
		(after_repo, after): (&Pds, &EntityBodyRecord),
	) -> Result<Self> {
		if PackageContent::of(before)? == PackageContent::of(after)? {
			return Self::Unchanged { newest }.xok();
		}
		let changes = match PackageSurface::read(before_repo, before).await? {
			Ok(before) => {
				let after = PackageSurface::read(after_repo, after).await??;
				SurfaceDiff::between(&before, &after).await
			}
			Err(why) => SurfaceDiff::unreadable(why),
		};
		Self::Changed { newest, changes }.xok()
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
