//! Who is signed in to a hosted account, each a row its every call reads.
use crate::prelude::*;
use beet_core::prelude::*;

/// A sign in to an account. Its row is read on each call presenting its
/// token, so removing it ends the sign in at once, and who approved it is
/// there for whoever asks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct HostedSignIn {
	/// Its id, random.
	pub id: SmolStr,
	/// How it was made and what it may do.
	pub means: SignInMeans,
	/// Who approved it: the account itself, or the member of a group signing
	/// in as it.
	pub approver: SmolStr,
	/// Every other account whose sign in this one rests on: its approver's,
	/// whoever's let that one in, and so on. It ends as any of theirs do.
	pub rests_on: BTreeSet<Did>,
	/// When it was made.
	pub created: Timestamp,
	/// When it lapses unless refreshed.
	pub expiry: Timestamp,
	/// The id of its one live refresh token.
	pub refresh: SmolStr,
}

/// How a [`HostedSignIn`] was made, which decides what it may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SignInMeans {
	/// The person themself, with what only they hold: everything.
	Person,
	/// The person themself on the host's own pages, by a cookie no other
	/// site's page sends and no call to the protocol takes.
	Browser,
	/// An app password: the public repo, its files and services, and never a
	/// space, the account's settings or its did.
	AppPassword {
		/// The password's name.
		name: SmolStr,
		/// Whether it reaches the person's private messages.
		privileged: bool,
	},
	/// An app the person let in: its scopes.
	App {
		/// Who the app is.
		client: SmolStr,
		/// What it was granted.
		scope: String,
		/// The thumbprint of the key its every call is signed with.
		thumbprint: SmolStr,
		/// The thumbprint of the key it proves who it is with, `None` for
		/// one that cannot.
		client_key: Option<SmolStr>,
	},
}

impl SignInMeans {
	/// How long an app that proves who it is stays signed in without use.
	pub const CONFIDENTIAL: Duration = Duration::from_hours(90 * 24);
	/// How long any other does.
	pub const PUBLIC: Duration = Duration::from_hours(14 * 24);

	/// How long a sign in so made lasts without use.
	pub fn lifetime(&self) -> Duration {
		match self {
			Self::App {
				client_key: None, ..
			} => Self::PUBLIC,
			_ => Self::CONFIDENTIAL,
		}
	}
}

impl HostedSignIn {
	/// A sign in by `means` of whoever `proven` is, let in at `now`.
	pub fn new(
		means: SignInMeans,
		proven: &ProvenSignIn,
		now: Timestamp,
	) -> Result<Self> {
		let mut random = SecureRandom::new()?;
		let mut id = || SmolStr::from(Es256Key::encode(&random.bytes::<16>()));
		Self {
			id: id(),
			refresh: id(),
			expiry: now + means.lifetime(),
			means,
			approver: proven.approver.clone(),
			rests_on: proven.rests_on.clone(),
			created: now,
		}
		.xok()
	}

	/// What it shows of who is signed in to `did` by it, for as long as it
	/// lasts.
	pub fn proven(&self, did: &Did) -> ProvenSignIn {
		ProvenSignIn {
			did: did.clone(),
			approver: self.approver.clone(),
			rests_on: self.rests_on.clone(),
			proof: SignInProof::SignIn(self.id.clone()),
		}
	}

	/// It as refreshed at `now`, its refresh token replaced.
	pub fn refreshed(mut self, now: Timestamp) -> Result<Self> {
		self.refresh =
			Es256Key::encode(&SecureRandom::new()?.bytes::<16>()).into();
		self.expiry = now + self.means.lifetime();
		self.xok()
	}

	/// The access and refresh tokens it presents from `now`.
	pub fn tokens(
		&self,
		did: &Did,
		secret: &HostSecret,
		now: Timestamp,
	) -> (String, String) {
		// a client tells a refreshed token from the last by its text, so two
		// made within a second must differ
		let round = Es256Key::encode(
			&secret.mac(HostSecretUse::SessionToken, self.refresh.as_bytes())
				[..9],
		);
		let sign = |refresh, exp: Timestamp| {
			SessionToken {
				did: did.clone(),
				sign_in: self.id.clone(),
				round: round.as_str().into(),
				refresh,
				exp: SpaceToken::secs(exp),
			}
			.sign(secret, now)
		};
		(
			sign(None, now + SessionToken::ACCESS),
			sign(Some(self.refresh.clone()), self.expiry),
		)
	}

	/// The scopes it holds, `None` for one that is no app's.
	pub fn grants(&self, did: &Did) -> Result<Option<ScopeGrants>> {
		match &self.means {
			SignInMeans::App { scope, .. } => {
				ScopeGrants::parse(scope, did)?.xmap(Some).xok()
			}
			_ => Ok(None),
		}
	}
}

impl TableStoreRow for HostedSignIn {
	fn table_name() -> SmolStr { "pds_sign_in".into() }
	fn key(&self) -> TableKey { self.id.clone().into() }
}

/// A password an account made for one older program, kept as its MAC: it is
/// random and long, so nothing slower is needed to keep it unguessed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedAppPassword {
	/// What the person calls it.
	pub name: SmolStr,
	/// Its MAC under the host's secret.
	pub mac: SmolStr,
	/// Whether it reaches the person's private messages.
	pub privileged: bool,
	/// Who made it, as a [`HostedSignIn`] says who approved it.
	pub approver: SmolStr,
	/// Every other account whose sign in it was made by the way of, as a
	/// [`HostedSignIn`] says.
	pub rests_on: BTreeSet<Did>,
	/// When it was made.
	pub created: Timestamp,
}

impl TableStoreRow for HostedAppPassword {
	fn table_name() -> SmolStr { "pds_app_password".into() }
	fn key(&self) -> TableKey { self.mac.clone().into() }
}

/// A code letting whoever holds it do one thing once, soon: sign in as the
/// person, or change the did. Kept as its MAC, as an app password is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedCode {
	/// Its MAC under the host's secret.
	pub mac: SmolStr,
	/// What it is good for.
	pub purpose: CodePurpose,
	/// When it lapses.
	pub expiry: Timestamp,
	/// The account it is of, for one kept in the host's own partition.
	#[serde(default)]
	pub did: Option<Did>,
	/// The MAC of the address it was sent to, for one that proves it.
	#[serde(default)]
	pub address: Option<SmolStr>,
	/// How the account was signed in to as it was sent, by
	/// [`round`](HostedLogin::round), for one that changes that.
	#[serde(default)]
	pub login: Option<SmolStr>,
}

/// Text a person copies: letters and digits nothing else looks like, in
/// groups of four, twenty bits each.
pub(super) struct CopiedText;

impl CopiedText {
	const LETTERS: &'static [u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

	/// `groups` of random text.
	pub fn generate(groups: usize) -> Result<String> {
		let mut random = SecureRandom::new()?;
		(0..groups)
			.map(|_| {
				random
					.bytes::<4>()
					.map(|byte| Self::LETTERS[usize::from(byte % 32)] as char)
					.iter()
					.collect::<String>()
			})
			.collect::<Vec<_>>()
			.join("-")
			.xok()
	}

	/// `text` as it was given out, however it was typed.
	pub fn normal(text: &str) -> String { text.trim().to_ascii_lowercase() }
}

/// What a [`HostedCode`] is good for.
#[derive(
	Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Reflect,
)]
#[serde(rename_all = "camelCase")]
pub enum CodePurpose {
	/// Signing in as the person.
	#[default]
	SignIn,
	/// Signing one operation of the account's did.
	Identity,
	/// Deleting the account.
	Delete,
	/// Giving the account another address.
	Email,
	/// Confirming the address it was sent to.
	Confirm,
	/// Choosing a new password.
	Reset,
	/// Beginning an account.
	SignUp,
}

impl HostedCode {
	/// How long one is good for.
	pub const LIFETIME: Duration = Duration::from_mins(15);

	/// One for `purpose` from now, kept once it has a MAC.
	pub(super) fn new(purpose: CodePurpose) -> Self {
		Self {
			mac: default(),
			purpose,
			expiry: Timestamp::now() + Self::LIFETIME,
			did: None,
			address: None,
			login: None,
		}
	}
}

impl TableStoreRow for HostedCode {
	fn table_name() -> SmolStr { "pds_code".into() }
	fn key(&self) -> TableKey { self.mac.clone().into() }
}

/// What an account's calls present: a JWT this host alone signs and reads,
/// naming the account, so the partition to read its [`HostedSignIn`] from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionToken {
	/// The account.
	pub did: Did,
	/// The sign in.
	pub sign_in: SmolStr,
	/// The refresh it was issued by, telling it from the one before.
	pub round: SmolStr,
	/// The refresh token's own id, `None` for an access token.
	pub refresh: Option<SmolStr>,
	/// When it lapses, in seconds since the epoch.
	pub exp: u64,
}

impl SessionToken {
	/// How long an access token is good for.
	pub const ACCESS: Duration = Duration::from_hours(1);
	const ACCESS_TYPE: &'static str = "at+jwt";
	const REFRESH_TYPE: &'static str = "refresh+jwt";

	/// The token signed with `secret`.
	pub fn sign(&self, secret: &HostSecret, now: Timestamp) -> String {
		let part =
			|value: Value| Es256Key::encode(value.to_json_string().as_bytes());
		let mut claims = value!({
			"sub": (self.did.as_str()),
			"sid": (self.sign_in.as_str()),
			"rnd": (self.round.as_str()),
			"iat": (SpaceToken::secs(now)),
			"exp": (self.exp),
		});
		if let (Value::Map(claims), Some(refresh)) =
			(&mut claims, &self.refresh)
		{
			claims.insert("jti", Value::from(refresh.as_str()));
		}
		let message = format!(
			"{}.{}",
			part(value!({ "typ": (self.r#type()), "alg": "HS256" })),
			part(claims)
		);
		let mac = secret.mac(HostSecretUse::SessionToken, message.as_bytes());
		format!("{message}.{}", Es256Key::encode(&mac))
	}

	/// The token `text` is, `None` where this host never signed it.
	pub fn read(text: &str, secret: &HostSecret) -> Option<Self> {
		let (message, mac) = text.rsplit_once('.')?;
		if !secret.verify(
			HostSecretUse::SessionToken,
			message.as_bytes(),
			&Es256Key::decode(mac).ok()?,
		) {
			return None;
		}
		let (header, claims) = message.split_once('.')?;
		let read = |part: &str| {
			Value::parse_json(
				core::str::from_utf8(&Es256Key::decode(part).ok()?).ok()?,
			)
			.ok()
		};
		let (header, claims) = (read(header)?, read(claims)?);
		let text = |value: &Value| value.as_str().ok().map(SmolStr::new);
		let token = Self {
			did: Did::parse(claims["sub"].as_str().ok()?).ok()?,
			sign_in: text(&claims["sid"])?,
			round: text(&claims["rnd"])?,
			refresh: text(&claims["jti"]),
			exp: claims["exp"].as_u64().ok()?,
		};
		(header["typ"].as_str().ok() == Some(token.r#type())).then_some(token)
	}

	/// Whether it has lapsed at `now`.
	pub fn is_expired(&self, now: Timestamp) -> bool {
		SpaceToken::secs(now) >= self.exp
	}

	fn r#type(&self) -> &'static str {
		match self.refresh {
			None => Self::ACCESS_TYPE,
			Some(_) => Self::REFRESH_TYPE,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A token is its host's alone, and an access token is no refresh token.
	#[beet_core::test]
	fn signs_a_token() {
		let secret = HostSecret::generate().unwrap();
		let now = Timestamp::from_secs(100);
		for refresh in [None, Some(SmolStr::from("r1"))] {
			let token = SessionToken {
				did: Did::parse("did:web:ada.example").unwrap(),
				sign_in: "s1".into(),
				round: "r0".into(),
				refresh,
				exp: 200,
			};
			let text = token.sign(&secret, now);
			SessionToken::read(&text, &secret).xpect_eq(Some(token.clone()));
			SessionToken::read(&text, &HostSecret::generate().unwrap())
				.xpect_none();
			SessionToken::read(&text.replace('.', "x."), &secret).xpect_none();
			token.is_expired(now).xpect_false();
			token.is_expired(Timestamp::from_secs(200)).xpect_true();
		}
	}
}
