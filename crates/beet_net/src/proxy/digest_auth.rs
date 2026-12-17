//! HTTP Digest access authentication with SHA-256 (RFC 7616), both halves: the
//! challenge a proxy sends and checks, and the answer a client computes.
//!
//! Only `algorithm=SHA-256` with `qop=auth` is spoken. The password never
//! crosses the wire: the server holds [`DigestCredential`], the hash of
//! `username:realm:password`, and checks that the client's
//! [`DigestResponse`] was computed from it over a nonce the server issued
//! ([`NonceTable`]), so a captured answer is refused when replayed.

use beet_core::prelude::*;
use core::fmt;
use sha2::Digest;
use sha2::Sha256;

/// The secret a Digest server holds, `H(username:realm:password)`, known in
/// RFC 7616 as `H(A1)`. Binds the username and realm, so neither is checked
/// apart from it. [`Debug`] redacts.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let credential = DigestCredential::new("Mufasa", "http-auth@example.org", "Circle of Life");
/// DigestCredential::parse(&credential.to_hex())
/// 	.unwrap()
/// 	.xpect_eq(credential);
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct DigestCredential([u8; 32]);

impl fmt::Debug for DigestCredential {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("DigestCredential(..)")
	}
}

impl DigestCredential {
	/// The credential of `username` with `password` in `realm`.
	pub fn new(username: &str, realm: &str, password: &str) -> Self {
		Self(Sha256::digest(format!("{username}:{realm}:{password}")).into())
	}

	/// The credential as stored, 64 hex digits.
	pub fn parse(hex: &str) -> Result<Self> {
		<[u8; 32]>::try_from(digest_ext::from_hex(hex.trim())?)
			.map_err(|bytes| {
				bevyhow!(
					"a digest credential is 32 bytes of hex, found {}",
					bytes.len()
				)
			})?
			.xmap(Self)
			.xok()
	}

	/// The credential as stored, 64 lowercase hex digits.
	pub fn to_hex(&self) -> String { digest_ext::to_hex(&self.0) }
}

/// A `Proxy-Authenticate` (or `WWW-Authenticate`) Digest challenge.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let challenge = DigestChallenge::new("proxy", "abc").with_stale(true);
/// let header = challenge.to_string();
/// header.clone().xpect_eq(
/// 	r#"Digest realm="proxy", qop="auth", algorithm=SHA-256, nonce="abc", stale=true"#,
/// );
/// DigestChallenge::parse(&header).unwrap().xpect_eq(challenge);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Get, SetWith)]
pub struct DigestChallenge {
	/// The protection space the credential belongs to.
	#[set_with(skip)]
	realm: SmolStr,
	/// The server's one-time value the answer is computed over.
	#[set_with(skip)]
	nonce: SmolStr,
	/// The refused answer was computed from the right credential over a nonce
	/// no longer accepted, so a client answers again without asking its user.
	stale: bool,
}

impl DigestChallenge {
	/// A challenge in `realm` over `nonce`.
	pub fn new(realm: impl Into<SmolStr>, nonce: impl Into<SmolStr>) -> Self {
		Self {
			realm: realm.into(),
			nonce: nonce.into(),
			stale: false,
		}
	}

	/// The challenge in a header value, refusing any but SHA-256 with
	/// `qop=auth`.
	pub fn parse(header: &str) -> Result<Self> {
		let params = AuthParams::parse(header)?;
		params.expect_sha256_auth()?;
		Self {
			realm: params.require("realm")?.into(),
			nonce: params.require("nonce")?.into(),
			stale: params
				.get("stale")
				.is_some_and(|stale| stale.eq_ignore_ascii_case("true")),
		}
		.xok()
	}
}

impl fmt::Display for DigestChallenge {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			r#"Digest realm="{}", qop="auth", algorithm=SHA-256, nonce="{}""#,
			self.realm, self.nonce
		)?;
		if self.stale {
			f.write_str(", stale=true")?;
		}
		Ok(())
	}
}

/// A `Proxy-Authorization` (or `Authorization`) Digest answer to a
/// [`DigestChallenge`].
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct DigestResponse {
	/// Who answers, bound into the credential.
	username: SmolStr,
	/// The challenge's realm.
	realm: SmolStr,
	/// The challenge's nonce.
	nonce: SmolStr,
	/// The request target the answer covers, `host:port` for a CONNECT.
	uri: SmolStr,
	/// How many answers the client has computed over this nonce, from 1.
	nonce_count: u32,
	/// The client's own one-time value.
	cnonce: SmolStr,
	/// The digest proving the credential, lowercase hex.
	response: SmolStr,
}

impl DigestResponse {
	/// The answer to `challenge` for `username` with `password`, covering a
	/// `method` request to `uri`: the client's half.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let challenge = DigestChallenge::new("proxy", "abc");
	/// let answer = DigestResponse::answer(
	/// 	&challenge, "kiosk", "hunter2", "CONNECT", "example.org:443", 1, "xyz",
	/// );
	/// let credential = DigestCredential::new("kiosk", "proxy", "hunter2");
	/// answer.verify(&credential, "CONNECT").xpect_true();
	/// DigestResponse::parse(&answer.to_string()).unwrap().xpect_eq(answer);
	/// ```
	pub fn answer(
		challenge: &DigestChallenge,
		username: &str,
		password: &str,
		method: &str,
		uri: &str,
		nonce_count: u32,
		cnonce: &str,
	) -> Self {
		let credential =
			DigestCredential::new(username, &challenge.realm, password);
		Self {
			username: username.into(),
			realm: challenge.realm.clone(),
			nonce: challenge.nonce.clone(),
			uri: uri.into(),
			nonce_count,
			cnonce: cnonce.into(),
			response: default(),
		}
		.xmap(|mut answer| {
			answer.response = answer.digest(&credential, method).into();
			answer
		})
	}

	/// The answer in a header value, refusing any but SHA-256 with
	/// `qop=auth`.
	pub fn parse(header: &str) -> Result<Self> {
		let params = AuthParams::parse(header)?;
		params.expect_sha256_auth()?;
		let nonce_count = params.require("nc")?;
		Self {
			username: params.require("username")?.into(),
			realm: params.require("realm")?.into(),
			nonce: params.require("nonce")?.into(),
			uri: params.require("uri")?.into(),
			nonce_count: u32::from_str_radix(nonce_count, 16).map_err(
				|_| bevyhow!("digest nc is not hex: {nonce_count:?}"),
			)?,
			cnonce: params.require("cnonce")?.into(),
			response: params.require("response")?.to_ascii_lowercase().into(),
		}
		.xok()
	}

	/// Whether this answer was computed from `credential` for a `method`
	/// request to its [`uri`](Self::uri), compared in constant time. The
	/// nonce's freshness is the [`NonceTable`]'s to judge.
	pub fn verify(&self, credential: &DigestCredential, method: &str) -> bool {
		digest_ext::constant_time_eq(
			self.digest(credential, method).as_bytes(),
			self.response.as_bytes(),
		)
	}

	/// `KD(H(A1), nonce:nc:cnonce:qop:H(A2))`, `A2` being `method:uri`.
	fn digest(&self, credential: &DigestCredential, method: &str) -> String {
		let request = digest_ext::hex::<Sha256>(
			format!("{method}:{}", self.uri).as_bytes(),
		);
		digest_ext::hex::<Sha256>(
			format!(
				"{}:{}:{:08x}:{}:auth:{request}",
				credential.to_hex(),
				self.nonce,
				self.nonce_count,
				self.cnonce,
			)
			.as_bytes(),
		)
	}
}

impl fmt::Display for DigestResponse {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			r#"Digest username="{}", realm="{}", nonce="{}", uri="{}", algorithm=SHA-256, qop=auth, nc={:08x}, cnonce="{}", response="{}""#,
			self.username,
			self.realm,
			self.nonce,
			self.uri,
			self.nonce_count,
			self.cnonce,
			self.response,
		)
	}
}

/// The nonces a Digest server has issued, each accepted until it expires and
/// each of its nonce counts accepted once.
///
/// A client counts its answers over one nonce, and parallel connections may
/// arrive out of order, so each nonce remembers the highest count it has seen
/// and which of the [`WINDOW`](Self::WINDOW) counts below it were used. A
/// count used twice, or older than the window, is a replay. The table holds
/// at most [`CAPACITY`](Self::CAPACITY) nonces, issuing past it forgetting
/// the oldest, whose client then answers a stale challenge.
pub struct NonceTable {
	entries: Vec<NonceEntry>,
	random: SecureRandom,
}

impl fmt::Debug for NonceTable {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("NonceTable")
			.field("live", &self.entries.len())
			.finish_non_exhaustive()
	}
}

/// What a [`NonceTable`] makes of a nonce and its count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonceCheck {
	/// Issued, live, and this count unused: now used.
	Fresh,
	/// Never issued here, forgotten, or expired.
	Stale,
	/// Live, but this count was used already or fell out of the window.
	Replayed,
}

impl NonceTable {
	/// The most nonces held at once.
	pub const CAPACITY: usize = 64;
	/// How many counts below the highest one seen are still accepted once.
	pub const WINDOW: u32 = 64;

	/// An empty table, its nonces drawn from the operating system's entropy.
	pub fn new() -> Result<Self> {
		Self {
			entries: default(),
			random: SecureRandom::new()?,
		}
		.xok()
	}

	/// A fresh nonce, live from `now`, after forgetting every nonce older
	/// than `lifetime` and, at capacity, the oldest.
	pub fn issue(&mut self, now: Instant, lifetime: Duration) -> SmolStr {
		self.entries.retain(|entry| {
			now.saturating_duration_since(entry.issued) < lifetime
		});
		if self.entries.len() >= Self::CAPACITY {
			self.entries.remove(0);
		}
		let nonce: SmolStr =
			digest_ext::to_hex(&self.random.bytes::<16>()).into();
		self.entries.push(NonceEntry {
			nonce: nonce.clone(),
			issued: now,
			highest: 0,
			seen: 0,
		});
		nonce
	}

	/// Judge `nonce` answered with `nonce_count` at `now`, recording the
	/// count when [`NonceCheck::Fresh`].
	pub fn check(
		&mut self,
		nonce: &str,
		nonce_count: u32,
		now: Instant,
		lifetime: Duration,
	) -> NonceCheck {
		let Some(entry) = self.entries.iter_mut().find(|entry| {
			digest_ext::constant_time_eq(
				entry.nonce.as_bytes(),
				nonce.as_bytes(),
			)
		}) else {
			return NonceCheck::Stale;
		};
		if now.saturating_duration_since(entry.issued) >= lifetime {
			return NonceCheck::Stale;
		}
		entry.record(nonce_count)
	}
}

/// One issued nonce and the counts used over it.
struct NonceEntry {
	nonce: SmolStr,
	issued: Instant,
	/// the highest count seen, `0` before any
	highest: u32,
	/// bit `n` set when the count `highest - n` was used
	seen: u64,
}

impl NonceEntry {
	fn record(&mut self, nonce_count: u32) -> NonceCheck {
		if nonce_count == 0 {
			return NonceCheck::Replayed;
		}
		if nonce_count > self.highest {
			let shift = nonce_count - self.highest;
			self.seen = if shift >= NonceTable::WINDOW {
				0
			} else {
				self.seen << shift
			};
			self.seen |= 1;
			self.highest = nonce_count;
			return NonceCheck::Fresh;
		}
		let offset = self.highest - nonce_count;
		if offset >= NonceTable::WINDOW || self.seen & (1 << offset) != 0 {
			return NonceCheck::Replayed;
		}
		self.seen |= 1 << offset;
		NonceCheck::Fresh
	}
}

/// The `key=value` parameters of a Digest header, keys lowercased and quoted
/// values unescaped.
struct AuthParams(Vec<(SmolStr, String)>);

impl AuthParams {
	fn parse(header: &str) -> Result<Self> {
		let header = header.trim();
		let (scheme, mut rest) = header.split_once(' ').unwrap_or((header, ""));
		if !scheme.eq_ignore_ascii_case("digest") {
			bevybail!("not a Digest header: {scheme:?}");
		}
		let mut params = Vec::new();
		loop {
			rest = rest
				.trim_start_matches(|ch: char| ch == ',' || ch.is_whitespace());
			if rest.is_empty() {
				return Self(params).xok();
			}
			let (key, after_key) = rest.split_once('=').ok_or_else(|| {
				bevyhow!("digest parameter without a value: {rest:?}")
			})?;
			let (value, after_value) = Self::value(after_key.trim_start())?;
			params.push((key.trim().to_ascii_lowercase().into(), value));
			rest = after_value;
		}
	}

	/// A token up to the next comma, or a quoted string with its escapes
	/// undone, and what follows it.
	fn value(input: &str) -> Result<(String, &str)> {
		let Some(quoted) = input.strip_prefix('"') else {
			let end = input.find(',').unwrap_or(input.len());
			return (input[..end].trim().to_string(), &input[end..]).xok();
		};
		let mut value = String::new();
		let mut chars = quoted.char_indices();
		while let Some((idx, ch)) = chars.next() {
			match ch {
				'"' => return (value, &quoted[idx + 1..]).xok(),
				'\\' => match chars.next() {
					Some((_, escaped)) => value.push(escaped),
					None => break,
				},
				ch => value.push(ch),
			}
		}
		bevybail!("unterminated quoted digest parameter")
	}

	fn get(&self, key: &str) -> Option<&str> {
		self.0
			.iter()
			.find(|(name, _)| name == key)
			.map(|(_, value)| value.as_str())
	}

	fn require(&self, key: &str) -> Result<&str> {
		self.get(key)
			.ok_or_else(|| bevyhow!("digest header lacks `{key}`"))
	}

	/// Refuse any algorithm but SHA-256 and any qop but `auth`, a missing
	/// algorithm being MD5 and a missing qop RFC 2069's.
	fn expect_sha256_auth(&self) -> Result {
		match self.get("algorithm") {
			Some(algorithm) if algorithm.eq_ignore_ascii_case("SHA-256") => {}
			other => bevybail!("digest algorithm {other:?} is not SHA-256"),
		}
		// a challenge lists its qops, an answer names one
		match self.get("qop") {
			Some(qop) if qop.split(',').any(|qop| qop.trim() == "auth") => {
				Ok(())
			}
			other => bevybail!("digest qop {other:?} is not auth"),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn challenge() -> DigestChallenge { DigestChallenge::new("proxy", "abc") }

	/// RFC 7616's SHA-256 example, section 3.9.1.
	#[beet_core::test]
	fn rfc_7616_example() {
		let challenge = DigestChallenge::new(
			"http-auth@example.org",
			"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v",
		);
		DigestResponse::answer(
			&challenge,
			"Mufasa",
			"Circle of Life",
			"GET",
			"/dir/index.html",
			1,
			"f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ",
		)
		.response()
		.xpect_eq(
			"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1",
		);
	}

	#[beet_core::test]
	fn refuses_the_wrong_password() {
		let answer = DigestResponse::answer(
			&challenge(),
			"kiosk",
			"guess",
			"CONNECT",
			"example.org:443",
			1,
			"xyz",
		);
		answer
			.verify(
				&DigestCredential::new("kiosk", "proxy", "hunter2"),
				"CONNECT",
			)
			.xpect_false();
	}

	#[beet_core::test]
	fn refuses_md5() {
		DigestResponse::parse(
			r#"Digest username="kiosk", realm="proxy", nonce="abc", uri="a:443", algorithm=MD5, qop=auth, nc=00000001, cnonce="xyz", response="00""#,
		)
		.xpect_err();
	}

	#[beet_core::test]
	fn parses_escapes_and_unordered_params() {
		let answer = DigestResponse::parse(
			r#"Digest qop=auth, response="AB", nc=0000000a, uri="a:443", algorithm=SHA-256, cnonce="x\"y", nonce="abc", realm="proxy", username="k,i""#,
		)
		.unwrap();
		answer.username().xpect_eq("k,i");
		answer.cnonce().xpect_eq("x\"y");
		answer.nonce_count().xpect_eq(10);
		answer.response().xpect_eq("ab");
	}

	#[beet_core::test]
	fn counts_are_used_once() {
		let mut table = NonceTable::new().unwrap();
		let now = Instant::now();
		let lifetime = Duration::from_secs(60);
		let nonce = table.issue(now, lifetime);
		table
			.check(&nonce, 2, now, lifetime)
			.xpect_eq(NonceCheck::Fresh);
		// out of order, inside the window
		table
			.check(&nonce, 1, now, lifetime)
			.xpect_eq(NonceCheck::Fresh);
		table
			.check(&nonce, 2, now, lifetime)
			.xpect_eq(NonceCheck::Replayed);
		table
			.check(&nonce, 1, now, lifetime)
			.xpect_eq(NonceCheck::Replayed);
		table
			.check(&nonce, 0, now, lifetime)
			.xpect_eq(NonceCheck::Replayed);
		table
			.check(&nonce, 100, now, lifetime)
			.xpect_eq(NonceCheck::Fresh);
		// below the window
		table
			.check(&nonce, 3, now, lifetime)
			.xpect_eq(NonceCheck::Replayed);
	}

	#[beet_core::test]
	fn nonces_expire() {
		let mut table = NonceTable::new().unwrap();
		let now = Instant::now();
		let lifetime = Duration::from_secs(60);
		let nonce = table.issue(now, lifetime);
		table
			.check(&nonce, 1, now + lifetime, lifetime)
			.xpect_eq(NonceCheck::Stale);
		table
			.check("unknown", 1, now, lifetime)
			.xpect_eq(NonceCheck::Stale);
	}

	#[beet_core::test]
	fn capacity_forgets_the_oldest() {
		let mut table = NonceTable::new().unwrap();
		let now = Instant::now();
		let lifetime = Duration::from_secs(60);
		let first = table.issue(now, lifetime);
		for _ in 0..NonceTable::CAPACITY {
			table.issue(now, lifetime);
		}
		table
			.check(&first, 1, now, lifetime)
			.xpect_eq(NonceCheck::Stale);
	}
}
