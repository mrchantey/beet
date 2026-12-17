//! [`ConnectHead`], the request head a forward proxy reads.

use crate::prelude::*;
use beet_core::prelude::*;

/// The head of a request a forward proxy reads: its method, its target and
/// its `Proxy-Authorization`, every other header ignored. Parsed apart from
/// [`Request`] because a CONNECT target is authority-form, `host:port`,
/// which a path-routed request has no place for.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let head = ConnectHead::parse(
/// 	b"CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\n",
/// )
/// .unwrap();
/// head.is_connect().xpect_true();
/// head.target().xpect_eq("example.org:443");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct ConnectHead {
	/// The method as sent, ie `CONNECT`.
	method: SmolStr,
	/// The request target as sent, `host:port` for a CONNECT.
	target: SmolStr,
	/// The `Proxy-Authorization` header's value, if sent.
	proxy_authorization: Option<String>,
}

impl ConnectHead {
	/// The longest head read before refusing it, in bytes.
	pub const MAX_LEN: usize = 8 * 1024;

	/// Parse a head, `head` holding at least its request line and headers.
	pub fn parse(head: &[u8]) -> Result<Self> {
		let end = http_ext::find_header_end(head).unwrap_or(head.len());
		let text = core::str::from_utf8(&head[..end])
			.map_err(|_| bevyhow!("request head is not utf8"))?;
		let mut lines = text.lines();
		let request_line = lines.next().unwrap_or_default();
		let mut parts = request_line.split(' ');
		let (Some(method), Some(target), Some(version), None) =
			(parts.next(), parts.next(), parts.next(), parts.next())
		else {
			bevybail!("malformed request line: {request_line:?}");
		};
		if !version.starts_with("HTTP/1.")
			|| method.is_empty()
			|| target.is_empty()
		{
			bevybail!("malformed request line: {request_line:?}");
		}
		let proxy_authorization = lines
			.filter_map(|line| line.split_once(':'))
			.find(|(name, _)| {
				name.trim().eq_ignore_ascii_case("proxy-authorization")
			})
			.map(|(_, value)| value.trim().to_string());
		Self {
			method: method.into(),
			target: target.into(),
			proxy_authorization,
		}
		.xok()
	}

	/// Whether this is a CONNECT, the only method a tunnel answers.
	pub fn is_connect(&self) -> bool {
		self.method == HttpMethod::Connect.as_str()
	}
}

/// Where a CONNECT asks to tunnel: a host name or IP literal, and a port.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let target = ConnectTarget::parse("[::1]:443").unwrap();
/// target.host().xpect_eq("::1");
/// target.to_string().xpect_eq("[::1]:443");
/// ConnectTarget::parse("example.org").xpect_err();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct ConnectTarget {
	/// A name or IP literal, an IPv6 literal without its brackets.
	host: SmolStr,
	/// The port, which a CONNECT always names.
	port: u16,
}

impl ConnectTarget {
	/// Parse an authority-form target, `host:port` or `[ipv6]:port`.
	pub fn parse(authority: &str) -> Result<Self> {
		let (host, port) = authority.rsplit_once(':').ok_or_else(|| {
			bevyhow!("CONNECT target names no port: {authority:?}")
		})?;
		let host = match host.strip_prefix('[') {
			Some(bracketed) => {
				bracketed.strip_suffix(']').ok_or_else(|| {
					bevyhow!("unclosed IPv6 literal: {authority:?}")
				})?
			}
			None if host.contains(':') => {
				bevybail!("an IPv6 literal must be bracketed: {authority:?}")
			}
			None => host,
		};
		let valid = |ch: char| {
			ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':')
		};
		if host.is_empty() || !host.chars().all(valid) {
			bevybail!("not a host: {host:?}");
		}
		Self {
			host: host.into(),
			port: port.parse().map_err(|_| bevyhow!("not a port: {port:?}"))?,
		}
		.xok()
	}
}

impl core::fmt::Display for ConnectTarget {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self.host.contains(':') {
			true => write!(f, "[{}]:{}", self.host, self.port),
			false => write!(f, "{}:{}", self.host, self.port),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn reads_the_authorization() {
		ConnectHead::parse(
			b"CONNECT a:443 HTTP/1.1\r\nproxy-authorization: Digest x=1\r\n\r\n",
		)
		.unwrap()
		.proxy_authorization()
		.clone()
		.xpect_eq(Some("Digest x=1".to_string()));
	}

	#[beet_core::test]
	fn reads_any_method() {
		let head =
			ConnectHead::parse(b"GET http://a/ HTTP/1.1\r\n\r\n").unwrap();
		head.is_connect().xpect_false();
		head.method().xpect_eq("GET");
	}

	#[beet_core::test]
	fn refuses_malformed_lines() {
		ConnectHead::parse(b"CONNECT\r\n\r\n").xpect_err();
		ConnectHead::parse(b"CONNECT a:443 SPDY/3\r\n\r\n").xpect_err();
		ConnectHead::parse(b"CONNECT a:443 HTTP/1.1 extra\r\n\r\n").xpect_err();
	}

	#[beet_core::test]
	fn refuses_bad_targets() {
		ConnectTarget::parse("a:port").xpect_err();
		ConnectTarget::parse(":443").xpect_err();
		ConnectTarget::parse("::1:443").xpect_err();
		ConnectTarget::parse("user@a:443").xpect_err();
		ConnectTarget::parse("a:70000").xpect_err();
	}
}
