//! People whose accounts other hosts keep, at this host's own pages.
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Someone whose account another host keeps, who signed in there to show
/// this one who they are: a group's members are of any host. It lets them
/// act as a group they belong to, found one where they may
/// ([`GroupHost::may_found`]) and end what they let act so, and is no
/// account here.
///
/// The browser alone holds it, sealed, so it leaves no row behind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElsewhereSignIn {
	/// Who they are.
	pub did: Did,
	/// What they typed of themself, a handle or a did.
	pub name: SmolStr,
	/// When their own host said so.
	pub proven: Timestamp,
}

/// Someone sent to their own host, and what they come back with is read by.
#[derive(Serialize, Deserialize)]
struct SentElsewhere {
	pending: PendingSignIn,
	name: SmolStr,
	/// The page of this host they go on to.
	back: String,
}

impl PdsHost {
	/// Where the host's client metadata is, which another host reads to say
	/// who is asking.
	pub const ELSEWHERE_METADATA_PATH: &'static str =
		"/oauth/elsewhere-client-metadata.json";
	/// Where a person's own host sends them back to.
	pub const ELSEWHERE_CALLBACK_PATH: &'static str =
		"/oauth/elsewhere-callback";

	/// The cookie of an [`ElsewhereSignIn`].
	const ELSEWHERE: &'static str = "pds_elsewhere";
	/// How long one lasts.
	const ELSEWHERE_AGE: Duration = Duration::from_hours(1);
	/// The cookie of a [`SentElsewhere`].
	const SENT: &'static str = "pds_sent";
	/// How long someone has to sign in there.
	const SENT_AGE: Duration = Duration::from_mins(15);
	/// The most a browser keeps of one cookie, its name and terms aside.
	const MOST_COOKIE: usize = 3800;

	/// What this host says of itself as a client of other hosts: it asks who
	/// a person is and for nothing they have.
	pub fn elsewhere_metadata(&self) -> Value {
		OAuthPublic::metadata_of_pages(
			self.url(),
			(Self::ELSEWHERE_METADATA_PATH, Self::ELSEWHERE_CALLBACK_PATH),
			&self.name(),
			AtprotoOAuth::ATPROTO,
			&[],
		)
	}

	/// Send the person `name` is to their own host to show who they are,
	/// `back` the page of this one they go on to: where they go, and the
	/// `set-cookie` their browser comes back with.
	///
	/// ## Errors
	/// Errors, in words for them, where the account is kept here or its host
	/// signs nobody in for another.
	pub async fn send_elsewhere(
		&self,
		name: &str,
		back: String,
	) -> Result<(String, String)> {
		let did = self.find_anywhere(name).await?;
		if self.open_account(&did).await.is_ok() {
			return Err(PdsRefusal::invalid(format!(
				"`{name}` is kept here, so sign in with its password"
			))
			.into());
		}
		let begin = async || {
			let (client, redirect) = OAuthPublic::of_pages(
				self.url(),
				(Self::ELSEWHERE_METADATA_PATH, Self::ELSEWHERE_CALLBACK_PATH),
				AtprotoOAuth::ATPROTO,
			)?;
			AtprotoSignIn::public(did.as_str())
				.with_scope(AtprotoOAuth::ATPROTO)
				.with_resolver(self.options().resolver.clone())
				.with_outbound(self.outbound())
				.begin(AtprotoClient::OauthPublic(client), redirect)
				.await
		};
		let pending = begin().await.map_err(|err| {
			debug!("no sign in of {did} at their own host: {err}");
			match err.downcast_ref::<ProviderLack>() {
				Some(lack) => PdsRefusal::invalid(lack.to_string()),
				None => PdsRefusal::invalid(format!(
					"the host of `{name}` answered no sign in, so try again \
					 in a while"
				)),
			}
		})?;
		let url = pending.url();
		let sent = self.seal_cookie(
			Self::SENT,
			&SentElsewhere {
				pending,
				name: name.into(),
				back,
			},
			Self::SENT_AGE,
		)?;
		(url, sent).xok()
	}

	/// Read what the browser sending `parts` came back from its person's own
	/// host with: where it goes on to, whether they are signed in, and each
	/// `set-cookie` it is told.
	///
	/// ## Errors
	/// Errors where this browser was sent nowhere, or too long ago.
	pub async fn return_elsewhere(
		&self,
		parts: &RequestParts,
	) -> Result<(String, bool, Vec<String>)> {
		let now = Timestamp::now();
		let sent = self
			.open_cookie::<SentElsewhere>(parts, Self::SENT)
			.filter(|sent| sent.pending.begun() + Self::SENT_AGE > now)
			.ok_or_else(|| {
				PdsRefusal::invalid(
					"this sign in was begun too long ago or in another \
					 browser, so begin it again from the app",
				)
			})?;
		let mut cookies = vec![self.set_cookie(Self::SENT, "", Duration::ZERO)];
		let landed = parts.url().to_string();
		let session = match sent.pending.finish(&landed, now).await {
			Ok(session) => session,
			Err(err) => {
				debug!("{} was not signed in elsewhere: {err}", sent.name);
				return (sent.back, false, cookies).xok();
			}
		};
		cookies.push(self.seal_cookie(
			Self::ELSEWHERE,
			&ElsewhereSignIn {
				did: session.did.clone(),
				name: sent.name,
				proven: now,
			},
			Self::ELSEWHERE_AGE,
		)?);
		// it said who they are, which is all it was for
		if let Err(err) = session.end(now).await {
			debug!("a sign in elsewhere lapses by itself: {err}");
		}
		(sent.back, true, cookies).xok()
	}

	/// Whoever the browser sending `parts` was shown to be by another host.
	pub fn elsewhere(&self, parts: &RequestParts) -> Option<ElsewhereSignIn> {
		self.open_cookie::<ElsewhereSignIn>(parts, Self::ELSEWHERE)
			.filter(|held| held.proven + Self::ELSEWHERE_AGE > Timestamp::now())
	}

	/// A `set-cookie` holding `value`, which only this host reads.
	fn seal_cookie<T: Serialize>(
		&self,
		cookie: &str,
		value: &T,
		age: Duration,
	) -> Result<String> {
		let sealed = self.options().secret.seal(
			HostSecretUse::Visitor,
			cookie,
			json_ext::to_string(value)?.as_bytes(),
		)?;
		let text = Es256Key::encode(&sealed);
		// a browser keeps none larger, and says nothing of it
		if text.len() > Self::MOST_COOKIE {
			return Err(PdsRefusal::invalid(
				"the host of that account gives addresses too long to sign \
				 in through",
			)
			.into());
		}
		self.set_cookie(cookie, &text, age).xok()
	}

	/// What [`seal_cookie`](Self::seal_cookie) sealed, `None` for none.
	fn open_cookie<T: DeserializeOwned>(
		&self,
		parts: &RequestParts,
		cookie: &str,
	) -> Option<T> {
		let sealed = Es256Key::decode(self.read_cookie(parts, cookie)?).ok()?;
		let opened = self
			.options()
			.secret
			.open(HostSecretUse::Visitor, cookie, &sealed)
			.ok()?;
		json_ext::from_str(core::str::from_utf8(&opened).ok()?).ok()
	}
}
