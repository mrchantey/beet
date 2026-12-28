use crate::prelude::*;
use beet_core::prelude::*;

/// A cookie a server keeps in a browser for its own pages: no script reads
/// it, and it goes to the whole of the one host and to no name beneath it.
///
/// Served over https it is `Secure` and named `__Host-<name>`, which a browser
/// takes from that host alone, so no page of a name beneath it, nor one read
/// over plain http, may set it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnCookie {
	name: SmolStr,
	is_secure: bool,
	same_site: &'static str,
}

impl OwnCookie {
	/// The cookie `name` of the server at `origin`, sent with a link followed
	/// from another site and with nothing else of one.
	pub fn new(name: &str, origin: &str) -> Self {
		let is_secure = origin.starts_with("https:");
		Self {
			name: match is_secure {
				true => format!("__Host-{name}").into(),
				false => name.into(),
			},
			is_secure,
			same_site: "Lax",
		}
	}

	/// Send it with nothing another site begins, a followed link included.
	pub fn strict(mut self) -> Self {
		self.same_site = "Strict";
		self
	}

	/// Each text a browser sent in `headers` for the cookie, a jar that holds
	/// it twice sending both.
	pub fn read<'a>(
		&self,
		headers: &'a HeaderMap,
	) -> impl Iterator<Item = &'a str> {
		Self::read_named(headers, &self.name)
	}

	/// Each text a browser sent in `headers` for the cookie named `name`,
	/// whoever set it, ie a page's own script.
	pub fn read_named<'a>(
		headers: &'a HeaderMap,
		name: &str,
	) -> impl Iterator<Item = &'a str> {
		headers
			.get_raw("cookie")
			.into_iter()
			.flatten()
			.flat_map(|line| line.split(';'))
			.filter_map(|pair| pair.trim().split_once('='))
			.filter(move |(held, _)| *held == name)
			.map(|(_, text)| text)
	}

	/// The `set-cookie` holding `text` for `age`, no time at all clearing it.
	pub fn set(&self, text: &str, age: Duration) -> String {
		let secure = match self.is_secure {
			true => "; Secure",
			false => "",
		};
		format!(
			"{}={text}; Path=/; HttpOnly; SameSite={}; Max-Age={}{secure}",
			self.name,
			self.same_site,
			age.as_secs()
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Over https a cookie takes the name only its host may set, and is read
	/// by that name alone.
	#[beet_core::test]
	fn is_its_hosts_alone_over_https() {
		let plain = OwnCookie::new("login", "http://localhost:8337");
		plain
			.set("a", Duration::from_secs(5))
			.xpect_eq("login=a; Path=/; HttpOnly; SameSite=Lax; Max-Age=5");
		let secure = OwnCookie::new("login", "https://pds.example").strict();
		secure.set("", Duration::ZERO).xpect_eq(
			"__Host-login=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Secure",
		);
		let mut headers = HeaderMap::default();
		headers
			.set_raw("cookie", "login=set beneath; __Host-login=ours; b=c=d");
		secure
			.read(&headers)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["ours"]);
		plain
			.read(&headers)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["set beneath"]);
		OwnCookie::read_named(&headers, "b")
			.collect::<Vec<_>>()
			.xpect_eq(vec!["c=d"]);
	}
}
