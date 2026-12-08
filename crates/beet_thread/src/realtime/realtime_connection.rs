//! [`RealtimeConnection`], the one type any code holding a realtime
//! conversation uses, whatever carries it.
use crate::realtime::*;
use beet_core::prelude::*;
use std::sync::Arc;

/// One live realtime conversation with a provider: events both ways, the
/// microphone's mute, the speaker's silencing and the levels of the
/// microphone and the speaker. The
/// words are the [`realtime`](crate::realtime) module's.
///
/// [`connect`](Self::connect) opens one by the transport installed at startup
/// ([`set_transport`](Self::set_transport)), else the one the target selects
/// ([`try_install_default_transport`](Self::try_install_default_transport)):
/// the browser's own peer on wasm, and natively, with the `webrtc` feature,
/// a peer of `beet_net`'s joined to `beet_av`'s microphone and speaker. A
/// scene declaring a
/// [`RealtimeTransport`], ie a [`MockRealtime`], connects through that
/// instead. Dropping the connection hangs up.
pub struct RealtimeConnection {
	link: Box<dyn RealtimeLink>,
}

/// What a connection is opened with.
#[derive(Debug, Clone, Default)]
pub struct RealtimeConfig {
	/// The provider's session settings the conversation opens with.
	pub session: RealtimeSession,
	/// The bearer the provider is called with, read as the connection opens:
	/// an api key natively, an ephemeral one in a browser, minted where the
	/// api key is kept ([`RealtimeApi::client_secret`]).
	pub key: Option<StoredSecret>,
	/// The microphone a native connection hears, by device name; empty for
	/// the default. A browser's is always its default.
	pub microphone: SmolStr,
	/// The speaker a native connection plays on, by device name; empty for
	/// the default. A browser's is always its default.
	pub speaker: SmolStr,
}

impl RealtimeConfig {
	/// The bearer the provider is called with.
	///
	/// ## Errors
	///
	/// Errors when no key is configured, or its store has none.
	pub async fn bearer(&self) -> Result<SecretValue> {
		let Some(key) = &self.key else {
			bevybail!("a realtime connection needs a key, and none was given");
		};
		key.get()
			.await?
			.ok_or_else(|| bevyhow!("the realtime key is unset"))
	}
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
	/// Drop what the speaker has queued at once, and what the provider
	/// holds for it: over WebRTC the provider sends a response's audio as it
	/// plays, so a cancel alone leaves the rest arriving. Dropping what it
	/// holds truncates its item to what it sent, so the conversation holds
	/// what was heard.
	fn silence(&mut self);
	/// The current levels.
	fn levels(&self) -> AudioLevels;
}

/// The process's realtime transport: installed
/// ([`RealtimeConnection::set_transport`]), else the target's default.
pub type RealtimeConnectFn =
	fn(RealtimeConfig) -> LocalBoxedFuture<'static, Result<RealtimeConnection>>;

static TRANSPORT: BackendSlot<RealtimeConnectFn> =
	BackendSlot::new("realtime transport");

impl RealtimeConnection {
	/// A connection carried by `link`.
	pub fn new(link: impl RealtimeLink) -> Self {
		Self {
			link: Box::new(link),
		}
	}

	/// Open a connection through the process's transport
	/// ([`Self::try_install_default_transport`]).
	///
	/// ## Errors
	///
	/// Errors when the transport fails to connect, or there is none.
	pub async fn connect(config: RealtimeConfig) -> Result<Self> {
		Self::try_install_default_transport()?(config).await
	}

	/// Install the transport [`Self::connect`] uses, whatever the target
	/// selects, as [`Request::set_http_client`](beet_net::prelude::Request::set_http_client)
	/// installs the http one. Call once at startup.
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first connect installed
	/// the default.
	pub fn set_transport(connect: RealtimeConnectFn) -> Result {
		TRANSPORT.install(connect)
	}

	/// The installed transport, else the target's, installed now: the
	/// browser's peer on wasm, the native peer with the `webrtc` feature.
	///
	/// ## Errors
	///
	/// Errors when none is installed and the target has none.
	pub fn try_install_default_transport() -> Result<RealtimeConnectFn> {
		TRANSPORT
			.get_or_install(|| {
				cfg_if! {
					if #[cfg(target_arch = "wasm32")] {
						let connect: RealtimeConnectFn =
							|config| Box::pin(connect_webrtc(config));
						connect.xok()
					} else if #[cfg(feature = "webrtc")] {
						let connect: RealtimeConnectFn =
							|config| Box::pin(NativeRealtime::connect(config));
						connect.xok()
					} else {
						bevybail!(
							"this build has no realtime transport of its own: \
							 enable the `webrtc` feature, install one with \
							 `RealtimeConnection::set_transport`, or declare one \
							 on the scene, ie a `MockRealtime`"
						)
					}
				}
			})
			.copied()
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

	/// Drop what the speaker has queued at once, and what the provider
	/// holds for it ([`RealtimeLink::silence`]).
	pub fn silence(&mut self) { self.link.silence(); }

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
