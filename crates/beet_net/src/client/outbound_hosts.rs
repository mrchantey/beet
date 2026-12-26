//! [`OutboundHosts`]: the hosts a whole process may send anything to.
use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::RwLock;

/// The hosts everything this process sends goes to, where it is held to any
/// ([`hold`](Self::hold)), ie a browser extension's runtime to the ones its
/// build declared. Every [`Request`] and [`Socket`] is checked against them as
/// it leaves, whatever made it, so nothing loaded later widens them.
///
/// - **A declared host** is a rule given as it was made.
/// - **A user's own** is one their sign in found, known only then: their
///   handle's, their account's PDS and the server it signs in at. Each is named
///   by one already let through, so nothing but a sign in adds the first.
/// - **What is sent** goes over https or wss but to this machine
///   ([`secured_host`](Self::secured_host)), and no redirect is followed, the
///   next host being one nobody declared.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let hosts = OutboundHosts::new([HostPattern::new("model.example.org")]);
/// hosts.check(&Url::parse("https://model.example.org/v1").unwrap()).unwrap();
/// hosts.check(&Url::parse("http://model.example.org/v1").unwrap()).unwrap_err();
/// hosts.check(&Url::parse("https://example.org/").unwrap()).unwrap_err();
/// ```
#[derive(Debug, Default, Clone)]
pub struct OutboundHosts {
	declared: Vec<HostPattern>,
	/// Each host a sign in found.
	found: HashSet<SmolStr>,
	/// The accounts signed in to, each one's PDS found as it resolves.
	accounts: HashSet<Did>,
}

/// What this process is held to, nothing where empty.
static HELD: BackendSlot<RwLock<OutboundHosts>> =
	BackendSlot::new("bound on the hosts sent to");

impl OutboundHosts {
	/// Those `declared` match and no other.
	pub fn new(declared: impl IntoIterator<Item = HostPattern>) -> Self {
		Self {
			declared: declared.into_iter().collect(),
			..default()
		}
	}

	/// Hold this process to these from here on, before anything is sent.
	///
	/// ## Errors
	/// Errors where it is held already.
	pub fn hold(self) -> Result { HELD.install(RwLock::new(self)) }

	/// The host `url` is sent to, `None` where it goes in the clear past this
	/// machine, or is spelled so that a browser may read another in it.
	pub fn secured_host(url: &Url) -> Option<&str> {
		let safe = matches!(url.scheme(), Scheme::Https | Scheme::Wss)
			|| url.is_loopback();
		let plain = url.authority().is_some_and(|authority| {
			authority.chars().all(|char| {
				char.is_ascii_alphanumeric()
					|| matches!(char, '.' | '-' | '_' | ':' | '[' | ']')
			})
		});
		url.host().filter(|_| safe && plain)
	}

	/// Whether `url` is the runtime's own, ie a file of its extension's: a path
	/// from its root, written so that no browser mends it into a host.
	fn is_own(url: &Url) -> bool {
		let path = url.to_string();
		*url.scheme() == Scheme::None
			&& url.authority().is_none()
			&& path.starts_with('/')
			&& !path.starts_with("//")
			&& !path.contains(|char: char| char == '\\' || char.is_control())
	}

	/// Refuse `url` where these do not name its host and it is not the
	/// runtime's own.
	///
	/// ## Errors
	/// Errors with a `403` naming the host.
	pub fn check(&self, url: &Url) -> Result {
		let is_known = Self::is_own(url)
			|| Self::secured_host(url).is_some_and(|host| {
				self.declared.iter().any(|pattern| pattern.matches(host))
					|| self.found.contains(&*host.to_ascii_lowercase())
			});
		match is_known {
			true => OK,
			false => HttpError::new(
				StatusCode::FORBIDDEN,
				format!(
					"this runtime sends nothing to `{}`, which it does not \
					 declare",
					url.host().unwrap_or_default()
				),
			)
			.xinto::<BevyError>()
			.xerr(),
		}
	}

	/// Let the host of `url` through, one a sign in found.
	fn allow_url(&mut self, url: &str) {
		if let Ok(url) = Url::parse(url)
			&& let Some(host) = Self::secured_host(&url)
		{
			self.found.insert(host.to_ascii_lowercase().into());
		}
	}

	/// Check `url` where this process is held to any hosts, answering whether
	/// it is.
	///
	/// ## Errors
	/// Errors as [`check`](Self::check) does.
	pub(crate) fn admit(url: &Url) -> Result<bool> {
		match HELD.get() {
			Some(held) => {
				held.read()
					.unwrap_or_else(|err| err.into_inner())
					.check(url)?;
				true.xok()
			}
			None => false.xok(),
		}
	}

	fn update(func: impl FnOnce(&mut Self)) {
		if let Some(held) = HELD.get() {
			func(&mut held.write().unwrap_or_else(|err| err.into_inner()));
		}
	}

	/// Let the hosts of `urls` through, each named by a host already let
	/// through or by the user signing in.
	#[cfg_attr(not(feature = "atproto"), expect(dead_code))]
	pub(crate) fn allow_found<'a>(urls: impl IntoIterator<Item = &'a str>) {
		Self::update(|held| {
			for url in urls {
				held.allow_url(url);
			}
		});
	}

	/// Let the PDS of `did`, the user's account, through wherever its document
	/// says it is.
	#[cfg_attr(not(feature = "atproto"), expect(dead_code))]
	pub(crate) fn allow_account(did: &Did) {
		Self::update(|held| {
			if did.method() == DidMethod::Web {
				held.allow_url(&format!("https://{}", did.identifier()));
			}
			held.accounts.insert(did.clone());
		});
	}

	/// `did` was found to be at `pds`, let through where it is an account's.
	#[cfg_attr(not(feature = "atproto"), expect(dead_code))]
	pub(crate) fn allow_resolved(did: &Did, pds: &str) {
		Self::update(|held| {
			if held.accounts.contains(did) {
				held.allow_url(pds);
			}
		});
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn holds_what_is_sent_to_its_hosts() {
		let mut hosts = OutboundHosts::new([
			HostPattern::new("model.example.org"),
			HostPattern::new("*.garden.example"),
			HostPattern::new("localhost"),
		]);
		hosts.allow_url("https://PDS.example/xrpc");
		// none of these is a host at all
		hosts.allow_url("http://clear.example");
		hosts.allow_url("https://user@smuggled.example");
		let mut wrong = Vec::new();
		for (url, allowed) in [
			("https://model.example.org/v1", true),
			("wss://model.example.org/v1", true),
			("https://www.garden.example/", true),
			("http://localhost:11434/v1", true),
			("https://pds.example/xrpc/x", true),
			("/panel.html", true),
			("http://model.example.org/v1", false),
			("ws://model.example.org/v1", false),
			("http://pds.example/xrpc/x", false),
			("https://garden.example/", false),
			("https://elsewhere.example/?text=Welcome", false),
			("wss://elsewhere.example/", false),
			("https://model.example.org.elsewhere.example/", false),
			("https://model.example.org@elsewhere.example/", false),
			("https://clear.example/", false),
			("https://smuggled.example/", false),
			// each of which a browser mends into another host
			("https:/elsewhere.example/", false),
			("https:elsewhere.example/", false),
			("https:///elsewhere.example/", false),
			(" https://elsewhere.example/", false),
			("ht\ttps://elsewhere.example/", false),
			("https://elsewhere.example#.garden.example/", false),
			("https://elsewhere.example?.garden.example/", false),
			("https://elsewhere.example\\.garden.example/", false),
			("https://elsewhere.example%2F.garden.example/", false),
			("https://elsewhere.example\t/.garden.example/", false),
		] {
			// one that does not parse is sent nowhere
			let is_ok =
				Url::parse(url).and_then(|url| hosts.check(&url)).is_ok();
			if is_ok != allowed {
				wrong.push(url);
			}
		}
		wrong.xpect_empty();
		// and these two are written as paths, so they are the runtime's own
		for (url, written) in [
			("//elsewhere.example/", "/elsewhere.example/"),
			("/\\elsewhere.example/", "/%5Celsewhere.example/"),
		] {
			Url::parse(url).unwrap().to_string().xpect_eq(written);
		}
	}
}
