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
/// ([`confirm`](Self::confirm)), and nothing a week after that PDS last let it
/// in, whatever kept it from saying so since.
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
/// word of a PDS goes on for that week, its person asked to let the runtime in
/// at the new one before anything reaches it ([`BackgroundGrant::is_moved`]).
/// A refusal that may be of a session this runtime lost the answer to, a
/// refresh being good once, takes nothing back either: nothing runs until the
/// person lets it in again.
///
/// What it acts by, that session and a vendor's token, is a secret of the
/// partition's ([`PartitionSecretStore`]), landing and leaving in one
/// transaction with what they agreed to.
#[derive(Debug, Clone)]
pub struct BackgroundAccount {
	/// The account.
	did: Did,
	/// The partition's own rows.
	tables: TableStore,
	/// The package's own, saying whose each vendor's name is, `None` where it
	/// has none and so answers no vendor.
	claims: Option<TableStore>,
	secrets: PartitionSecretStore,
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
	/// Whether the PDS let the runtime in no more and why is not known: where
	/// their account is could not be found out since, or [an answer was never
	/// heard](Self::is_unheard). Nothing runs until it is.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_refused: bool,
	/// The session last asked to be refreshed, digested.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub refreshing: Option<SmolStr>,
	/// Whether that one was asked for before, what came of it then never
	/// having been heard. A session is refreshed once, so a refusal after that
	/// may be of this runtime's own making.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_unheard: bool,
	/// The server that let the runtime in.
	pub issuer: SmolStr,
	/// The PDS the account was at then, which may be let in to by another
	/// server.
	pub pds: SmolStr,
}

/// How often one account was run for by itself in the hour it last was.
#[derive(
	Debug, Default, Clone, PartialEq, Serialize, Deserialize, TypePath,
)]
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

impl BackgroundGrant {
	/// How long the PDS is left alone after it was last asked, longer the
	/// longer it let nothing in.
	fn wait(&self) -> Duration {
		let silent = self.asked.millis() - self.confirmed.millis();
		(Duration::from_millis(silent.max(0) as u64) / 12).clamp(
			BackgroundAccount::ASK_AGAIN,
			BackgroundAccount::CONFIRM_EVERY,
		)
	}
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

	/// Forget some of what `tables` hold from too long before `now` to come
	/// again.
	async fn forget_old(tables: &TableStore, now: Timestamp) -> Result {
		let marks = tables.table::<Self>();
		let old = marks
			.scan_index(
				Self::BEGAN,
				IndexScan::default()
					.through([Value::from_serde(&(now - Self::KEPT))?])
					.limit(Self::FORGOTTEN),
			)
			.await?;
		for old in old.rows {
			marks.remove(old.key()).await?;
		}
		OK
	}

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
	/// Why one stops whose person took it back while its PDS was asked, which
	/// may have left a session behind.
	const TAKEN_BACK: &'static str = "they took it back meanwhile";
	/// The secret its session at the account's PDS is.
	const SESSION: &'static str = "atproto-session";
	/// How long what the PDS said stands.
	pub const CONFIRM_EVERY: Duration = Duration::from_hours(1);
	/// The path of the action copying an account's records, which is woken and
	/// never called.
	pub const COPY: &'static str = "background/copy";
	/// How long what changed waits to be copied.
	const COPY_EVERY: Duration = Duration::from_hours(1);
	/// How long a PDS that did not answer is left alone at first, later
	/// longer.
	const ASK_AGAIN: Duration = Duration::from_mins(5);
	/// The longest anything runs with no word of the account's PDS, or is
	/// held for one.
	pub const MOST_UNCONFIRMED: Duration = Duration::from_hours(7 * 24);
	/// The header marking a refusal to run anything for an account that lets
	/// nothing be done, whatever an action's own answer says.
	pub const NOT_LET: &'static str = "beet-not-let";
	/// The header marking a vendor's message refused by the account's host for
	/// now ([`HostTerms`]), which the vendor is not to send again.
	pub const NOT_NOW: &'static str = "beet-not-now";

	/// The account's part, over `tables`, its partition `id`, whose secrets
	/// `secret` seals and whose names at a vendor are `claims`' to say, the
	/// package's own.
	///
	/// ## Errors
	/// Errors where `id` is no account's partition.
	pub fn new(
		tables: TableStore,
		claims: Option<TableStore>,
		id: &PartitionId,
		secret: HostSecret,
		resolver: DidResolver,
	) -> Result<Self> {
		Self {
			did: RuntimeTableStore::account_of(id)?,
			secrets: PartitionSecretStore::new(
				tables.clone(),
				id.as_str(),
				secret,
			),
			tables,
			claims,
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
		StoredSecret::new(
			SecretStore::new(self.secrets.clone()),
			SecretRef::new(label.into()),
		)
	}

	/// Each vendor this runtime holds a token of the account's for.
	pub async fn vendors(&self) -> Result<Vec<SmolStr>> {
		let prefix = CallbackGate::token_label("");
		SecretStore::new(self.secrets.clone())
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

	/// What the account whose partition is `tables` agreed to, `None` where it
	/// did not.
	pub async fn grant_of(
		tables: &TableStore,
	) -> Result<Option<BackgroundGrant>> {
		tables.table::<BackgroundGrant>().get(Self::KEY).await
	}

	/// What they agreed to, `None` where they did not.
	pub async fn grant(&self) -> Result<Option<BackgroundGrant>> {
		Self::grant_of(&self.tables).await
	}

	/// The person agreed to `reason`, `session` being what their PDS let this
	/// runtime in with, ended again where it is of no use. What waited for them
	/// to runs from here.
	///
	/// ## Errors
	/// Errors where the session is another account's or lets this runtime do
	/// less than keep a copy of its records.
	pub async fn agree(
		&self,
		session: &AtprotoSession,
		reason: impl Into<SmolStr>,
	) -> Result {
		let before = self.session().await?;
		if let Err(err) = self.agree_by(session, reason.into()).await {
			self.end(Some(session.clone())).await;
			return Err(err);
		}
		self.end(before).await;
		OK
	}

	async fn agree_by(
		&self,
		session: &AtprotoSession,
		reason: SmolStr,
	) -> Result {
		if session.did != self.did {
			bevybail!(
				"`{}` agreed to what was asked of `{}`",
				session.did,
				self.did
			);
		}
		if !AtprotoOAuth::grants_copy(&session.scope) {
			bevybail!(
				"the PDS of {} let this runtime in for `{}`, which is not \
				 enough to keep a copy of its records there",
				self.did,
				session.scope
			);
		}
		let now = (self.clock)();
		let grant = BackgroundGrant {
			reason,
			agreed: now,
			confirmed: now,
			asked: now,
			is_moved: false,
			is_refused: false,
			refreshing: None,
			is_unheard: false,
			issuer: session.server.issuer.clone(),
			pds: self.resolver.resolve(&self.did).await?.pds_endpoint()?,
		};
		// one held from before what is agreed to now is of no token here
		if self.grant().await?.is_none() {
			self.forget_claims(None).await?;
		}
		let mut writes = vec![
			self.tables.table().put_write(grant, Precondition::Any)?,
			self.secrets.put_write(
				&SecretRef::new(Self::SESSION),
				&session.to_secret()?,
				SecretMeta::new(
					Some("this runtime's session at the account's PDS"),
					Some(SecretRoll::manual("agree to it again")),
				),
			)?,
		];
		let wakes = self.tables.table::<Wake>();
		for wake in wakes.scan_all(default()).await? {
			if wake.held.is_some() {
				writes
					.push(wakes.put_write(wake.released(), Precondition::Any)?);
			}
		}
		self.tables.apply(writes).await?;
		self.tables.kept().await
	}

	/// Answer what `vendor` posts for each of `names`, which `token` was just
	/// proven to act for there, keeping the token for as long as they agree.
	///
	/// ## Errors
	/// Errors with a [`BackgroundUnasked`] where they agreed to nothing, or
	/// took it back meanwhile.
	pub async fn connect(
		&self,
		vendor: &str,
		token: &SecretValue,
		names: &[SmolStr],
	) -> Result {
		let claims = self.claims.as_ref().ok_or_else(|| {
			bevyhow!(
				"a package answering a vendor keeps whose each name of the \
				 vendor's is in its own tables, and this one designates none: \
				 `<TableStore {{PackageTableStore}}>`"
			)
		})?;
		let grants = self.tables.table::<BackgroundGrant>();
		ConflictRetry::default()
			.run(|| async {
				let (grant, cid) = grants
					.get_with_cid(Self::KEY)
					.await?
					.ok_or(BackgroundUnasked)?;
				let writes = vec![
					grants.put_write(grant, Precondition::Matches(cid))?,
					self.secrets.put_write(
						&SecretRef::new(CallbackGate::token_label(vendor)),
						token.expose(),
						SecretMeta::new(
							Some("the account's token for a vendor"),
							Some(SecretRoll::manual(
								"connect the vendor again",
							)),
						),
					)?,
				];
				self.tables.apply(writes).await
			})
			.await?;
		CallbackClaim::give(claims, vendor, names, &self.did).await?;
		// stopped meanwhile, it had no name of the vendor's to give up yet
		if self.grant().await?.is_none() {
			self.forget_claims(None).await?;
			return Err(BackgroundUnasked.into());
		}
		OK
	}

	/// Give up every name it holds, at `vendor` alone where one is given.
	async fn forget_claims(&self, vendor: Option<&str>) -> Result {
		match &self.claims {
			Some(claims) => {
				CallbackClaim::forget(claims, vendor, &self.did).await
			}
			None => OK,
		}
	}

	/// Answer nothing more of `vendor`'s, its token dropped.
	pub async fn disconnect(&self, vendor: &str) -> Result {
		self.forget_claims(Some(vendor)).await?;
		let token = self.secret(CallbackGate::token_label(vendor));
		token
			.store()
			.delete(core::slice::from_ref(token.secret()))
			.await?;
		self.tables.kept().await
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
	/// no vendor's name is its any longer, every secret held for it is dropped,
	/// and the session at its PDS ended, though that be out of reach. Its
	/// records are untouched.
	pub async fn stop(&self) -> Result {
		let session = self.session().await?;
		// first, there being no telling later that any is left
		self.forget_claims(None).await?;
		let mut writes = self.secrets.clear_writes().await?;
		writes.extend([
			self.tables
				.table::<BackgroundGrant>()
				.remove_write(Self::KEY, Precondition::Any),
			self.tables
				.table::<BackgroundRuns>()
				.remove_write(Self::KEY, Precondition::Any),
		]);
		let wakes = self.tables.table::<Wake>();
		for wake in wakes.scan_all(default()).await? {
			writes.push(wakes.remove_write(wake.key(), Precondition::Any));
		}
		self.tables.apply(writes).await?;
		self.tables.kept().await?;
		self.end(session).await;
		OK
	}

	/// The session at the account's PDS, `None` where there is none to open.
	///
	/// ## Errors
	/// Errors where whether there is one could not be read.
	async fn session(&self) -> Result<Option<AtprotoSession>> {
		let secret = self.secret(Self::SESSION);
		match secret.get().await {
			Ok(Some(value)) => {
				match AtprotoSession::parse(&secret.describe(), value.expose())
				{
					Ok(session) => session.xsome().xok(),
					// one kept in another shape is as good as none
					Err(err) => {
						warn!("a session of {} is of no use: {err}", self.did);
						Ok(None)
					}
				}
			}
			Ok(None) => Ok(None),
			Err(err) if err.downcast_ref::<SecretUnopened>().is_some() => {
				warn!("{err}");
				Ok(None)
			}
			Err(err) => Err(err),
		}
	}

	/// The account's own PDS, as this runtime is let in there.
	///
	/// ## Errors
	/// Errors where it is not.
	pub async fn pds(&self) -> Result<Pds> {
		let auth = self.auth();
		let session = match self.session().await? {
			Some(session) if session.tokens().is_fresh((self.clock)()) => {
				session.xok()
			}
			Some(_) => auth.refresh().await,
			None => Err(BackgroundUnasked.into()),
		};
		let session = match session {
			Ok(session) => session,
			Err(err) => {
				// what that means is asked before anything more is run
				if OAuthSessionError::is_signed_out(&err)
					|| err.downcast_ref::<BackgroundUnasked>().is_some()
				{
					self.amend(|grant| grant.is_refused = true).await?;
				}
				return Err(err);
			}
		};
		Pds::new(
			XrpcPds::new(self.did.clone())
				.with_resolver(self.resolver.clone())
				// the person says where it is, and this host is not theirs
				.with_outbound(self.outbound())
				.with_auth(Some(auth))
				.with_granted(session.scope),
		)
		.xok()
	}

	/// How whatever the person says the address of is asked.
	fn outbound(&self) -> Outbound {
		Outbound::of(&self.resolver.plc_directory)
	}

	/// The session as a credential, which marks each refresh of it before it is
	/// asked for.
	fn auth(&self) -> AtprotoOAuth {
		let this = self.clone();
		AtprotoOAuth::new(self.did.clone(), self.secret(Self::SESSION))
			.with_clock(self.clock)
			.with_outbound(self.outbound())
			.with_before_refresh(move |session| {
				let this = this.clone();
				async move { this.mark_refresh(&session).await }
			})
	}

	/// Mark that `session` is about to be refreshed, kept before it is, since a
	/// machine lost between the two would ask with it again.
	///
	/// ## Errors
	/// Errors with a [`BackgroundUnasked`] where they took it back.
	async fn mark_refresh(&self, session: &AtprotoSession) -> Result {
		let token = session.tokens().refresh_token().unwrap_or_default();
		let digest =
			SmolStr::from(digest_ext::hex::<sha2::Sha256>(token.as_bytes()));
		self.amend(|grant| {
			grant.is_unheard = grant.refreshing.as_ref() == Some(&digest);
			grant.refreshing = Some(digest.clone());
		})
		.await?
		.map(|_| ())
		.ok_or_else(|| BackgroundUnasked.into())
	}

	/// `change` what they agreed to, answering it as it then stands, `None`
	/// where they took it back.
	async fn amend(
		&self,
		change: impl Fn(&mut BackgroundGrant),
	) -> Result<Option<BackgroundGrant>> {
		let grants = self.tables.table::<BackgroundGrant>();
		let grant = ConflictRetry::default()
			.run(|| async {
				let Some((mut grant, cid)) =
					grants.get_with_cid(Self::KEY).await?
				else {
					return Ok(None);
				};
				change(&mut grant);
				let write = grants
					.put_write(grant.clone(), Precondition::Matches(cid))?;
				self.tables.apply(vec![write]).await?;
				grant.xsome().xok()
			})
			.await?;
		self.tables.kept().await?;
		grant.xok()
	}

	/// What this runtime may do for the account by itself now, its PDS asked
	/// where that is due, all of it stopped where that says no.
	pub async fn confirm(&self) -> Result<BackgroundLeave> {
		let Some(grant) = self.grant().await? else {
			return BackgroundLeave::None.xok();
		};
		let now = (self.clock)();
		let is_past = now >= grant.confirmed + Self::MOST_UNCONFIRMED;
		let again = grant.asked + grant.wait();
		if grant.is_refused && now < again && !is_past {
			return BackgroundLeave::Later(again).xok();
		}
		let is_fresh = now < grant.confirmed + Self::CONFIRM_EVERY
			|| (grant.asked > grant.confirmed && now < again);
		if !is_past && (grant.is_moved || (is_fresh && !grant.is_refused)) {
			return BackgroundLeave::Run.xok();
		}
		if grant.is_moved {
			return self.stopped("its account moved a week ago").await;
		}
		let Some(grant) = self.amend(|grant| grant.asked = now).await? else {
			return BackgroundLeave::None.xok();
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
				Err(_) if is_past => {
					return self
						.stopped("its PDS said nothing for a week")
						.await;
				}
				Err(err)
					if err.downcast_ref::<BackgroundUnasked>().is_some() =>
				{
					return self.stopped(Self::TAKEN_BACK).await;
				}
				Err(err) => {
					debug!("{} is not asked for now: {err}", self.did);
					return match grant.is_refused {
						true => BackgroundLeave::Later(now + grant.wait()),
						false => BackgroundLeave::Run,
					}
					.xok();
				}
			},
		};
		// as the refresh left it
		let Some(grant) = self.grant().await? else {
			return self.stopped(Self::TAKEN_BACK).await;
		};
		let (kept, leave) = match is_let_in {
			true => (
				self.amend(|grant| {
					grant.confirmed = now;
					grant.is_refused = false;
				})
				.await?,
				BackgroundLeave::Run,
			),
			false => match self.is_gone_from(&grant).await {
				_ if is_past => {
					return self
						.stopped("its PDS has not let it in for a week")
						.await;
				}
				Ok(true) => (
					self.amend(|grant| {
						grant.is_moved = true;
						grant.is_refused = false;
					})
					.await?,
					BackgroundLeave::Run,
				),
				Ok(false) if !grant.is_unheard => {
					return self
						.stopped("its PDS lets this runtime in no more")
						.await;
				}
				// they may have taken it back, so nothing runs until it is known
				told => {
					match told {
						Err(err) => debug!(
							"where {} is could not be found out: {err}",
							self.did
						),
						Ok(_) => warn!(
							"{} is to let this runtime in again: an answer of \
							 its PDS never came",
							self.did
						),
					}
					(
						self.amend(|grant| grant.is_refused = true).await?,
						BackgroundLeave::Later(now + grant.wait()),
					)
				}
			},
		};
		match kept {
			Some(_) => leave.xok(),
			None => self.stopped(Self::TAKEN_BACK).await,
		}
	}

	/// Stop, there being no more to wait for, as `reason` says.
	async fn stopped(&self, reason: &str) -> Result<BackgroundLeave> {
		info!("nothing more is done for {}: {reason}", self.did);
		self.stop().await?;
		BackgroundLeave::Stopped.xok()
	}

	/// Whether the account is at another server than let this runtime in as
	/// `grant` says.
	async fn is_gone_from(&self, grant: &BackgroundGrant) -> Result<bool> {
		let document = self.resolver.resolve(&self.did).await?;
		if document.pds_endpoint()? == grant.pds {
			return false.xok();
		}
		let server = AuthorizationServer::discover_by(
			&document.pds_endpoint()?,
			Some(self.outbound()),
		)
		.await?;
		(server.issuer != grant.issuer).xok()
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
	pub async fn once<Fut: Future<Output = Result<Value>>>(
		&self,
		id: &str,
		func: impl FnOnce() -> Fut,
	) -> Result<OnceAnswer> {
		let marks = self.tables.table::<OnceMark>();
		let mark = OnceMark::new(id, (self.clock)());
		if let Some(held) = marks.get(mark.key()).await? {
			return held
				.answer
				.map_or(OnceAnswer::Unknown, OnceAnswer::Done)
				.xok();
		}
		OnceMark::forget_old(&self.tables, mark.began).await?;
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

	/// Finish what was run for the account in `scope`: where they took back
	/// what they agreed to amid it, no wake it asked for lands and whatever it
	/// left behind since is dropped, its records kept.
	pub async fn finish(&self, scope: &PartitionScope) -> Result {
		if self.grant().await?.is_some() {
			return OK;
		}
		let wakes = scope.store().table::<Wake>();
		for wake in wakes.scan_all(default()).await? {
			wakes.remove(wake.key()).await?;
		}
		self.stop().await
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
		OnceMark::forget_old(scope.store(), now).await?;
		marks.put(mark).await?;
		false.xok()
	}

	/// Copy `records`, this account's of `package`, to its own PDS, as a device
	/// of its would ([`AccountRuntime::copy`]), this runtime being the one at
	/// the records service `own`. One the account moved from since, which its
	/// devices could not tell, stops keeping them and does nothing more.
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
			if standing.term < active.term {
				if standing.is_keeping() {
					records.close(standing.term).await?;
				}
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
