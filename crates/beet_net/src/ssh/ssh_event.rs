use beet_core::prelude::*;
use bytes::Bytes;

/// SSH event payload exchanged between client and server.
///
/// A single enum covering the full lifecycle: connection, data transfer,
/// terminal control, and disconnection.
#[derive(Debug, Clone)]
pub enum SshEvent {
	/// Connection established.
	///
	/// Received on the server when a client opens a session.
	/// Received on the client when the session is ready.
	Connect,
	/// Raw binary data payload.
	Data(Bytes),
	/// Diagnostic bytes for the client's stderr, ie SSH extended data, kept
	/// apart from the [`Data`](Self::Data) a pipe captures as the answer.
	Stderr(Bytes),
	/// Client requests a pseudo-terminal from the server.
	RequestPty(RequestPty),
	/// Terminal window resize notification.
	Resize(SshWindowSize),
	/// Client requests a shell session.
	RequestShell,
	/// Client requests a command in place of a shell, ie the
	/// `/docs` of `ssh -t <host> /docs`.
	RequestExec(SmolStr),
	/// Client requests X11 forwarding.
	RequestX11(RequestX11),
	/// Session closed, optionally with an exit code and reason.
	///
	/// **Send** this to close the connection.
	/// **Receive** this when the peer closes.
	Close(Option<SshCloseFrame>),
}

impl SshEvent {
	/// The SSH extended data type a [`Stderr`](Self::Stderr) payload travels
	/// as (RFC 4254 §5.2). Only the native russh transports frame it.
	#[cfg(all(
		any(feature = "russh_client", feature = "russh_server"),
		not(target_arch = "wasm32")
	))]
	pub(crate) const STDERR_EXTENDED_DATA: u32 = 1;

	/// Create a [`SshEvent::Data`] payload from a UTF-8 string.
	pub fn text(text: impl Into<String>) -> Self {
		Self::Data(Bytes::from(text.into().into_bytes()))
	}

	/// Create a [`SshEvent::Stderr`] payload from a UTF-8 string.
	pub fn stderr(text: impl Into<String>) -> Self {
		Self::Stderr(Bytes::from(text.into().into_bytes()))
	}

	/// Create a [`SshEvent::Data`] payload from raw bytes.
	pub fn bytes(data: impl Into<Bytes>) -> Self { Self::Data(data.into()) }

	/// Returns the inner byte slice if this is a [`SshEvent::Data`] variant.
	pub fn as_bytes(&self) -> Option<&[u8]> {
		match self {
			Self::Data(b) => Some(b.as_ref()),
			_ => None,
		}
	}

	/// Returns the inner string slice if this is a [`SshEvent::Data`] variant containing valid UTF-8.
	pub fn as_str(&self) -> Option<&str> {
		self.as_bytes().and_then(|b| std::str::from_utf8(b).ok())
	}
}

/// A message to send to the SSH peer.
///
/// Trigger this on a connection entity to forward data to the peer.
/// Listen for outgoing events by adding a global observer via [`App::add_observer`].
#[derive(Debug, Clone, Deref, EntityTargetEvent)]
pub struct SshSend(pub SshEvent);

impl SshSend {
	/// Consumes self and returns the inner [`SshEvent`].
	pub fn take(self) -> SshEvent { self.0 }
	/// Returns a reference to the inner [`SshEvent`].
	pub fn inner(&self) -> &SshEvent { &self.0 }
}

/// A message received from the SSH peer.
///
/// Triggered on the connection entity when data arrives from the peer.
/// Listen for incoming events by adding a global observer via [`App::add_observer`].
/// The server entity (if any) can be obtained via `ev.target()`'s parent.
#[derive(Debug, Clone, Deref, EntityTargetEvent)]
pub struct SshRecv(pub SshEvent);

impl SshRecv {
	/// Consumes self and returns the inner [`SshEvent`].
	pub fn take(self) -> SshEvent { self.0 }
	/// Returns a reference to the inner [`SshEvent`].
	pub fn inner(&self) -> &SshEvent { &self.0 }
}

/// Close frame attached to [`SshEvent::Close`].
#[derive(Debug, Clone)]
pub struct SshCloseFrame {
	/// SSH process exit code (0 = success).
	pub code: u32,
	/// Human-readable reason for the closure.
	pub reason: SmolStr,
}

impl SshCloseFrame {
	/// Returns `Ok(())` for code 0, or a [`BevyError`] for non-zero codes.
	pub fn into_result(self) -> Result {
		if self.code == 0 {
			Ok(())
		} else {
			Err(bevyhow!(
				"SSH session closed: {} (code {})",
				self.reason,
				self.code
			))
		}
	}
}

impl From<SshCloseFrame> for Result {
	fn from(frame: SshCloseFrame) -> Self { frame.into_result() }
}

/// Pseudo-terminal request parameters, sent by the client to the server.
#[derive(Debug, Default, Clone)]
pub struct RequestPty {
	/// Terminal type string, e.g. `"xterm-256color"`.
	pub terminal: SmolStr,
	/// Terminal window dimensions.
	pub window: SshWindowSize,
	/// Terminal mode codes as (code, value) pairs per RFC 4254 §8.
	pub terminal_modes: Vec<(u8, u32)>,
}

/// Terminal window dimensions.
#[derive(Debug, Default, Clone, Copy)]
pub struct SshWindowSize {
	/// Width and height in character cells (columns × rows).
	pub cells: UVec2,
	/// Width and height in pixels.
	pub pixels: UVec2,
}

/// X11 forwarding request parameters.
#[derive(Debug, Clone)]
pub struct RequestX11 {
	/// X11 authentication protocol name.
	pub auth_protocol: SmolStr,
	/// X11 authentication cookie.
	pub auth_cookie: SmolStr,
	/// X11 screen number.
	pub screen: u32,
}

/// Per-connection info inserted on each connection entity when a client opens a session.
#[derive(Debug, Default, Clone, Component)]
pub struct SshPeerInfo {
	/// The username supplied during authentication, if any, which anyone may
	/// give as anyone's.
	pub username: Option<SmolStr>,
	/// The client's network address, if the transport exposed it. Read by
	/// a terminal session for its country lookup; not all connections carry one.
	pub peer_addr: Option<std::net::SocketAddr>,
	/// The key the client proved it holds, the one thing here that recognizes
	/// a person on their next visit. `None` where it logged in without one,
	/// which most clients do unless the server [asks](SshServer::ask_key).
	pub key: Option<SshKeyId>,
}

/// Names a public key by its fingerprint, ie `SHA256:47DEQpj8HBSa..`, as
/// `ssh-keygen -l` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SshKeyId(SmolStr);

impl SshKeyId {
	/// The key of `fingerprint`, whose holder has proven it theirs.
	pub(crate) fn new(fingerprint: impl Into<SmolStr>) -> Self {
		Self(fingerprint.into())
	}

	/// The fingerprint, its algorithm first.
	pub fn as_str(&self) -> &str { &self.0 }

	/// The key's name where a path is one, its fingerprint having a `/`.
	pub fn file_name(&self) -> String { digest_ext::to_hex(self.0.as_bytes()) }

	/// The key [`file_name`](Self::file_name) named, `None` for any other
	/// name.
	pub fn of_file_name(file_name: &str) -> Option<Self> {
		digest_ext::from_hex(file_name)
			.ok()
			.and_then(|bytes| String::from_utf8(bytes).ok())
			.map(Self::new)
	}
}

impl std::fmt::Display for SshKeyId {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.0)
	}
}
