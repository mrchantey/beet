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

impl PdsHost {
	/// The cookie naming the sign in.
	const COOKIE: &'static str = "pds_sign_in";

	/// The cookie's name, which over https no page of a name beneath the
	/// host's, each of them an account's, may set.
	fn cookie(&self) -> SmolStr {
		match self.url().starts_with("https://") {
			true => format!("__Host-{}", Self::COOKIE).into(),
			false => Self::COOKIE.into(),
		}
	}

	/// A `set-cookie` holding `text` for `age`.
	fn set_cookie(&self, text: &str, age: Duration) -> String {
		let secure = match self.url().starts_with("https://") {
			true => "; Secure",
			false => "",
		};
		format!(
			"{}={text}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
			self.cookie(),
			age.as_secs()
		)
	}

	/// Sign a browser in as `did`, `approver` having proven who they are,
	/// answering the `set-cookie` it is told.
	pub async fn begin_visit(
		&self,
		did: &Did,
		approver: &Did,
	) -> Result<(HostedVisit, String)> {
		let now = Timestamp::now();
		let sign_in =
			HostedSignIn::new(SignInMeans::Browser, approver.as_str(), now)?;
		self.account(did)
			.await?
			.rows()
			.table()
			.put(sign_in.clone())
			.await?;
		let token = SessionToken {
			did: did.clone(),
			sign_in: sign_in.id.clone(),
			round: default(),
			refresh: None,
			exp: SpaceToken::secs(sign_in.expiry),
		}
		.sign(&self.options().secret, now);
		let cookie = self.set_cookie(&token, SignInMeans::Browser.lifetime());
		(
			HostedVisit {
				did: did.clone(),
				sign_in,
			},
			cookie,
		)
			.xok()
	}

	/// Whoever the browser sending `parts` is signed in as, its row read each
	/// time, so one ended elsewhere is ended here.
	pub async fn visit(
		&self,
		parts: &RequestParts,
	) -> Result<Option<HostedVisit>> {
		let name = self.cookie();
		let token = parts
			.headers
			.first_raw("cookie")
			.into_iter()
			.flat_map(|cookies| cookies.split(';'))
			.filter_map(|cookie| cookie.trim().split_once('='))
			.find(|(held, _)| *held == name)
			.and_then(|(_, text)| {
				SessionToken::read(text, &self.options().secret)
			});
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
		self.set_cookie("", Duration::ZERO).xok()
	}

	/// The account `name` that `password` signs in to on the host's own
	/// pages: one its person chose, or a code of the operator's. An app
	/// password never is. Where it names a login by another account, being
	/// signed in as that one, `visit`, is what proves it.
	pub async fn sign_in_visitor(
		&self,
		name: &str,
		password: &str,
		visit: Option<&HostedVisit>,
	) -> Result<(HostedVisit, String)> {
		let (did, approver) = if password.is_empty()
			&& let Some(visit) = visit
		{
			let proof = LoginProof::Account(visit.did.clone());
			let (did, approval) = self.sign_in(name, proof).await?;
			(did, approval.approver)
		} else {
			match self.issued(name, password).await? {
				Some((did, SignInMeans::Person)) => (did.clone(), did),
				_ => {
					let proof = LoginProof::Password(password.to_string());
					let (did, approval) = self.sign_in(name, proof).await?;
					(did, approval.approver)
				}
			}
		};
		if matches!(
			self.listing(&did).await?.status,
			AccountStatus::Takendown | AccountStatus::Suspended
		) {
			return Err(PdsRefusal::forbidden(
				"AccountTakedown",
				format!("the account was closed by {}", self.name()),
			)
			.into());
		}
		self.begin_visit(&did, &approver).await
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

	/// Change `did`'s password to `password`, `current` being the one it has,
	/// ending every other sign in but `kept`.
	pub async fn change_password(
		&self,
		did: &Did,
		current: &str,
		password: &str,
		kept: Option<&str>,
	) -> Result {
		if self.login(did).await?.is_some() {
			let proof = LoginProof::Password(current.to_string());
			self.sign_in(did.as_str(), proof).await?;
		}
		self.set_password(did, password, kept).await?;
		self.tell_password_changed(did).await;
		OK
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

	/// Delete `did` for good, spending the `code` sent for
	/// [`Delete`](CodePurpose::Delete), `password` being the one it has.
	pub async fn delete_account(
		&self,
		did: &Did,
		password: &str,
		code: &str,
	) -> Result {
		if self.login(did).await?.is_some() {
			let proof = LoginProof::Password(password.to_string());
			self.sign_in(did.as_str(), proof).await?;
		}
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
