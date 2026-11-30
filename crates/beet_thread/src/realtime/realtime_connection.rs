//! [`RealtimeConnection`], the one type any code holding a realtime
//! conversation uses, whatever carries it.
use crate::realtime::*;
use beet_core::prelude::*;
use bevy::platform::sync::OnceLock;
use std::sync::Arc;

/// One live realtime conversation with a provider: events both ways, the
/// microphone's mute, the speaker's silencing and the levels of the
/// microphone and the speaker. The
/// words are the [`realtime`](crate::realtime) module's.
///
/// [`connect`](Self::connect) opens one by the transport its target
/// selects: the browser's own peer on wasm, else the transport installed at
/// startup ([`set_transport`](Self::set_transport)). A scene declaring a
/// [`RealtimeTransport`], ie a [`MockRealtime`], connects through that
/// instead. Dropping the connection hangs up.
pub struct RealtimeConnection {
	link: Box<dyn RealtimeLink>,
}

/// What a connection is opened with.
#[derive(Debug, Clone, Default)]
pub struct RealtimeConfig {
	/// The provider's session settings the conversation opens with.
	pub session: RealtimeSessionCreateRequest,
	/// The bearer the provider is called with, an ephemeral key in a browser
	/// ([`RealtimeApi::create_session`]).
	pub key: Option<String>,
}

/// The microphone's and the speaker's peak levels, each from `0` to `1`.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct AudioLevels {
	/// What the microphone hears.
	pub microphone: f32,
	/// What the speaker plays.
	pub speaker: f32,
}

/// What carries one connection: a transport's live half, owned by its
/// [`RealtimeConnection`]. Never `Send`, since a browser's peer is not.
pub trait RealtimeLink: 'static {
	/// Send a client event.
	fn send(&mut self, event: &RealtimeClientEvent) -> Result;
	/// The next server event, `None` once the conversation closes. Dropped
	/// before it resolves it loses nothing, so a caller may race it.
	fn recv(
		&mut self,
	) -> LocalBoxedFuture<'_, Option<Result<RealtimeServerEvent>>>;
	/// Mute or open the microphone. A muted microphone still sends silence,
	/// so the conversation stays alive.
	fn set_muted(&mut self, muted: bool);
	/// Drop what the speaker has queued at once, answering how much of the
	/// response it was playing had been heard, so its item is truncated to
	/// that.
	fn silence(&mut self) -> Duration;
	/// The current levels.
	fn levels(&self) -> AudioLevels;
}

/// A runtime installed transport ([`RealtimeConnection::set_transport`]).
pub type RealtimeConnectFn =
	fn(RealtimeConfig) -> LocalBoxedFuture<'static, Result<RealtimeConnection>>;

static TRANSPORT: OnceLock<RealtimeConnectFn> = OnceLock::new();

impl RealtimeConnection {
	/// A connection carried by `link`.
	pub fn new(link: impl RealtimeLink) -> Self {
		Self {
			link: Box::new(link),
		}
	}

	/// Open a connection by the transport the target selects: the browser's
	/// peer on wasm, else the one installed by [`Self::set_transport`].
	///
	/// ## Errors
	///
	/// Errors when the transport fails to connect, or none is installed.
	pub async fn connect(config: RealtimeConfig) -> Result<Self> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				let Some(key) = config.key.clone() else {
					bevybail!(
						"a browser's realtime connection needs an ephemeral \
						 key, minted by `RealtimeApi::create_session`"
					);
				};
				connect_webrtc(key, config.session).await
			} else {
				match TRANSPORT.get() {
					Some(connect) => connect(config).await,
					None => bevybail!(
						"no realtime transport: install one with \
						 `RealtimeConnection::set_transport`, or declare one \
						 on the scene, ie a `MockRealtime`"
					),
				}
			}
		}
	}

	/// Install the transport [`Self::connect`] uses where the target selects
	/// none, as [`Request::set_http_client`](beet_net::prelude::Request::set_http_client)
	/// installs the http one. Call once at startup.
	///
	/// ## Errors
	///
	/// Errors when a transport is already installed.
	pub fn set_transport(connect: RealtimeConnectFn) -> Result {
		TRANSPORT
			.set(connect)
			.map_err(|_| bevyhow!("a realtime transport is already installed"))
	}

	/// Send a client event.
	///
	/// ## Errors
	///
	/// Errors when the transport refuses it, ie its channel closed.
	pub fn send(&mut self, event: &RealtimeClientEvent) -> Result {
		self.link.send(event)
	}

	/// The next server event, `None` once the conversation closes. Safe to
	/// race: dropped before it resolves, it loses nothing.
	pub async fn recv(&mut self) -> Option<Result<RealtimeServerEvent>> {
		self.link.recv().await
	}

	/// Mute or open the microphone.
	pub fn set_muted(&mut self, muted: bool) { self.link.set_muted(muted); }

	/// Drop what the speaker has queued at once, answering how much of the
	/// response it was playing had been heard.
	pub fn silence(&mut self) -> Duration { self.link.silence() }

	/// The microphone's and the speaker's levels.
	pub fn levels(&self) -> AudioLevels { self.link.levels() }
}

/// A transport a scene declares, so the connections opened beneath it go
/// through it rather than the target's own: the handle over a
/// [`RealtimeTransportProvider`], landed by its declaration, ie
/// [`MockRealtime`], and found by ancestry from the agent opening a
/// connection.
#[derive(Clone, Component)]
pub struct RealtimeTransport(Arc<dyn RealtimeTransportProvider>);

/// A declared transport's provider ([`RealtimeTransport`]).
pub trait RealtimeTransportProvider: 'static + Send + Sync {
	/// What the transport is, for logs and errors.
	fn describe(&self) -> String;
	/// Open a connection through this transport. The future is local, since
	/// a browser's peer is not `Send`.
	fn connect(
		&self,
		config: RealtimeConfig,
	) -> LocalBoxedFuture<'static, Result<RealtimeConnection>>;
}

impl RealtimeTransport {
	/// A handle over `provider`.
	pub fn new(provider: impl RealtimeTransportProvider) -> Self {
		Self(Arc::new(provider))
	}

	/// Open a connection through this transport.
	///
	/// ## Errors
	///
	/// Errors when the transport fails to connect.
	pub async fn connect(
		&self,
		config: RealtimeConfig,
	) -> Result<RealtimeConnection> {
		self.0.connect(config).await
	}
}

impl std::fmt::Debug for RealtimeTransport {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_tuple("RealtimeTransport")
			.field(&self.0.describe())
			.finish()
	}
}
