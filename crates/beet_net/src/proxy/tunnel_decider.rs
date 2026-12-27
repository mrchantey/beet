//! [`TunnelDecider`], what a [`ForwardProxy`] asks before it opens a tunnel.

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use core::fmt;
use core::future::Future;

/// Decides whether an admitted client may open a tunnel to a target, asked
/// once per tunnel before its dial.
///
/// Async, so a decider may wait on whoever it asks, ie an operator answering
/// a host no rule names. Its answer is never the last word on the target's
/// network: a [`ForwardProxy`] still refuses a target that is not public, by
/// the address its name resolved to, unless it is told
/// [`allow_private_targets`](ForwardProxy::allow_private_targets).
///
/// [`AllowedPorts`] is the decider a proxy has unless given another,
/// [`AllowedHosts`] one admitting the hosts its rules name.
pub trait TunnelDecider: 'static + Send + Sync + fmt::Debug {
	/// Answer whether `ask`'s client may reach its target.
	fn decide(&self, ask: &TunnelAsk) -> impl Future<Output = TunnelDecision>;
}

/// One tunnel put to a [`TunnelDecider`]: who asked, for which host and port.
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct TunnelAsk {
	/// The admitted client asking.
	client: TunnelClient,
	/// The host the CONNECT named, a name or an IP literal.
	host: SmolStr,
	/// The port the CONNECT named.
	port: u16,
}

impl TunnelAsk {
	/// `client` asking for `host` and `port`.
	pub fn new(
		client: TunnelClient,
		host: impl Into<SmolStr>,
		port: u16,
	) -> Self {
		Self {
			client,
			host: host.into(),
			port,
		}
	}
}

/// Who an admitted client is, by what admitted it ([`ProxyAdmission`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TunnelClient {
	/// The username a Digest answer proved.
	User(SmolStr),
	/// The listener the client arrived on, ie the unix socket its file
	/// permissions give one client alone.
	Listener(StreamAddr),
}

impl fmt::Display for TunnelClient {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::User(user) => write!(f, "{user}"),
			Self::Listener(addr) => write!(f, "{addr}"),
		}
	}
}

/// A [`TunnelDecider`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelDecision {
	/// Open the tunnel.
	Allow,
	/// Refuse it with `403`, saying why in its [`TunnelReport`].
	Refuse(SmolStr),
}

/// [`AllowedPorts`] as a decider: a proxy's unless it is given another.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let ask = TunnelAsk::new(TunnelClient::User("kiosk".into()), "example.org", 22);
/// AllowedPorts::default()
/// 	.decide(&ask)
/// 	.await
/// 	.xpect_eq(TunnelDecision::Refuse("port 22 is not allowed".into()));
/// # });
/// ```
impl TunnelDecider for AllowedPorts {
	async fn decide(&self, ask: &TunnelAsk) -> TunnelDecision {
		match self.0.contains(&ask.port) {
			true => TunnelDecision::Allow,
			false => TunnelDecision::Refuse(
				format!("port {} is not allowed", ask.port).into(),
			),
		}
	}
}

/// [`AllowedHosts`] as a decider, refusing every host no rule names and a
/// named one on a port its rule does not open, its [`TunnelReport`] naming the host, so a proxy's log
/// shows what was kept out as well as what passed. A host it allows is still
/// refused where it resolves to a private network, that being the
/// [`ForwardProxy`]'s own check.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let hosts = AllowedHosts::new([AllowedHost::new("*.example.org")]);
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
impl TunnelDecider for AllowedHosts {
	async fn decide(&self, ask: &TunnelAsk) -> TunnelDecision {
		if self.allows(ask.host(), ask.port()) {
			return TunnelDecision::Allow;
		}
		let is_named = self
			.hosts()
			.iter()
			.any(|rule| rule.host().matches(ask.host()));
		TunnelDecision::Refuse(
			match is_named {
				true => format!("port {} is not allowed", ask.port()),
				false => format!("host {} is not allowed", ask.host()),
			}
			.into(),
		)
	}
}

/// Any [`TunnelDecider`], shared, so a [`ProxyServer`] declares one and each
/// start's [`ForwardProxy`] asks the same.
#[derive(Clone)]
pub struct SharedDecider(Arc<dyn ErasedDecider>);

impl SharedDecider {
	/// Share `decider`.
	pub fn new(decider: impl TunnelDecider) -> Self { Self(Arc::new(decider)) }

	/// Answer whether `ask`'s client may reach its target.
	pub async fn decide(&self, ask: &TunnelAsk) -> TunnelDecision {
		self.0.decide_boxed(ask).await
	}
}

impl fmt::Debug for SharedDecider {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		self.0.fmt_erased(f)
	}
}

/// [`TunnelDecider`] as an object, its future boxed.
trait ErasedDecider: 'static + Send + Sync {
	fn decide_boxed<'a>(
		&'a self,
		ask: &'a TunnelAsk,
	) -> LocalBoxedFuture<'a, TunnelDecision>;

	fn fmt_erased(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}

impl<T: TunnelDecider> ErasedDecider for T {
	fn decide_boxed<'a>(
		&'a self,
		ask: &'a TunnelAsk,
	) -> LocalBoxedFuture<'a, TunnelDecision> {
		Box::pin(self.decide(ask))
	}

	fn fmt_erased(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		fmt::Debug::fmt(self, f)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn ask(host: &str, port: u16) -> TunnelAsk {
		TunnelAsk::new(TunnelClient::User("kiosk".into()), host, port)
	}

	#[beet_core::test]
	async fn refuses_an_undeclared_host() {
		let hosts = AllowedHosts::new([
			AllowedHost::new("example.org"),
			AllowedHost::new("*.example.com"),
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
	async fn refuses_a_port_its_host_does_not_name() {
		let hosts = AllowedHosts::new([
			AllowedHost::new("example.org:8443"),
			AllowedHost::new("example.net"),
		]);
		hosts
			.decide(&ask("example.org", 8443))
			.await
			.xpect_eq(TunnelDecision::Allow);
		hosts
			.decide(&ask("example.org", 443))
			.await
			.xpect_eq(TunnelDecision::Refuse("port 443 is not allowed".into()));
		hosts.decide(&ask("example.net", 8443)).await.xpect_eq(
			TunnelDecision::Refuse("port 8443 is not allowed".into()),
		);
	}
}
