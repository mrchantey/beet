//! [`AllowedHosts`], a [`TunnelDecider`] admitting the hosts its rules name.

use crate::prelude::*;
use beet_core::prelude::*;

/// The hosts a CONNECT may name, each matched by a [`HostPattern`], on the
/// ports of its [`AllowedPorts`], `443` alone by default. Every other target
/// is refused, its [`TunnelReport`] naming the host, so a proxy's log shows
/// what was kept out as well as what passed.
///
/// A host it allows is still refused where it resolves to a private network,
/// that being the [`ForwardProxy`]'s own check.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let hosts = AllowedHosts::new([HostPattern::new("*.example.org")]);
/// let ask = |host: &str, port| {
/// 	TunnelAsk::new(TunnelClient::User("kiosk".into()), host, port)
/// };
/// hosts.decide(&ask("www.example.org", 443)).await.xpect_eq(TunnelDecision::Allow);
/// hosts
/// 	.decide(&ask("example.org", 443))
/// 	.await
/// 	.xpect_eq(TunnelDecision::Refuse("host example.org is not allowed".into()));
/// hosts
/// 	.decide(&ask("www.example.org", 80))
/// 	.await
/// 	.xpect_eq(TunnelDecision::Refuse("port 80 is not allowed".into()));
/// # });
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Get, SetWith)]
pub struct AllowedHosts {
	/// The hosts a CONNECT may name.
	#[set_with(skip)]
	hosts: Vec<HostPattern>,
	/// The ports it may name on any of them.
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

	/// Whether a rule matches `host`.
	pub fn allows_host(&self, host: &str) -> bool {
		self.hosts.iter().any(|pattern| pattern.matches(host))
	}
}

impl TunnelDecider for AllowedHosts {
	async fn decide(&self, ask: &TunnelAsk) -> TunnelDecision {
		match self.ports.decide(ask).await {
			TunnelDecision::Allow if self.allows_host(ask.host()) => {
				TunnelDecision::Allow
			}
			TunnelDecision::Allow => TunnelDecision::Refuse(
				format!("host {} is not allowed", ask.host()).into(),
			),
			refused => refused,
		}
	}
}

/// A rule matching the host a CONNECT names: a name or IP literal exactly,
/// or with a leading `*.` every name below the rest, at any depth, but never
/// the rest itself, so `*.example.org` admits `cdn.example.org` and refuses
/// `example.org`. Matching ignores ASCII case and a host's one trailing dot.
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

	/// Whether this rule matches `host`, the host a CONNECT named.
	pub fn matches(&self, host: &str) -> bool {
		let host = host.strip_suffix('.').unwrap_or(host).as_bytes();
		match self.0.strip_prefix("*.") {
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
}

#[cfg(test)]
mod test {
	use super::*;

	fn ask(host: &str, port: u16) -> TunnelAsk {
		TunnelAsk::new(TunnelClient::User("kiosk".into()), host, port)
	}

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
	async fn refuses_an_undeclared_host() {
		let hosts = AllowedHosts::new([
			HostPattern::new("example.org"),
			HostPattern::new("*.example.com"),
		]);
		hosts
			.decide(&ask("example.org", 443))
			.await
			.xpect_eq(TunnelDecision::Allow);
		hosts
			.decide(&ask("cdn.example.com", 443))
			.await
			.xpect_eq(TunnelDecision::Allow);
		hosts.decide(&ask("example.com", 443)).await.xpect_eq(
			TunnelDecision::Refuse("host example.com is not allowed".into()),
		);
		hosts.decide(&ask("example.net", 443)).await.xpect_eq(
			TunnelDecision::Refuse("host example.net is not allowed".into()),
		);
	}

	#[beet_core::test]
	async fn refuses_a_port_before_its_host() {
		AllowedHosts::new([HostPattern::new("example.org")])
			.with_ports(AllowedPorts(vec![8443]))
			.decide(&ask("example.org", 443))
			.await
			.xpect_eq(TunnelDecision::Refuse("port 443 is not allowed".into()));
	}
}
