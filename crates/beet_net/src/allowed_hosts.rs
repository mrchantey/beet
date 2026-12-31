//! [`AllowedHosts`], the hosts an environment declares it reaches, whatever
//! enforces them: a forward proxy deciding each tunnel, or a page's
//! `Content-Security-Policy`.

use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// The hosts an environment reaches, each an [`AllowedHost`] rule naming the
/// one port it opens, `443` where it names none.
///
/// A component, so any environment's entity declares it: a device behind a
/// proxy, the runtime on it, a page it shows. What an environment reaches is
/// its own declaration with every one beneath it ([`AllowedHostsQuery`]),
/// and whatever guards it enforces that: a forward proxy decides each tunnel
/// by it, a page's server compiles it into a policy the browser enforces.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let hosts = AllowedHosts::new([
/// 	AllowedHost::new("*.example.org"),
/// 	AllowedHost::new("example.com:8443"),
/// ]);
/// hosts.allows("www.example.org", 443).xpect_true();
/// hosts.allows("example.org", 443).xpect_false();
/// hosts.allows("example.com", 8443).xpect_true();
/// hosts.allows("example.com", 443).xpect_false();
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect, Get)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct AllowedHosts {
	/// The hosts it reaches.
	hosts: Vec<AllowedHost>,
}

impl AllowedHosts {
	/// Allow `hosts`.
	pub fn new(hosts: impl IntoIterator<Item = AllowedHost>) -> Self {
		Self {
			hosts: hosts.into_iter().collect(),
		}
	}

	/// Allow the comma separated `list`, the form a setting carries, ie a
	/// board's `ALLOWED_HOSTS` ([`host_list`](Self::host_list)).
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let hosts =
	/// 	AllowedHosts::parse_list("example.org, *.example.com:8443").unwrap();
	/// hosts.allows("www.example.com", 8443).xpect_true();
	/// hosts.host_list().xpect_eq("example.org,*.example.com:8443");
	/// ```
	///
	/// ## Errors
	///
	/// Errors on a malformed rule, and where `list` names no host, so a
	/// gateway never serves a list it misread.
	pub fn parse_list(list: &str) -> Result<Self> {
		let hosts = list
			.split(',')
			.map(str::trim)
			.filter(|host| !host.is_empty())
			.map(AllowedHost::parse)
			.collect::<Result<Vec<_>>>()?;
		if hosts.is_empty() {
			bevybail!("the host list `{list}` names no host");
		}
		Self::new(hosts).xok()
	}

	/// The hosts as a comma separated list, the form
	/// [`parse_list`](Self::parse_list) reads.
	pub fn host_list(&self) -> String {
		self.hosts
			.iter()
			.map(AllowedHost::as_str)
			.collect::<Vec<_>>()
			.join(",")
	}

	/// Whether a rule allows `host` on `port`.
	pub fn allows(&self, host: &str, port: u16) -> bool {
		self.hosts
			.iter()
			.any(|rule| rule.port() == port && rule.host().matches(host))
	}

	/// Whether all that `inner` allows, a rule here allows too.
	pub fn covers(&self, inner: &AllowedHost) -> bool {
		self.hosts.iter().any(|rule| rule.covers(inner))
	}

	/// Adds every rule of `other` that this lacks.
	pub fn extend(&mut self, other: &AllowedHosts) {
		for rule in &other.hosts {
			if !self.hosts.contains(rule) {
				self.hosts.push(rule.clone());
			}
		}
	}

	/// Each rule of `inner` these do not cover.
	pub fn beyond(&self, inner: &AllowedHosts) -> AllowedHosts {
		Self::new(
			inner
				.hosts
				.iter()
				.filter(|rule| !self.covers(rule))
				.cloned(),
		)
	}

	/// Refuses `inner` where it reaches beyond these rules, naming each
	/// rule they lack, as an outer gateway refuses a declaration written
	/// after it was provisioned.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let outer = AllowedHosts::new([AllowedHost::new("*.example.org")]);
	/// outer
	/// 	.refuse_beyond(&AllowedHosts::new([AllowedHost::new("cdn.example.org")]))
	/// 	.xpect_ok();
	/// outer
	/// 	.refuse_beyond(&AllowedHosts::new([AllowedHost::new("example.org")]))
	/// 	.unwrap_err()
	/// 	.to_string()
	/// 	.xpect_contains("example.org");
	/// ```
	pub fn refuse_beyond(&self, inner: &AllowedHosts) -> Result {
		let beyond = self.beyond(inner);
		if !beyond.hosts.is_empty() {
			bevybail!(
				"reaches hosts its gateway refuses: {}",
				beyond.host_list().replace(',', ", ")
			);
		}
		OK
	}
}

/// One rule of [`AllowedHosts`], the hosts a [`HostPattern`] matches on one
/// port: `example.org` for `443`, `example.org:8443` for another, an IPv6
/// literal bracketed where it names a port, `[::1]:8443`. Held in one form,
/// lowercase and `:443` left off, so equal rules compare equal.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let rule = AllowedHost::new("*.Example.org:8443");
/// rule.host().xpect_eq(HostPattern::new("*.example.org"));
/// rule.port().xpect_eq(8443);
/// AllowedHost::new("example.org:443").as_str().xpect_eq("example.org");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect, StringPrimitive)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
pub struct AllowedHost(SmolStr);

impl AllowedHost {
	/// The port of a rule naming none, so a credential read off a client
	/// reaches TLS endpoints alone unless another is written.
	const DEFAULT_PORT: u16 = 443;

	/// Parse a rule, a [`HostPattern`] and the port it may name.
	///
	/// ## Errors
	///
	/// Errors on a malformed host, and on a port that is empty, zero or no
	/// number.
	pub fn parse(rule: &str) -> Result<Self> {
		let (host, port) = Self::split(rule);
		let host = HostPattern::parse(host)?;
		let port = match port {
			None => Self::DEFAULT_PORT,
			Some(port) => port
				.parse::<u16>()
				.ok()
				.filter(|number| {
					*number != 0 && port.bytes().all(|ch| ch.is_ascii_digit())
				})
				.ok_or_else(|| bevyhow!("not a port in host rule {rule:?}"))?,
		};
		match port {
			Self::DEFAULT_PORT => Self(host.as_str().into()),
			port => Self(format!("{}:{port}", host.url_host()).into()),
		}
		.xok()
	}

	/// A rule written in code, ie `AllowedHost::new("example.org:8443")`;
	/// authored input goes through [`parse`](Self::parse).
	///
	/// # Panics
	///
	/// Panics if the rule is invalid.
	pub fn new(rule: &str) -> Self { Self::parse(rule).unwrap() }

	/// The host of `rule` and the text of its port, the brackets of an IPv6
	/// literal left off and a bare one, of several colons, read whole.
	fn split(rule: &str) -> (&str, Option<&str>) {
		if let Some((host, rest)) =
			rule.strip_prefix('[').and_then(|rest| rest.split_once(']'))
		{
			// anything but a port after the bracket is no port either
			return match rest {
				"" => (host, None),
				rest => (host, Some(rest.strip_prefix(':').unwrap_or(rest))),
			};
		}
		match rule.split_once(':') {
			Some((host, port)) if !port.contains(':') => (host, Some(port)),
			_ => (rule, None),
		}
	}

	/// The hosts it matches.
	pub fn host(&self) -> HostPattern {
		HostPattern(Self::split(&self.0).0.into())
	}

	/// The port it opens.
	pub fn port(&self) -> u16 {
		Self::split(&self.0)
			.1
			.and_then(|port| port.parse().ok())
			.unwrap_or(Self::DEFAULT_PORT)
	}

	/// Its origin over `https:`, as a `Content-Security-Policy` names a source, a
	/// port other than `443` written out.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// AllowedHost::new("*.example.org:8443")
	/// 	.origin()
	/// 	.xpect_eq("https://*.example.org:8443");
	/// ```
	pub fn origin(&self) -> String {
		let host = self.host().url_host();
		match self.port() {
			Self::DEFAULT_PORT => format!("https://{host}"),
			port => format!("https://{host}:{port}"),
		}
	}

	/// Whether all that `inner` allows, this allows too.
	pub fn covers(&self, inner: &AllowedHost) -> bool {
		self.port() == inner.port() && self.host().covers(&inner.host())
	}
}

/// A rule matching a host: a name or IP literal exactly, or with a leading
/// `*.` every name below the rest, at any depth, but never the rest itself,
/// so `*.example.org` admits `cdn.example.org` and refuses `example.org`, as
/// a `Content-Security-Policy` source reads it. Matching ignores ASCII case
/// and a host's one trailing dot.
///
/// A `*.` rule names at least two labels, so no rule admits a whole
/// top-level domain.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let pattern = HostPattern::new("*.Example.org");
/// pattern.matches("a.b.example.ORG.").xpect_true();
/// pattern.matches("example.org").xpect_false();
/// pattern.matches("badexample.org").xpect_false();
/// HostPattern::parse("*.org").xpect_err();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect, StringPrimitive)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
pub struct HostPattern(SmolStr);

impl HostPattern {
	/// Parse a rule, a host name or IP literal (an IPv6 one unbracketed)
	/// optionally led by `*.`, held lowercase.
	pub fn parse(pattern: &str) -> Result<Self> {
		let (wildcard, host) = match pattern.strip_prefix("*.") {
			Some(rest) => (true, rest),
			None => (false, pattern),
		};
		let valid = |ch: char| {
			ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':')
		};
		if host.is_empty() || !host.chars().all(valid) {
			bevybail!("not a host pattern: {pattern:?}");
		}
		if host.split('.').any(str::is_empty) && !host.contains(':') {
			bevybail!("a host pattern has an empty label: {pattern:?}");
		}
		if wildcard && (host.contains(':') || !host.contains('.')) {
			bevybail!(
				"a `*.` pattern names a domain of two or more labels: {pattern:?}"
			);
		}
		Self(pattern.to_ascii_lowercase().into()).xok()
	}

	/// A rule written in code, ie `HostPattern::new("*.example.org")`;
	/// authored input goes through [`parse`](Self::parse).
	///
	/// # Panics
	///
	/// Panics if the pattern is invalid.
	pub fn new(pattern: &str) -> Self { Self::parse(pattern).unwrap() }

	/// The domain below which a `*.` rule matches, `None` for an exact one.
	pub fn wildcard_domain(&self) -> Option<&str> { self.0.strip_prefix("*.") }

	/// The host as a url writes it, and a `Content-Security-Policy` source: an
	/// IPv6 literal bracketed.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// HostPattern::new("::1").url_host().xpect_eq("[::1]");
	/// HostPattern::new("*.example.org").url_host().xpect_eq("*.example.org");
	/// ```
	pub fn url_host(&self) -> SmolStr {
		match self.0.contains(':') {
			true => format!("[{}]", self.0).into(),
			false => self.0.clone(),
		}
	}

	/// Whether this rule matches `host`.
	pub fn matches(&self, host: &str) -> bool {
		let host = host.strip_suffix('.').unwrap_or(host).as_bytes();
		match self.wildcard_domain() {
			// a label, a dot, then the domain
			Some(domain) => {
				let domain = domain.as_bytes();
				host.len() > domain.len() + 1
					&& host[host.len() - domain.len() - 1] == b'.'
					&& host[host.len() - domain.len()..]
						.eq_ignore_ascii_case(domain)
			}
			None => host.eq_ignore_ascii_case(self.0.as_bytes()),
		}
	}

	/// Whether every host `inner` matches, this matches too.
	pub fn covers(&self, inner: &HostPattern) -> bool {
		match (self.wildcard_domain(), inner.wildcard_domain()) {
			(_, None) => self.matches(&inner.0),
			// `*.example.org` covers `*.example.org` and `*.cdn.example.org`
			(Some(outer), Some(domain)) => {
				domain == outer || self.matches(domain)
			}
			(None, Some(_)) => false,
		}
	}
}

/// Reads what an environment reaches: its own [`AllowedHosts`] with every
/// one declared beneath it, so a gateway guarding a device enforces the hosts
/// of each runtime and page inside it.
#[derive(SystemParam)]
pub struct AllowedHostsQuery<'w, 's> {
	declared: Query<'w, 's, &'static AllowedHosts>,
	children: Query<'w, 's, &'static Children>,
}

impl AllowedHostsQuery<'_, '_> {
	/// The hosts `entity` and everything beneath it reach, `None` where none
	/// of them declares any.
	pub fn reached_by(&self, entity: Entity) -> Option<AllowedHosts> {
		if self.declared.is_empty() {
			return None;
		}
		core::iter::once(entity)
			.chain(self.children.iter_descendants(entity))
			.filter_map(|entity| self.declared.get(entity).ok())
			.fold(None, |reached: Option<AllowedHosts>, declared| {
				let mut reached = reached.unwrap_or_default();
				reached.extend(declared);
				Some(reached)
			})
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn matches_a_name_exactly() {
		let pattern = HostPattern::new("example.org");
		pattern.matches("example.org").xpect_true();
		pattern.matches("EXAMPLE.org.").xpect_true();
		pattern.matches("www.example.org").xpect_false();
		pattern.matches("example.org.evil").xpect_false();
	}

	#[beet_core::test]
	fn matches_below_a_wildcard() {
		let pattern = HostPattern::new("*.example.org");
		pattern.matches("www.example.org").xpect_true();
		pattern.matches("a.b.example.org").xpect_true();
		pattern.matches("example.org").xpect_false();
		pattern.matches(".example.org").xpect_false();
		pattern.matches("wwwexample.org").xpect_false();
		pattern.matches("www.example.org.evil").xpect_false();
	}

	#[beet_core::test]
	fn matches_an_ip_literal() {
		HostPattern::new("93.184.215.14")
			.matches("93.184.215.14")
			.xpect_true();
		HostPattern::new("::1").matches("::1").xpect_true();
	}

	#[beet_core::test]
	fn refuses_malformed_patterns() {
		HostPattern::parse("").xpect_err();
		HostPattern::parse("*.").xpect_err();
		HostPattern::parse("*").xpect_err();
		HostPattern::parse("*.org").xpect_err();
		HostPattern::parse("a.*.example.org").xpect_err();
		HostPattern::parse("*.*.example.org").xpect_err();
		HostPattern::parse("example..org").xpect_err();
		HostPattern::parse("user@example.org").xpect_err();
		HostPattern::parse("*.::1").xpect_err();
	}

	#[beet_core::test]
	fn covers_what_it_matches() {
		let wildcard = HostPattern::new("*.example.org");
		wildcard
			.covers(&HostPattern::new("cdn.example.org"))
			.xpect_true();
		wildcard
			.covers(&HostPattern::new("*.example.org"))
			.xpect_true();
		wildcard
			.covers(&HostPattern::new("*.cdn.example.org"))
			.xpect_true();
		wildcard
			.covers(&HostPattern::new("example.org"))
			.xpect_false();
		HostPattern::new("cdn.example.org")
			.covers(&HostPattern::new("*.cdn.example.org"))
			.xpect_false();
	}

	#[beet_core::test]
	fn a_rule_holds_one_form() {
		for (rule, text, host, port) in [
			("Example.org", "example.org", "example.org", 443),
			("example.org:443", "example.org", "example.org", 443),
			(
				"*.example.org:8443",
				"*.example.org:8443",
				"*.example.org",
				8443,
			),
			("::1", "::1", "::1", 443),
			("[::1]", "::1", "::1", 443),
			("[::1]:443", "::1", "::1", 443),
			("[::1]:8443", "[::1]:8443", "::1", 8443),
		] {
			let rule = AllowedHost::new(rule);
			rule.as_str().xpect_eq(text);
			rule.host().xpect_eq(HostPattern::new(host));
			rule.port().xpect_eq(port);
		}
	}

	#[beet_core::test]
	fn refuses_malformed_rules() {
		for rule in [
			"",
			":443",
			"example.org:",
			"example.org:0",
			"example.org:+443",
			"example.org:65536",
			"example.org:https",
			"[::1]:",
			"[::1]8443x",
			"[::1",
		] {
			AllowedHost::parse(rule).xpect_err();
		}
	}

	#[beet_core::test]
	fn refuses_what_reaches_beyond() {
		let err = AllowedHosts::new([AllowedHost::new("example.org")])
			.refuse_beyond(&AllowedHosts::new([
				AllowedHost::new("example.org"),
				AllowedHost::new("example.org:8443"),
				AllowedHost::new("example.net"),
			]))
			.unwrap_err();
		BevyhowError::unlocated(&err.to_string()).xpect_eq(
			"reaches hosts its gateway refuses: example.org:8443, example.net",
		);
	}

	/// Each declaration's port stays with its own host, through the text a
	/// setting carries too.
	#[beet_core::test]
	fn reaches_what_is_declared_beneath() {
		let mut world = World::new();
		let frame = world
			.spawn((
				AllowedHosts::new([AllowedHost::new("settings.example.net")]),
				children![
					(Name::new("runtime"), children![AllowedHosts::new([
						AllowedHost::new("example.org:8443"),
						AllowedHost::new("*.cdn.example.org"),
					])]),
					AllowedHosts::new([AllowedHost::new("example.org:8443")]),
				],
			))
			.id();
		let empty = world.spawn(children![Name::new("nothing")]).id();
		let (reached, nothing) = world
			.run_system_once(move |query: AllowedHostsQuery| {
				(query.reached_by(frame), query.reached_by(empty))
			})
			.unwrap();
		nothing.xpect_none();
		let reached = reached.unwrap();
		reached.host_list().xpect_eq(
			"settings.example.net,example.org:8443,*.cdn.example.org",
		);
		AllowedHosts::parse_list(&reached.host_list())
			.unwrap()
			.xpect_eq(reached.clone());
		reached.allows("settings.example.net", 443).xpect_true();
		reached.allows("example.org", 8443).xpect_true();
		reached.allows("settings.example.net", 8443).xpect_false();
		reached.allows("example.org", 443).xpect_false();
	}
}
