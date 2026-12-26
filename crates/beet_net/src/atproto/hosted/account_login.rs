//! [`AccountLogins`]: how whoever is behind a hosted account proves it is
//! them.
use super::pds_host::*;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// The ways an account here may be signed in to, each a provider an account's
/// [`HostedLogin`] names: a password ([`PasswordLogin`]), or the sign in of
/// another account ([`AccountsLogin`], [`GroupLogin`]) for one no single person
/// is behind. An
/// account with none is signed in to by a code of its host's operator.
#[derive(Clone)]
pub struct AccountLogins(Vec<Arc<dyn AccountLoginProvider>>);

/// One way of signing in to an account.
pub trait AccountLoginProvider: 'static + Send + Sync {
	/// What an account's [`HostedLogin`] names it by.
	fn name(&self) -> &str;

	/// Who `proof` shows is signing in to `account`, `None` where it shows
	/// nobody who may.
	fn check(
		&self,
		account: HostedPds,
		login: HostedLogin,
		proof: LoginProof,
	) -> SendBoxedFuture<Result<Option<LoginApproval>>>;

	/// Take as long as [`check`](Self::check) does, for a name nobody here
	/// has.
	fn pretend(&self, _proof: &LoginProof) -> Result { OK }

	/// Whether an account signed in to so is one person's, who may be written
	/// to and choose a password by email. One of several is not: whichever of
	/// them had the address would take it from the others.
	fn is_personal(&self) -> bool { false }
}

/// What someone signing in shows.
#[derive(Clone, PartialEq, Eq)]
pub enum LoginProof {
	/// What they typed.
	Password(String),
	/// That they are signed in as another account, which whoever asks has
	/// proven.
	Account(Did),
}

/// Whoever may sign in to an account, found.
#[derive(Debug, Clone, PartialEq)]
pub struct LoginApproval {
	/// Who they are: the account itself, or the one they are signed in as.
	pub approver: Did,
	/// What the account's row is to hold from now on, where that changed.
	pub login: Option<HostedLogin>,
}

/// How one account is signed in to, a row of its own partition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedLogin {
	/// The [`AccountLoginProvider`] that checks it.
	pub provider: SmolStr,
	/// What that one keeps, nothing that could be guessed against.
	pub kept: Value,
	/// Random and another each time it is chosen anew, so whatever rested on
	/// the last is told from what rests on this.
	pub round: SmolStr,
}

impl HostedLogin {
	/// The key of the one row.
	pub const KEY: &'static str = "self";

	/// One newly chosen, which `provider` checks by what it `kept`.
	pub fn new(provider: &str, kept: Value) -> Result<Self> {
		Self {
			provider: provider.into(),
			kept,
			round: Es256Key::encode(&SecureRandom::new()?.bytes::<9>()).into(),
		}
		.xok()
	}
}

impl TableStoreRow for HostedLogin {
	fn table_name() -> SmolStr { "pds_login".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl core::fmt::Debug for LoginProof {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Password(_) => f.write_str("Password(..)"),
			Self::Account(did) => f.debug_tuple("Account").field(did).finish(),
		}
	}
}

impl core::fmt::Debug for AccountLogins {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_list()
			.entries(self.0.iter().map(|provider| provider.name()))
			.finish()
	}
}

impl Default for AccountLogins {
	fn default() -> Self {
		Self(vec![Arc::new(AccountsLogin), Arc::new(GroupLogin)])
	}
}

impl AccountLogins {
	/// Add `provider`, in place of one of its name.
	pub fn add(&mut self, provider: impl AccountLoginProvider) {
		self.0.retain(|held| held.name() != provider.name());
		self.0.push(Arc::new(provider));
	}

	/// The provider `name` is.
	pub fn get(&self, name: &str) -> Option<&Arc<dyn AccountLoginProvider>> {
		self.0.iter().find(|provider| provider.name() == name)
	}
}

/// Signs a person in by a password, kept by a [`PasswordVerifier`].
#[derive(Debug, Clone)]
pub struct PasswordLogin(pub PasswordVerifier);

impl PasswordLogin {
	/// What a [`HostedLogin`] of one names.
	pub const NAME: &'static str = "password";

	/// What to keep of a newly chosen `password`.
	///
	/// ## Errors
	/// Errors, in words for whoever chose it, where it is too short or long.
	pub fn login(
		verifier: &PasswordVerifier,
		password: &str,
	) -> Result<HostedLogin> {
		HostedLogin::new(
			Self::NAME,
			Value::from_serde(&verifier.keep(password)?)?,
		)
	}

	fn try_check(
		&self,
		did: &Did,
		login: HostedLogin,
		proof: LoginProof,
	) -> Result<Option<LoginApproval>> {
		let LoginProof::Password(password) = proof else {
			return Ok(None);
		};
		let approval = |login| LoginApproval {
			approver: did.clone(),
			login,
		};
		match self.0.check(&login.kept.clone().into_serde()?, &password)? {
			PasswordCheck::Wrong => None,
			PasswordCheck::Right => Some(approval(None)),
			PasswordCheck::Moved(kept) => Some(approval(Some(HostedLogin {
				kept: Value::from_serde(&kept)?,
				..login
			}))),
		}
		.xok()
	}
}

impl AccountLoginProvider for PasswordLogin {
	fn name(&self) -> &str { Self::NAME }

	fn check(
		&self,
		account: HostedPds,
		login: HostedLogin,
		proof: LoginProof,
	) -> SendBoxedFuture<Result<Option<LoginApproval>>> {
		let checked = self.try_check(PdsProvider::did(&account), login, proof);
		Box::pin(async move { checked })
	}

	fn pretend(&self, proof: &LoginProof) -> Result {
		if let LoginProof::Password(password) = proof {
			self.0.refuse(password)?;
		}
		OK
	}

	fn is_personal(&self) -> bool { true }
}

/// Signs someone in as an account because of who they are already signed in
/// as, one of those the account names. It has no password and needs no email.
#[derive(Debug, Default, Clone, Copy)]
pub struct AccountsLogin;

impl AccountsLogin {
	/// What a [`HostedLogin`] of one names.
	pub const NAME: &'static str = "accounts";

	/// The login of an account that each of `accounts` signs in to.
	pub fn login(accounts: &[Did]) -> Result<HostedLogin> {
		HostedLogin::new(Self::NAME, Value::from_serde(&accounts)?)
	}
}

impl AccountLoginProvider for AccountsLogin {
	fn name(&self) -> &str { Self::NAME }

	fn check(
		&self,
		_account: HostedPds,
		login: HostedLogin,
		proof: LoginProof,
	) -> SendBoxedFuture<Result<Option<LoginApproval>>> {
		Box::pin(async move {
			let LoginProof::Account(did) = proof else {
				return Ok(None);
			};
			login
				.kept
				.into_serde::<Vec<Did>>()?
				.contains(&did)
				.then_some(LoginApproval {
					approver: did,
					login: None,
				})
				.xok()
		})
	}
}

/// How often one thing may be tried over a while.
#[derive(Debug, Clone, Copy)]
pub(super) struct TryLimit {
	/// What is tried, telling its count from another's.
	name: &'static str,
	most: u32,
	window: Duration,
}

impl TryLimit {
	/// Proofs shown for one account.
	pub const SIGN_IN: Self = Self {
		name: "sign-in",
		most: 10,
		window: Duration::from_mins(15),
	};
	/// Proofs shown by one sign in, of who it is again.
	pub const AGAIN: Self = Self {
		name: "again",
		..Self::SIGN_IN
	};
	/// Codes sent to one address for whoever asks, none of them known: no
	/// more in a while than a code lasts, so one of those sent is still good
	/// however many a stranger asks for.
	pub const ASKED: Self = Self {
		name: "asked",
		most: 3,
		window: HostedCode::LIFETIME,
	};
	/// Codes sent to one address for accounts it was given as, none of them
	/// known to be its reader's.
	pub const CONFIRM: Self = Self {
		name: "confirm",
		..Self::MAIL
	};
	/// Codes sent for one account to the address it confirmed.
	pub const MAIL: Self = Self {
		name: "mail",
		most: 6,
		window: Duration::from_hours(1),
	};

	/// Refuse what was done too often at `now`, saying `why`, until
	/// `until`.
	pub fn exceeded(why: &str, until: Timestamp, now: Timestamp) -> BevyError {
		let wait = SpaceToken::secs(until)
			.saturating_sub(SpaceToken::secs(now))
			.max(1);
		PdsRefusal::new(
			"RateLimitExceeded",
			format!("{why}, try again in {} minutes", wait.div_ceil(60)),
		)
		.with_status(StatusCode::TOO_MANY_REQUESTS)
		.with_header("retry-after", wait.to_string())
		.into()
	}
}

/// How often one thing was tried lately, in the host's partition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedTries {
	/// The MAC of what is tried and on whom, which may be an address.
	pub mac: SmolStr,
	/// How often since it was first.
	pub count: u32,
	/// When the count begins again.
	pub expiry: Timestamp,
}

impl TableStoreRow for HostedTries {
	fn table_name() -> SmolStr { "pds_tries".into() }
	fn key(&self) -> TableKey { self.mac.clone().into() }
}

/// Someone who has shown they may sign in to an account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProvenSignIn {
	/// The account.
	pub did: Did,
	/// Who they are: the account itself, or the one they are signed in as.
	pub approver: SmolStr,
	/// Every other account whose sign in this one rests on
	/// ([`HostedSignIn::rests_on`]).
	pub rests_on: BTreeSet<Did>,
	/// What showed it.
	pub proof: SignInProof,
}

impl ProvenSignIn {
	/// `approver` let in to `did`, as `proof` showed.
	pub fn new(did: Did, approver: Did, proof: SignInProof) -> Self {
		Self {
			approver: approver.as_str().into(),
			rests_on: Some(approver)
				.into_iter()
				.filter(|approver| *approver != did)
				.collect(),
			did,
			proof,
		}
	}

	/// Whoever `did` is, on the word of whoever runs the host.
	pub fn operator(did: Did) -> Self {
		Self::new(did.clone(), did, SignInProof::Operator)
	}
}

/// The accounts of this host that a sign in to one of them let someone in to
/// ([`AccountsLogin`]), themselves or by way of another, kept before the sign
/// in there is, so what it let in elsewhere is found as its own sign ins end.
/// One that has ended since is named still.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct HostedApprovals {
	/// The account that approves.
	approver: Did,
	/// Those it let someone in to.
	accounts: BTreeSet<Did>,
}

impl TableStoreRow for HostedApprovals {
	fn table_name() -> SmolStr { "pds_approvals".into() }
	fn key(&self) -> TableKey { self.approver.as_str().into() }
}

/// What let a sign in be made. It has to stand still at the moment the sign
/// in is kept, so one checked against a password being changed is never kept
/// after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SignInProof {
	/// How the account is signed in to, by its [`round`](HostedLogin::round).
	Login(SmolStr),
	/// The app password of this MAC.
	AppPassword(SmolStr),
	/// Another sign in to the account, by id.
	SignIn(SmolStr),
	/// Whoever runs the host, themself or by a code of theirs.
	Operator,
}

impl PdsHost {
	/// Whoever `proof` shows is signing in as `name`, a handle, a did or an
	/// address an account confirmed. Tries are counted for each account, or
	/// text that is no account's name, and a wrong one is answered as one for
	/// nobody.
	///
	/// ## Errors
	/// Errors with `AuthenticationRequired` where it shows nobody who may,
	/// and `RateLimitExceeded` once too many did.
	pub async fn sign_in(
		&self,
		name: &str,
		proof: LoginProof,
	) -> Result<ProvenSignIn> {
		self.sign_in_from(name, proof, None).await
	}

	/// [`sign_in`](Self::sign_in) from `browser`, the mark of one this account
	/// was signed in to before, whose tries are counted by themselves: a
	/// stranger's wrong guesses never keep out whoever is at it.
	pub(super) async fn sign_in_from(
		&self,
		name: &str,
		proof: LoginProof,
		browser: Option<(Did, SmolStr)>,
	) -> Result<ProvenSignIn> {
		let found = self.find_person(name).await.ok();
		// already signed in to, so there is nothing to guess, and counting it
		// would let a stranger's guesses keep out everyone who may
		if let (Some(did), LoginProof::Account(_)) = (&found, &proof) {
			return self
				.check_login(did, proof)
				.await?
				.ok_or_else(Self::no_sign_in);
		}
		let who = match (&found, browser) {
			(Some(did), Some((known, mark))) if *did == known => {
				format!("{did} {mark}")
			}
			// counted apart from the account's name, or running one out would
			// tell whose address it is
			(Some(did), _) if !MailAddress::is_named(name) => did.to_string(),
			_ => name.trim().to_lowercase(),
		};
		self.count_try(TryLimit::SIGN_IN, &who).await?;
		let proven = match found {
			Some(did) => self.check_login(&did, proof).await?,
			None => {
				self.pretend(&proof)?;
				None
			}
		}
		.ok_or_else(Self::no_sign_in)?;
		self.forget_tries(TryLimit::SIGN_IN, &who).await?;
		proven.xok()
	}

	/// Have whoever is signed in to `did` by `sign_in` show again that they
	/// know its `password`, where it has one.
	pub(super) async fn prove_again(
		&self,
		did: &Did,
		sign_in: &str,
		password: &str,
	) -> Result {
		if self.login(did).await?.is_none() {
			return OK;
		}
		let who = format!("{did} {sign_in}");
		self.count_try(TryLimit::AGAIN, &who).await?;
		let proof = LoginProof::Password(password.to_string());
		self.check_login(did, proof).await?.ok_or_else(|| {
			PdsRefusal::unauthorized(
				"AuthenticationRequired",
				"that is not the password you have",
			)
		})?;
		self.forget_tries(TryLimit::AGAIN, &who).await
	}

	/// Keep `sign_in`, one to `did` that `proof` let be made, if it stands
	/// still.
	///
	/// ## Errors
	/// Errors as a wrong proof does where it no longer does.
	pub(super) async fn keep_sign_in(
		&self,
		did: &Did,
		sign_in: &HostedSignIn,
		proof: &SignInProof,
	) -> Result {
		for approver in &sign_in.rests_on {
			self.note_approval(approver, did).await?;
		}
		let account = self.account(did).await?;
		let rows = account.rows();
		ConflictRetry::default()
			.run(|| async {
				let mut writes = Self::standing(rows, proof).await?;
				writes.push(
					rows.table()
						.put_write(sign_in.clone(), Precondition::Absent)?,
				);
				rows.apply(writes).await
			})
			.await
	}

	/// Note that a sign in to `did` rests on one to `approver`.
	async fn note_approval(&self, approver: &Did, did: &Did) -> Result {
		let table = self.rows().table::<HostedApprovals>();
		ConflictRetry::default()
			.run(|| async {
				let held = table.get_with_cid(approver.as_str()).await?;
				let (mut row, precondition) = match held {
					Some((row, cid)) => (row, Precondition::Matches(cid)),
					None => (
						HostedApprovals {
							approver: approver.clone(),
							accounts: default(),
						},
						Precondition::Absent,
					),
				};
				if row.accounts.insert(did.clone()) {
					table.put_if(row, precondition).await?;
				}
				OK
			})
			.await
	}

	/// The writes that change nothing and land only while `proof` stands, for
	/// what rests on it to land beside.
	pub(super) async fn standing(
		rows: &TableStore,
		proof: &SignInProof,
	) -> Result<Vec<TableWrite>> {
		async fn unchanged<T: TableStoreRow>(
			rows: &TableStore,
			key: &str,
			stands: impl FnOnce(&T) -> bool,
		) -> Result<TableWrite> {
			let table = rows.table::<T>();
			let (row, cid) = table
				.get_with_cid(key)
				.await?
				.filter(|(row, _)| stands(row))
				.ok_or_else(|| {
					PdsRefusal::unauthorized(
						"AuthenticationRequired",
						"what let this sign in be made has ended, so sign in \
						 again",
					)
				})?;
			table.put_write(row, Precondition::Matches(cid))
		}
		match proof {
			SignInProof::Login(round) => {
				unchanged::<HostedLogin>(rows, HostedLogin::KEY, |login| {
					login.round == *round
				})
				.await?
			}
			SignInProof::AppPassword(mac) => {
				unchanged::<HostedAppPassword>(rows, mac, |_| true).await?
			}
			SignInProof::SignIn(id) => {
				let now = Timestamp::now();
				unchanged::<HostedSignIn>(rows, id, |held| held.expiry > now)
					.await?
			}
			SignInProof::Operator => return Ok(Vec::new()),
		}
		.xvec()
		.xok()
	}

	/// The refusal of a sign in, which never says whether the name or the
	/// proof was wrong.
	pub(super) fn no_sign_in() -> BevyError {
		PdsRefusal::unauthorized(
			"AuthenticationRequired",
			"no account here signs in with that name and password",
		)
		.into()
	}

	fn pretend(&self, proof: &LoginProof) -> Result {
		match self.options().logins.get(PasswordLogin::NAME) {
			Some(provider) => provider.pretend(proof),
			None => OK,
		}
	}

	async fn check_login(
		&self,
		did: &Did,
		proof: LoginProof,
	) -> Result<Option<ProvenSignIn>> {
		let account = self.account(did).await?;
		let table = account.rows().table::<HostedLogin>();
		let held = table.get_with_cid(HostedLogin::KEY).await?;
		let provider = held
			.as_ref()
			.and_then(|(login, _)| self.options().logins.get(&login.provider));
		let (Some((login, cid)), Some(provider)) = (held, provider) else {
			self.pretend(&proof)?;
			return Ok(None);
		};
		let round = login.round.clone();
		let checked =
			provider.check(account.clone(), login, proof.clone()).await;
		let approval = match checked {
			Ok(approval) => approval,
			// theirs to mend who runs this, ie by a key put back, and never
			// told apart by whoever is trying names
			Err(err) => {
				error!("{did} cannot be signed in to: {err}");
				self.pretend(&proof)?;
				None
			}
		};
		if let Some(login) = approval
			.as_ref()
			.and_then(|approval| approval.login.clone())
		{
			// one changed meanwhile is newer than this
			match table.put_if(login, Precondition::Matches(cid)).await {
				Err(err) if !TableError::is_conflict(&err) => return Err(err),
				_ => {}
			}
		}
		approval
			.map(|approval| {
				ProvenSignIn::new(
					did.clone(),
					approval.approver,
					SignInProof::Login(round),
				)
			})
			.xok()
	}

	/// How `did` is signed in to, `None` for an account that is only by a
	/// code of the operator's.
	pub async fn login(&self, did: &Did) -> Result<Option<HostedLogin>> {
		self.account(did)
			.await?
			.rows()
			.table::<HostedLogin>()
			.get(HostedLogin::KEY)
			.await
	}

	/// Refuse to write to `did`, or let it choose a password by email, where
	/// it is signed in to as [others](AccountLoginProvider::is_personal).
	pub async fn check_personal(&self, did: &Did) -> Result {
		let Some(login) = self.login(did).await? else {
			return OK;
		};
		match self.options().logins.get(&login.provider) {
			Some(provider) if provider.is_personal() => OK,
			_ => Err(PdsRefusal::forbidden(
				"NotAuthorized",
				"this account is signed in to by the accounts of its people, \
				 so has no address or password of its own",
			)
			.into()),
		}
	}

	/// Sign in to `did` by `login` from now on, ending every sign in to it
	/// but `kept` and every app password: whoever had the last way in has
	/// none.
	pub async fn set_login(
		&self,
		did: &Did,
		login: HostedLogin,
		kept: Option<&str>,
	) -> Result {
		if self.options().logins.get(&login.provider).is_none() {
			bevybail!("this host signs nobody in by `{}`", login.provider);
		}
		let account = self.account(did).await?;
		let rows = account.rows();
		// in this order, each is kept only while the one before it stands
		rows.table().put(login).await?;
		self.end_own_sign_ins(did, kept).await?;
		let passwords = rows.table::<HostedAppPassword>();
		for row in passwords.get_all().await? {
			self.remove_app_password(did, &row.name).await?;
		}
		// last, being the one part that rests on other accounts' tables
		self.end_approved(did).await?;
		self.forget_tries(TryLimit::SIGN_IN, did.as_str()).await?;
		match self.email(did).await?.address {
			Some(address) => {
				let address = address.as_str().to_lowercase();
				self.forget_tries(TryLimit::SIGN_IN, &address).await
			}
			None => OK,
		}
	}

	/// [`set_login`](Self::set_login) to `password`, newly chosen.
	///
	/// ## Errors
	/// Errors with `InvalidPassword` where it is none to keep.
	pub async fn set_password(
		&self,
		did: &Did,
		password: &str,
		kept: Option<&str>,
	) -> Result {
		let login = self.password_login(password)?;
		self.set_login(did, login, kept).await
	}

	/// What this host keeps of `password`, newly chosen.
	pub(super) fn password_login(&self, password: &str) -> Result<HostedLogin> {
		let verifier = self.options().passwords.as_ref().ok_or_else(|| {
			PdsRefusal::new(
				"InvalidPassword",
				"this host keeps no passwords: leave it out, and sign in with \
				 a code from whoever runs it",
			)
		})?;
		PasswordLogin::login(verifier, password).map_err(|err| {
			PdsRefusal::new("InvalidPassword", err.to_string()).into()
		})
	}

	/// Every sign in to `did`, the latest first.
	pub async fn sign_ins(&self, did: &Did) -> Result<Vec<HostedSignIn>> {
		let mut held = self
			.account(did)
			.await?
			.rows()
			.table::<HostedSignIn>()
			.get_all()
			.await?;
		let now = Timestamp::now();
		held.retain(|sign_in| sign_in.expiry > now);
		held.sort_by(|first, second| second.created.cmp(&first.created));
		held.xok()
	}

	/// End the sign in `id` to `did`, at once.
	pub async fn end_sign_in(&self, did: &Did, id: &str) -> Result {
		self.account(did)
			.await?
			.rows()
			.table::<HostedSignIn>()
			.remove(id)
			.await
	}

	/// Every sign in to another account of this host that rests on one to
	/// `approver`, ie an app they let act as a group, each with that account,
	/// the latest first. One stays listed once they are no member of the
	/// group, when it can do nothing.
	pub async fn approved_sign_ins(
		&self,
		approver: &Did,
	) -> Result<Vec<(Did, HostedSignIn)>> {
		let mut held = Vec::new();
		for did in self.approved_accounts(approver).await? {
			match self.sign_ins(&did).await {
				Ok(sign_ins) => held.extend(
					sign_ins
						.into_iter()
						.filter(|sign_in| sign_in.rests_on.contains(approver))
						.map(|sign_in| (did.clone(), sign_in)),
				),
				// deleted since, and its sign ins with it
				Err(err) if PdsRefusal::of(&err).is_some() => {}
				Err(err) => return Err(err),
			}
		}
		held.sort_by(|(_, first), (_, second)| {
			second.created.cmp(&first.created)
		});
		held.xok()
	}

	/// End the sign in `id`, one of `approver`'s
	/// [`approved_sign_ins`](Self::approved_sign_ins).
	///
	/// ## Errors
	/// Errors where it is none of them.
	pub async fn end_approved_sign_in(
		&self,
		approver: &Did,
		id: &str,
	) -> Result {
		let (did, _) = self
			.approved_sign_ins(approver)
			.await?
			.into_iter()
			.find(|(_, sign_in)| sign_in.id == id)
			.ok_or_else(|| {
				PdsRefusal::invalid("you let in no such sign in, or it ended")
			})?;
		self.end_sign_in(&did, id).await
	}

	/// Every account a sign in to `approver` let someone in to, one it lets
	/// nobody in to any more among them.
	async fn approved_accounts(&self, approver: &Did) -> Result<BTreeSet<Did>> {
		self.rows()
			.table::<HostedApprovals>()
			.get(approver.as_str())
			.await?
			.map(|row| row.accounts)
			.unwrap_or_default()
			.xok()
	}

	/// End every sign in to `did` but `kept`, among them any that one of
	/// them lets in as this is done, and every one to another account that
	/// `did` [approved](Self::end_approved).
	pub async fn end_sign_ins(&self, did: &Did, kept: Option<&str>) -> Result {
		self.end_own_sign_ins(did, kept).await?;
		self.end_approved(did).await
	}

	/// End every sign in to `did` but `kept`.
	async fn end_own_sign_ins(&self, did: &Did, kept: Option<&str>) -> Result {
		self.end_sign_ins_where(did, |sign_in| {
			Some(sign_in.id.as_str()) != kept
		})
		.await
	}

	/// End every sign in to `did` that `is_ending`.
	async fn end_sign_ins_where(
		&self,
		did: &Did,
		is_ending: impl Fn(&HostedSignIn) -> bool,
	) -> Result {
		let account = self.account(did).await?;
		let sign_ins = account.rows().table::<HostedSignIn>();
		loop {
			// each is kept only while what let it in stands, so with none
			// left there can be no more
			let mut ending = sign_ins.get_all().await?;
			ending.retain(&is_ending);
			if ending.is_empty() {
				return OK;
			}
			for sign_in in ending {
				sign_ins.remove(sign_in.id.as_str()).await?;
			}
		}
	}

	/// End every sign in to another account of this host that rests on one to
	/// `approver`, and each app password made by one: whoever was in as
	/// `approver` may have made any of them. One account whose tables fail
	/// keeps none of the others from it.
	///
	/// ## Errors
	/// Errors where any account's sign ins may stand still.
	pub(super) async fn end_approved(&self, approver: &Did) -> Result {
		let mut ended = OK;
		for did in self.approved_accounts(approver).await? {
			match self.end_resting_on(&did, approver).await {
				// deleted since, and its sign ins with it
				Err(err) if PdsRefusal::of(&err).is_some() => {}
				Err(err) => ended = Err(err),
				Ok(()) => {}
			}
		}
		ended
	}

	/// End every sign in to `did` that rests on one to `approver`, and each
	/// app password made by one.
	async fn end_resting_on(&self, did: &Did, approver: &Did) -> Result {
		self.end_sign_ins_where(did, |sign_in| {
			sign_in.rests_on.contains(approver)
		})
		.await?;
		let account = self.account(did).await?;
		let passwords = account.rows().table::<HostedAppPassword>();
		for password in passwords.get_all().await? {
			if password.rests_on.contains(approver) {
				self.remove_app_password(did, &password.name).await?;
			}
		}
		OK
	}

	/// Count one more try of `limit` on `who`, before what is tried is.
	///
	/// ## Errors
	/// Errors with `RateLimitExceeded` where there were too many.
	pub(super) async fn count_try(&self, limit: TryLimit, who: &str) -> Result {
		let table = self.rows().table::<HostedTries>();
		let mac = self.tries_mac(limit, who);
		ConflictRetry::default()
			.run(|| async {
				let now = Timestamp::now();
				let held = table.get_with_cid(mac.as_str()).await?;
				let precondition = match &held {
					Some((_, cid)) => Precondition::Matches(cid.clone()),
					None => Precondition::Absent,
				};
				let mut row = held
					.map(|(row, _)| row)
					.filter(|row| row.expiry > now)
					.unwrap_or_else(|| HostedTries {
						mac: mac.clone(),
						count: 0,
						expiry: now + limit.window,
					});
				if row.count >= limit.most {
					return Err(TryLimit::exceeded(
						"too many tries",
						row.expiry,
						now,
					));
				}
				row.count += 1;
				table.put_if(row, precondition).await?;
				OK
			})
			.await
	}

	async fn forget_tries(&self, limit: TryLimit, who: &str) -> Result {
		self.rows()
			.table::<HostedTries>()
			.remove(self.tries_mac(limit, who).as_str())
			.await
	}

	fn tries_mac(&self, limit: TryLimit, who: &str) -> SmolStr {
		Es256Key::encode(&self.options().secret.mac(
			HostSecretUse::Tries,
			format!("{} {who}", limit.name).as_bytes(),
		))
		.into()
	}
}
