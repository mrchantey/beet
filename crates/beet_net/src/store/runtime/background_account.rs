//! [`BackgroundAccount`]: what an account let its package's runtime do while
//! none of its devices is on.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// One account's part in what its package does with every device off
/// ([`Background`]), over the partition the runtime keeps for it.
///
/// The person agrees by a sign in at their own PDS, by the runtime's own client
/// and for no more than the package's space ([`AtprotoOAuth::package_scope`]).
/// So the runtime is on the list their PDS keeps of what they let in, and is
/// stopped by being taken off it there as by [`stop`](Self::stop) here: nothing
/// runs an hour after it last asked without asking again
/// ([`confirm`](Self::confirm)).
///
/// ```mermaid
/// flowchart TD
/// 	due[Something is due] --> agreed{Did they agree?}
/// 	agreed -->|no| never[It does not run]
/// 	agreed -->|yes| hour{Has their PDS said so within the hour?}
/// 	hour -->|yes| run[It runs]
/// 	hour -->|no| ask[Its session there is refreshed]
/// 	ask -->|refreshed, or out of reach| run
/// 	ask -->|refused, their account being there still| stop[All of it stops]
/// 	ask -->|refused, their account being elsewhere| run
/// ```
///
/// An account that went to another PDS took nothing back, so what needs no
/// word of a PDS goes on, its person asked to let the runtime in at the new
/// one before anything reaches it ([`BackgroundGrant::is_moved`]).
///
/// What it acts by, that session and a vendor's token, is a secret of the
/// partition's ([`PartitionSecretStore`]).
#[derive(Debug, Clone)]
pub struct BackgroundAccount {
	/// The account.
	did: Did,
	/// The partition's own rows.
	tables: TableStore,
	secrets: SecretStore,
	resolver: DidResolver,
	clock: fn() -> Timestamp,
}

/// What a person agreed to, one row of their partition while they do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct BackgroundGrant {
	/// Why, as it was shown to them ([`Background::reason`]).
	pub reason: SmolStr,
	/// When they agreed.
	pub agreed: Timestamp,
	/// When their PDS last let the runtime in.
	pub confirmed: Timestamp,
	/// When it was last asked, whether or not it answered.
	pub asked: Timestamp,
	/// Whether their account went to another PDS, which has yet to let the
	/// runtime in.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_moved: bool,
	/// Whether the PDS let the runtime in no more and where their account is
	/// could not be found out since, so nothing runs until it is.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_refused: bool,
	/// The server that let the runtime in.
	pub issuer: SmolStr,
	/// The PDS the account was at then, which may be let in to by another
	/// server.
	pub pds: SmolStr,
}

/// How often one account was run for by itself in the hour it last was.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct BackgroundRuns {
	/// The hour, counted from the first of 1970.
	hour: i64,
	runs: u32,
}

/// What a runtime may do for an account by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundLeave {
	/// Nothing: they never agreed to any of it here.
	None,
	/// Nothing: they took it back, which was found out just now.
	Stopped,
	/// Whatever is due.
	Run,
	/// Nothing until this time, having run as often as it may in the hour or
	/// its PDS having refused it without a word of why.
	Later(Timestamp),
}

/// Something done outside the partition, which no transaction takes back,
/// marked before and after ([`BackgroundAccount::once`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct OnceMark {
	/// What it is known by, digested.
	id: SmolStr,
	/// When it began.
	began: Timestamp,
	/// What it answered, `None` where that is not known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	answer: Option<Value>,
}

/// What came of something done at most once ([`BackgroundAccount::once`]).
#[derive(Debug, Clone, PartialEq)]
pub enum OnceAnswer {
	/// It was done, now or by a run before this one, and answered this.
	Done(Value),
	/// It was begun and nobody heard whether it was done, so it is not tried
	/// again: say so, and let the person look.
	Unknown,
}

impl TableStoreRow for BackgroundGrant {
	fn table_name() -> SmolStr { "background_grant".into() }
	fn key(&self) -> TableKey { BackgroundAccount::KEY.into() }
}

impl TableStoreRow for BackgroundRuns {
	fn table_name() -> SmolStr { "background_runs".into() }
	fn key(&self) -> TableKey { BackgroundAccount::KEY.into() }
}

impl TableStoreRow for OnceMark {
	fn table_name() -> SmolStr { "background_once".into() }
	fn key(&self) -> TableKey { self.id.as_str().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::BEGAN, ["began"])]
	}
}

impl OnceMark {
	const BEGAN: &'static str = "began";
	/// How long one is kept, past which nothing sends the same again.
	const KEPT: Duration = Duration::from_hours(30 * 24);
	/// The most forgotten at a time.
	const FORGOTTEN: usize = 32;

	fn new(id: &str, now: Timestamp) -> Self {
		Self {
			id: digest_ext::hex::<sha2::Sha256>(id.as_bytes()).into(),
			began: now,
			answer: None,
		}
	}
}

impl BackgroundAccount {
	/// The one row of each of its tables.
	const KEY: &'static str = "self";
	/// The secret its session at the account's PDS is.
	const SESSION: &'static str = "atproto-session";
	/// How long what the PDS said stands.
	pub const CONFIRM_EVERY: Duration = Duration::from_hours(1);
	/// The path of the action copying an account's records, which is woken and
	/// never called.
	pub const COPY: &'static str = "background/copy";
	/// How long what changed waits to be copied.
	const COPY_EVERY: Duration = Duration::from_hours(1);
	/// How long a PDS that did not answer is left alone.
	const ASK_AGAIN: Duration = Duration::from_mins(5);

	/// The account `did`'s part, over `tables`, its partition `id`, whose
	/// secrets `secret` seals.
	///
	/// ## Errors
	/// Errors where `id` is no account's partition.
	pub fn new(
		tables: TableStore,
		id: &PartitionId,
		secret: HostSecret,
		resolver: DidResolver,
	) -> Result<Self> {
		Self {
			did: RuntimeTableStore::account_of(id)?,
			secrets: SecretStore::new(PartitionSecretStore::new(
				tables.clone(),
				id.as_str(),
				secret,
			)),
			tables,
			resolver,
			clock: Timestamp::now,
		}
		.xok()
	}

	/// The one `request`'s action acts for, where the account it runs for let
	/// the package work while its devices are off.
	///
	/// ## Errors
	/// Errors with a [`BackgroundUnasked`] where it did not.
	pub fn of(request: &Request) -> Result<Self> {
		request
			.extensions
			.get::<Self>()
			.cloned()
			.ok_or_else(|| BackgroundUnasked.into())
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The account.
	pub fn did(&self) -> &Did { &self.did }

	/// What this runtime holds for the account under `label`, ie a vendor's
	/// token: sealed, and gone as they take back what they agreed to.
	pub fn secret(&self, label: impl Into<SmolStr>) -> StoredSecret {
		StoredSecret::new(self.secrets.clone(), SecretRef::new(label.into()))
	}

	/// Each vendor this runtime holds a token of the account's for.
	pub async fn vendors(&self) -> Result<Vec<SmolStr>> {
		let prefix = CallbackGate::token_label("");
		self.secrets
			.list()
			.await?
			.iter()
			.filter_map(|held| {
				held.secret.label().strip_prefix(prefix.as_str())
			})
			.map(SmolStr::from)
			.collect::<Vec<_>>()
			.xok()
	}

	/// What they agreed to, `None` where they did not.
	pub async fn grant(&self) -> Result<Option<BackgroundGrant>> {
		self.tables
			.table::<BackgroundGrant>()
			.get(Self::KEY)
			.await
	}

	/// The person agreed to `reason`, `session` being what their PDS let this
	/// runtime in with. What waited for them to runs from here.
	///
	/// ## Errors
	/// Errors where the session is another account's.
	pub async fn agree(
		&self,
		session: &AtprotoSession,
		reason: impl Into<SmolStr>,
	) -> Result {
		if session.did != self.did {
			bevybail!(
				"`{}` agreed to what was asked of `{}`",
				session.did,
				self.did
			);
		}
		let before = self.session().await?;
		let roll = SecretRoll::manual("agree to it again");
		self.secrets
			.overwrite(
				&SecretRef::new(Self::SESSION),
				&session.to_secret()?,
				Some("this runtime's session at the account's PDS"),
				Some(roll),
			)
			.await?;
		let now = (self.clock)();
		let grant = BackgroundGrant {
			reason: reason.into(),
			agreed: now,
			confirmed: now,
			asked: now,
			is_moved: false,
			is_refused: false,
			issuer: session.server.issuer.clone(),
			pds: self.resolver.resolve(&self.did).await?.pds_endpoint()?,
		};
		let mut writes =
			vec![self.tables.table().put_write(grant, Precondition::Any)?];
		let wakes = self.tables.table::<Wake>();
		for wake in wakes.scan_all(default()).await? {
			if wake.held.is_some() {
				writes.push(
					wakes.put_write(wake.released(), Precondition::Any)?,
				);
			}
		}
		self.tables.apply(writes).await?;
		self.tables.kept().await?;
		self.end(before).await;
		OK
	}

	/// End `session` at its PDS, though that be out of reach.
	async fn end(&self, session: Option<AtprotoSession>) {
		if let Some(session) = session
			&& let Err(err) = session.end((self.clock)()).await
		{
			debug!("a session of {} lapses by itself: {err}", self.did);
		}
	}

	/// Do nothing more for the account by itself: what waited to be is forgotten,
	/// every secret held for it dropped, and the session at its PDS ended,
	/// though that be out of reach. Its records are untouched.
	pub async fn stop(&self) -> Result {
		let session = self.session().await?;
		let grants = self.tables.table::<BackgroundGrant>();
		let mut writes = vec![
			grants.remove_write(Self::KEY, Precondition::Any),
			self.tables
				.table::<BackgroundRuns>()
				.remove_write(Self::KEY, Precondition::Any),
		];
		let wakes = self.tables.table::<Wake>();
		for wake in wakes.scan_all(default()).await? {
			writes.push(wakes.remove_write(wake.key(), Precondition::Any));
		}
		self.tables.apply(writes).await?;
		let held = self.secrets.list().await?;
		self.secrets
			.delete(
				&held
					.into_iter()
					.map(|entry| entry.secret)
					.collect::<Vec<_>>(),
			)
			.await?;
		self.tables.kept().await?;
		self.end(session).await;
		OK
	}

	/// The session at the account's PDS, `None` where there is none to open.
	async fn session(&self) -> Result<Option<AtprotoSession>> {
		let secret = self.secret(Self::SESSION);
		match secret.get().await {
			Ok(Some(value)) => {
				AtprotoSession::parse(&secret.describe(), value.expose())
					.map(Some)
			}
			Ok(None) => Ok(None),
			// sealed by a secret this host has no more
			Err(err) => {
				warn!("{err}");
				Ok(None)
			}
		}
	}

	/// The account's own PDS, as this runtime is let in there.
	///
	/// ## Errors
	/// Errors where it is not.
	pub async fn pds(&self) -> Result<Pds> {
		let session =
			self.session().await?.ok_or(BackgroundUnasked)?;
		Pds::new(
			XrpcPds::new(self.did.clone())
				.with_resolver(self.resolver.clone())
				.with_auth(Some(self.auth()))
				.with_granted(session.scope),
		)
		.xok()
	}

	fn auth(&self) -> AtprotoOAuth {
		AtprotoOAuth::new(self.did.clone(), self.secret(Self::SESSION))
			.with_clock(self.clock)
	}

	/// What this runtime may do for the account by itself now, its PDS asked
	/// where that is due, all of it stopped where that says no.
	pub async fn confirm(&self) -> Result<BackgroundLeave> {
		let Some(grant) = self.grant().await? else {
			return BackgroundLeave::None.xok();
		};
		let now = (self.clock)();
		let again = grant.asked + Self::ASK_AGAIN;
		if grant.is_refused && now < again {
			return BackgroundLeave::Later(again).xok();
		}
		let is_fresh = now < grant.confirmed + Self::CONFIRM_EVERY
			|| (grant.asked > grant.confirmed && now < again);
		if grant.is_moved || (is_fresh && !grant.is_refused) {
			return BackgroundLeave::Run.xok();
		}
		let asked = BackgroundGrant {
			asked: now,
			..grant.clone()
		};
		// one refused before has no session left to ask with
		let is_let_in = match self.session().await? {
			None => false,
			Some(_) => match self.auth().refresh().await {
				// one left may let in what it did before for as long as it likes
				Ok(_) => match self.is_gone_from(&grant).await {
					Ok(is_gone) => !is_gone,
					Err(err) => {
						debug!("where {} is, is unknown: {err}", self.did);
						true
					}
				},
				Err(err) if OAuthSessionError::is_signed_out(&err) => false,
				Err(err) => {
					debug!("{} is not asked for now: {err}", self.did);
					self.keep(asked).await?;
					return BackgroundLeave::Run.xok();
				}
			},
		};
		if is_let_in {
			self.keep(BackgroundGrant {
				confirmed: now,
				is_refused: false,
				..asked
			})
			.await?;
			return BackgroundLeave::Run.xok();
		}
		match self.is_gone_from(&grant).await {
			Ok(true) => {
				self.keep(BackgroundGrant {
					is_moved: true,
					is_refused: false,
					..asked
				})
				.await?;
				BackgroundLeave::Run.xok()
			}
			Ok(false) => {
				info!("{} no longer lets this runtime in", self.did);
				self.stop().await?;
				BackgroundLeave::Stopped.xok()
			}
			// they may have taken it back, so nothing runs until it is known
			Err(err) => {
				debug!("where {} is could not be found out: {err}", self.did);
				self.keep(BackgroundGrant {
					is_refused: true,
					..asked
				})
				.await?;
				BackgroundLeave::Later(now + Self::ASK_AGAIN).xok()
			}
		}
	}

	/// Whether the account is at another server than let this runtime in as
	/// `grant` says.
	async fn is_gone_from(&self, grant: &BackgroundGrant) -> Result<bool> {
		let document = self.resolver.resolve(&self.did).await?;
		if document.pds_endpoint()? == grant.pds {
			return false.xok();
		}
		let outbound = Outbound::of(&self.resolver.plc_directory);
		let server = AuthorizationServer::discover_by(
			&document.pds_endpoint()?,
			Some(outbound),
		)
		.await?;
		(server.issuer != grant.issuer).xok()
	}

	async fn keep(&self, grant: BackgroundGrant) -> Result {
		self.tables.table().put(grant).await?;
		self.tables.kept().await
	}

	/// Count one run for the account by itself, of at most `most` in an hour:
	/// whether it may.
	pub async fn admit(&self, most: u32) -> Result<BackgroundLeave> {
		let leave = self.confirm().await?;
		if leave != BackgroundLeave::Run {
			return leave.xok();
		}
		const HOUR: i64 = 60 * 60;
		let hour = (self.clock)().secs().div_euclid(HOUR);
		let table = self.tables.table::<BackgroundRuns>();
		let runs = table
			.get(Self::KEY)
			.await?
			.filter(|held| held.hour == hour)
			.unwrap_or(BackgroundRuns { hour, runs: 0 });
		if runs.runs >= most {
			return BackgroundLeave::Later(Timestamp::from_secs(
				(hour + 1) * HOUR,
			))
			.xok();
		}
		table
			.put(BackgroundRuns {
				runs: runs.runs + 1,
				..runs
			})
			.await?;
		leave.xok()
	}

	/// Do `func`, which no transaction takes back, ie sending a message, at
	/// most once under `id`, whatever stops this runtime amid it: a run after
	/// one that was stopped is answered what that heard, or
	/// [`Unknown`](OnceAnswer::Unknown) where it heard nothing or no more than
	/// that something went wrong there.
	///
	/// ## Errors
	/// Errors where `func` was refused by whoever it asked, an [`HttpError`]
	/// of the four hundreds, so was not done and may be tried again.
	pub async fn once(
		&self,
		id: &str,
		func: impl AsyncFnOnce() -> Result<Value>,
	) -> Result<OnceAnswer> {
		let marks = self.tables.table::<OnceMark>();
		let mark = OnceMark::new(id, (self.clock)());
		if let Some(held) = marks.get(mark.key()).await? {
			return held
				.answer
				.map_or(OnceAnswer::Unknown, OnceAnswer::Done)
				.xok();
		}
		marks.put(mark.clone()).await?;
		// one a machine lost would be done again
		self.tables.kept().await?;
		match func().await {
			Ok(answer) => {
				marks
					.put(OnceMark {
						answer: Some(answer.clone()),
						..mark
					})
					.await?;
				OnceAnswer::Done(answer).xok()
			}
			Err(err)
				if err.downcast_ref::<HttpError>().is_some_and(|refused| {
					(400..500).contains(&refused.status_code.as_u16())
				}) =>
			{
				marks.remove(mark.key()).await?;
				Err(err)
			}
			Err(err) => {
				warn!("nobody heard whether `{id}` was done: {err}");
				OnceAnswer::Unknown.xok()
			}
		}
	}

	/// Whether `id` came before, marking that it did in the transaction of
	/// `scope`, its partition's, and what came too long ago to come again
	/// forgotten.
	pub async fn is_repeat(
		&self,
		scope: &PartitionScope,
		id: &str,
	) -> Result<bool> {
		let marks = scope.store().table::<OnceMark>();
		let now = (self.clock)();
		let mark = OnceMark::new(id, now);
		if marks.get(mark.key()).await?.is_some() {
			return true.xok();
		}
		let old = self
			.tables
			.table::<OnceMark>()
			.scan_index(
				OnceMark::BEGAN,
				IndexScan::default()
					.through([Value::from_serde(&(now - OnceMark::KEPT))?])
					.limit(OnceMark::FORGOTTEN),
			)
			.await?;
		for old in old.rows {
			marks.remove(old.key()).await?;
		}
		marks.put(mark).await?;
		false.xok()
	}

	/// Copy `records`, this account's of `package`, to its own PDS, as a device
	/// of its would ([`AccountRuntime::copy`]), this runtime being the one at
	/// the records service `own`. One the account moved from since, which its
	/// devices could not tell, stops keeping them.
	///
	/// ## Errors
	/// Errors where the account's PDS cannot be reached or refuses it.
	pub async fn copy(
		&self,
		records: &RuntimeRecords,
		package: &PackageAddress,
		own: &str,
	) -> Result {
		if self.grant().await?.is_none_or(|grant| grant.is_moved) {
			return OK;
		}
		let client = records.in_process(own);
		let service = SmolStr::from(own);
		let runtime = AccountRuntime::new(self.pds().await?, package, own)
			.with_reach(move |asked| match asked == service {
				true => client.clone(),
				false => RecordsClient::new(asked, |request| {
					let asked = request.path_string();
					Box::pin(async move {
						bevybail!("`{asked}` is another runtime's to answer")
					})
				}),
			});
		let active = runtime.active().await?;
		if active.service != own {
			let standing = records.standing().await?;
			if standing.is_keeping() && standing.term < active.term {
				records.close(standing.term).await?;
				records.kept().await?;
				self.stop().await?;
			}
			return OK;
		}
		let active = ActiveRuntime {
			service: active.service,
			term: active.term,
		};
		runtime.copy(&active).await.map(|_| ())
	}

	/// Ask for a copy of what `store`, its partition, has changed, an hour from
	/// now where none is asked for already.
	pub async fn ask_copy(&self, store: &TableStore) -> Result {
		let wakes = store.table::<Wake>();
		if wakes.get(Self::COPY).await?.is_some() {
			return OK;
		}
		let due = (self.clock)() + Self::COPY_EVERY;
		wakes.put(Wake::new(Self::COPY, due)).await.map(|_| ())
	}
}
