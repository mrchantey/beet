//! The host's own pages: who is signed in to them, and what they alone do.
use super::pds_call::*;
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Whoever a browser is signed in as on the host's own pages.
#[derive(Debug, Clone, PartialEq)]
pub struct HostedVisit {
	/// The account.
	pub did: Did,
	/// The sign in, made of [`SignInMeans::Browser`].
	pub sign_in: HostedSignIn,
}

impl HostedVisit {
	/// What it shows of who they are, for as long as it lasts.
	pub fn proven(&self) -> ProvenSignIn { self.sign_in.proven(&self.did) }
}

impl PdsHost {
	/// The cookie naming the sign in.
	const COOKIE: &'static str = "pds_sign_in";

	/// The cookie marking a browser an account was signed in to.
	const KNOWN: &'static str = "pds_known";
	/// How long one stays known.
	const KNOWN_AGE: Duration = Duration::from_hours(365 * 24);

	/// The name of `cookie`, which over https no page of a name beneath the
	/// host's, each of them an account's, may set.
	fn cookie(&self, cookie: &str) -> SmolStr {
		match self.url().starts_with("https://") {
			true => format!("__Host-{cookie}").into(),
			false => cookie.into(),
		}
	}

	/// The text of `cookie` in `parts`.
	pub(super) fn read_cookie<'a>(
		&self,
		parts: &'a RequestParts,
		cookie: &str,
	) -> Option<&'a str> {
		let name = self.cookie(cookie);
		parts
			.headers
			.first_raw("cookie")
			.into_iter()
			.flat_map(|cookies| cookies.split(';'))
			.filter_map(|cookie| cookie.trim().split_once('='))
			.find(|(held, _)| *held == name)
			.map(|(_, text)| text)
	}

	/// The account the browser sending `parts` was signed in to before, and
	/// the mark it was given then, `None` once the account is signed in to
	/// another way: whoever knew the last password gets no guesses at this
	/// one by it.
	async fn known_browser(
		&self,
		parts: &RequestParts,
	) -> Result<Option<(Did, SmolStr)>> {
		let Some((did, mark, mac)) =
			self.read_cookie(parts, Self::KNOWN).and_then(|text| {
				let (signed, mac) = text.rsplit_once('.')?;
				let (did, mark) = signed.rsplit_once('.')?;
				(Did::parse(did).ok()?, mark, Es256Key::decode(mac).ok()?)
					.xsome()
			})
		else {
			return Ok(None);
		};
		if self.account(&did).await.is_err() {
			return Ok(None);
		}
		let signed = self.known_text(&did, mark).await?;
		self.options()
			.secret
			.verify(HostSecretUse::Tries, signed.as_bytes(), &mac)
			.then(|| (did, mark.into()))
			.xok()
	}

	/// What is signed of `mark`, one of a browser signed in to `did`.
	async fn known_text(&self, did: &Did, mark: &str) -> Result<String> {
		let round = self
			.login(did)
			.await?
			.map(|login| login.round)
			.unwrap_or_default();
		format!("{} {did}.{mark} {round}", Self::KNOWN).xok()
	}

	/// The `set-cookie` marking a browser as one `did` was signed in to.
	async fn know_browser(&self, did: &Did) -> Result<String> {
		let mark = Es256Key::encode(&SecureRandom::new()?.bytes::<9>());
		let signed = self.known_text(did, &mark).await?;
		let mac = self
			.options()
			.secret
			.mac(HostSecretUse::Tries, signed.as_bytes());
		self.set_cookie(
			Self::KNOWN,
			&format!("{did}.{mark}.{}", Es256Key::encode(&mac)),
			Self::KNOWN_AGE,
		)
		.xok()
	}

	/// A `set-cookie` holding `text` as `cookie` for `age`.
	pub(super) fn set_cookie(
		&self,
		cookie: &str,
		text: &str,
		age: Duration,
	) -> String {
		let secure = match self.url().starts_with("https://") {
			true => "; Secure",
			false => "",
		};
		format!(
			"{}={text}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
			self.cookie(cookie),
			age.as_secs()
		)
	}

	/// Sign a browser in as whoever `proven` is, answering each `set-cookie`
	/// it is told.
	async fn begin_visit(
		&self,
		proven: &ProvenSignIn,
	) -> Result<(HostedVisit, Vec<String>)> {
		let now = Timestamp::now();
		let did = &proven.did;
		let sign_in = HostedSignIn::new(SignInMeans::Browser, proven, now)?;
		self.keep_sign_in(did, &sign_in, &proven.proof).await?;
		let token = SessionToken {
			did: did.clone(),
			sign_in: sign_in.id.clone(),
			round: default(),
			refresh: None,
			exp: SpaceToken::secs(sign_in.expiry),
		}
		.sign(&self.options().secret, now);
		let lifetime = SignInMeans::Browser.lifetime();
		(
			HostedVisit {
				did: did.clone(),
				sign_in,
			},
			vec![
				self.set_cookie(Self::COOKIE, &token, lifetime),
				self.know_browser(did).await?,
			],
		)
			.xok()
	}

	/// Whoever the browser sending `parts` is signed in as, its row read each
	/// time, so one ended elsewhere is ended here.
	pub async fn visit(
		&self,
		parts: &RequestParts,
	) -> Result<Option<HostedVisit>> {
		let token = self
			.read_cookie(parts, Self::COOKIE)
			.and_then(|text| SessionToken::read(text, &self.options().secret));
		let now = Timestamp::now();
		let Some(token) = token.filter(|token| !token.is_expired(now)) else {
			return Ok(None);
		};
		let Ok(account) = self.account(&token.did).await else {
			return Ok(None);
		};
		account
			.rows()
			.table::<HostedSignIn>()
			.get(token.sign_in.as_str())
			.await?
			.filter(|sign_in| {
				sign_in.means == SignInMeans::Browser && sign_in.expiry > now
			})
			.map(|sign_in| HostedVisit {
				did: token.did,
				sign_in,
			})
			.xok()
	}

	/// End `visit`, answering the `set-cookie` that clears it.
	pub async fn end_visit(&self, visit: &HostedVisit) -> Result<String> {
		self.end_sign_in(&visit.did, &visit.sign_in.id).await?;
		self.set_cookie(Self::COOKIE, "", Duration::ZERO).xok()
	}

	/// The account `name` that `password` signs in to on the host's own
	/// pages: one its person chose, or a code of the operator's. An app
	/// password never is. Where it names a login by another account, being
	/// signed in as that one, `visit`, is what proves it. `parts` are of the
	/// request the browser made.
	///
	/// ## Errors
	/// Errors for a group, whose people sign in as themselves and act as it
	/// where an app asks ([`act_as_group`](Self::act_as_group)).
	pub async fn sign_in_visitor(
		&self,
		parts: &RequestParts,
		name: &str,
		password: &str,
		visit: Option<&HostedVisit>,
	) -> Result<(HostedVisit, Vec<String>)> {
		if let Ok(did) = self.find(name).await
			&& self.is_group(&did).await?
		{
			return Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!(
					"`{name}` is a group, which nobody signs in to: sign in \
					 as yourself, and act as it from an app"
				),
			)
			.into());
		}
		let proven = if password.is_empty()
			&& let Some(visit) = visit
		{
			let proof = LoginProof::Account(visit.did.clone());
			let mut proven = self.sign_in(name, proof).await?;
			// back in to where it began, it rests on the others alone
			proven.rests_on.extend(
				visit
					.sign_in
					.rests_on
					.iter()
					.filter(|account| **account != proven.did)
					.cloned(),
			);
			proven
		} else {
			match self.issued(name, password).await? {
				Some((proven, SignInMeans::Person)) => proven,
				_ => {
					let proof = LoginProof::Password(password.to_string());
					let browser = self.known_browser(parts).await?;
					self.sign_in_from(name, proof, browser).await?
				}
			}
		};
		if matches!(
			self.listing(&proven.did).await?.status,
			AccountStatus::Takendown | AccountStatus::Suspended
		) {
			return Err(PdsRefusal::forbidden(
				"AccountTakedown",
				format!("the account was closed by {}", self.name()),
			)
			.into());
		}
		let begun = self.begin_visit(&proven).await?;
		// one that ended meanwhile lets nobody in, nor does one to an account
		// since closed: whatever ended it looked before this was kept
		if let Some(visit) = visit
			&& proven.did != visit.did
			&& proven.approver == visit.did.as_str()
			&& !self.stands(visit).await?
		{
			self.end_sign_in(&proven.did, &begun.0.sign_in.id).await?;
			return Err(Self::no_sign_in());
		}
		begun.xok()
	}

	/// Whether `visit` has not ended, nor its account been closed by its
	/// person or the host.
	async fn stands(&self, visit: &HostedVisit) -> Result<bool> {
		let account = match self.account(&visit.did).await {
			Ok(account) => account,
			Err(err) if PdsRefusal::of(&err).is_some() => return false.xok(),
			Err(err) => return Err(err),
		};
		// its own row, which a listing follows
		if !account
			.account()
			.await?
			.is_some_and(|account| account.status.takes_writes())
		{
			return false.xok();
		}
		account
			.rows()
			.table::<HostedSignIn>()
			.exists(visit.sign_in.id.as_str())
			.await
	}

	/// The fields of a form one of the host's own pages sent.
	///
	/// ## Errors
	/// Errors where it was sent [from elsewhere](Self::check_own_page).
	pub async fn own_form(
		&self,
		request: Request,
	) -> Result<(RequestParts, HashMap<String, String>)> {
		let call = PdsCall::read(request, PdsCall::MAX_FORM).await?;
		self.check_own_page(&call.parts)?;
		let form = call.form()?;
		(call.parts, form).xok()
	}

	/// Change the password of whoever `visit` is to `password`, `current`
	/// being the one they have, ending every sign in but theirs and answering
	/// the `set-cookie` that keeps their browser known.
	pub async fn change_password(
		&self,
		visit: &HostedVisit,
		current: &str,
		password: &str,
	) -> Result<String> {
		let (did, id) = (&visit.did, visit.sign_in.id.as_str());
		self.prove_again(did, id, current).await?;
		self.set_password(did, password, Some(id)).await?;
		self.tell_password_changed(did).await;
		self.know_browser(did).await
	}

	/// Spend the `code` sent to `did` for `purpose`.
	pub async fn take_code(
		&self,
		did: &Did,
		code: &str,
		purpose: CodePurpose,
	) -> Result {
		self.spend_code(self.account(did).await?.rows(), code, purpose)
			.await?;
		OK
	}

	/// The app passwords of `did`, by name.
	pub async fn app_passwords(
		&self,
		did: &Did,
	) -> Result<Vec<HostedAppPassword>> {
		let mut held = self
			.account(did)
			.await?
			.rows()
			.table::<HostedAppPassword>()
			.get_all()
			.await?;
		held.sort_by(|first, second| first.name.cmp(&second.name));
		held.xok()
	}

	/// Delete the account of whoever `visit` is for good, `password` being
	/// the one they have and `code` one sent for
	/// [`Delete`](CodePurpose::Delete).
	pub async fn delete_own_account(
		&self,
		visit: &HostedVisit,
		password: &str,
		code: &str,
	) -> Result {
		self.prove_again(&visit.did, &visit.sign_in.id, password)
			.await?;
		self.delete_account(&visit.did, code).await
	}

	/// Delete `did` for good, spending the `code` sent for
	/// [`Delete`](CodePurpose::Delete).
	pub(super) async fn delete_account(&self, did: &Did, code: &str) -> Result {
		self.spend_code(
			self.account(did).await?.rows(),
			code,
			CodePurpose::Delete,
		)
		.await?;
		self.close(did, AccountStatus::Deleted).await
	}

	/// Refuse a form that no page of the host's own sent: a name beneath the
	/// host's is the same site to a browser, so its cookie alone proves
	/// nothing.
	///
	/// ## Errors
	/// Errors with `NotAuthorized` for one from elsewhere, or that does not
	/// say.
	pub fn check_own_page(&self, parts: &RequestParts) -> Result {
		match parts.headers.first_raw("origin") {
			Some(origin) if origin.eq_ignore_ascii_case(self.url()) => OK,
			_ => Err(PdsRefusal::forbidden(
				"NotAuthorized",
				format!(
					"this form is sent from a page of {} alone",
					self.name()
				),
			)
			.into()),
		}
	}

	/// The keys in `did`'s list that are not this host's, the first of them
	/// able to undo what any after it did.
	pub async fn own_keys(&self, did: &Did) -> Result<Vec<SmolStr>> {
		let host = self.options().signer.did_key().to_string();
		self.directory()
			.latest(did)
			.await?
			.ok_or_else(|| Self::no_operations(did))?
			.rotation_keys
			.into_iter()
			.filter(|key| *key != host)
			.collect::<Vec<_>>()
			.xok()
	}

	fn no_operations(did: &Did) -> BevyError {
		PdsRefusal::invalid(format!(
			"{did} is changed where it is published, and holds no keys here"
		))
		.into()
	}

	/// Put `key`, one whose private half only the person holds, first in
	/// `did`'s list, spending the `code` sent for
	/// [`Identity`](CodePurpose::Identity).
	///
	/// From then on a person whose host is gone, or turned on them, says who
	/// they are with it, and undoes for three days what any other key did.
	pub async fn add_own_key(
		&self,
		did: &Did,
		key: &DidKey,
		code: &str,
	) -> Result {
		let key = SmolStr::from(key.to_string());
		// what is refused is before the code is spent
		let held = self.own_keys(did).await?;
		if key == self.options().signer.did_key().to_string() {
			return Err(PdsRefusal::invalid("that is this host's key").into());
		}
		if held.len() >= Self::MOST_OWN && !held.contains(&key) {
			return Err(PdsRefusal::invalid(format!(
				"the account has {} keys of its own, remove one first",
				held.len()
			))
			.into());
		}
		self.change_keys(did, code, |keys| {
			keys.retain(|held| *held != key);
			keys.insert(0, key);
		})
		.await
	}

	/// Take `key`, one of the person's own, out of `did`'s list, spending
	/// the `code` sent for [`Identity`](CodePurpose::Identity).
	pub async fn remove_own_key(
		&self,
		did: &Did,
		key: &str,
		code: &str,
	) -> Result {
		if !self.own_keys(did).await?.iter().any(|held| held == key) {
			return Err(PdsRefusal::invalid(
				"the account has no such key of its own",
			)
			.into());
		}
		self.change_keys(did, code, |keys| keys.retain(|held| held != key))
			.await
	}

	/// The most keys a did's list holds, this host's among them.
	const MOST_OWN: usize = 4;

	async fn change_keys(
		&self,
		did: &Did,
		code: &str,
		change: impl FnOnce(&mut Vec<SmolStr>),
	) -> Result {
		let account = self.account(did).await?;
		self.spend_code(account.rows(), code, CodePurpose::Identity)
			.await?;
		self.change_did(did, |operation| change(&mut operation.rotation_keys))
			.await?;
		account.owe(RepoEvent::identity(did, None)?).await
	}
}
