//! A [`PdsHost`]'s accounts: beginning one, signing in, moving, and the did
//! behind it.
use super::account_mail::AccountPerson;
use super::host_auth::*;
use super::pds_call::*;
use super::sign_ins::CopiedText;
use crate::prelude::*;
use beet_core::prelude::*;

impl PdsHost {
	/// The longest another service may be called for on one token.
	const SERVICE_AUTH_AGE: u64 = 60 * 60;

	/// The answer to `method` of `com.atproto.server`, `None` for one this
	/// host does not have.
	pub(super) async fn server_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		match method {
			"describeServer" => PdsAnswer::json(value!({
				"did": (self.did()?.as_str()),
				"availableUserDomains": (Value::List(
					self.options()
						.handle_domains
						.iter()
						.map(|domain| Value::from(format!(".{domain}")))
						.collect()
				)),
				"inviteCodeRequired": (self.options().invite_only),
				"blobUploadLimit": (self.options().limits.file_bytes),
				"links": {},
				"contact": {},
			})),
			"createAccount" => self.begin_account(call).await?,
			"createSession" => self.create_session(call).await?,
			"refreshSession" => self.refresh_session(call).await?,
			"deleteSession" => {
				let (account, sign_in, _) = self.refresh_token(call).await?;
				account
					.rows()
					.table::<HostedSignIn>()
					.remove(sign_in.id.as_str())
					.await?;
				PdsAnswer::done()
			}
			"getSession" => {
				let caller = self.caller(call).await?;
				let mut session =
					self.session(&caller.did, caller.status).await?;
				if caller
					.trusted("one granted the account's email", |grants| {
						grants.email()
					})
					.is_ok()
				{
					self.name_email(&caller.did, &mut session).await?;
				}
				PdsAnswer::json(session)
			}
			"getServiceAuth" => self.get_service_auth(call).await?,
			"activateAccount" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				self.check_did(&caller.did).await?;
				self.activate(&caller.did).await?;
				PdsAnswer::done()
			}
			"deactivateAccount" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				self.close(&caller.did, AccountStatus::Deactivated).await?;
				PdsAnswer::done()
			}
			"checkAccountStatus" => self.check_status(call).await?,
			"deleteAccount" => {
				let input = call.input()?;
				let did = input.need("did", Did::parse)?;
				let password = input.text("password").unwrap_or_default();
				if self.login(&did).await?.is_some() {
					let proof = LoginProof::Password(password.to_string());
					self.sign_in(did.as_str(), proof).await?;
				}
				self.delete_account(&did, input.required("token")?).await?;
				PdsAnswer::done()
			}
			"requestAccountDelete" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				self.send_code(&caller.did, CodePurpose::Delete).await?;
				PdsAnswer::done()
			}
			"requestPasswordReset" => {
				self.send_password_reset(
					&call.input()?.need("email", MailAddress::parse)?,
				)
				.await?;
				PdsAnswer::done()
			}
			"resetPassword" => {
				let input = call.input()?;
				self.reset_password(
					input.required("token")?,
					input.required("password")?,
				)
				.await?;
				PdsAnswer::done()
			}
			"requestEmailConfirmation" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				self.send_confirmation(&caller.did).await?;
				PdsAnswer::done()
			}
			"confirmEmail" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				let input = call.input()?;
				let address = input.need("email", MailAddress::parse)?;
				if self.email(&caller.did).await?.pending != Some(address) {
					return Err(PdsRefusal::new(
						"InvalidEmail",
						"that is not the address waiting to be confirmed",
					)
					.into());
				}
				self.confirm_email(&caller.did, input.required("token")?)
					.await?;
				PdsAnswer::done()
			}
			"requestEmailUpdate" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				let confirmed =
					self.email(&caller.did).await?.address.is_some();
				if confirmed {
					self.send_code(&caller.did, CodePurpose::Email).await?;
				}
				PdsAnswer::json(value!({ "tokenRequired": confirmed }))
			}
			"updateEmail" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				let input = call.input()?;
				let address = input.need("email", MailAddress::parse)?;
				if self.email(&caller.did).await?.address.is_some() {
					let token = input.text("token").ok_or_else(|| {
						PdsRefusal::new(
							"TokenRequired",
							"a code sent to the address there now is needed",
						)
					})?;
					self.spend_code(
						self.account(&caller.did).await?.rows(),
						token,
						CodePurpose::Email,
					)
					.await?;
				}
				self.ask_email(&caller.did, &address).await?;
				PdsAnswer::done()
			}
			"createAppPassword" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				let input = call.input()?;
				let name = input.required("name")?;
				let privileged =
					input.0["privileged"].as_bool().unwrap_or(false);
				let (password, row) = self
					.create_app_password(
						&caller.sign_in.proven(&caller.did),
						name,
						privileged,
					)
					.await?;
				PdsAnswer::json(value!({
					"name": (row.name.as_str()),
					"password": password,
					"createdAt": (row.created.format_iso8601()),
					"privileged": (row.privileged),
				}))
			}
			"listAppPasswords" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				let passwords = self
					.account(&caller.did)
					.await?
					.rows()
					.table::<HostedAppPassword>()
					.get_all()
					.await?
					.into_iter()
					.map(|row| {
						value!({
							"name": (row.name.as_str()),
							"createdAt": (row.created.format_iso8601()),
							"privileged": (row.privileged),
						})
					})
					.collect();
				PdsAnswer::json(
					value!({ "passwords": (Value::List(passwords)) }),
				)
			}
			"revokeAppPassword" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				let input = call.input()?;
				self.remove_app_password(&caller.did, input.required("name")?)
					.await?;
				PdsAnswer::done()
			}
			_ => return Ok(None),
		}
		.xmap(Some)
		.xok()
	}

	/// The answer to `method` of `com.atproto.identity`, `None` for one this
	/// host does not have.
	pub(super) async fn identity_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		match method {
			"resolveHandle" => {
				let handle = call.required("handle")?;
				let did = self.resolve_handle(handle).await?;
				PdsAnswer::json(value!({ "did": (did.as_str()) }))
			}
			"resolveDid" => {
				let did = call.need("did", Did::parse)?;
				let document =
					self.document(&did, false).await.map_err(|err| {
						PdsRefusal::new("DidNotFound", err.to_string())
					})?;
				PdsAnswer::json(
					value!({ "didDoc": (Value::from_serde(&document)?) }),
				)
			}
			"resolveIdentity" => {
				let name = call.required("identifier")?;
				let did = match name.starts_with("did:") {
					true => call.need("identifier", Did::parse)?,
					false => self.resolve_handle(name).await?,
				};
				let document =
					self.document(&did, false).await.map_err(|err| {
						PdsRefusal::new("DidNotFound", err.to_string())
					})?;
				// a handle is one's only where it names them back
				let handle = match document.handle() {
					Some(handle)
						if self.resolve_handle(handle).await.ok().as_ref()
							== Some(&did) =>
					{
						handle
					}
					_ => "handle.invalid",
				};
				PdsAnswer::json(value!({
					"did": (did.as_str()),
					"handle": handle,
					"didDoc": (Value::from_serde(&document)?),
				}))
			}
			"updateHandle" => {
				let caller = self.caller(call).await?;
				caller
					.trusted("one granted the account's handle", |grants| {
						grants.identity("handle")
					})?;
				self.set_handle(&caller.did, call.input()?.required("handle")?)
					.await?;
				PdsAnswer::done()
			}
			"getRecommendedDidCredentials" => {
				let caller = self.caller(call).await?;
				PdsAnswer::json(self.recommended(&caller.did).await?)
			}
			"requestPlcOperationSignature" => {
				let caller = self.caller(call).await?;
				caller.person()?;
				self.send_code(&caller.did, CodePurpose::Identity).await?;
				PdsAnswer::done()
			}
			"signPlcOperation" => self.sign_did_operation(call).await?,
			"submitPlcOperation" => self.submit_did_operation(call).await?,
			_ => return Ok(None),
		}
		.xmap(Some)
		.xok()
	}

	/// What the did document of `did` names for the account to live here.
	pub(super) async fn recommended(&self, did: &Did) -> Result<Value> {
		let handles = self
			.listing(did)
			.await?
			.handle
			.into_iter()
			.map(|handle| Value::from(format!("at://{handle}")))
			.collect();
		let keys = self.keys(did).await?.verification_methods();
		value!({
			"rotationKeys": [(self.options().signer.did_key().as_str())],
			"alsoKnownAs": (Value::List(handles)),
			"verificationMethods": (Value::from_serde(&keys)?),
			"services": (Value::from_serde(&self.services())?),
		})
		.xok()
	}

	/// The account `name` is, a did or a handle, on any host.
	pub(super) async fn find_anywhere(&self, name: &str) -> Result<Did> {
		match name.starts_with("did:") {
			true => Did::parse(name),
			false => self.resolve_handle(name.trim_start_matches('@')).await,
		}
	}

	/// The did `handle` names: one of this host's as it holds it, any other
	/// asked for.
	pub(super) async fn resolve_handle(&self, handle: &str) -> Result<Did> {
		// its own row, the listing following it only once the host settles: one
		// just begun is found by whoever it signs in to next
		if let Ok(did) = self.find(handle).await
			&& let Ok(account) = self.account(&did).await
			&& account
				.account()
				.await?
				.is_some_and(|account| account.status.refusal().is_none())
		{
			return Ok(did);
		}
		let missing = || {
			PdsRefusal::new(
				"HandleNotFound",
				format!("`{handle}` names no account"),
			)
		};
		// one beneath this host's own domains is nowhere else
		if self.label_of(&handle.to_ascii_lowercase()).is_some() {
			return Err(missing().into());
		}
		self.options()
			.handles
			.resolve(handle)
			.await
			.map_err(|_| missing().into())
	}

	async fn begin_account(&self, call: &PdsCall) -> Result<Response> {
		let input = call.input()?;
		let login = input
			.text("password")
			.map(|password| self.password_login(password))
			.transpose()?;
		let email = match input.text("email") {
			Some(_) => Some(input.need("email", MailAddress::parse)?),
			None => None,
		};
		if !input.0["plcOp"].is_null() {
			return Err(PdsRefusal::invalid(
				"this host issues each did itself: leave `plcOp` out, or \
				 arrive with a did of your own",
			)
			.into());
		}
		let handle = input.required("handle")?;
		let arriving = match input.text("did") {
			Some(_) => {
				let did = input.need("did", Did::parse)?;
				let host = self.did()?;
				let (iss, _) = self
					.service_caller(
						call,
						nsid!("com.atproto.server.createAccount"),
						|aud| aud.split('#').next() == Some(host.as_str()),
					)
					.await?;
				if iss != did {
					return Err(PdsRefusal::forbidden(
						"NotAuthorized",
						format!("{iss} brings no account but its own"),
					)
					.into());
				}
				Some(did)
			}
			None => None,
		};
		let person = AccountPerson {
			login,
			email: AccountEmail {
				address: None,
				pending: email.clone(),
			},
			group: None,
		};
		let did = self
			.by_invitation(
				input.text("inviteCode").unwrap_or_default(),
				async {
					match arriving {
						Some(did) => {
							self.adopt_account(&did, handle, person).await?;
							did.xok()
						}
						None => {
							let recovery = input
								.text("recoveryKey")
								.map(SmolStr::new)
								.into_iter()
								.collect();
							self.create_account_of(handle, recovery, person)
								.await
						}
					}
				},
			)
			.await?;
		if email.is_some()
			&& let Err(err) = self.send_confirmation(&did).await
		{
			// the account is begun, and another code is asked for from it
			debug!("a new account's address was not written to: {err}");
		}
		// its own maker is handed the first sign in to it
		self.begin_session(SignInMeans::Person, &ProvenSignIn::operator(did))
			.await
	}

	/// Begin an account by `begin`, spending one use of `invite` where this
	/// host asks for one.
	pub(super) async fn by_invitation(
		&self,
		invite: &str,
		begin: impl Future<Output = Result<Did>>,
	) -> Result<Did> {
		if !self.options().invite_only {
			return begin.await;
		}
		self.count_invite(invite, false).await?;
		let begun = begin.await;
		// an invitation is spent on an account, never on a name refused; one
		// begun whose did the directory never heard of is finished later
		if let Err(err) = &begun
			&& Self::is_refused_whole(err)
		{
			self.count_invite(invite, true).await?;
		}
		begun
	}

	/// Sign whoever `proven` is in by `means`, answering as a session.
	async fn begin_session(
		&self,
		means: SignInMeans,
		proven: &ProvenSignIn,
	) -> Result<Response> {
		let did = &proven.did;
		let account = self.account(did).await?;
		let status = account
			.account()
			.await?
			.map_or(AccountStatus::Deleted, |account| account.status);
		let now = Timestamp::now();
		let sign_in = HostedSignIn::new(means, proven, now)?;
		self.keep_sign_in(did, &sign_in, &proven.proof).await?;
		self.session_with_tokens(did, status, &sign_in, now).await
	}

	async fn session_with_tokens(
		&self,
		did: &Did,
		status: AccountStatus,
		sign_in: &HostedSignIn,
		now: Timestamp,
	) -> Result<Response> {
		let (access, refresh) =
			sign_in.tokens(did, &self.options().secret, now);
		let mut session = self.session(did, status).await?;
		session.insert("accessJwt", access)?;
		session.insert("refreshJwt", refresh)?;
		PdsAnswer::json(session)
			.with_header("cache-control", "no-store")
			.xok()
	}

	/// Who `did` is, as a session says it.
	async fn session(&self, did: &Did, status: AccountStatus) -> Result<Value> {
		let handle = self.listing(did).await?.handle;
		let mut session = value!({
			"did": (did.as_str()),
			"handle": (handle.as_deref().unwrap_or("handle.invalid")),
			"active": (status.is_active()),
		});
		if let Some(reason) = status.reason() {
			session.insert("status", reason)?;
		}
		// a client finds the account's host in it, and does without it
		if let Ok(document) = self.document(did, false).await {
			session.insert("didDoc", Value::from_serde(&document)?)?;
		}
		session.xok()
	}

	/// Add where `did` is written to to `session`, as clients read it.
	async fn name_email(&self, did: &Did, session: &mut Value) -> Result {
		let email = self.email(did).await?;
		if let Some(address) = email.pending.as_ref().or(email.address.as_ref())
		{
			session.insert("email", address.as_str())?;
			session.insert("emailConfirmed", email.pending.is_none())?;
		}
		OK
	}

	async fn create_session(&self, call: &PdsCall) -> Result<Response> {
		let input = call.input()?;
		let name = input.required("identifier")?;
		let password = input.required("password")?;
		let (proven, means) = match self.issued(name, password).await? {
			Some(issued) => issued,
			None => {
				let proof = LoginProof::Password(password.to_string());
				(self.sign_in(name, proof).await?, SignInMeans::Person)
			}
		};
		let status = self.listing(&proven.did).await?.status;
		if matches!(status, AccountStatus::Takendown | AccountStatus::Suspended)
			&& input.0["allowTakendown"].as_bool().ok() != Some(true)
		{
			return Err(PdsRefusal::unauthorized(
				"AccountTakedown",
				"the account was taken down",
			)
			.into());
		}
		self.begin_session(means, &proven).await
	}

	/// The sign in `text` is to the account `name`, where this host issued it
	/// rather than a person choosing it: an app password, or a code. Neither
	/// is ever guessed, so tries of one are not counted.
	pub(super) async fn issued(
		&self,
		name: &str,
		text: &str,
	) -> Result<Option<(ProvenSignIn, SignInMeans)>> {
		let Ok(did) = self.find_person(name).await else {
			return Ok(None);
		};
		let account = self.account(&did).await?;
		let app = account
			.rows()
			.table::<HostedAppPassword>()
			.get(self.password_mac(text).as_str())
			.await?;
		if let Some(app) = app {
			return Ok(Some((
				ProvenSignIn {
					did,
					approver: app.approver,
					rests_on: app.rests_on,
					proof: SignInProof::AppPassword(app.mac),
				},
				SignInMeans::AppPassword {
					name: app.name,
					privileged: app.privileged,
				},
			)));
		}
		match self
			.spend_code(account.rows(), text, CodePurpose::SignIn)
			.await
		{
			Ok(_) => Some((ProvenSignIn::operator(did), SignInMeans::Person)),
			Err(err) if PdsRefusal::of(&err).is_some() => None,
			Err(err) => return Err(err),
		}
		.xok()
	}

	/// The sign in whose refresh token `call` bears, one no app holds.
	async fn refresh_token(
		&self,
		call: &PdsCall,
	) -> Result<(HostedPds, HostedSignIn, Cid)> {
		let expired = |message: &str| -> BevyError {
			PdsRefusal::new("ExpiredToken", message).into()
		};
		let token = call
			.header("authorization")
			.and_then(|header| header.split_once(' '))
			.filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
			.and_then(|(_, token)| {
				SessionToken::read(token.trim(), &self.options().secret)
			})
			.filter(|token| token.refresh.is_some())
			.ok_or_else(|| {
				PdsRefusal::unauthorized(
					"InvalidToken",
					"the call bears no refresh token of this host's",
				)
			})?;
		let account = self.account(&token.did).await?;
		let Some((sign_in, cid)) = account
			.rows()
			.table::<HostedSignIn>()
			.get_with_cid(token.sign_in.as_str())
			.await?
			.filter(|(sign_in, _)| {
				sign_in.expiry > Timestamp::now()
					&& !matches!(
						sign_in.means,
						SignInMeans::App { .. } | SignInMeans::Browser
					)
			})
		else {
			return Err(expired("the sign in has ended"));
		};
		match token.refresh.as_ref() == Some(&sign_in.refresh) {
			true => (account, sign_in, cid).xok(),
			false => Err(expired("the refresh token was used before")),
		}
	}

	async fn refresh_session(&self, call: &PdsCall) -> Result<Response> {
		let (account, sign_in, cid) = self.refresh_token(call).await?;
		let status = account
			.account()
			.await?
			.map_or(AccountStatus::Deleted, |account| account.status);
		let now = Timestamp::now();
		let next = sign_in.refreshed(now)?;
		account
			.rows()
			.table()
			.put_if(next.clone(), Precondition::Matches(cid))
			.await
			.map_err(|err| match TableError::is_conflict(&err) {
				true => PdsRefusal::new(
					"ExpiredToken",
					"the refresh token is being used",
				)
				.into(),
				false => err,
			})?;
		let did = PdsProvider::did(&account).clone();
		self.session_with_tokens(&did, status, &next, now).await
	}

	async fn get_service_auth(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.any_caller(call).await?;
		let aud = call.required("aud")?;
		let lxm = call.need("lxm", Nsid::parse)?;
		let exp = call.parsed("exp", |exp| exp.parse::<u64>()?.xok())?;
		let now = SpaceToken::secs(Timestamp::now());
		if exp
			.is_some_and(|exp| exp <= now || exp > now + Self::SERVICE_AUTH_AGE)
		{
			return Err(PdsRefusal::new(
				"BadExpiration",
				"`exp` is past, or more than an hour ahead",
			)
			.into());
		}
		self.check_service(&caller, aud, &lxm)?;
		if !caller.status.takes_writes() && lxm.as_str() != Self::CREATE_ACCOUNT
		{
			return Err(PdsRefusal::unauthorized(
				"AccountTakedown",
				"an account taken down speaks to no service but the host it \
				 leaves for",
			)
			.into());
		}
		let token = self.service_token(&caller.did, aud, lxm, exp).await?;
		PdsAnswer::json(value!({ "token": token })).xok()
	}

	const CREATE_ACCOUNT: &'static str = "com.atproto.server.createAccount";

	/// Refuse a call of `lxm` at `aud` in the account's name that `caller`
	/// may not have made.
	pub(super) fn check_service(
		&self,
		caller: &PdsCaller,
		aud: &str,
		lxm: &Nsid,
	) -> Result {
		let name = lxm.as_str();
		// what only the account's own host is asked, and never by a token it
		// hands out
		if name != Self::CREATE_ACCOUNT
			&& [
				"com.atproto.server.",
				"com.atproto.identity.",
				"com.atproto.admin.",
			]
			.iter()
			.any(|namespace| name.starts_with(namespace))
		{
			return Err(PdsRefusal::invalid(format!(
				"no service is called for `{lxm}` in an account's name"
			))
			.into());
		}
		if name == Self::CREATE_ACCOUNT
			|| name.starts_with("com.atproto.space.")
			|| name.starts_with("com.atproto.memberspace.")
		{
			caller.trusted("one granted this method", |grants| {
				grants.rpc(name, aud)
			})?;
		}
		caller.rpc(name, aud)
	}

	async fn check_status(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.any_caller(call).await?;
		let account = self.account(&caller.did).await?;
		let Some(commit) = account.commit().await? else {
			return Err(account.missing_repo());
		};
		let rows = account.rows();
		let uses = rows
			.table::<HostedBlobUse>()
			.get_all()
			.await?
			.into_iter()
			.map(|used| used.cid)
			.collect::<HashSet<_>>();
		PdsAnswer::json(value!({
			"activated": (caller.status.is_active()),
			"validDid": (self.check_did(&caller.did).await.is_ok()),
			"repoCommit": (commit.block()?.0.as_str()),
			"repoRev": (commit.rev.to_string()),
			"repoBlocks": (rows.table::<HostedBlock>().list().await?.len() as u64),
			"indexedRecords": (rows.table::<HostedRecord>().list().await?.len() as u64),
			"privateStateValues": 0u64,
			"expectedBlobs": (uses.len() as u64),
			"importedBlobs": ((uses.len() - account.missing_blobs().await?.len()) as u64),
		}))
		.xok()
	}

	/// Refuse an account whose did does not name this host and the keys it
	/// holds for it, so none is opened that no one could verify.
	pub async fn check_did(&self, did: &Did) -> Result {
		let refuse = |message: &str| -> BevyError {
			PdsRefusal::invalid(format!("the document of {did} {message}"))
				.into()
		};
		let document = self.document(did, true).await?;
		let keys = self.keys(did).await?;
		if document.pds_endpoint().ok().as_deref() != Some(self.url()) {
			return Err(refuse("names another host"));
		}
		if document.signing_key().ok()
			!= Some(AccountKey::P256(keys.signing.public_key()))
		{
			return Err(refuse("names another signing key"));
		}
		if document.kem_key().ok() != Some(DidKey::new(keys.kem.public_key())) {
			return Err(refuse("names another `#atproto_kem` key"));
		}
		OK
	}

	/// Close the account `did` to `status`, telling the network.
	///
	/// ## Errors
	/// Errors with `AccountPending` for one the directory was never told of,
	/// which would open once it was.
	pub(super) async fn close(
		&self,
		did: &Did,
		status: AccountStatus,
	) -> Result {
		self.finish_now(did).await?;
		self.expects(did).await?;
		let account = self.account(did).await?;
		let events = vec![RepoEvent::account(did, status)?];
		match status {
			AccountStatus::Deleted => {
				// a deletion stopped after it is not done again, so what is
				// known of now ends first
				self.end_approved(did).await?;
				self.forget_email(did).await?;
				account.delete_account(events).await?;
				self.forget_keys(did);
			}
			status => account.set_status(status, events).await?,
		}
		// one that only moved elsewhere is its person's still, and no other
		// lets anyone in from here on
		match status {
			AccountStatus::Deactivated => OK,
			_ => self.end_approved(did).await,
		}
	}

	/// Make a password for one older program that signs in to the account
	/// `by` is, telling it this once. Only a `privileged` one reaches the person's private
	/// messages.
	///
	/// ## Errors
	/// Errors for a group, which nobody signs in to as itself.
	pub async fn create_app_password(
		&self,
		by: &ProvenSignIn,
		name: &str,
		privileged: bool,
	) -> Result<(String, HostedAppPassword)> {
		let account = self.account(&by.did).await?;
		if Pds::new(account.clone()).is_group().await? {
			// whoever held it would act within nobody's roles
			return Err(PdsRefusal::forbidden(
				"Forbidden",
				"a group has no password: its members sign in as themselves",
			)
			.into());
		}
		let table = account.rows().table::<HostedAppPassword>();
		if table.get_all().await?.iter().any(|held| held.name == name) {
			return Err(PdsRefusal::invalid(format!(
				"an app password named `{name}` exists already"
			))
			.into());
		}
		let password = CopiedText::generate(5)?;
		let row = HostedAppPassword {
			name: name.into(),
			mac: self.password_mac(&password),
			privileged,
			approver: by.approver.clone(),
			rests_on: by.rests_on.clone(),
			created: Timestamp::now(),
		};
		ConflictRetry::default()
			.run(|| async {
				let mut writes =
					Self::standing(account.rows(), &by.proof).await?;
				writes
					.push(table.put_write(row.clone(), Precondition::Absent)?);
				account.rows().apply(writes).await
			})
			.await?;
		(password, row).xok()
	}

	/// Remove the app password `name`, ending each sign in made with it.
	pub async fn remove_app_password(&self, did: &Did, name: &str) -> Result {
		let account = self.account(did).await?;
		let passwords = account.rows().table::<HostedAppPassword>();
		for row in passwords.get_all().await? {
			if row.name == name {
				passwords.remove(row.mac.as_str()).await?;
			}
		}
		let sign_ins = account.rows().table::<HostedSignIn>();
		for row in sign_ins.get_all().await? {
			if matches!(
				&row.means,
				SignInMeans::AppPassword { name: held, .. } if held == name
			) {
				sign_ins.remove(row.id.as_str()).await?;
			}
		}
		OK
	}

	/// Make a code letting whoever `did` is given it do `purpose` once, soon.
	pub async fn create_code(
		&self,
		did: &Did,
		purpose: CodePurpose,
	) -> Result<String> {
		self.keep_code(
			self.account(did).await?.rows(),
			HostedCode::new(purpose),
		)
		.await
	}

	/// Spend the code `code` for `purpose` kept in `rows`, answering what was
	/// kept of it.
	pub(super) async fn spend_code(
		&self,
		rows: &TableStore,
		code: &str,
		purpose: CodePurpose,
	) -> Result<HostedCode> {
		let refuse = |name: &str, message: &str| -> BevyError {
			PdsRefusal::new(name, message).into()
		};
		let table = rows.table::<HostedCode>();
		let Some((row, cid)) = table
			.get_with_cid(self.password_mac(code).as_str())
			.await?
			.filter(|(row, _)| row.purpose == purpose)
		else {
			return Err(refuse("InvalidToken", "the code is not one for this"));
		};
		// whoever removes it is the one who may use it
		table
			.remove_if(row.mac.as_str(), Precondition::Matches(cid))
			.await
			.map_err(|_| refuse("InvalidToken", "the code was used before"))?;
		match row.expiry > Timestamp::now() {
			true => Ok(row),
			false => Err(refuse("ExpiredToken", "the code has lapsed")),
		}
	}

	/// Make an invitation letting `uses` accounts begin here.
	pub async fn create_invite(&self, uses: u32) -> Result<String> {
		let code = CopiedText::generate(5)?;
		self.rows()
			.table()
			.put(HostedInvite {
				mac: self.password_mac(&code),
				uses,
				created: Timestamp::now(),
			})
			.await?;
		code.xok()
	}

	/// Spend one use of the invitation `code`, or give one back.
	async fn count_invite(&self, code: &str, back: bool) -> Result {
		let table = self.rows().table::<HostedInvite>();
		ConflictRetry::default()
			.run(|| async {
				let Some((mut row, cid)) = table
					.get_with_cid(self.password_mac(code).as_str())
					.await?
					.filter(|(row, _)| back || row.uses > 0)
				else {
					return Err(PdsRefusal::new(
						"InvalidInviteCode",
						"an account begins here by invitation, and this is \
						 none or is used up",
					)
					.into());
				};
				row.uses = match back {
					true => row.uses.saturating_add(1),
					false => row.uses - 1,
				};
				table.put_if(row, Precondition::Matches(cid)).await?;
				OK
			})
			.await
	}

	/// What a password or a code is held as.
	pub(super) fn password_mac(&self, text: &str) -> SmolStr {
		Es256Key::encode(
			&self.options().secret.mac(
				HostSecretUse::Password,
				CopiedText::normal(text).as_bytes(),
			),
		)
		.into()
	}

	/// The answer to `method` of `app.bsky.actor`, `None` for one this host
	/// does not have: what the account keeps for its apps, which their own
	/// services leave to its host.
	pub(super) async fn preferences_call(
		&self,
		method: &str,
		call: &PdsCall,
	) -> Result<Option<Response>> {
		if !["getPreferences", "putPreferences"].contains(&method) {
			return Ok(None);
		}
		let caller = self.caller(call).await?;
		let service = self.options().proxy.clone().unwrap_or_default();
		caller.rpc(&format!("app.bsky.actor.{method}"), &service)?;
		let table = self
			.account(&caller.did)
			.await?
			.rows()
			.table::<HostedPreferences>();
		// an app password is told nothing of who the person is
		let shown = |preference: &Value| {
			caller.trusted("", |_| true).is_ok()
				|| preference["$type"].as_str().ok()
					!= Some("app.bsky.actor.defs#personalDetailsPref")
		};
		let held = async || -> Result<Vec<Value>> {
			match table.get(HostedPreferences::KEY).await? {
				Some(row) => {
					row.preferences.into_wire().as_list()?.to_vec().xok()
				}
				None => Vec::new().xok(),
			}
		};
		if method == "getPreferences" {
			let preferences = held().await?.into_iter().filter(shown).collect();
			return PdsAnswer::json(
				value!({ "preferences": (Value::List(preferences)) }),
			)
			.xmap(Some)
			.xok();
		}
		let input = call.input()?;
		let asked = input.list("preferences")?;
		if asked.iter().any(|preference| {
			preference["$type"].as_str().is_err() || !shown(preference)
		}) {
			return Err(PdsRefusal::invalid(
				"each preference names its `$type`, one this sign in may \
				 change",
			)
			.into());
		}
		let kept = held()
			.await?
			.into_iter()
			.filter(|preference| !shown(preference))
			.chain(asked.iter().cloned())
			.collect();
		table
			.put(HostedPreferences {
				preferences: AtprotoValue::from_wire(Value::List(kept))?,
			})
			.await?;
		PdsAnswer::done().xmap(Some).xok()
	}

	/// Sign the operation that moves the account's did as its owner asks,
	/// who gave the code for it, for them to submit.
	async fn sign_did_operation(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.any_caller(call).await?;
		caller.trusted("one granted the account's did", |grants| {
			grants.identity("*")
		})?;
		let input = call.input()?;
		self.spend_code(
			self.account(&caller.did).await?.rows(),
			input.required("token")?,
			CodePurpose::Identity,
		)
		.await?;
		let last =
			self.directory().latest(&caller.did).await?.ok_or_else(|| {
				PdsRefusal::invalid(format!(
					"the directory knows no {}",
					caller.did
				))
			})?;
		let mut next = last.clone();
		fn asked<T: DeserializeOwned>(
			input: &PdsInput,
			name: &str,
			field: &mut T,
		) -> Result {
			if !input.0[name].is_null() {
				*field = input.read(name, |value| {
					value.clone().into_serde::<T>()?.xok()
				})?;
			}
			OK
		}
		asked(&input, "rotationKeys", &mut next.rotation_keys)?;
		asked(&input, "alsoKnownAs", &mut next.also_known_as)?;
		asked(
			&input,
			"verificationMethods",
			&mut next.verification_methods,
		)?;
		asked(&input, "services", &mut next.services)?;
		let signed = next.after(&last)?.sign(&self.options().signer).await?;
		PdsAnswer::json(value!({ "operation": (Value::from_serde(&signed)?) }))
			.xok()
	}

	/// Submit the operation naming this host in the did of an account
	/// arriving, checked so none leaves its owner with a did no one can use.
	async fn submit_did_operation(&self, call: &PdsCall) -> Result<Response> {
		let caller = self.caller(call).await?;
		caller.trusted("one granted the account's did", |grants| {
			grants.identity("*")
		})?;
		let operation = call.input()?.read("operation", |value| {
			value.clone().into_serde::<PlcOperation>()?.xok()
		})?;
		let refuse = |message: &str| -> BevyError {
			PdsRefusal::invalid(format!("the operation {message}")).into()
		};
		let keys = self.keys(&caller.did).await?.verification_methods();
		let handle = self.listing(&caller.did).await?.handle;
		if !operation
			.rotation_keys
			.contains(&self.options().signer.did_key())
		{
			return Err(refuse("leaves out this host's rotation key"));
		}
		if operation.services.get(PlcOperation::PDS)
			!= self.services().get(PlcOperation::PDS)
		{
			return Err(refuse("names another host"));
		}
		for (name, key) in &keys {
			if operation.verification_methods.get(name) != Some(key) {
				return Err(refuse(&format!("names another `{name}` key")));
			}
		}
		if let Some(handle) = &handle
			&& operation.also_known_as.first().map(SmolStr::as_str)
				!= Some(format!("at://{handle}").as_str())
		{
			return Err(refuse("does not begin with the account's handle"));
		}
		self.directory().submit(&caller.did, &operation).await?;
		self.document(&caller.did, true).await?;
		self.account(&caller.did)
			.await?
			.owe(RepoEvent::identity(&caller.did, handle.as_deref())?)
			.await?;
		PdsAnswer::done().xok()
	}

	/// Give `did` the standing `status`, for `reason`, telling the network
	/// and keeping that it was done: what the host does to an account,
	/// rather than its owner.
	pub async fn set_standing(
		&self,
		did: &Did,
		status: AccountStatus,
		reason: Option<&str>,
	) -> Result {
		let held = self.listing(did).await?.status;
		let act = match status {
			AccountStatus::Active => "restore",
			AccountStatus::Deactivated => "deactivate",
			AccountStatus::Takendown => "takedown",
			AccountStatus::Suspended => "suspend",
			AccountStatus::Deleted => "delete",
		};
		// kept first, so nothing is done that is not said
		self.rows()
			.table()
			.put(HostedAct {
				id: Tid::now(),
				did: did.clone(),
				act: act.into(),
				reason: reason.map(SmolStr::new),
			})
			.await?;
		match status {
			_ if status == held => return OK,
			AccountStatus::Active => {
				self.check_did(did).await?;
				self.activate(did).await?;
			}
			status => self.close(did, status).await?,
		}
		OK
	}

	/// Hold `did` to `limits`, `None` being what the host lets anyone.
	pub async fn set_limits(
		&self,
		did: &Did,
		limits: Option<PdsLimits>,
	) -> Result {
		self.account(did).await?.set_limits(limits).await
	}
}
