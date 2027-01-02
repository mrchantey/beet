//! This machine's own AWS identity, and the session that elevates it.

use crate::prelude::*;
use beet_core::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// The global document and the one pair it holds: **this machine's own AWS
/// identity**, tier 0c of the credential model.
///
/// It lives at `~/.config/beet/secrets.toml`, sealed, so a fresh machine gets it
/// from one copied file and one restored age key. It is
/// declared by no entry and nothing auto-loads it: [`AwsExec`] and
/// [`AdminSession`] open it on demand, signing in-process with the pair, or
/// mapping it onto the standard variable names for one child.
///
/// ## Why the records are not named for the standard variables
///
/// A name may live in only one document a launch loads, and every package's own
/// document already holds `AWS_ACCESS_KEY_ID`. Naming these the same would mean
/// a launch in any package either shadowing its AWS deploy credential with this
/// read-only pair or refusing to load. So they are named for whose they are,
/// and the mapping onto the standard names happens per child, where it is
/// visible.
pub struct AgentIdentity;

impl AgentIdentity {
	/// The record holding `beet-agent`'s access key id.
	pub const KEY_ID: &'static str = "BEET_AGENT_ACCESS_KEY_ID";
	/// The record holding its secret half.
	pub const KEY_SECRET: &'static str = "BEET_AGENT_SECRET_ACCESS_KEY";
	/// The iam user this pair belongs to, which also names its MFA device, so
	/// the device's arn is `mfa/beet-agent`.
	pub const USER: &'static str = "beet-agent";
	/// The role [`AdministratorAccess`](AdminSession) is attached to. Reachable
	/// from [`USER`](Self::USER) alone, and only with an MFA code.
	pub const ADMIN_ROLE: &'static str = "beet-admin";

	/// `~/.config/beet/secrets.toml`, beside the age identity that opens it.
	/// [`fs_ext::config_dir`] is `~/.config`, so the `beet` segment is ours to
	/// add, exactly as [`AgeIdentityFile`]'s own path constant does.
	pub fn path() -> Result<PathBuf> {
		fs_ext::config_dir().map(|dir| dir.join("beet").join("secrets.toml"))
	}

	/// The document, or the one instruction that produces it. Absence is a
	/// machine that has not been set up rather than an error to decode, so it
	/// says what to run.
	pub async fn handle() -> Result<SecretsHandle> {
		let path = Self::path()?;
		if !fs_ext::exists(&path)? {
			bevybail!(
				"no global document at `{}`, so this machine has no aws \
				identity of its own: copy the one that holds `{}` there, then \
				restore the age key that opens it",
				path.display(),
				Self::KEY_ID
			);
		}
		SecretsHandle::from_uri(&path.to_string_lossy())
	}

	/// The aws cli as `vars` and nothing else, the one child [`AwsExec`]
	/// spawns: each value redacted from any
	/// rendering of the command, the launch's own variables dropped, and an
	/// inherited profile and session token with them, since a long-lived pair
	/// beside a foreign token authenticates as nobody. Removals apply before
	/// additions, so a session's own token survives.
	pub fn aws<'a>(
		vars: &[(SmolStr, SmolStr)],
		args: impl IntoIterator<Item = &'a str>,
	) -> ChildProcess {
		vars.iter()
			.fold(ChildProcess::new("aws"), |process, (_, value)| {
				process.with_secret(value.clone())
			})
			.without_launch_env()
			.without_env("AWS_PROFILE")
			.without_env("AWS_SESSION_TOKEN")
			.with_args(args)
			.with_envs(vars.to_vec())
	}

	/// The global document's record `name`, opened on demand like the pair
	/// and handed to the caller alone, never to an environment. `None` when
	/// the document holds no such record.
	pub async fn record(name: &str) -> Result<Option<SecretValue>> {
		Self::handle()
			.await?
			.read()
			.await?
			.open(&AgeIdentityFile::require()?)?
			.get(name)
			.map(|secret| secret.value.clone())
			.xok()
	}

	/// `beet-agent`'s pair, read from the global document.
	///
	/// Reads the two records by name through the same narrowing
	/// [`SecretsExec`] uses, so a document missing one half says which rather
	/// than handing out half a credential.
	pub async fn credentials() -> Result<AwsCredentials> {
		let handle = Self::handle().await?;
		let pairs = SecretsExec::narrow(
			handle
				.read()
				.await?
				.open(&AgeIdentityFile::require()?)?
				.env_vars(),
			Some(&format!("{},{}", Self::KEY_ID, Self::KEY_SECRET)),
			&handle.describe(),
		)?;
		let value = |name: &str| {
			pairs
				.iter()
				.find(|(key, _)| key == name)
				.map(|(_, value)| value.expose())
				.ok_or_else(|| {
					bevyhow!("the global document holds no `{name}`")
				})
		};
		AwsCredentials::new(value(Self::KEY_ID)?, value(Self::KEY_SECRET)?)
			.xok()
	}
}

/// What [`AdminSession::read`] found on tmpfs.
#[derive(Debug, Clone)]
pub enum AdminSessionState {
	/// A session with time left on it.
	Live(AdminSession),
	/// One that has lapsed, and whose file has just been removed. Worth
	/// distinguishing from [`None`](Self::None) so a caller can say why the
	/// identity changed under it.
	Expired,
	/// No session, which is the normal state.
	None,
}

/// A live administrator session: the temporary credential
/// `sts:AssumeRole` minted, on tmpfs and nowhere else.
///
/// Stored under `$XDG_RUNTIME_DIR/beet/admin-session`, which is tmpfs on every
/// Linux desktop, so the session dies with the login session at the latest and
/// with its own expiry otherwise. Deliberately not the config directory: an
/// administrator credential that survives a reboot is a long-lived
/// administrator credential, which is the thing this whole model removes.
#[derive(Debug, Clone)]
pub struct AdminSession {
	/// The role's temporary credential, its expiry always set.
	credentials: AwsCredentials,
	/// When the grant lapses, as a unix second.
	expires: i64,
}

impl AdminSession {
	/// The session `credentials` is, refused when it carries no expiry or
	/// session token: an assumed role's credential always has both.
	pub fn new(credentials: AwsCredentials) -> Result<Self> {
		let (Some(expiry), Some(_)) =
			(credentials.expiry(), credentials.session_token())
		else {
			bevybail!(
				"an administrator session is a role's temporary credential, \
				with a session token and an expiry"
			);
		};
		Self {
			expires: expiry.secs(),
			credentials,
		}
		.xok()
	}

	/// The role's credential, to sign in-process with.
	pub fn credentials(&self) -> &AwsCredentials { &self.credentials }

	/// When the grant lapses, as a unix second.
	pub fn expires(&self) -> i64 { self.expires }

	/// Where the session is written, in its [`dir`](Self::dir).
	pub fn path() -> Result<PathBuf> {
		Self::dir()?.join(Self::SESSION_FILE).xok()
	}

	/// The session file's name in its [`dir`](Self::dir).
	const SESSION_FILE: &'static str = "admin-session";

	/// The private tmpfs directory the session, and the request that buys
	/// one, are written to: `$XDG_RUNTIME_DIR/beet`.
	pub fn dir() -> Result<PathBuf> {
		let Some(dir) = fs_ext::runtime_dir() else {
			bevybail!(
				"no `XDG_RUNTIME_DIR`, so there is no tmpfs to keep an \
				administrator session on, and it will not be written \
				anywhere that survives a reboot: run the command under `-- \
				<command>` instead, which keeps nothing"
			);
		};
		dir.join("beet").xok()
	}

	/// What is on tmpfs: a live session, one that has lapsed, or nothing.
	///
	/// A lapsed session is distinguished from none deliberately, and its file is
	/// removed either way. "Your session ran out" and "you never had one" have
	/// the same remedy but very different causes, and a caller that cannot tell
	/// them apart cannot explain why a command that worked a minute ago stopped.
	///
	/// A machine with no tmpfs to keep one on, ie a server nobody logged in
	/// to, has none.
	pub fn read() -> Result<AdminSessionState> {
		Self::read_in(fs_ext::runtime_dir())
	}

	/// [`read`](Self::read) beneath `runtime_dir`, where the machine has one.
	fn read_in(runtime_dir: Option<PathBuf>) -> Result<AdminSessionState> {
		match runtime_dir {
			Some(dir) => {
				Self::read_at(dir.join("beet").join(Self::SESSION_FILE))
			}
			None => AdminSessionState::None.xok(),
		}
	}

	/// [`read`](Self::read) the session at `path`, the seam a test points at
	/// a scratch directory: the real one may hold the operator's live grant.
	fn read_at(path: impl AsRef<Path>) -> Result<AdminSessionState> {
		let path = path.as_ref();
		if !fs_ext::exists(&path)? {
			return AdminSessionState::None.xok();
		}
		let body = fs_ext::read_to_string(&path)?;
		let field = |key: &str| {
			body.lines()
				.find_map(|line| line.strip_prefix(&format!("{key}=")))
				.map(str::trim)
		};
		let (Some(key_id), Some(secret), Some(token), Some(expires)) = (
			field("AWS_ACCESS_KEY_ID"),
			field("AWS_SECRET_ACCESS_KEY"),
			field("AWS_SESSION_TOKEN"),
			field("BEET_ADMIN_EXPIRES"),
		) else {
			// a truncated file is not a session, and keeping it would make
			// every later read fail the same way
			fs_ext::remove(&path)?;
			return AdminSessionState::None.xok();
		};
		let expires = expires.parse::<i64>().unwrap_or_default();
		let session = Self {
			credentials: AwsCredentials::new(key_id, secret)
				.with_session_token(token)
				.with_expiry(Timestamp::from_secs(expires)),
			expires,
		};
		// a session file anyone else can read is not one, and the age identity
		// path already refuses on the same rule
		if !fs_ext::is_private(&path)? {
			fs_ext::remove(&path)?;
			bevybail!(
				"the administrator session at `{}` was readable by more than \
				its owner, so it has been removed rather than used: `beet \
				admin` mints another",
				path.display()
			);
		}
		// further out than the role can grant means a clock that moved or a
		// file that was edited; either way it will fail as `ExpiredToken`, and
		// saying so beats announcing hours that do not exist
		if session.remaining_secs() > AdminSession::MAX_REMAINING {
			fs_ext::remove(&path)?;
			bevybail!(
				"the administrator session claims {} seconds left, beyond the \
				role's own ceiling, so the clock has moved or the file was \
				edited: removed, and `beet admin` mints another",
				session.remaining_secs()
			);
		}
		match session.remaining_secs() > 0 {
			true => AdminSessionState::Live(session).xok(),
			false => {
				fs_ext::remove(&path)?;
				AdminSessionState::Expired.xok()
			}
		}
	}

	/// The longest a grant can legitimately have left: the role's own
	/// `MaxSessionDuration`. Anything beyond it is a clock or an edit.
	const MAX_REMAINING: i64 = 43200;

	/// Seconds left on the grant, zero once it has lapsed.
	pub fn remaining_secs(&self) -> i64 {
		(self.expires - Timestamp::now().secs()).max(0)
	}

	/// Write the session to tmpfs through [`fs_ext::write_private`], which
	/// creates it `0600` in one `open` so there is no moment it is readable by
	/// anyone else, and creates the parent directory on the way.
	pub fn write(&self) -> Result { self.write_to(Self::path()?) }

	/// [`write`](Self::write) the session to `path`.
	fn write_to(&self, path: impl AsRef<Path>) -> Result {
		let path = path.as_ref();
		if let Some(parent) = path.parent() {
			fs_ext::create_dir_private(parent)?;
		}
		fs_ext::write_private(
			&path,
			format!(
				"AWS_ACCESS_KEY_ID={}\nAWS_SECRET_ACCESS_KEY={}\n\
				 AWS_SESSION_TOKEN={}\nBEET_ADMIN_EXPIRES={}\n",
				self.credentials.access_key_id(),
				self.credentials.secret_access_key(),
				self.credentials.session_token().unwrap_or_default(),
				self.expires
			),
		)?;
		OK
	}

	/// The three variables a child signing its own requests needs to act as
	/// the role (`tofu`, `docker`, `beet aws`).
	pub fn sdk_vars(&self) -> Vec<(SmolStr, SmolStr)> {
		self.credentials.env_vars()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A session `secs` from now, for the round trips below.
	fn session(secs: i64) -> AdminSession {
		AdminSession::new(
			AwsCredentials::new("ASIAEXAMPLE", "secrethalf")
				.with_session_token("sessiontoken")
				.with_expiry(Timestamp::from_secs(
					Timestamp::now().secs() + secs,
				)),
		)
		.unwrap()
	}

	/// The record names are not the standard ones, because a name lives in one
	/// document and every package's own already holds those.
	#[beet_core::test]
	fn the_records_are_not_the_standard_names() {
		AgentIdentity::KEY_ID.xpect_contains("BEET_AGENT");
		AgentIdentity::KEY_SECRET.xpect_contains("BEET_AGENT");
		// the collision this naming exists to avoid
		(AgentIdentity::KEY_ID != "AWS_ACCESS_KEY_ID").xpect_true();
		(AgentIdentity::KEY_SECRET != "AWS_SECRET_ACCESS_KEY").xpect_true();
	}

	/// The document is under `beet/`, not loose in `~/.config`.
	/// `fs_ext::config_dir` is the XDG directory rather than beet's own, and
	/// getting that wrong reports "no global document" on a machine that has
	/// one -- which reads as a setup problem rather than as a path bug.
	#[beet_core::test]
	fn the_document_is_under_the_beet_config_dir() {
		let path = AgentIdentity::path().unwrap();
		path.to_string_lossy()
			.as_ref()
			.xpect_contains("beet/secrets.toml");
		path.parent()
			.unwrap()
			.file_name()
			.unwrap()
			.to_string_lossy()
			.as_ref()
			.xpect_eq("beet");
	}

	/// The round trip, and the three states `read` distinguishes. Written
	/// against the real file rather than against the arithmetic, because the
	/// arithmetic was never the risky part: the mode of the file is, and so is
	/// a stale credential left on disk for the next reader to pick up.
	#[beet_core::test]
	fn a_session_round_trips_and_lapses() {
		// a scratch directory, never the real one, which may hold the
		// operator's live grant
		let dir = TempDir::new().unwrap();
		let path = dir.join("beet").join("admin-session");
		let live = session(600);
		live.write_to(&path).unwrap();
		// owner-only, with no window in which it was not
		fs_ext::is_private(&path).unwrap().xpect_true();
		match AdminSession::read_at(&path).unwrap() {
			AdminSessionState::Live(read) => {
				read.credentials().access_key_id().xpect_eq("ASIAEXAMPLE");
				read.credentials()
					.session_token()
					.xpect_eq(Some("sessiontoken"));
				(read.remaining_secs() > 590).xpect_true();
			}
			_ => panic!("a session with ten minutes left read as not live"),
		}
		// a lapsed one is Expired, and its file is GONE rather than left for
		// the next reader
		session(-1).write_to(&path).unwrap();
		matches!(
			AdminSession::read_at(&path).unwrap(),
			AdminSessionState::Expired
		)
		.xpect_true();
		fs_ext::exists(&path).unwrap().xpect_false();
		// and absence is None rather than an error
		matches!(
			AdminSession::read_at(&path).unwrap(),
			AdminSessionState::None
		)
		.xpect_true();
		// as it is on a machine with no tmpfs to keep one on
		matches!(
			AdminSession::read_in(None).unwrap(),
			AdminSessionState::None
		)
		.xpect_true();
		// a file claiming more than the role can grant is a moved clock
		session(43200 * 3).write_to(&path).unwrap();
		AdminSession::read_at(&path)
			.unwrap_err()
			.to_string()
			.xpect_contains("beyond the role's own ceiling");
		fs_ext::exists(&path).unwrap().xpect_false();
		// a truncated file is no session, not a panic
		fs_ext::write_private(&path, "AWS_ACCESS_KEY_ID=only\n").unwrap();
		matches!(
			AdminSession::read_at(&path).unwrap(),
			AdminSessionState::None
		)
		.xpect_true();
	}

	/// The three a child needs, token included: a role's credentials without it
	/// authenticate as nobody.
	#[beet_core::test]
	fn a_session_hands_over_all_three_variables() {
		session(600)
			.sdk_vars()
			.iter()
			.map(|(name, _)| name.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"AWS_ACCESS_KEY_ID",
				"AWS_SECRET_ACCESS_KEY",
				"AWS_SESSION_TOKEN",
			]);
	}
}
