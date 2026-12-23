use beet_core::prelude::*;

/// The loopback address a server lets a client register, by default
/// `http://127.0.0.1:<port>/oauth/callback` at any port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectShape {
	/// How the host is written.
	pub host: LoopbackHost,
	/// The one port registered, `None` where the server takes any.
	pub port: Option<u16>,
	/// The path, ie `/oauth/callback`.
	pub path: SmolStr,
}

/// How a loopback address is written, which a server compares as text.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackHost {
	/// `127.0.0.1`, what RFC 8252 asks for.
	#[default]
	Ip,
	/// `localhost`.
	Localhost,
}

impl Default for RedirectShape {
	fn default() -> Self {
		Self {
			host: default(),
			port: None,
			path: "/oauth/callback".into(),
		}
	}
}

impl RedirectShape {
	/// The port of a redirect nothing listens for, where none is registered.
	pub const PASTED_PORT: u16 = 8742;

	/// The redirect uri at `port`.
	pub fn uri(&self, port: u16) -> String {
		let host = match self.host {
			LoopbackHost::Ip => "127.0.0.1",
			LoopbackHost::Localhost => "localhost",
		};
		let slash = match self.path.starts_with('/') || self.path.is_empty() {
			true => "",
			false => "/",
		};
		format!("http://{host}:{port}{slash}{}", self.path)
	}
}
