//! [`ProxyDialer`], the client side of a [`ForwardProxy`].

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;

/// A [`StreamDialer`] reaching every target through an authenticated forward
/// proxy: it dials the proxy with its own dialer, sends a CONNECT and answers
/// the proxy's Digest challenge, then hands back the tunneled stream.
///
/// Like a browser's auth cache, it remembers the last challenge and answers
/// it ahead of the next CONNECT, counting each answer, so only the first dial
/// and one after a nonce expires take a second round trip. A refusal of a
/// fresh answer is the credential's, and fails the dial.
pub struct ProxyDialer<D> {
	dialer: D,
	proxy: ConnectTarget,
	username: SmolStr,
	password: SecretValue,
	/// the challenge last answered and the count of answers to it
	challenge: Mutex<Option<(DigestChallenge, u32)>>,
}

impl<D> core::fmt::Debug for ProxyDialer<D> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("ProxyDialer")
			.field("proxy", &self.proxy)
			.field("username", &self.username)
			.finish_non_exhaustive()
	}
}

impl<D: StreamDialer> ProxyDialer<D> {
	/// Tunnel through the proxy at `proxy`, reached with `dialer`, as
	/// `username` with `password`.
	pub fn new(
		dialer: D,
		proxy: ConnectTarget,
		username: impl Into<SmolStr>,
		password: SecretValue,
	) -> Self {
		Self {
			dialer,
			proxy,
			username: username.into(),
			password,
			challenge: Mutex::new(None),
		}
	}

	/// The next answer to the remembered challenge, if any.
	fn next_answer(&self, target: &str) -> Result<Option<DigestResponse>> {
		let mut challenge = self
			.challenge
			.lock()
			.unwrap_or_else(PoisonError::into_inner);
		let Some((challenge, count)) = challenge.as_mut() else {
			return Ok(None);
		};
		*count += 1;
		let cnonce = digest_ext::to_hex(&SecureRandom::new()?.bytes::<16>());
		DigestResponse::answer(
			challenge,
			&self.username,
			self.password.expose(),
			HttpMethod::Connect.as_str(),
			target,
			*count,
			&cnonce,
		)
		.xmap(Some)
		.xok()
	}

	/// One CONNECT, answering the stream on `200`, else the status and the
	/// challenge a `407` carried.
	async fn connect(
		&self,
		target: &str,
		answer: Option<&DigestResponse>,
	) -> Result<Result<D::Stream<'_>, (StatusCode, Option<DigestChallenge>)>> {
		let mut stream = self
			.dialer
			.dial(self.proxy.host(), self.proxy.port())
			.await?;
		let mut head =
			format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
		if let Some(answer) = answer {
			head.push_str(&format!("Proxy-Authorization: {answer}\r\n"));
		}
		head.push_str("\r\n");
		stream.write_all(head.as_bytes()).await?;
		let response = Self::read_head(&mut stream).await?;
		let status = response
			.lines()
			.next()
			.and_then(|line| line.split(' ').nth(1))
			.and_then(|code| code.parse::<u16>().ok())
			.map(StatusCode::new)
			.ok_or_else(|| {
				bevyhow!("malformed proxy response: {response:?}")
			})?;
		if status == StatusCode::OK {
			return Ok(Ok(stream));
		}
		let challenge = response
			.lines()
			.filter_map(|line| line.split_once(':'))
			.find(|(name, _)| {
				name.trim().eq_ignore_ascii_case("proxy-authenticate")
			})
			.map(|(_, value)| DigestChallenge::parse(value))
			.transpose()?;
		Ok(Err((status, challenge)))
	}

	/// The response head, read a byte at a time so no tunneled byte is taken
	/// with it.
	async fn read_head(stream: &mut impl ByteStream) -> Result<String> {
		let mut head = Vec::new();
		let mut byte = [0u8; 1];
		while !head.ends_with(b"\r\n\r\n") {
			if head.len() > ConnectHead::MAX_LEN {
				bevybail!("proxy response head is too long");
			}
			match stream.read(&mut byte).await? {
				0 => bevybail!("proxy closed before its response head"),
				_ => head.push(byte[0]),
			}
		}
		String::from_utf8(head)?.xok()
	}
}

impl<D: StreamDialer> StreamDialer for ProxyDialer<D> {
	type Stream<'a>
		= D::Stream<'a>
	where
		Self: 'a;

	async fn dial(&self, host: &str, port: u16) -> Result<D::Stream<'_>> {
		let target = ConnectTarget::parse(&format!("{host}:{port}"))
			.or_else(|_| ConnectTarget::parse(&format!("[{host}]:{port}")))?
			.to_string();
		// the remembered answer, then at most one to a fresh challenge
		let mut answer = self.next_answer(&target)?;
		for _ in 0..2 {
			let (status, challenge) =
				match self.connect(&target, answer.as_ref()).await? {
					Ok(stream) => return Ok(stream),
					Err(refusal) => refusal,
				};
			let Some(challenge) = challenge else {
				bevybail!(
					"proxy refused CONNECT {target}: {}",
					status.as_u16()
				);
			};
			// a fresh answer refused, not as stale, is a wrong credential
			if answer.is_some() && !challenge.stale() {
				bevybail!("proxy refused the credential for CONNECT {target}");
			}
			*self
				.challenge
				.lock()
				.unwrap_or_else(PoisonError::into_inner) = Some((challenge, 0));
			answer = self.next_answer(&target)?;
		}
		bevybail!(
			"proxy answered CONNECT {target} with a stale challenge twice"
		)
	}
}
