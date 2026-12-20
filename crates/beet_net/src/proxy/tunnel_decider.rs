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

/// The ports a CONNECT may name, any host: a proxy's decider unless it is
/// given another, `443` alone by default, so a credential read off a client
/// reaches TLS endpoints alone.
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
#[derive(Debug, Clone, PartialEq, Eq, Deref, Reflect)]
pub struct AllowedPorts(pub Vec<u16>);

impl Default for AllowedPorts {
	fn default() -> Self { Self(vec![443]) }
}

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
