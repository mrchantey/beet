use beet_core::prelude::*;

/// The redirect address a server lets a client register, by default the
/// loopback one `http://127.0.0.1:<port>/oauth/callback` at any port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectShape {
	/// The host, and with it the scheme.
	pub host: LoopbackHost,
	/// The one port registered, `None` where the server takes any, and for a
	/// [`LoopbackHost::Hosted`] at https's own.
	pub port: Option<u16>,
	/// The path, ie `/oauth/callback`.
	pub path: SmolStr,
}

/// How the host of a redirect is written, which a server compares as text.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum LoopbackHost {
	/// `127.0.0.1`, what RFC 8252 asks for.
	#[default]
	Ip,
	/// `localhost`.
	Localhost,
	/// Another host over https, ie `books.example.org`, for a server that sends
	/// a code to no loopback. Nothing here listens there, so the address the
	/// browser lands on is pasted back.
	Hosted(SmolStr),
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

	/// The redirect uri at `port`, a [`LoopbackHost::Hosted`] being only at the
	/// one it registers.
	pub fn uri(&self, port: u16) -> String {
		let origin = match (&self.host, self.port) {
			(LoopbackHost::Ip, _) => format!("http://127.0.0.1:{port}"),
			(LoopbackHost::Localhost, _) => format!("http://localhost:{port}"),
			(LoopbackHost::Hosted(host), Some(port)) => {
				format!("https://{host}:{port}")
			}
			(LoopbackHost::Hosted(host), None) => format!("https://{host}"),
		};
		let slash = match self.path.starts_with('/') || self.path.is_empty() {
			true => "",
			false => "/",
		};
		format!("{origin}{slash}{}", self.path)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A hosted address is https, at a port only where it registers one.
	#[beet_core::test]
	fn writes_each_host() {
		let uri = |host: LoopbackHost, port: Option<u16>| {
			RedirectShape {
				host,
				port,
				path: "/callback".into(),
			}
			.uri(port.unwrap_or(8742))
		};
		uri(LoopbackHost::Ip, None).xpect_eq("http://127.0.0.1:8742/callback");
		uri(LoopbackHost::Localhost, Some(9000))
			.xpect_eq("http://localhost:9000/callback");
		let hosted = || LoopbackHost::Hosted("books.example.org".into());
		uri(hosted(), None).xpect_eq("https://books.example.org/callback");
		uri(hosted(), Some(8443))
			.xpect_eq("https://books.example.org:8443/callback");
	}
}
