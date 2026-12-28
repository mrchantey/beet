//! [`ForwardProxy`], the target-agnostic CONNECT proxy.

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;
use bevy::platform::sync::atomic::AtomicUsize;
use bevy::platform::sync::atomic::Ordering;
use core::net::IpAddr;

/// An admitting forward proxy that only tunnels: it reads a CONNECT, admits
/// its client ([`ProxyAdmission`]), asks its [`TunnelDecider`] about the
/// target, dials it and pumps bytes both ways until either side closes. It
/// never parses or forwards a plain request.
///
/// Generic over the [`StreamListener`] it accepts on and the [`StreamDialer`]
/// it reaches targets through, so the same core runs over `async-io` natively
/// and over embassy-net on a bare target, two stacks in one box. Each
/// connection ends in one [`TunnelReport`], logged as it ends. A request is
/// refused, in this order, with:
///
/// 1. `400`, `408` or `431` for a head that is malformed, late or too long,
/// 2. `405` for any method but CONNECT,
/// 3. `407` with a fresh [`DigestChallenge`] without a valid
///    [`DigestResponse`], marked stale when the answer proved the credential
///    over a nonce expired or a count replayed, where the proxy admits by
///    [`ProxyAdmission::Digest`],
/// 4. `403` for an IP literal on a private network, unless
///    [`allow_private_targets`](Self::allow_private_targets), before any
///    decider is asked,
/// 5. `403` for a target the [`decider`](Self::with_decider) refuses,
/// 6. `503` while [`max_tunnels`](Self::max_tunnels) are open,
/// 7. `502` when the target cannot be reached,
/// 8. `403` for a name that resolved to a private network, unless
///    [`allow_private_targets`](Self::allow_private_targets), judged by the
///    address it connected to, so a name a decider allowed reaches nothing on
///    the proxy's own networks.
///
/// Every refusal closes its connection.
#[derive(Debug, Get, SetWith)]
pub struct ForwardProxy {
	/// How a client is admitted.
	#[set_with(skip)]
	admission: ProxyAdmission,
	/// The protection space a Digest credential was hashed in, which a client
	/// shows its user when asked for it.
	#[set_with(into)]
	realm: SmolStr,
	/// Whether a tunnel may be opened, asked once per tunnel.
	#[get(skip)]
	#[set_with(skip)]
	decider: SharedDecider,
	/// Whether a target may be private, loopback or link-local, whatever the
	/// decider answered, `false` by default, so a client reaches the public
	/// internet alone and never the networks the proxy sits on.
	allow_private_targets: bool,
	/// The most tunnels open at once, past which a request is answered `503`.
	max_tunnels: usize,
	/// How long a client has to send its head.
	head_timeout: Duration,
	/// How long a dial may take.
	dial_timeout: Duration,
	/// How long an issued nonce is accepted.
	nonce_lifetime: Duration,
	/// Bytes buffered each way in each tunnel.
	buffer_len: usize,
	#[get(skip)]
	#[set_with(skip)]
	nonces: Mutex<NonceTable>,
	/// how many tunnels are open
	#[get(skip)]
	#[set_with(skip)]
	tunnels: AtomicUsize,
}

/// How a [`ForwardProxy`] admits a client before asking its decider about
/// the target. There is no open proxy: a proxy is always told one.
#[derive(Debug, Clone)]
pub enum ProxyAdmission {
	/// A client proves this credential, hashed in the proxy's
	/// [`realm`](ForwardProxy::realm), with HTTP Digest, ie a kiosk crossing
	/// a box's Wi-Fi.
	Digest(DigestCredential),
	/// Every client the proxy's listener accepts is admitted, known by that
	/// listener's address, so the listener must be one only its client
	/// reaches: a unix socket whose file only that client can open, ie one
	/// socket per sandbox.
	Listener,
}

impl From<DigestCredential> for ProxyAdmission {
	fn from(credential: DigestCredential) -> Self { Self::Digest(credential) }
}

impl ForwardProxy {
	/// A proxy admitting clients by `admission`, a [`DigestCredential`]
	/// hashed in [`realm`](Self::realm) or the listener they arrived on, and
	/// tunneling where `decider` allows, with every other setting its default.
	/// What it reaches is always told.
	pub fn new(
		admission: impl Into<ProxyAdmission>,
		decider: impl TunnelDecider,
	) -> Result<Self> {
		Self {
			admission: admission.into(),
			realm: "proxy".into(),
			decider: SharedDecider::new(decider),
			allow_private_targets: false,
			max_tunnels: 16,
			head_timeout: Duration::from_secs(10),
			dial_timeout: Duration::from_secs(10),
			nonce_lifetime: Duration::from_secs(300),
			buffer_len: 4096,
			nonces: Mutex::new(NonceTable::new()?),
			tunnels: AtomicUsize::new(0),
		}
		.xok()
	}

	/// Ask `decider` whether each tunnel may open, in place of the one given.
	pub fn with_decider(mut self, decider: impl TunnelDecider) -> Self {
		self.decider = SharedDecider::new(decider);
		self
	}

	/// Serve every connection `listener` accepts, reaching targets through
	/// `dialer`, until dropped.
	///
	/// Runs one accept loop per tunnel and one spare in a single task, so the
	/// spare answers `503` while every tunnel is taken rather than leaving a
	/// client queued. A failed accept is logged and retried.
	///
	/// ## Errors
	///
	/// Errors when the listener cannot say its address, which a proxy
	/// admitting by [`ProxyAdmission::Listener`] knows its clients by.
	pub async fn serve(
		&self,
		listener: &impl StreamListener,
		dialer: &impl StreamDialer,
	) -> Result {
		let arrived_on = listener.local_addr()?;
		let loops = (0..=self.max_tunnels).map(|_| async {
			loop {
				match listener.accept().await {
					Ok(client) => {
						self.serve_connection(client, &arrived_on, dialer)
							.await;
					}
					Err(err) => {
						warn!("proxy accept failed: {err}");
						time_ext::sleep(Duration::from_millis(100)).await;
					}
				}
			}
		});
		async_ext::join_all(loops).await;
		Ok(())
	}

	/// Serve one connection accepted on the listener at `arrived_on` to its
	/// end, logging and answering its [`TunnelReport`].
	pub async fn serve_connection(
		&self,
		mut client: impl ByteStream,
		arrived_on: &StreamAddr,
		dialer: &impl StreamDialer,
	) -> TunnelReport {
		let mut report = TunnelReport::new();
		let (outcome, detail) = match self
			.tunnel(&mut client, arrived_on, dialer, &mut report)
			.await
		{
			Ok(detail) => (TunnelOutcome::Tunneled, detail),
			Err(refusal) => {
				let detail = refusal.detail.clone();
				self.refuse(&mut client, &refusal).await;
				(refusal.outcome, detail)
			}
		};
		let report = report.end(outcome, detail);
		report.log();
		report
	}

	/// Admit and pump one tunnel, answering how a tunnel that broke did, or
	/// the refusal to answer instead.
	async fn tunnel(
		&self,
		client: &mut impl ByteStream,
		arrived_on: &StreamAddr,
		dialer: &impl StreamDialer,
		report: &mut TunnelReport,
	) -> Result<Option<String>, Refusal> {
		let (head, early_bytes) = self.read_head(client).await?;
		if !head.is_connect() {
			return Err(Refusal::new(TunnelOutcome::MethodNotAllowed));
		}
		let target = ConnectTarget::parse(head.target()).map_err(|err| {
			Refusal::new(TunnelOutcome::BadRequest).with_detail(err)
		})?;
		report.set_target(&target);
		let tunnel_client = self.admit(&head, arrived_on)?;
		report.set_client(tunnel_client.clone());
		// a literal is refused undialed and unasked, a name once it has resolved
		if let Ok(ip) = target.host().parse::<IpAddr>() {
			self.admit_address(ip)?;
		}
		let ask =
			TunnelAsk::new(tunnel_client, target.host().clone(), target.port());
		if let TunnelDecision::Refuse(why) = self.decider.decide(&ask).await {
			return Err(Refusal::new(TunnelOutcome::Forbidden).with_detail(why));
		}
		let _permit = self
			.try_permit()
			.ok_or_else(|| Refusal::new(TunnelOutcome::OverLimit))?;
		let mut remote = async_ext::timeout(
			self.dial_timeout,
			dialer.dial(target.host(), target.port()),
		)
		.await
		.map_err(|err| {
			Refusal::new(TunnelOutcome::DialFailed).with_detail(err)
		})?
		.map_err(|err| {
			Refusal::new(TunnelOutcome::DialFailed).with_detail(err)
		})?;
		let connected = remote.peer_addr().map_err(|err| {
			Refusal::new(TunnelOutcome::DialFailed).with_detail(err)
		})?;
		match connected.ip() {
			Some(ip) => self.admit_address(ip)?,
			// a dialer reaching a target by anything but IP reaches this machine
			None if !self.allow_private_targets => {
				return Err(Refusal::new(TunnelOutcome::Forbidden)
					.with_detail(format!(
						"{connected} is not a public address"
					)));
			}
			None => {}
		}

		// the tunnel is open: a failure from here is the tunnel's, not a refusal
		let mut pump = StreamPump::new(self.buffer_len);
		let result = async {
			client
				.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
				.await?;
			remote.write_all(&early_bytes).await?;
			pump.run(client, &mut remote).await
		}
		.await;
		report.set_bytes(
			pump.client_to_target() + early_bytes.len() as u64,
			pump.target_to_client(),
		);
		result.err().map(|err| err.to_string()).xok()
	}

	/// Read the head, answering it and any bytes sent after it.
	async fn read_head(
		&self,
		client: &mut impl ByteStream,
	) -> Result<(ConnectHead, Vec<u8>), Refusal> {
		let mut buf = Vec::new();
		let mut chunk = [0u8; 512];
		let end = async_ext::timeout(self.head_timeout, async {
			loop {
				if let Some(end) = http_ext::find_header_end(&buf) {
					return Ok(end);
				}
				if buf.len() > ConnectHead::MAX_LEN {
					return Err(Refusal::new(TunnelOutcome::HeadTooLarge));
				}
				match client.read(&mut chunk).await {
					Ok(0) => {
						return Err(Refusal::new(TunnelOutcome::BadRequest)
							.with_detail("closed before its head"));
					}
					Ok(read) => buf.extend_from_slice(&chunk[..read]),
					Err(err) => {
						return Err(Refusal::new(TunnelOutcome::BadRequest)
							.with_detail(err));
					}
				}
			}
		})
		.await
		.map_err(|_| Refusal::new(TunnelOutcome::TimedOut))??;
		let head = ConnectHead::parse(&buf[..end]).map_err(|err| {
			Refusal::new(TunnelOutcome::BadRequest).with_detail(err)
		})?;
		(head, buf.split_off(end)).xok()
	}

	/// Admit the client by the proxy's [`ProxyAdmission`], answering who it
	/// is.
	fn admit(
		&self,
		head: &ConnectHead,
		arrived_on: &StreamAddr,
	) -> Result<TunnelClient, Refusal> {
		match &self.admission {
			ProxyAdmission::Digest(credential) => {
				self.authorize(head, credential)
			}
			ProxyAdmission::Listener => {
				TunnelClient::Listener(arrived_on.clone()).xok()
			}
		}
	}

	/// Check the head's Digest answer, answering the username it proved, else
	/// refusing with a fresh challenge, stale when the answer proved the
	/// credential over a spent nonce.
	fn authorize(
		&self,
		head: &ConnectHead,
		credential: &DigestCredential,
	) -> Result<TunnelClient, Refusal> {
		let mut nonces =
			self.nonces.lock().unwrap_or_else(PoisonError::into_inner);
		let now = Instant::now();
		let answer = head
			.proxy_authorization()
			.as_deref()
			.map(DigestResponse::parse);
		let (stale, detail) = match answer {
			None => (false, "no credential".to_string()),
			Some(Err(err)) => (false, err.to_string()),
			Some(Ok(answer))
				if answer.realm() != &self.realm
					|| answer.uri() != head.target()
					|| !answer.verify(credential, head.method()) =>
			{
				(false, "wrong credential".to_string())
			}
			Some(Ok(answer)) => match nonces.check(
				answer.nonce(),
				answer.nonce_count(),
				now,
				self.nonce_lifetime,
			) {
				NonceCheck::Fresh => {
					return TunnelClient::User(answer.username().clone()).xok();
				}
				NonceCheck::Stale => (true, "stale nonce".to_string()),
				NonceCheck::Replayed => {
					(true, "replayed nonce count".to_string())
				}
			},
		};
		let challenge = DigestChallenge::new(
			self.realm.clone(),
			nonces.issue(now, self.nonce_lifetime),
		)
		.with_stale(stale);
		Err(Refusal::new(TunnelOutcome::Unauthorized)
			.with_detail(detail)
			.with_challenge(challenge))
	}

	/// Refuse `ip` unless it is public or
	/// [`allow_private_targets`](Self::allow_private_targets) is set.
	fn admit_address(&self, ip: IpAddr) -> Result<(), Refusal> {
		match self.allow_private_targets || is_public(ip) {
			true => Ok(()),
			false => Err(Refusal::new(TunnelOutcome::Forbidden)
				.with_detail(format!("{ip} is not a public address"))),
		}
	}

	/// A tunnel slot, freed when dropped, `None` while every one is taken.
	fn try_permit(&self) -> Option<TunnelPermit<'_>> {
		// an over-limit permit is dropped at once, taking its count back
		let open = self.tunnels.fetch_add(1, Ordering::AcqRel);
		let permit = TunnelPermit(&self.tunnels);
		(open < self.max_tunnels).then_some(permit)
	}

	/// Answer `refusal`, then half-close and read until the client closes or
	/// the head timeout passes, so the answer is read before the connection
	/// drops. A client already gone is ignored.
	async fn refuse(&self, client: &mut impl ByteStream, refusal: &Refusal) {
		let status = refusal.outcome.status();
		let mut answer =
			format!("HTTP/1.1 {} {}\r\n", status.as_u16(), status.message());
		if let Some(challenge) = &refusal.challenge {
			answer.push_str(&format!("Proxy-Authenticate: {challenge}\r\n"));
		}
		if refusal.outcome == TunnelOutcome::MethodNotAllowed {
			answer.push_str("Allow: CONNECT\r\n");
		}
		answer.push_str("Content-Length: 0\r\nConnection: close\r\n\r\n");
		let answered = async {
			client.write_all(answer.as_bytes()).await?;
			client.flush().await?;
			client.shutdown_write().await
		}
		.await;
		if answered.is_err() {
			return;
		}
		let mut chunk = [0u8; 512];
		async_ext::timeout(self.head_timeout, async {
			while let Ok(1..) = client.read(&mut chunk).await {}
		})
		.await
		.ok();
	}
}

/// Whether `ip` is reachable on the public internet: not private, shared
/// (carrier-grade NAT), loopback, link-local, unspecified, broadcast,
/// multicast or documentation, an IPv4-mapped IPv6 address judged as its
/// IPv4 one.
fn is_public(ip: IpAddr) -> bool {
	match ip {
		IpAddr::V4(ip) => {
			let [first, second, ..] = ip.octets();
			let shared = first == 100 && (64..128).contains(&second);
			!(ip.is_private()
				|| shared || ip.is_loopback()
				|| ip.is_link_local()
				|| ip.is_unspecified()
				|| ip.is_broadcast()
				|| ip.is_multicast()
				|| ip.is_documentation())
		}
		IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
			Some(mapped) => is_public(IpAddr::V4(mapped)),
			None => {
				let first = ip.segments()[0];
				let unique_local = first & 0xfe00 == 0xfc00;
				let link_local = first & 0xffc0 == 0xfe80;
				let documentation =
					first == 0x2001 && ip.segments()[1] == 0x0db8;
				!(ip.is_loopback()
					|| ip.is_unspecified()
					|| ip.is_multicast()
					|| unique_local || link_local
					|| documentation)
			}
		},
	}
}

/// A refusal on its way to the client.
#[derive(Debug)]
struct Refusal {
	outcome: TunnelOutcome,
	detail: Option<String>,
	/// the `Proxy-Authenticate` a `407` carries
	challenge: Option<DigestChallenge>,
}

impl Refusal {
	fn new(outcome: TunnelOutcome) -> Self {
		Self {
			outcome,
			detail: None,
			challenge: None,
		}
	}

	fn with_detail(mut self, detail: impl core::fmt::Display) -> Self {
		self.detail = Some(detail.to_string());
		self
	}

	fn with_challenge(mut self, challenge: DigestChallenge) -> Self {
		self.challenge = Some(challenge);
		self
	}
}

/// One open tunnel's slot, freed when dropped.
struct TunnelPermit<'a>(&'a AtomicUsize);

impl Drop for TunnelPermit<'_> {
	fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

#[cfg(all(test, feature = "byte_stream", not(target_arch = "wasm32")))]
pub(super) mod test {
	use super::*;
	use bevy::platform::sync::Arc;
	use core::net::SocketAddr;
	use futures_lite::future;

	const USERNAME: &str = "kiosk";
	const PASSWORD: &str = "hunter2";

	/// A proxy's listener and an echo target's, the proxy allowing the
	/// target's port unless a test narrows it.
	struct Fixture {
		proxy: ForwardProxy,
		listener: AsyncIoListener,
		echo: AsyncIoListener,
	}

	impl Fixture {
		/// A proxy admitting by Digest on a loopback port.
		fn new() -> Self {
			Self::with_admission(
				DigestCredential::new(USERNAME, "proxy", PASSWORD),
				AsyncIoListener::bind_loopback().unwrap(),
			)
		}

		/// A proxy admitting by its listener, a unix socket in `dir`.
		#[cfg(unix)]
		fn on_socket(dir: &TempDir) -> Self {
			let path = dir.as_ref().join("proxy.sock");
			Self::with_admission(
				ProxyAdmission::Listener,
				AsyncIoListener::bind(StreamAddr::unix(path.to_string_lossy()))
					.unwrap(),
			)
		}

		fn with_admission(
			admission: impl Into<ProxyAdmission>,
			listener: AsyncIoListener,
		) -> Self {
			let echo = AsyncIoListener::bind_loopback().unwrap();
			let proxy = ForwardProxy::new(admission, loopback(port_of(&echo)))
				.unwrap()
				// the echo target is on loopback
				.with_allow_private_targets(true)
				.with_head_timeout(Duration::from_secs(2));
			Self {
				proxy,
				listener,
				echo,
			}
		}

		fn addr(&self) -> SocketAddr {
			self.listener.local_addr().unwrap().socket_addr().unwrap()
		}

		fn echo_port(&self) -> u16 { port_of(&self.echo) }

		/// A client of this proxy with `password`.
		fn dialer(&self, password: &str) -> ProxyDialer<AsyncIoDialer> {
			ProxyDialer::new(
				AsyncIoDialer,
				ConnectTarget::parse(&self.addr().to_string()).unwrap(),
				USERNAME,
				password.into(),
			)
		}

		/// Run `client` while the proxy and the echo target serve.
		async fn run<Out>(&self, client: impl Future<Output = Out>) -> Out {
			self.run_with(&AsyncIoDialer, client).await
		}

		/// [`run`](Self::run), the proxy dialing with `dialer`.
		async fn run_with<Out>(
			&self,
			dialer: &impl StreamDialer,
			client: impl Future<Output = Out>,
		) -> Out {
			future::or(client, async {
				let (served, _) = future::zip(
					self.proxy.serve(&self.listener, dialer),
					echo(&self.echo),
				)
				.await;
				served.unwrap();
				unreachable!("serving never ends")
			})
			.await
		}

		/// Serve `count` connections one at a time beside `client`,
		/// answering each one's report.
		async fn reports<Out>(
			&self,
			count: usize,
			client: impl Future<Output = Out>,
		) -> (Out, Vec<TunnelReport>) {
			let arrived_on = self.listener.local_addr().unwrap();
			let served = async {
				let mut reports = Vec::new();
				for _ in 0..count {
					let stream = self.listener.accept().await.unwrap();
					reports.push(
						self.proxy
							.serve_connection(
								stream,
								&arrived_on,
								&AsyncIoDialer,
							)
							.await,
					);
				}
				reports
			};
			future::or(future::zip(client, served), async {
				echo(&self.echo).await;
				unreachable!("serving never ends")
			})
			.await
		}
	}

	/// The port `listener` was assigned.
	fn port_of(listener: &AsyncIoListener) -> u16 {
		listener.local_addr().unwrap().socket_addr().unwrap().port()
	}

	/// This machine by name and address on `port`, where a test's target
	/// listens.
	pub(crate) fn loopback(port: u16) -> AllowedHosts {
		AllowedHosts::new(
			["127.0.0.1", "localhost"]
				.map(|host| AllowedHost::new(&format!("{host}:{port}"))),
		)
	}

	/// A decider answering every ask alike, keeping each.
	#[derive(Debug, Default, Clone)]
	struct Recorder {
		allow: bool,
		asks: Arc<Mutex<Vec<TunnelAsk>>>,
	}

	impl Recorder {
		fn allowing() -> Self {
			Self {
				allow: true,
				..default()
			}
		}

		fn asks(&self) -> Vec<TunnelAsk> { self.asks.lock().unwrap().clone() }
	}

	impl TunnelDecider for Recorder {
		async fn decide(&self, ask: &TunnelAsk) -> TunnelDecision {
			self.asks.lock().unwrap().push(ask.clone());
			match self.allow {
				true => TunnelDecision::Allow,
				false => TunnelDecision::Refuse("recorder refuses".into()),
			}
		}
	}

	/// A dialer counting its dials.
	#[derive(Default)]
	struct CountingDialer(AtomicUsize);

	impl StreamDialer for CountingDialer {
		type Stream<'a> = AsyncIoStream;

		async fn dial(&self, host: &str, port: u16) -> Result<AsyncIoStream> {
			self.0.fetch_add(1, Ordering::Relaxed);
			AsyncIoDialer.dial(host, port).await
		}
	}

	/// Send a bare CONNECT for `host:port` to the proxy at `proxy`, answering
	/// the stream and the response's status line, read to the end of its head
	/// and no further, so a tunneled stream starts clean.
	async fn connect(
		proxy: &StreamAddr,
		host: &str,
		port: u16,
	) -> (AsyncIoStream, String) {
		let mut stream = AsyncIoStream::connect(proxy.clone()).await.unwrap();
		stream
			.write_all(
				format!("CONNECT {host}:{port} HTTP/1.1\r\n\r\n").as_bytes(),
			)
			.await
			.unwrap();
		let mut head = Vec::new();
		let mut byte = [0u8; 1];
		while !head.ends_with(b"\r\n\r\n") {
			match stream.read(&mut byte).await.unwrap() {
				0 => break,
				_ => head.push(byte[0]),
			}
		}
		let head = String::from_utf8(head).unwrap();
		let status = head.lines().next().unwrap_or_default().to_string();
		(stream, status)
	}

	/// Echo every byte back until the peer half-closes, then half-close,
	/// four connections at once.
	pub(crate) async fn echo(listener: &AsyncIoListener) {
		async_ext::join_all((0..4).map(|_| async {
			loop {
				let Ok(mut stream) = listener.accept().await else {
					continue;
				};
				let mut chunk = [0u8; 512];
				while let Ok(read @ 1..) = stream.read(&mut chunk).await {
					if stream.write_all(&chunk[..read]).await.is_err() {
						break;
					}
				}
				stream.shutdown_write().await.ok();
			}
		}))
		.await;
	}

	/// Send `head` to the proxy and half-close, answering all it sends back.
	async fn exchange(addr: SocketAddr, head: &str) -> String {
		let mut stream = AsyncIoStream::connect(addr).await.unwrap();
		stream.write_all(head.as_bytes()).await.unwrap();
		stream.shutdown_write().await.unwrap();
		String::from_utf8(stream.read_to_end().await.unwrap()).unwrap()
	}

	/// A CONNECT head for `127.0.0.1:port`, answering `answer` if given.
	fn connect_head(port: u16, answer: Option<&DigestResponse>) -> String {
		let authorization = answer
			.map(|answer| format!("Proxy-Authorization: {answer}\r\n"))
			.unwrap_or_default();
		format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n{authorization}\r\n")
	}

	/// The challenge in a `407`.
	fn challenge_of(response: &str) -> DigestChallenge {
		response
			.lines()
			.find_map(|line| line.strip_prefix("Proxy-Authenticate: "))
			.map(DigestChallenge::parse)
			.unwrap()
			.unwrap()
	}

	#[beet_core::test]
	async fn tunnels_both_ways() {
		let fixture = Fixture::new();
		fixture
			.run(async {
				let dialer = fixture.dialer(PASSWORD);
				let mut stream = dialer
					.dial("127.0.0.1", fixture.echo_port())
					.await
					.unwrap();
				let mut chunk = [0u8; 4];
				for word in [b"ping", b"pong"] {
					stream.write_all(word).await.unwrap();
					let mut read = 0;
					while read < word.len() {
						read += stream.read(&mut chunk[read..]).await.unwrap();
					}
					chunk.xpect_eq(*word);
				}
			})
			.await;
	}

	/// The client's half-close reaches the target, whose reply and close
	/// reach the client, and only then does the tunnel end and report.
	#[beet_core::test]
	async fn half_close_ends_the_tunnel() {
		let fixture = Fixture::new();
		let port = fixture.echo_port();
		let (echoed, reports) = fixture
			.reports(2, async {
				let dialer = fixture.dialer(PASSWORD);
				let mut stream = dialer.dial("127.0.0.1", port).await.unwrap();
				stream.write_all(b"hello").await.unwrap();
				stream.shutdown_write().await.unwrap();
				stream.read_to_end().await.unwrap()
			})
			.await;
		echoed.xpect_eq(b"hello".to_vec());
		reports[0].outcome().xpect_eq(TunnelOutcome::Unauthorized);
		let tunnel = &reports[1];
		tunnel.outcome().xpect_eq(TunnelOutcome::Tunneled);
		tunnel
			.client()
			.clone()
			.xpect_eq(Some(TunnelClient::User(USERNAME.into())));
		tunnel.host().clone().xpect_eq(Some("127.0.0.1".into()));
		tunnel.port().xpect_eq(Some(port));
		tunnel.client_to_target().xpect_eq(5);
		tunnel.target_to_client().xpect_eq(5);
	}

	#[beet_core::test]
	async fn missing_credential_answers_407() {
		let fixture = Fixture::new();
		let response = fixture
			.run(exchange(
				fixture.addr(),
				&connect_head(fixture.echo_port(), None),
			))
			.await;
		response
			.clone()
			.xpect_starts_with("HTTP/1.1 407 Proxy Authentication Required\r\n")
			.xpect_contains(r#"Proxy-Authenticate: Digest realm="proxy", qop="auth", algorithm=SHA-256, nonce=""#);
		challenge_of(&response).stale().xpect_false();
	}

	#[beet_core::test]
	async fn wrong_credential_answers_407() {
		let fixture = Fixture::new();
		fixture
			.run(
				fixture
					.dialer("guess")
					.dial("127.0.0.1", fixture.echo_port()),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("refused the credential");
	}

	#[beet_core::test]
	async fn replay_answers_407_with_a_fresh_nonce() {
		let fixture = Fixture::new();
		let port = fixture.echo_port();
		fixture
			.run(async {
				let challenge = challenge_of(
					&exchange(fixture.addr(), &connect_head(port, None)).await,
				);
				let answer = DigestResponse::answer(
					&challenge,
					USERNAME,
					PASSWORD,
					"CONNECT",
					&format!("127.0.0.1:{port}"),
					1,
					"cnonce",
				);
				exchange(fixture.addr(), &connect_head(port, Some(&answer)))
					.await
					.xpect_starts_with("HTTP/1.1 200 ");
				let replayed = exchange(
					fixture.addr(),
					&connect_head(port, Some(&answer)),
				)
				.await;
				replayed.clone().xpect_starts_with("HTTP/1.1 407 ");
				let fresh = challenge_of(&replayed);
				fresh.stale().xpect_true();
				fresh.nonce().xpect_not_eq(challenge.nonce().clone());
			})
			.await;
	}

	#[beet_core::test]
	async fn plain_get_answers_405() {
		let fixture = Fixture::new();
		fixture
			.run(exchange(
				fixture.addr(),
				"GET http://example.org/ HTTP/1.1\r\nHost: example.org\r\n\r\n",
			))
			.await
			.xpect_starts_with("HTTP/1.1 405 Method Not Allowed\r\n")
			.xpect_contains("Allow: CONNECT\r\n");
	}

	#[beet_core::test]
	async fn port_off_the_allowlist_answers_403() {
		let mut fixture = Fixture::new();
		fixture.proxy = fixture.proxy.with_decider(loopback(443));
		fixture
			.run(
				fixture
					.dialer(PASSWORD)
					.dial("127.0.0.1", fixture.echo_port()),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("403");
	}

	#[beet_core::test]
	async fn private_target_answers_403() {
		let mut fixture = Fixture::new();
		fixture.proxy = fixture.proxy.with_allow_private_targets(false);
		let port = fixture.echo_port();
		let (_, reports) = fixture
			.reports(3, async {
				let dialer = fixture.dialer(PASSWORD);
				// a literal, refused before any dial
				dialer
					.dial("127.0.0.1", port)
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("403");
				// a name, refused by the address it reached
				dialer
					.dial("localhost", port)
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("403");
			})
			.await;
		for report in &reports[1..] {
			report.outcome().xpect_eq(TunnelOutcome::Forbidden);
			report
				.detail()
				.clone()
				.unwrap()
				.xpect_contains("is not a public address");
		}
	}

	#[beet_core::test]
	fn judges_public_addresses() {
		for public in ["1.1.1.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
			is_public(public.parse().unwrap()).xpect_true();
		}
		for private in [
			"10.0.0.1",
			"172.16.0.1",
			"192.168.4.1",
			"100.64.0.1",
			"127.0.0.1",
			"169.254.1.1",
			"0.0.0.0",
			"255.255.255.255",
			"224.0.0.251",
			"::1",
			"fd00::1",
			"fe80::1",
			"::ffff:192.168.1.1",
		] {
			is_public(private.parse().unwrap()).xpect_false();
		}
	}

	#[beet_core::test]
	async fn unreachable_target_answers_502() {
		let mut fixture = Fixture::new();
		let closed = port_of(&AsyncIoListener::bind_loopback().unwrap());
		fixture.proxy = fixture.proxy.with_decider(loopback(closed));
		fixture
			.run(fixture.dialer(PASSWORD).dial("127.0.0.1", closed))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("502");
	}

	#[beet_core::test]
	async fn limit_answers_503_and_frees_on_close() {
		let mut fixture = Fixture::new();
		fixture.proxy = fixture.proxy.with_max_tunnels(1);
		let port = fixture.echo_port();
		fixture
			.run(async {
				let dialer = fixture.dialer(PASSWORD);
				let open = dialer.dial("127.0.0.1", port).await.unwrap();
				dialer
					.dial("127.0.0.1", port)
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("503");
				drop(open);
				// the slot frees once the pump sees both sides close
				for _ in 0..100 {
					if dialer.dial("127.0.0.1", port).await.is_ok() {
						return;
					}
					time_ext::sleep_millis(10).await;
				}
				panic!("the closed tunnel never freed its slot");
			})
			.await;
	}

	#[beet_core::test]
	async fn silent_client_answers_408() {
		let mut fixture = Fixture::new();
		fixture.proxy =
			fixture.proxy.with_head_timeout(Duration::from_millis(50));
		fixture
			.run(async {
				let mut stream =
					AsyncIoStream::connect(fixture.addr()).await.unwrap();
				String::from_utf8(stream.read_to_end().await.unwrap()).unwrap()
			})
			.await
			.xpect_starts_with("HTTP/1.1 408 ");
	}

	/// A client of a socket-admitted proxy is admitted unasked for a
	/// credential, known to the decider by its socket, and its TLS handshake
	/// crosses the tunnel to a loopback server the proxy may reach.
	#[cfg(all(unix, feature = "secure"))]
	#[beet_core::test]
	async fn listener_admits_a_tls_handshake() {
		use crate::tls::test_client;
		let dir = TempDir::new().unwrap();
		let mut fixture = Fixture::on_socket(&dir);
		let server = AsyncIoListener::bind_loopback().unwrap();
		let port = port_of(&server);
		let decider = Recorder::allowing();
		fixture.proxy = fixture.proxy.with_decider(decider.clone());
		let socket = fixture.listener.local_addr().unwrap();
		let answer = fixture.run(async {
			let (stream, status) = connect(&socket, "127.0.0.1", port).await;
			status.xpect_eq("HTTP/1.1 200 Connection Established");
			let tls = test_client::handshake(stream).await.unwrap();
			test_client::raw_get(tls, "/").await.unwrap()
		});
		let answer = future::or(answer, async {
			tls_hello(&server).await;
			unreachable!("serving never ends")
		})
		.await;
		answer.xpect_contains("200").xpect_contains("hello");
		decider.asks().xpect_eq(vec![TunnelAsk::new(
			TunnelClient::Listener(socket),
			"127.0.0.1",
			port,
		)]);
	}

	/// Answer one request on each TLS connection with `hello`, trusting the
	/// dev cert.
	#[cfg(all(unix, feature = "secure"))]
	async fn tls_hello(listener: &AsyncIoListener) {
		use futures_lite::AsyncReadExt;
		use futures_lite::AsyncWriteExt;
		let tls = ServerTls::from_component(&Tls::default()).unwrap();
		loop {
			let Ok(stream) = listener.accept().await else {
				continue;
			};
			let Ok(mut stream) = tls.accept(stream).await else {
				continue;
			};
			let mut request = [0u8; 1024];
			stream.read(&mut request).await.ok();
			stream
				.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\nhello")
				.await
				.ok();
			stream.close().await.ok();
		}
	}

	/// A target the decider refuses is answered `403` and never dialed.
	#[cfg(unix)]
	#[beet_core::test]
	async fn decider_refusal_opens_nothing() {
		let dir = TempDir::new().unwrap();
		let mut fixture = Fixture::on_socket(&dir);
		fixture.proxy = fixture.proxy.with_decider(Recorder::default());
		let socket = fixture.listener.local_addr().unwrap();
		let port = fixture.echo_port();
		let dialer = CountingDialer::default();
		fixture
			.run_with(&dialer, connect(&socket, "127.0.0.1", port))
			.await
			.1
			.xpect_eq("HTTP/1.1 403 Forbidden");
		dialer.0.load(Ordering::Relaxed).xpect_eq(0);
	}

	/// A name the decider allows is still refused where it resolves to this
	/// machine.
	#[cfg(unix)]
	#[beet_core::test]
	async fn allowed_name_resolving_to_loopback_is_refused() {
		let dir = TempDir::new().unwrap();
		let mut fixture = Fixture::on_socket(&dir);
		fixture.proxy = fixture
			.proxy
			.with_decider(Recorder::allowing())
			.with_allow_private_targets(false);
		let socket = fixture.listener.local_addr().unwrap();
		let port = fixture.echo_port();
		let (status, reports) = fixture
			.reports(1, async { connect(&socket, "localhost", port).await.1 })
			.await;
		status.xpect_eq("HTTP/1.1 403 Forbidden");
		reports[0]
			.detail()
			.clone()
			.unwrap()
			.xpect_contains("is not a public address");
	}
}
