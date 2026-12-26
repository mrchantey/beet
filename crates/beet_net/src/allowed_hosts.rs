//! [`AllowedHosts`], the hosts an environment declares it reaches, whatever
//! enforces them: a forward proxy deciding each tunnel, or a page's
//! `Content-Security-Policy`.

use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// The hosts an environment reaches, each matched by a [`HostPattern`], on
/// the ports of its [`AllowedPorts`], `443` alone by default.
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
/// let hosts = AllowedHosts::new([HostPattern::new("*.example.org")]);
/// hosts.allows_host("www.example.org").xpect_true();
/// hosts.allows_host("example.org").xpect_false();
/// ```
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Component, Reflect, Get, SetWith,
)]
#[reflect(Component, Default)]
pub struct AllowedHosts {
	/// The hosts it reaches.
	#[set_with(skip)]
	hosts: Vec<HostPattern>,
	/// The ports it reaches on any of them.
	ports: AllowedPorts,
}

impl AllowedHosts {
	/// Allow `hosts` on port `443` alone.
	pub fn new(hosts: impl IntoIterator<Item = HostPattern>) -> Self {
		Self {
			hosts: hosts.into_iter().collect(),
			ports: AllowedPorts::default(),
		}
	}

	/// Allow the comma separated `list` on port `443` alone, the form a
	/// setting carries, ie a board's `ALLOWED_HOSTS` ([`host_list`](Self::host_list)).
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let hosts = AllowedHosts::parse_list("example.org, *.example.com").unwrap();
	/// hosts.allows_host("www.example.com").xpect_true();
	/// hosts.host_list().xpect_eq("example.org,*.example.com");
	/// ```
	///
	/// ## Errors
	///
	/// Errors on a malformed pattern, and where `list` names no host, so a
	/// gateway never serves a list it misread.
	pub fn parse_list(list: &str) -> Result<Self> {
		let hosts = list
			.split(',')
			.map(str::trim)
			.filter(|host| !host.is_empty())
			.map(HostPattern::parse)
			.collect::<Result<Vec<_>>>()?;
		if hosts.is_empty() {
			bevybail!("the host list `{list}` names no host");
		}
		Self::new(hosts).xok()
	}

	/// The hosts as a comma separated list, the form
	/// [`parse_list`](Self::parse_list) reads, ports aside.
	pub fn host_list(&self) -> String {
		self.hosts
			.iter()
			.map(HostPattern::as_str)
			.collect::<Vec<_>>()
			.join(",")
	}

	/// Whether a rule matches `host`.
	pub fn allows_host(&self, host: &str) -> bool {
		self.hosts.iter().any(|pattern| pattern.matches(host))
	}

	/// Adds every host and port `other` reaches that this lacks.
	pub fn extend(&mut self, other: &AllowedHosts) {
		for pattern in other.hosts.iter() {
			if !self.hosts.contains(pattern) {
				self.hosts.push(pattern.clone());
			}
		}
		for port in other.ports.iter() {
			if !self.ports.contains(port) {
				self.ports.0.push(*port);
			}
		}
	}

	/// Refuses `inner` where it reaches beyond these rules, naming each
	/// host and port they lack, as an outer gateway refuses a declaration
	/// written after it was provisioned.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let outer = AllowedHosts::new([HostPattern::new("*.example.org")]);
	/// outer
	/// 	.refuse_beyond(&AllowedHosts::new([HostPattern::new("cdn.example.org")]))
	/// 	.xpect_ok();
	/// outer
	/// 	.refuse_beyond(&AllowedHosts::new([HostPattern::new("example.org")]))
	/// 	.unwrap_err()
	/// 	.to_string()
	/// 	.xpect_contains("example.org");
	/// ```
	pub fn refuse_beyond(&self, inner: &AllowedHosts) -> Result {
		let hosts = inner
			.hosts
			.iter()
			.filter(|pattern| {
				!self.hosts.iter().any(|outer| outer.covers(pattern))
			})
			.map(HostPattern::as_str)
			.collect::<Vec<_>>();
		let ports = inner
			.ports
			.iter()
			.filter(|port| !self.ports.contains(port))
			.map(|port| port.to_string())
			.collect::<Vec<_>>();
		match (hosts.is_empty(), ports.is_empty()) {
			(true, true) => Ok(()),
			(false, true) => bevybail!(
				"reaches hosts its gateway refuses: {}",
				hosts.join(", ")
			),
			(true, false) => bevybail!(
				"reaches ports its gateway refuses: {}",
				ports.join(", ")
			),
			(false, false) => bevybail!(
				"reaches hosts its gateway refuses: {}, and ports: {}",
				hosts.join(", "),
				ports.join(", ")
			),
		}
	}
}

/// The ports an environment reaches on any of its hosts, `443` alone by
/// default, so a credential read off a client reaches TLS endpoints alone.
#[derive(Debug, Clone, PartialEq, Eq, Deref, Reflect)]
#[reflect(Default)]
pub struct AllowedPorts(pub Vec<u16>);

impl Default for AllowedPorts {
	fn default() -> Self { Self(vec![443]) }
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
		core::iter::once(entity)
			.chain(self.children.iter_descendants(entity))
			.filter_map(|entity| self.declared.get(entity).ok())
			.fold(None, |reached: Option<AllowedHosts>, declared| {
				let mut reached = reached.unwrap_or_else(|| AllowedHosts {
					hosts: Vec::new(),
					ports: AllowedPorts(Vec::new()),
				});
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
	fn refuses_what_reaches_beyond() {
		let outer = AllowedHosts::new([HostPattern::new("example.org")]);
		outer
			.refuse_beyond(
				&AllowedHosts::new([
					HostPattern::new("example.org"),
					HostPattern::new("example.net"),
				])
				.with_ports(AllowedPorts(vec![443, 8443])),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"reaches hosts its gateway refuses: example.net, and ports: 8443",
			);
	}

	#[beet_core::test]
	fn reaches_what_is_declared_beneath() {
		let mut world = World::new();
		let frame = world
			.spawn((
				AllowedHosts::new([HostPattern::new("settings.example.net")]),
				children![
					(Name::new("runtime"), children![
						AllowedHosts::new([
							HostPattern::new("example.org"),
							HostPattern::new("*.cdn.example.org"),
						])
						.with_ports(AllowedPorts(vec![443, 8443]))
					]),
					AllowedHosts::new([HostPattern::new("example.org")]),
				],
			))
			.id();
		let empty = world.spawn(children![Name::new("nothing")]).id();
		world
			.run_system_once(move |query: AllowedHostsQuery| {
				(query.reached_by(frame), query.reached_by(empty))
			})
			.unwrap()
			.xpect_eq((
				Some(
					AllowedHosts::new([
						HostPattern::new("settings.example.net"),
						HostPattern::new("example.org"),
						HostPattern::new("*.cdn.example.org"),
					])
					.with_ports(AllowedPorts(vec![443, 8443])),
				),
				None,
			));
	}
}
