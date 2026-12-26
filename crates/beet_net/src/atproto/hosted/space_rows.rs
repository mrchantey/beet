//! The rows an account keeps as the host of its spaces, and what it owes
//! others about them.
use crate::prelude::*;
use beet_core::prelude::*;

impl HostedAccount {
	/// The id of the next thing owed for it, later than every one before.
	pub fn next_owed(&mut self) -> Tid {
		*self.owed.insert(match self.owed {
			Some(last) => Tid::after(last),
			None => Tid::now(),
		})
	}
}

impl HostedSpace {
	/// Move it to its next revision, answering it.
	pub fn next_rev(&mut self) -> Tid {
		*self.rev.insert(match self.rev {
			Some(last) => Tid::after(last),
			None => Tid::now(),
		})
	}
}

/// A repo of a space the account created, wherever it is kept, as last heard
/// of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct HostedWriter {
	/// `<space>/<repo>`.
	pub path: SmolStr,
	/// The repo's owner.
	pub repo: Did,
	/// Its revision.
	pub rev: Tid,
	/// Its digest at that revision.
	pub data: Value,
	/// The space revision that recorded it.
	pub space_rev: Option<Tid>,
}

impl HostedWriter {
	/// The path of `repo`'s row in `space`.
	pub fn path_of(space: &SpaceRef, repo: &Did) -> SmolStr {
		format!("{}/{repo}", HostedSpace::path_of(space)).into()
	}

	/// The row of `writer` in `space`.
	pub fn new(space: &SpaceRef, writer: &WriterState) -> Self {
		Self {
			path: Self::path_of(space, &writer.repo),
			repo: writer.repo.clone(),
			rev: writer.repo_rev,
			data: Value::Bytes(writer.data.to_vec()),
			space_rev: writer.space_rev,
		}
	}

	/// The writer it is of.
	pub fn state(self) -> Result<WriterState> {
		WriterState {
			repo: self.repo,
			repo_rev: self.rev,
			data: self.data.as_bytes()?.try_into()?,
			space_rev: self.space_rev,
		}
		.xok()
	}
}

impl TableStoreRow for HostedWriter {
	fn table_name() -> SmolStr { "pds_writer".into() }
	fn key(&self) -> TableKey { self.path.clone().into() }
}

/// A syncer told of each change to a space the account created, for as long
/// as the credential it registered with lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedRegistration {
	/// `<space>/<hash of the endpoint and token>`, the two naming it
	/// together.
	pub path: SmolStr,
	/// The space.
	pub space: SpaceRef,
	/// Where it is told.
	pub endpoint: SmolStr,
	/// What it is told with, so it knows the space's host.
	pub token: SmolStr,
	/// When it lapses.
	pub expiry: Timestamp,
	/// Whether it has been told that it lapsed.
	pub lapsed: bool,
}

impl HostedRegistration {
	/// `registration` for `space` until `expiry`.
	pub fn new(
		space: &SpaceRef,
		registration: &SyncRegistration,
		expiry: Timestamp,
	) -> Self {
		Self {
			path: Self::path_of(space, registration),
			space: space.clone(),
			endpoint: registration.endpoint.clone(),
			token: registration.token.clone(),
			expiry,
			lapsed: false,
		}
	}

	/// The path of `registration`'s row.
	pub fn path_of(
		space: &SpaceRef,
		registration: &SyncRegistration,
	) -> SmolStr {
		let name = Cid::raw(
			format!("{} {}", registration.endpoint, registration.token)
				.as_bytes(),
		);
		format!("{}/{name}", HostedSpace::path_of(space)).into()
	}
}

impl TableStoreRow for HostedRegistration {
	fn table_name() -> SmolStr { "pds_registration".into() }
	fn key(&self) -> TableKey { self.path.clone().into() }
}

/// A credential the account issued to read a space it created, kept until it
/// lapses so it can be ended sooner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedCredential {
	/// Its `jti`.
	pub id: SmolStr,
	/// The space.
	pub space: SpaceRef,
	/// Whom it was issued to, `None` for a reader of a public space who did
	/// not say.
	pub reader: Option<Did>,
	/// The member of the group the reader is who asked in its name.
	#[serde(default)]
	pub approver: Option<Did>,
	/// When it lapses.
	pub expiry: Timestamp,
	/// Whether it was ended.
	pub revoked: bool,
}

impl TableStoreRow for HostedCredential {
	fn table_name() -> SmolStr { "pds_credential".into() }
	fn key(&self) -> TableKey { self.id.clone().into() }
}

/// A token asking for a space's credential in the account's name, kept until
/// it lapses so what is given for it is known to be the member's who asked,
/// where the account is a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedDelegation {
	/// Its `jti`.
	pub id: SmolStr,
	/// The member, `None` for the account itself.
	pub approver: Option<Did>,
	/// When it lapses.
	pub expiry: Timestamp,
}

impl TableStoreRow for HostedDelegation {
	fn table_name() -> SmolStr { "pds_delegation".into() }
	fn key(&self) -> TableKey { self.id.clone().into() }
}

/// Someone waiting to be let into the group the account is, told to nobody
/// but those who may let them in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedJoinRequest {
	/// What they asked.
	pub request: JoinRequest,
}

impl TableStoreRow for HostedJoinRequest {
	fn table_name() -> SmolStr { "pds_join_request".into() }
	fn key(&self) -> TableKey { self.request.member.as_str().into() }
}

/// Something in the queue of the group the account is, told to nobody but its
/// moderators.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedModSubject {
	/// It as the queue has it.
	pub view: SubjectView,
}

impl TableStoreRow for HostedModSubject {
	fn table_name() -> SmolStr { "pds_mod_subject".into() }
	fn key(&self) -> TableKey { self.view.subject.to_string().into() }
}

/// Something that happened to a [`HostedModSubject`], kept for as long as the
/// group is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedModEvent {
	/// What it was, and who did it.
	pub view: ModEventView,
}

impl TableStoreRow for HostedModEvent {
	fn table_name() -> SmolStr { "pds_mod_event".into() }
	fn key(&self) -> TableKey {
		format!("{}/{}", self.view.subject, self.view.event_id).into()
	}
}

/// When someone last asked the group's moderators to look at something, so
/// nobody asks without end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedReporter {
	/// Who asked.
	pub reporter: Did,
	/// Each time they did within the day, oldest first.
	pub asked: Vec<Timestamp>,
}

impl HostedReporter {
	const MINUTE: Duration = Duration::from_secs(60);
	const DAY: Duration = Duration::from_secs(24 * 60 * 60);
	/// How often one may ask within five minutes.
	const BURST: usize = 10;
	/// How often one may ask within a day.
	const DAILY: usize = 100;

	/// Ask once more at `now`, or when they may again.
	pub fn ask(&mut self, now: Timestamp) -> Result<(), Timestamp> {
		self.asked.retain(|asked| *asked + Self::DAY > now);
		// the last so many of a while hold off the next until the first of
		// them is as old as it
		let until = |most: usize, window: Duration| {
			let first = self.asked.len().checked_sub(most)?;
			let until = *self.asked.get(first)? + window;
			(until > now).then_some(until)
		};
		match until(Self::DAILY, Self::DAY)
			.max(until(Self::BURST, Self::MINUTE * 5))
		{
			Some(until) => Err(until),
			None => {
				self.asked.push(now);
				Ok(())
			}
		}
	}
}

impl TableStoreRow for HostedReporter {
	fn table_name() -> SmolStr { "pds_mod_reporter".into() }
	fn key(&self) -> TableKey { self.reporter.as_str().into() }
}

/// A token presented to the account that is never taken twice, or a
/// credential of another's space its host has ended: kept until it would
/// lapse anyway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct SpentToken {
	/// Its `jti`.
	pub id: SmolStr,
	/// When it lapses.
	pub expiry: Timestamp,
}

impl TableStoreRow for SpentToken {
	fn table_name() -> SmolStr { "pds_spent_token".into() }
	fn key(&self) -> TableKey { self.id.clone().into() }
}

/// How a message owed to another host is tried again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
	/// How often it was tried.
	pub attempts: u32,
	/// When it is next tried.
	pub due: Timestamp,
	/// When it is given up.
	pub until: Timestamp,
}

impl Delivery {
	/// A message tried now and again for `lifetime`.
	pub fn new(lifetime: Duration) -> Self {
		let now = Timestamp::now();
		Self {
			attempts: 0,
			due: now,
			until: now + lifetime,
		}
	}

	/// The delivery after a try that failed at `now`, each wait four times
	/// the last from a minute to six hours, `None` once it is given up.
	pub fn again(&self, now: Timestamp) -> Option<Self> {
		let wait = Duration::from_mins(1) * 4u32.pow(self.attempts.min(5));
		let due = now + wait.min(Duration::from_hours(6));
		(due < self.until).then(|| Self {
			attempts: self.attempts + 1,
			due,
			until: self.until,
		})
	}
}

/// News of a space owed to a syncer registered for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct OwedNotice {
	/// When it happened.
	pub id: Tid,
	/// Where it is told.
	pub endpoint: SmolStr,
	/// The body told, `com.atproto.space.notifySpaceUpdate`'s.
	pub body: Value,
	/// When it is tried.
	pub delivery: Delivery,
}

impl OwedNotice {
	/// `notice` owed to `registration`. A write is told once and best
	/// effort, the next saying where the space then stands; a deletion or a
	/// lapse has no next, so is tried for three days.
	pub fn new(
		id: Tid,
		registration: &HostedRegistration,
		notice: &SpaceNotice,
	) -> Self {
		Self {
			id,
			endpoint: registration.endpoint.clone(),
			body: value!({
				"space": (registration.space.to_string()),
				"token": (registration.token.as_str()),
				"update": (notice.to_value()),
			}),
			delivery: Delivery::new(match notice {
				SpaceNotice::RepoWrite { .. }
				| SpaceNotice::RepoRemoved { .. } => Duration::ZERO,
				_ => Duration::from_hours(72),
			}),
		}
	}
}

impl TableStoreRow for OwedNotice {
	fn table_name() -> SmolStr { "pds_owed_notice".into() }
	fn key(&self) -> TableKey { self.id.to_string().into() }
}

/// The account's repo in a space another created, owed to that space's host
/// at its latest revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct OwedUpdate {
	/// The space.
	pub space: SpaceRef,
	/// The repo's owner.
	pub repo: Did,
	/// Its revision.
	pub rev: Tid,
	/// Its digest.
	pub data: Value,
	/// When it is tried.
	pub delivery: Delivery,
}

impl OwedUpdate {
	/// `writer`'s repo owed to `space`'s host for a day, in place of any
	/// earlier revision.
	pub fn new(space: &SpaceRef, writer: &WriterState) -> Self {
		Self {
			space: space.clone(),
			repo: writer.repo.clone(),
			rev: writer.repo_rev,
			data: Value::Bytes(writer.data.to_vec()),
			delivery: Delivery::new(Duration::from_hours(24)),
		}
	}

	/// The repo as the space's host records it.
	pub fn writer(&self) -> Result<WriterState> {
		WriterState {
			repo: self.repo.clone(),
			repo_rev: self.rev,
			data: self.data.as_bytes()?.try_into()?,
			space_rev: None,
		}
		.xok()
	}
}

impl TableStoreRow for OwedUpdate {
	fn table_name() -> SmolStr { "pds_owed_update".into() }
	fn key(&self) -> TableKey {
		HostedWriter::path_of(&self.space, &self.repo).into()
	}
}

/// Credentials the account ended, owed to the host of a repo in the space so
/// it stops honoring them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct OwedRevocation {
	/// The space.
	pub space: SpaceRef,
	/// The owner of the repo whose host is told.
	pub repo: Did,
	/// When they were ended.
	pub id: Tid,
	/// Each credential's `jti`.
	pub credentials: Vec<SmolStr>,
	/// When it is tried.
	pub delivery: Delivery,
}

impl TableStoreRow for OwedRevocation {
	fn table_name() -> SmolStr { "pds_owed_revocation".into() }
	fn key(&self) -> TableKey { format!("{}/{}", self.id, self.repo).into() }
}

/// Leave for the host a group moves to, to pull it from here, the one row
/// [`migratePrepare`](GroupMoveMethod::PREPARE) replaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedExport {
	/// The MAC of the token it is pulled with.
	pub mac: SmolStr,
	/// When the token lapses.
	pub expiry: Timestamp,
	/// What the group held as it was given, so one written to since is not
	/// left behind in part.
	pub held: Cid,
}

impl HostedExport {
	/// The key of the one row.
	pub const KEY: &'static str = "self";
}

impl TableStoreRow for HostedExport {
	fn table_name() -> SmolStr { "pds_export".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// A group taken in whole from another host and not yet opened, the one row
/// of its kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedReceipt {
	/// When the last of it arrived.
	pub received: Timestamp,
}

impl HostedReceipt {
	/// The key of the one row.
	pub const KEY: &'static str = "self";
}

impl TableStoreRow for HostedReceipt {
	fn table_name() -> SmolStr { "pds_receipt".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}
