//! Who a call to a [`PdsHost`] is from, and what they may do.
use super::pds_call::*;
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;
use core::sync::atomic::Ordering;
use sha2::Digest;

/// An account's own sign in making a call.
#[derive(Debug, Clone)]
pub(super) struct PdsCaller {
	/// The account.
	pub did: Did,
	/// The sign in.
	pub sign_in: HostedSignIn,
	/// What an app holding it was granted, `None` for no app's.
	grants: Option<ScopeGrants>,
	/// The member who approved the sign in to a group and what their roles
	/// hold now, which bounds whatever the app was granted, `None` for a
	/// sign in to any other account and for the group's own.
	member: Option<(Did, ScopeGrants)>,
	/// The account's standing.
	pub status: AccountStatus,
}

impl PdsCaller {
	/// Refuse anyone but the person: an app, whatever it was granted, and an
	/// app password.
	pub fn person(&self) -> Result {
		match &self.sign_in.means {
			SignInMeans::Person if self.member.is_none() => OK,
			_ => Err(self.refusal("only the person signed in themself")),
		}
	}

	/// Refuse an app password, and an app `allowed` refuses.
	pub fn trusted(
		&self,
		what: &str,
		allowed: impl Fn(&ScopeGrants) -> bool,
	) -> Result {
		self.held(&allowed)?;
		match (&self.sign_in.means, &self.grants) {
			(SignInMeans::Person, _) => OK,
			(SignInMeans::App { .. }, Some(grants)) if allowed(grants) => OK,
			_ => Err(self.refusal(what)),
		}
	}

	/// Refuse an app `allowed` refuses.
	pub fn granted(
		&self,
		what: &str,
		allowed: impl Fn(&ScopeGrants) -> bool,
	) -> Result {
		self.held(&allowed)?;
		match &self.grants {
			Some(grants) if !allowed(grants) => Err(self.refusal(what)),
			_ => OK,
		}
	}

	/// The member a group's sign in was approved by, `None` for any other.
	pub fn approver(&self) -> Option<&Did> {
		self.member.as_ref().map(|(member, _)| member)
	}

	/// Refuse what `allowed` refuses of the roles of the member acting as a
	/// group.
	fn held(&self, allowed: &impl Fn(&ScopeGrants) -> bool) -> Result {
		match &self.member {
			Some((_, held)) if !allowed(held) => Err(PdsRefusal::forbidden(
				"Forbidden",
				"your roles in the group don't allow this",
			)
			.into()),
			_ => OK,
		}
	}

	/// Refuse a file of `media` this caller may not upload. Whoever may write
	/// any record as a group may upload what it names: no permission set can
	/// hold a `blob` scope, and a file no record names reaches nobody.
	pub fn blob(&self, media: &MediaType) -> Result {
		self.held(&|held| held.blob(media) || held.has_write())?;
		match &self.grants {
			Some(grants) if !grants.blob(media) => {
				Err(self.refusal("one granted files of this type"))
			}
			_ => OK,
		}
	}

	/// Refuse a caller that may not do `act` in `space`.
	pub fn space(&self, space: &SpaceRef, act: SpaceAct<'_>) -> Result {
		self.trusted("one granted this space", |grants| {
			grants.space(space, &act)
		})
	}

	/// Refuse a write to the public repo this caller may not make.
	pub fn repo(&self, action: &str, collection: &Nsid) -> Result {
		self.granted("one granted this collection", |grants| {
			grants.repo(action, collection)
		})
	}

	/// Refuse a call of `lxm` at `aud` this caller may not make.
	pub fn rpc(&self, lxm: &str, aud: &str) -> Result {
		if lxm.starts_with(ScopeGrants::CHAT)
			&& matches!(&self.sign_in.means, SignInMeans::AppPassword {
				privileged: false,
				..
			}) {
			return Err(self.refusal("one made for private messages too"));
		}
		self.granted("one granted this method", |grants| grants.rpc(lxm, aud))
	}

	fn refusal(&self, who: &str) -> BevyError {
		let means = match &self.sign_in.means {
			SignInMeans::Person | SignInMeans::Browser => "this sign in",
			SignInMeans::AppPassword { .. } => "an app password",
			SignInMeans::App { .. } => "the scopes this app was granted",
		};
		PdsRefusal::forbidden(
			"ScopeMissingError",
			format!("{means} cannot reach this, only {who} can"),
		)
		.into()
	}
}

/// Who reads a repo in a space.
pub(super) enum SpaceReader {
	/// Its owner.
	Owner,
	/// Whoever holds a credential for the space.
	Credential,
}

impl PdsHost {
	/// How long a nonce is given out for. It is taken for as long again.
	const NONCE_SECS: u64 = 5 * 60;

	/// The caller of `call`, whose session it presents: a token bound to the
	/// key its every call is signed with, or a bearer token of the person or
	/// an app password.
	pub(super) async fn caller(&self, call: &PdsCall) -> Result<PdsCaller> {
		let caller = self.any_caller(call).await?;
		match caller.status {
			AccountStatus::Takendown | AccountStatus::Suspended => {
				Err(PdsRefusal::unauthorized(
					"AccountTakedown",
					"the account was taken down",
				)
				.into())
			}
			_ => {
				// what a call may change is noted before it does
				if call.parts.method() == &HttpMethod::Post {
					self.expects(&caller.did).await?;
				}
				caller.xok()
			}
		}
	}

	/// [`caller`](Self::caller), one whose account this host took down among
	/// them: they may still leave.
	pub(super) async fn any_caller(&self, call: &PdsCall) -> Result<PdsCaller> {
		let authorization = call.header("authorization").unwrap_or_default();
		let (bound, text) = match authorization.split_once(' ') {
			Some((scheme, token)) if scheme.eq_ignore_ascii_case("DPoP") => {
				(true, token.trim())
			}
			Some((scheme, token)) if scheme.eq_ignore_ascii_case("Bearer") => {
				(false, token.trim())
			}
			_ => {
				return Err(PdsRefusal::unauthorized(
					"AuthenticationRequired",
					"this call is made signed in",
				)
				.into());
			}
		};
		let ended = |message: &str| -> BevyError {
			match bound {
				true => PdsRefusal::unauthorized("invalid_token", message)
					.with_header(
						"www-authenticate",
						"DPoP error=\"invalid_token\"",
					),
				// what a client of a session takes as its cue to refresh
				false => PdsRefusal::new("ExpiredToken", message),
			}
			.into()
		};
		let Some(token) = SessionToken::read(text, &self.options().secret)
			.filter(|token| token.refresh.is_none())
		else {
			return Err(PdsRefusal::unauthorized(
				"InvalidToken",
				"the token is none of this host's",
			)
			.into());
		};
		if token.is_expired(Timestamp::now()) {
			return Err(ended("the token has expired"));
		}
		let thumbprint = match bound {
			true => Some(self.proof(call, Some(text)).map_err(|err| {
				// a refused nonce is a 401 of anything but a token endpoint
				match PdsRefusal::of(&err) {
					Some(refusal) if refusal.name == DpopNonce::USE_NONCE => {
						refusal
							.clone()
							.with_status(StatusCode::UNAUTHORIZED)
							.with_header(
								"www-authenticate",
								"DPoP error=\"use_dpop_nonce\"",
							)
							.into()
					}
					_ => err,
				}
			})?),
			false => None,
		};
		let account = self.account(&token.did).await?;
		let sign_in = account
			.rows()
			.table::<HostedSignIn>()
			.get(token.sign_in.as_str())
			.await?;
		let Some(sign_in) = sign_in.filter(|sign_in| {
			sign_in.expiry > Timestamp::now()
				// one of the host's own pages, which its cookie alone presents
				&& sign_in.means != SignInMeans::Browser
		}) else {
			return Err(ended("the sign in has ended"));
		};
		let holder = match &sign_in.means {
			SignInMeans::App { thumbprint, .. } => Some(thumbprint),
			_ => None,
		};
		if holder != thumbprint.as_ref() {
			return Err(PdsRefusal::unauthorized(
				"invalid_token",
				"the token is bound to another key",
			)
			.into());
		}
		let status = account
			.account()
			.await?
			.map_or(AccountStatus::Deleted, |account| account.status);
		if status == AccountStatus::Deleted {
			return Err(ended("the account was deleted"));
		}
		PdsCaller {
			grants: sign_in.grants(&token.did)?,
			member: account.approving_member(&sign_in.approver).await?,
			did: token.did,
			sign_in,
			status,
		}
		.xok()
	}

	/// Check the DPoP proof `call` carries, of `token` where it presents
	/// one, answering the thumbprint of the key it is signed with.
	pub(super) fn proof(
		&self,
		call: &PdsCall,
		token: Option<&str>,
	) -> Result<SmolStr> {
		let refuse = |message: &str| -> BevyError {
			PdsRefusal::new("invalid_dpop_proof", message).into()
		};
		let proof = call
			.header("dpop")
			.ok_or_else(|| refuse("the call carries no DPoP proof"))?;
		let header = Self::jwt_header(proof)
			.ok_or_else(|| refuse("the proof is no JWT"))?;
		let jwk = &header["jwk"];
		if header["typ"].as_str().ok() != Some(DpopProof::TYP)
			|| !jwk["d"].is_null()
		{
			return Err(refuse("the proof is no DPoP proof"));
		}
		let (_, claims) = Es256Key::verify_jwt(jwk, proof)
			.map_err(|_| refuse("the proof does not verify"))?;
		let claim = |name: &str| claims[name].as_str().ok();
		let method = call.parts.method().into_http();
		if claim("htm") != Some(method.as_str())
			|| claim("htu")
				.map(|url| url.split(['?', '#']).next().unwrap_or_default())
				!= Some(&format!("{}{}", self.url(), call.parts.path_string()))
		{
			return Err(refuse("the proof is of another request"));
		}
		if !claim("nonce").is_some_and(|nonce| self.takes_nonce(nonce)) {
			return Err(PdsRefusal::new(
				DpopNonce::USE_NONCE,
				"the proof must carry this host's nonce",
			)
			.with_header(DpopNonce::HEADER, self.nonce())
			.into());
		}
		if let Some(token) = token
			&& claim("ath")
				!= Some(&Es256Key::encode(&sha2::Sha256::digest(
					token.as_bytes(),
				))) {
			return Err(refuse("the proof is of another token"));
		}
		let thumbprint = Es256Key::thumbprint_of(jwk);
		let id = claim("jti")
			.filter(|id| !id.is_empty())
			.ok_or_else(|| refuse("the proof has no `jti`"))?;
		if !self.memory.first_use(
			&format!("{thumbprint} {id}"),
			Timestamp::now() + Duration::from_secs(2 * Self::NONCE_SECS),
		) {
			return Err(refuse("the proof was used before"));
		}
		thumbprint.xok()
	}

	/// The nonce a proof is to carry now. None is kept: each is the MAC of
	/// the minutes it is good for.
	pub(super) fn nonce(&self) -> SmolStr { self.nonce_of(self.window()) }

	fn takes_nonce(&self, nonce: &str) -> bool {
		let window = self.window();
		nonce == self.nonce_of(window)
			|| nonce == self.nonce_of(window.saturating_sub(1))
	}

	fn window(&self) -> u64 {
		SpaceToken::secs(Timestamp::now()) / Self::NONCE_SECS
			+ self.memory.nonce_shift.load(Ordering::Relaxed)
	}

	fn nonce_of(&self, window: u64) -> SmolStr {
		Es256Key::encode(
			&self
				.options()
				.secret
				.mac(HostSecretUse::DpopNonce, &window.to_be_bytes())[..18],
		)
		.into()
	}

	/// The header of the JWT `text`.
	pub(super) fn jwt_header(text: &str) -> Option<Value> {
		Value::parse_json(
			core::str::from_utf8(
				&Es256Key::decode(text.split('.').next()?).ok()?,
			)
			.ok()?,
		)
		.ok()
	}

	/// The account another host's call of `lxm` is from, its service auth
	/// addressed to one of `audiences`, answered with the one it names.
	pub(super) async fn service_caller(
		&self,
		call: &PdsCall,
		lxm: Nsid,
		audiences: impl Fn(&str) -> bool,
	) -> Result<(Did, SmolStr)> {
		let refuse = |message: String| -> BevyError {
			PdsRefusal::unauthorized("BadJwt", message).into()
		};
		let token = call
			.header("authorization")
			.and_then(|header| header.split_once(' '))
			.filter(|(scheme, _)| {
				scheme.eq_ignore_ascii_case(ServiceAuth::SCHEME)
			})
			.map(|(_, token)| token.trim())
			.ok_or_else(|| {
				refuse(format!("a call of `{lxm}` carries service auth"))
			})?;
		let aud = token
			.split('.')
			.nth(1)
			.and_then(Self::jwt_header)
			.and_then(|claims| claims["aud"].as_str().ok().map(SmolStr::new))
			.filter(|aud| audiences(aud))
			.ok_or_else(|| {
				refuse("the token is addressed to no one here".into())
			})?;
		let key = |fresh| {
			let lxm = lxm.clone();
			let aud = aud.clone();
			async move {
				ServiceAuth::verify_with(
					token,
					&aud,
					&lxm,
					|did| async move { self.signing_key(&did, fresh).await },
					Timestamp::now(),
				)
				.await
			}
		};
		// a key read minutes ago may have been changed since
		let auth = match key(false).await {
			Ok(auth) => auth,
			Err(_) => key(true).await.map_err(|err| refuse(err.to_string()))?,
		};
		(auth.iss, aud).xok()
	}

	/// Whoever reads `repo`'s records in `space`: its owner signed in, or
	/// the holder of a credential for the space.
	pub(super) async fn space_reader(
		&self,
		call: &PdsCall,
		space: &SpaceRef,
		repo: &Did,
	) -> Result<SpaceReader> {
		if Self::presents_credential(call) {
			self.credential(call, space, repo).await?;
			// a stranger to the account reads only one that is open
			self.open_account(repo).await?;
			return Ok(SpaceReader::Credential);
		}
		let caller = self.caller(call).await?;
		if &caller.did != repo {
			// as an absent repo is answered: whether one is here is no
			// business of theirs
			return Err(PdsRefusal::new(
				"RepoNotFound",
				format!("no repo of {repo} in `{space}`"),
			)
			.into());
		}
		caller.space(space, SpaceAct::ReadSelf)?;
		SpaceReader::Owner.xok()
	}

	fn presents_credential(call: &PdsCall) -> bool {
		call.header("authorization")
			.and_then(|header| header.split_once(' '))
			.is_some_and(|(scheme, _)| {
				scheme.eq_ignore_ascii_case(CredentialSignature::SCHEME)
			})
	}

	/// Check the space credential `call` presents to `audience`: bound to
	/// the key the call is signed with, issued by `space`'s authority, and
	/// neither lapsed nor ended.
	pub(super) async fn credential(
		&self,
		call: &PdsCall,
		space: &SpaceRef,
		audience: &Did,
	) -> Result {
		let invalid = |message: String| -> BevyError {
			PdsRefusal::unauthorized("InvalidCredential", message).into()
		};
		let jwt = call
			.header("authorization")
			.filter(|_| Self::presents_credential(call))
			.and_then(|header| header.split_once(' '))
			.map(|(_, jwt)| jwt.trim())
			.ok_or_else(|| {
				invalid("the call presents no space credential".into())
			})?;
		let token = SpaceToken::parse(SpaceTokenKind::Credential, jwt)
			.map_err(|err| invalid(err.to_string()))?;
		CredentialSignature::verify(
			call.parts.headers(),
			&token.bound().map_err(|err| invalid(err.to_string()))?,
		)
		.map_err(|err| invalid(err.to_string()))?;
		if call.header(CredentialSignature::AUDIENCE) != Some(audience.as_str())
		{
			return Err(PdsRefusal::unauthorized(
				"BadSpaceAudience",
				"the credential is presented to another account",
			)
			.into());
		}
		if token.iss()? != space.authority {
			return Err(invalid(
				"the credential is not the space authority's".into(),
			));
		}
		let now = Timestamp::now();
		if token.expired(now) {
			return Err(Self::credential_expired());
		}
		let verify = async |fresh| {
			token.verify(
				&self.signing_key(&space.authority, fresh).await?,
				space,
				None,
				now,
			)
		};
		if verify(false).await.is_err() {
			verify(true).await.map_err(|err| invalid(err.to_string()))?;
		}
		let ended =
			|| invalid("the credential was ended before it lapsed".into());
		// the account that issued it here knows what became of it
		if let Ok(authority) = self.account(&space.authority).await
			&& let Some(issued) = authority
				.rows()
				.table::<HostedCredential>()
				.get(token.jti())
				.await?
		{
			if issued.revoked {
				return Err(ended());
			}
			if issued.expiry <= now {
				return Err(Self::credential_expired());
			}
		}
		// and another host says so of one it issued
		match self
			.account(audience)
			.await?
			.rows()
			.table::<SpentToken>()
			.exists(Self::ended_id(&space.authority, token.jti()).as_str())
			.await?
		{
			true => Err(ended()),
			false => OK,
		}
	}

	fn credential_expired() -> BevyError {
		PdsRefusal::unauthorized(
			"ExpiredCredential",
			"the credential has expired",
		)
		.into()
	}

	/// Whether `did` is an account of this host open to the network: one that
	/// is closed may live elsewhere, its copy here no longer true of it.
	pub(super) async fn is_open(&self, did: &Did) -> Result<bool> {
		let Ok(account) = self.account(did).await else {
			return Ok(false);
		};
		account
			.account()
			.await?
			.is_some_and(|account| account.status.is_active())
			.xok()
	}

	/// The account `did`, refused by its standing's own name unless it is
	/// open to the network.
	pub(super) async fn open_account(&self, did: &Did) -> Result<HostedPds> {
		let account = self.account(did).await?;
		let status = account
			.account()
			.await?
			.map_or(AccountStatus::Deleted, |account| account.status);
		match status.refusal() {
			None => account.xok(),
			Some(name) => Err(PdsRefusal::new(
				name,
				format!("{did} is {}", status.reason().unwrap_or("not active")),
			)
			.into()),
		}
	}
}
