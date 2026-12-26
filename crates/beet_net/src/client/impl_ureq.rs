use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use std::io::Read;
use std::net::SocketAddr;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::resolver::ResolvedSocketAddrs;
use ureq::unversioned::resolver::Resolver;
use ureq::unversioned::transport::Buffers;
use ureq::unversioned::transport::ConnectProxyConnector;
use ureq::unversioned::transport::ConnectionDetails;
use ureq::unversioned::transport::Connector;
use ureq::unversioned::transport::NextTimeout;
use ureq::unversioned::transport::TcpConnector;
use ureq::unversioned::transport::Transport;

pub(super) async fn send_ureq(req: Request) -> Result<Response> {
	super::send::check_https_features(&req)?;

	// read before the parts are taken: the policy rides the request, not its
	// parts, since a server never follows anything
	let max_redirects = req.redirects.max();
	let agent = match &req.trust {
		PeerTrust::PublicRoots => agent().clone(),
		PeerTrust::PinnedKey(pin) => pinned_agent(pin)?,
	};
	let bounds = req.bounds;
	let (parts, body) = req.into_parts();

	// Run the whole blocking exchange on a thread pool, the body read included:
	// `agent.run` resolves only the status and headers, handing back a reader that
	// pulls the body straight off the socket. Reading it on the caller's thread
	// blocks it, and without `bevy_multithreaded` that thread is the world thread
	// every system, every connection and every other task also runs on (see
	// [`AsyncSpawner`]). The sharp case is a beet process fetching its own server
	// over the loopback port: the blocked thread is the one that owes it the body,
	// so neither side can finish. Only a streamed body crosses back, the
	// response's ([`create_streaming_body`]) and the request's ([`SentBody`]),
	// and both do their blocking on the same pool.
	let http_parts: http::request::Parts = parts.try_into()?;
	match body {
		Body::Bytes(bytes) => {
			let request = title_cased(http_parts, Some(bytes.len()))?;
			blocking::unblock(move || {
				run(
					&agent,
					request.map(|_| bytes.as_ref()),
					max_redirects,
					bounds,
				)
			})
			.await
		}
		Body::Stream(stream) => {
			let request = title_cased(http_parts, None)?;
			let (sender, body) = SentBody::new(request.headers());
			let send = blocking::unblock(move || {
				let request =
					request.map(|_| ureq::SendBody::from_owned_reader(body));
				run(&agent, request, max_redirects, bounds)
			});
			let (response, sent) =
				futures_lite::future::zip(send, sender.pump(stream)).await;
			// the body's own error says why the exchange failed
			sent?;
			response
		}
	}
}

/// Run `request` to its response, blocking.
fn run(
	agent: &ureq::Agent,
	request: http::Request<impl ureq::AsSendBody>,
	max_redirects: u32,
	bounds: Option<AnswerBounds>,
) -> Result<Response> {
	// the redirect budget is the one setting a request overrides, so every
	// policy shares the agent's connection pool
	let request = agent
		.configure_request(request)
		// `0` answers the `3xx` to the caller rather than erroring:
		// `max_redirects_do_error` is `max_redirects > 0 && ..`
		.max_redirects(max_redirects)
		// the thread waiting is no future to drop, so it is told when to stop
		.timeout_global(bounds.map(|bounds| bounds.timeout))
		.build();
	agent
		.run(request)
		.map_err(transport_error)
		.and_then(|response| {
			into_response(response, bounds.map(|bounds| bounds.max_bytes))
		})
}

/// A streamed request body as the blocking reader ureq pulls it through, a
/// chunk at a time: [`SentBodySender::pump`] reads the next only as the last
/// is taken.
///
/// A body dropped before its end is a read error, which fails the request with
/// its connection, so a server never takes what it got for the whole.
struct SentBody {
	/// `None` ends the body; a closed channel is one left unfinished.
	receiver: async_channel::Receiver<Option<Bytes>>,
	chunk: Bytes,
	ended: bool,
}

/// The async end of a [`SentBody`].
struct SentBodySender {
	sender: async_channel::Sender<Option<Bytes>>,
	/// The `Content-Length` it is sent under, `None` for a chunked body.
	length: Option<u64>,
}

impl SentBody {
	/// The two ends of a body sent under `headers`.
	fn new(headers: &http::HeaderMap) -> (SentBodySender, Self) {
		let (sender, receiver) = async_channel::bounded(1);
		let length = headers
			.get(http::header::CONTENT_LENGTH)
			.and_then(|length| length.to_str().ok()?.parse().ok());
		(SentBodySender { sender, length }, Self {
			receiver,
			chunk: Bytes::new(),
			ended: false,
		})
	}
}

impl SentBodySender {
	/// Hand each chunk of `stream` on. An exchange over before the body is, ie
	/// one refused by its length, takes no more of it.
	///
	/// ## Errors
	/// The stream's own error, or a body of another length than it declared.
	/// The chunk reaching that length is held until the stream ends, since the
	/// client stops reading there: sent sooner, a longer body would arrive as
	/// a whole one.
	async fn pump(self, mut stream: BodyStream) -> Result {
		use beet_core::exports::futures_lite::StreamExt;
		let mut missing = self.length;
		let mut last = None;
		while let Some(chunk) = stream.next().await {
			let chunk = chunk?;
			if chunk.is_empty() {
				continue;
			}
			if let Some(missing) = &mut missing {
				*missing = missing.checked_sub(chunk.len() as u64).ok_or_else(
					|| {
						bevyhow!(
							"the request body is longer than its \
								 Content-Length"
						)
					},
				)?;
			}
			if missing == Some(0) {
				last = Some(chunk);
			} else if self.sender.send(Some(chunk)).await.is_err() {
				return Ok(());
			}
		}
		if let Some(missing) = missing.filter(|missing| *missing > 0) {
			bevybail!(
				"the request body ended {missing} bytes short of its \
				 Content-Length"
			);
		}
		// a refusal here is an exchange that wanted no more
		for chunk in last.map(Some).into_iter().chain([None]) {
			self.sender.send(chunk).await.ok();
		}
		Ok(())
	}
}

impl Read for SentBody {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		while self.chunk.is_empty() && !self.ended {
			match self.receiver.recv_blocking() {
				Ok(Some(chunk)) => self.chunk = chunk,
				Ok(None) => self.ended = true,
				Err(_) => {
					return Err(std::io::Error::other(
						"the request body stopped before its end",
					));
				}
			}
		}
		let len = self.chunk.len().min(buf.len());
		buf[..len].copy_from_slice(&self.chunk.split_to(len));
		Ok(len)
	}
}

/// `err`, as a [`RequestNotSent`] where no connection was made to send on.
fn transport_error(err: ureq::Error) -> BevyError {
	let not_sent = match &err {
		ureq::Error::HostNotFound
		| ureq::Error::ConnectionFailed
		| ureq::Error::Timeout(
			ureq::Timeout::Resolve | ureq::Timeout::Connect,
		) => true,
		ureq::Error::Io(err) => {
			err.kind() == std::io::ErrorKind::ConnectionRefused
		}
		_ => false,
	};
	match not_sent {
		true => RequestNotSent::new(err.to_string()).into(),
		false => err.into(),
	}
}

/// The request with each header name in its title case (`Content-Type`), as
/// curl and most clients write them. Names are case-insensitive, yet some
/// embedded servers compare them exactly, ie Samsung's IP Control answers a
/// lowercase `host` or `content-length` with a `400`. `Host` and a body's
/// `Content-Length` are set here rather than left to ureq, which writes the
/// headers it generates in lowercase. A streamed body, of no `len`, is chunked
/// unless its caller declared one.
fn title_cased(
	parts: http::request::Parts,
	len: Option<usize>,
) -> Result<http::Request<()>> {
	use http::Method;
	use http::header;
	let host = parts
		.uri
		.authority()
		.filter(|_| !parts.headers.contains_key(header::HOST))
		.map(|authority| authority.as_str().to_owned());
	let sized = len.filter(|len| {
		(*len > 0
			|| matches!(
				parts.method,
				Method::POST | Method::PUT | Method::PATCH
			)) && !parts.headers.contains_key(header::CONTENT_LENGTH)
			&& !parts.headers.contains_key(header::TRANSFER_ENCODING)
	});
	let mut builder = http::Request::builder()
		.method(parts.method)
		.uri(parts.uri)
		.version(parts.version);
	for (name, value) in parts.headers.iter() {
		builder = ureq_proto::client::header_raw(
			builder,
			&title_case(name.as_str()),
			value.as_bytes(),
		);
	}
	if let Some(host) = host {
		builder =
			ureq_proto::client::header_raw(builder, "Host", host.as_bytes());
	}
	if let Some(len) = sized {
		builder = ureq_proto::client::header_raw(
			builder,
			"Content-Length",
			len.to_string().as_bytes(),
		);
	}
	builder.body(())?.xok()
}

/// `content-type` as `Content-Type`, each hyphenated word capitalized.
fn title_case(name: &str) -> String {
	let mut cased = String::with_capacity(name.len());
	let mut word_start = true;
	for ch in name.chars() {
		cased.push(if word_start {
			ch.to_ascii_uppercase()
		} else {
			ch
		});
		word_start = ch == '-';
	}
	cased
}

/// The longest a request may take to connect, tls included.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// The one agent every request runs on, so connections are pooled across
/// requests rather than each paying a fresh TCP and TLS handshake.
fn agent() -> &'static ureq::Agent {
	static AGENT: std::sync::LazyLock<ureq::Agent> =
		std::sync::LazyLock::new(|| {
			ureq::Agent::with_parts(
				agent_config().xmap(with_tls).build(),
				ConnectProxyConnector::default()
					.chain(TcpConnector::default())
					.chain(EarlyAnswerConnector)
					.xmap(with_tls_connector),
				ReachableFirst::default(),
			)
		});
	&AGENT
}

/// What every agent shares, whatever its tls.
fn agent_config() -> AgentConfig {
	ureq::config::Config::builder()
		// 4xx/5xx are answers, not io failures: the caller wants the response
		// whatever its status, so only a connection error fails the request.
		.http_status_as_error(false)
		// ie WebDAV's `PROPFIND` and `REPORT`
		.allow_non_standard_methods(true)
		// the socket and the tls handshake, never the response: a stalled
		// connect otherwise waits out the operating system's SYN retries
		.timeout_connect(Some(CONNECT_TIMEOUT))
}

/// Wraps each socket as an [`EarlyAnswer`], chained beneath the tls so an
/// `https` answer is kept as a plain one is.
#[derive(Debug)]
struct EarlyAnswerConnector;

impl<In: Transport> Connector<In> for EarlyAnswerConnector {
	type Out = EarlyAnswer<In>;

	fn connect(
		&self,
		_details: &ConnectionDetails,
		chained: Option<In>,
	) -> Result<Option<Self::Out>, ureq::Error> {
		Ok(chained.map(|socket| EarlyAnswer {
			socket,
			refused: None,
			answered: false,
		}))
	}
}

/// A socket whose peer may answer before it has read the whole request, ie a
/// `401` to an upload, then close on the rest of the body.
///
/// ureq reads no answer until the body is sent, so the refused write would
/// fail the request with the reason unread. Here that write and any after it
/// are dropped, and the read that follows finds the answer, else fails as the
/// write did. The rest of the body is still taken from its source.
#[derive(Debug)]
struct EarlyAnswer<T> {
	socket: T,
	/// How the first refused write failed.
	refused: Option<std::io::ErrorKind>,
	/// Whether anything was read since.
	answered: bool,
}

impl<T: Transport> Transport for EarlyAnswer<T> {
	fn buffers(&mut self) -> &mut dyn Buffers { self.socket.buffers() }

	fn transmit_output(
		&mut self,
		amount: usize,
		timeout: NextTimeout,
	) -> Result<(), ureq::Error> {
		use std::io::ErrorKind;
		if self.refused.is_some() {
			return Ok(());
		}
		match self.socket.transmit_output(amount, timeout) {
			Err(ureq::Error::Io(err))
				if matches!(
					err.kind(),
					ErrorKind::BrokenPipe
						| ErrorKind::ConnectionReset
						| ErrorKind::ConnectionAborted
				) =>
			{
				self.refused = Some(err.kind());
				Ok(())
			}
			result => result,
		}
	}

	fn await_input(
		&mut self,
		timeout: NextTimeout,
	) -> Result<bool, ureq::Error> {
		let result = self.socket.await_input(timeout);
		match (self.refused, &result) {
			(Some(_), Ok(true)) => self.answered = true,
			(Some(kind), Ok(false) | Err(ureq::Error::Io(_)))
				if !self.answered =>
			{
				return Err(std::io::Error::from(kind).into());
			}
			_ => {}
		}
		result
	}

	fn is_open(&mut self) -> bool {
		self.refused.is_none() && self.socket.is_open()
	}

	fn is_tls(&self) -> bool { self.socket.is_tls() }
}

/// A request pinned to a peer's key ([`PeerTrust::PinnedKey`]) runs on an
/// agent of its own, its tls ureq's rustls connector over a config ureq's
/// `TlsConfig` cannot express.
#[cfg(feature = "rustls-tls")]
mod pinned {
	use super::*;
	use futures_rustls::rustls;
	use std::io::Write;
	use ureq::unversioned::transport::Either;
	use ureq::unversioned::transport::LazyBuffers;
	use ureq::unversioned::transport::TransportAdapter;

	/// The agent a request pinned to `pin` runs on, one per pin, so each pinned
	/// peer pools its own connections and none is reused under another trust.
	pub(super) fn pinned_agent(pin: &PublicKeyPin) -> Result<ureq::Agent> {
		static AGENTS: std::sync::LazyLock<
			std::sync::Mutex<HashMap<PublicKeyPin, ureq::Agent>>,
		> = std::sync::LazyLock::new(default);
		let mut agents = AGENTS.lock().unwrap_or_else(|err| err.into_inner());
		if let Some(agent) = agents.get(pin) {
			return agent.clone().xok();
		}
		let tls = PeerTrust::PinnedKey(pin.clone()).rustls_client_config()?;
		let agent = ureq::Agent::with_parts(
			agent_config().build(),
			TcpConnector::default().chain(EarlyAnswerConnector).chain(
				PinnedTlsConnector {
					config: Arc::new(tls),
				},
			),
			ReachableFirst::default(),
		);
		agents.insert(pin.clone(), agent.clone());
		agent.xok()
	}

	/// ureq's own rustls connector with a [`PeerTrust`] config, which ureq's
	/// `TlsConfig` cannot express: it wraps a plain transport for an `https`
	/// url, and passes anything else through.
	struct PinnedTlsConnector {
		config: Arc<rustls::ClientConfig>,
	}

	impl<In: Transport> Connector<In> for PinnedTlsConnector {
		type Out = Either<In, PinnedTlsTransport>;

		fn connect(
			&self,
			details: &ConnectionDetails,
			chained: Option<In>,
		) -> Result<Option<Self::Out>, ureq::Error> {
			let Some(transport) = chained else {
				return Err(ureq::Error::Tls("tls needs a chained transport"));
			};
			if !details.needs_tls() || transport.is_tls() {
				return Ok(Some(Either::A(transport)));
			}
			// an ipv6 literal keeps its brackets in the uri
			let host = details
				.uri
				.host()
				.ok_or(ureq::Error::Tls("an https url without a host"))?
				.trim_matches(['[', ']'])
				.to_string();
			let name = rustls::pki_types::ServerName::try_from(host).map_err(
				|_| ureq::Error::Tls("an https host that is no server name"),
			)?;
			// the handshake runs on the first write, as ureq's own connector's
			let conn =
				rustls::ClientConnection::new(self.config.clone(), name)?;
			let sock = TransportAdapter::new(
				transport.boxed(),
				details.current_time.clone(),
			);
			Ok(Some(Either::B(PinnedTlsTransport {
				buffers: LazyBuffers::new(
					details.config.input_buffer_size(),
					details.config.output_buffer_size(),
				),
				stream: rustls::StreamOwned { conn, sock },
			})))
		}
	}

	impl core::fmt::Debug for PinnedTlsConnector {
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
			f.debug_struct("PinnedTlsConnector").finish_non_exhaustive()
		}
	}

	/// A tls session [`PinnedTlsConnector`] opened, as ureq's `RustlsTransport`.
	struct PinnedTlsTransport {
		buffers: LazyBuffers,
		stream: rustls::StreamOwned<rustls::ClientConnection, TransportAdapter>,
	}

	impl Transport for PinnedTlsTransport {
		fn buffers(&mut self) -> &mut dyn Buffers { &mut self.buffers }

		fn transmit_output(
			&mut self,
			amount: usize,
			timeout: NextTimeout,
		) -> Result<(), ureq::Error> {
			self.stream.get_mut().set_timeout(timeout);
			let output = &self.buffers.output()[..amount];
			self.stream.write_all(output)?;
			Ok(())
		}

		fn await_input(
			&mut self,
			timeout: NextTimeout,
		) -> Result<bool, ureq::Error> {
			self.stream.get_mut().set_timeout(timeout);
			let input = self.buffers.input_append_buf();
			let amount = self.stream.read(input)?;
			self.buffers.input_appended(amount);
			Ok(amount > 0)
		}

		fn is_open(&mut self) -> bool {
			self.stream.get_mut().get_mut().is_open()
		}

		fn is_tls(&self) -> bool { true }
	}

	impl core::fmt::Debug for PinnedTlsTransport {
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
			f.debug_struct("PinnedTlsTransport").finish_non_exhaustive()
		}
	}
}
#[cfg(feature = "rustls-tls")]
use pinned::pinned_agent;

#[cfg(not(feature = "rustls-tls"))]
fn pinned_agent(pin: &PublicKeyPin) -> Result<ureq::Agent> {
	bevybail!(
		"pinning a peer's key (`{pin}`) needs the `rustls-tls` feature, \
		 which checks a certificate by its key alone"
	)
}


/// ureq's [`DefaultResolver`] with the reachable address first.
///
/// ureq tries resolved addresses one at a time in the order the system gives
/// them, and a network that advertises an IPv6 route it cannot carry puts every
/// IPv6 address first: each costs its share of the connect timeout (without
/// one, the operating system's SYN retries, about two minutes) before an IPv4
/// address is tried. So the families are interleaved and raced as RFC 8305
/// (Happy Eyeballs) does, one attempt started every
/// [`ATTEMPT_DELAY`](Self::ATTEMPT_DELAY), and the first address to connect
/// leads the list. The probe connection is dropped and ureq opens its own to
/// the winner.
///
/// ureq resolves before it looks in its pool, so a winner is remembered per
/// host for [`WINNER_TTL`](Self::WINNER_TTL): a request that reuses a pooled
/// connection pays no probe, and a host's addresses are raced again once it
/// lapses or the winner leaves the resolved set.
#[derive(Debug, Default)]
struct ReachableFirst {
	resolver: DefaultResolver,
	winners: std::sync::Mutex<HashMap<String, (SocketAddr, Instant)>>,
}

impl ReachableFirst {
	/// The stagger between attempts, RFC 8305's recommended default.
	const ATTEMPT_DELAY: Duration = Duration::from_millis(250);
	/// How long one attempt may take before the race leaves it behind.
	const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10);
	/// How long a host's winner leads its addresses without a new race.
	const WINNER_TTL: Duration = Duration::from_secs(300);

	/// The remembered winner for `host`, while it is fresh and still among
	/// `addrs`, else a new race's.
	fn winner(&self, host: &str, addrs: &[SocketAddr]) -> Option<SocketAddr> {
		let winners =
			self.winners.lock().unwrap_or_else(|err| err.into_inner());
		if let Some((addr, won)) = winners.get(host)
			&& won.elapsed() < Self::WINNER_TTL
			&& addrs.contains(addr)
		{
			return Some(*addr);
		}
		// the race runs unlocked, so one slow host holds no other back
		drop(winners);
		let winner = Self::race(addrs)?;
		self.winners
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.insert(host.to_string(), (winner, Instant::now()));
		Some(winner)
	}

	/// `addrs` with the families alternating, the system's preferred family
	/// first and each family's own order kept.
	fn interleave(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
		let Some(first) = addrs.first() else {
			return Vec::new();
		};
		let (preferred, other): (Vec<_>, Vec<_>) = addrs
			.iter()
			.copied()
			.partition(|addr| addr.is_ipv6() == first.is_ipv6());
		let mut other = other.into_iter();
		let mut interleaved = Vec::with_capacity(addrs.len());
		for addr in preferred {
			interleaved.push(addr);
			interleaved.extend(other.next());
		}
		interleaved.extend(other);
		interleaved
	}

	/// The first of `addrs` to accept a TCP connection, each attempt started
	/// [`ATTEMPT_DELAY`](Self::ATTEMPT_DELAY) after the last; [`None`] when
	/// none connects. An attempt still running when another wins finishes on
	/// its own thread and is dropped.
	fn race(addrs: &[SocketAddr]) -> Option<SocketAddr> {
		let (sender, receiver) = mpsc::channel();
		let won = Arc::new(AtomicBool::new(false));
		for (index, addr) in addrs.iter().copied().enumerate() {
			let (sender, won) = (sender.clone(), won.clone());
			std::thread::spawn(move || {
				std::thread::sleep(Self::ATTEMPT_DELAY * index as u32);
				if !won.load(Ordering::Relaxed)
					&& TcpStream::connect_timeout(&addr, Self::ATTEMPT_TIMEOUT)
						.is_ok()
				{
					sender.send(addr).ok();
				}
			});
		}
		// every attempt holds a sender, so a race nobody wins disconnects
		drop(sender);
		let winner = receiver
			.recv_timeout(
				Self::ATTEMPT_TIMEOUT
					+ Self::ATTEMPT_DELAY * addrs.len() as u32,
			)
			.ok();
		won.store(true, Ordering::Relaxed);
		winner
	}
}

impl Resolver for ReachableFirst {
	fn resolve(
		&self,
		uri: &ureq::http::Uri,
		config: &ureq::config::Config,
		timeout: NextTimeout,
	) -> Result<ResolvedSocketAddrs, ureq::Error> {
		let mut resolved = self.resolver.resolve(uri, config, timeout)?;
		if resolved.len() > 1 {
			let mut ordered = Self::interleave(&resolved);
			let host = uri.authority().map(|auth| auth.as_str()).unwrap_or("");
			// nobody connecting leaves the interleaved order, and ureq's own
			// attempt reports the failure
			if let Some(winner) = self.winner(host, &ordered) {
				ordered.retain(|addr| *addr != winner);
				ordered.insert(0, winner);
			}
			resolved.copy_from_slice(&ordered);
		}
		Ok(resolved)
	}
}

/// The `ureq` agent-config builder, named so the tls branches below can hand
/// one through without restating the typestate.
type AgentConfig = ureq::config::ConfigBuilder<ureq::typestate::AgentScope>;

// The tls provider is the only part of the agent config the feature set
// changes: `native-tls` wins where both are on, and a build with neither
// never names `ureq::tls`, which is itself gated behind them.
cfg_if! {
	if #[cfg(feature = "native-tls")] {
		fn with_tls(config: AgentConfig) -> AgentConfig {
			config.tls_config(
				ureq::tls::TlsConfig::builder()
					.provider(ureq::tls::TlsProvider::NativeTls)
					.build(),
			)
		}

		fn with_tls_connector<In: Transport>(
			connector: impl Connector<(), Out = In>,
		) -> impl Connector<()> {
			connector.chain(
				ureq::unversioned::transport::NativeTlsConnector::default(),
			)
		}
	} else if #[cfg(feature = "rustls-tls")] {
		fn with_tls(config: AgentConfig) -> AgentConfig {
			config.tls_config(
				ureq::tls::TlsConfig::builder()
					.provider(ureq::tls::TlsProvider::Rustls)
					.build(),
			)
		}

		fn with_tls_connector<In: Transport>(
			connector: impl Connector<(), Out = In>,
		) -> impl Connector<()> {
			connector.chain(
				ureq::unversioned::transport::RustlsConnector::default(),
			)
		}
	} else {
		fn with_tls(config: AgentConfig) -> AgentConfig { config }

		fn with_tls_connector(
			connector: impl Connector<()>,
		) -> impl Connector<()> {
			connector
		}
	}
}

/// `res` with its body, at most `max` bytes of it where given.
fn into_response(
	res: http::Response<ureq::Body>,
	max: Option<usize>,
) -> Result<Response> {
	// Check if this is a streaming response (SSE or chunked)
	let is_event_stream = res
		.headers()
		.get("content-type")
		.and_then(|v| v.to_str().ok())
		.map_or(false, |ct| ct.contains("text/event-stream"));

	let is_chunked = res
		.headers()
		.get("transfer-encoding")
		.and_then(|v| v.to_str().ok())
		.map_or(false, |te| te.contains("chunked"));

	// longer than a caller should be made to hold, as every client has it
	let is_large = res
		.headers()
		.get("content-length")
		.and_then(|length| length.to_str().ok()?.parse::<u64>().ok())
		.is_some_and(|length| length > Body::MAX_BUFFER_SIZE as u64);

	let should_stream = is_event_stream || is_chunked || is_large;

	// Build ResponseParts with headers
	let mut parts = ResponseParts::new(res.status().into());
	for (key, value) in res.headers().iter() {
		if let Ok(value_str) = value.to_str() {
			parts.headers.set_raw(key.to_string(), value_str);
		}
	}

	// `Body::read_to_vec` caps at 10MB; bypass via the unlimited reader.
	let reader = UnpackedBody::new(res.into_body().into_reader());
	let body = if should_stream {
		create_streaming_body(reader)
	} else {
		// one more than may be, so a longer one is seen to be
		let held = max.unwrap_or(Body::MAX_BUFFER_SIZE) as u64 + 1;
		let mut bytes_vec = Vec::new();
		let mut start = reader.take(held);
		start.read_to_end(&mut bytes_vec)?;
		match max {
			// a reply compressed never says how long it is
			None if bytes_vec.len() as u64 == held => create_streaming_body(
				std::io::Cursor::new(bytes_vec).chain(start.into_inner()),
			),
			_ => Body::Bytes(Bytes::from(bytes_vec)),
		}
	};

	Ok(Response::from_parts(parts, Bytes::new()).with_body(body))
}

/// A reply's bytes, which `ureq` has decompressed.
///
/// One that says it is compressed and holds nothing, ie of a `HEAD`, a `304` or
/// a length of zero, is no archive cut short, but empty.
struct UnpackedBody<R> {
	reader: R,
	/// Whether anything has been read.
	has_begun: bool,
}

impl<R> UnpackedBody<R> {
	fn new(reader: R) -> Self {
		Self {
			reader,
			has_begun: false,
		}
	}

	/// Whether `err` is of compressed bytes that ended too soon. A connection
	/// lost is told as itself.
	fn is_cut_short(err: &std::io::Error) -> bool {
		err.get_ref()
			.and_then(|err| err.downcast_ref::<ureq::Error>())
			.is_some_and(|err| match err {
				ureq::Error::Decompress(_, err) => {
					err.kind() == std::io::ErrorKind::UnexpectedEof
				}
				_ => false,
			})
	}
}

impl<R: Read> Read for UnpackedBody<R> {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		match self.reader.read(buf) {
			Err(err) if !self.has_begun && Self::is_cut_short(&err) => Ok(0),
			answer => {
				self.has_begun = true;
				answer
			}
		}
	}
}

/// Creates a streaming body from a blocking reader, ie a ureq body's.
/// Spawns blocking reads on a thread pool and sends chunks through a channel.
fn create_streaming_body(mut reader: impl 'static + Send + Read) -> Body {
	use futures_lite::stream;

	// a few chunks ahead of the reader and no more
	let (sender, receiver) = async_channel::bounded::<Result<Bytes>>(4);

	// Spawn the blocking reader on a thread pool
	blocking::unblock(move || {
		let mut buf = vec![0u8; 64 * 1024];

		loop {
			match reader.read(&mut buf) {
				Ok(0) => {
					// EOF reached
					break;
				}
				Ok(n) => {
					let chunk = Bytes::copy_from_slice(&buf[..n]);
					// If receiver is dropped, stop reading
					if sender.send_blocking(Ok(chunk)).is_err() {
						break;
					}
				}
				Err(err) => {
					let _ = sender.send_blocking(Err(BevyError::from(err)));
					break;
				}
			}
		}
	})
	.detach();

	// Convert the receiver into a stream
	let byte_stream = stream::unfold(receiver, |rx| async move {
		match rx.recv().await {
			Ok(result) => Some((result, rx)),
			Err(_) => None, // Channel closed
		}
	});

	Body::stream(byte_stream)
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A body far larger than any loopback socket buffer, so the server cannot
	/// hand the whole response off to the kernel and walk away: it has to still be
	/// writing while the client is reading.
	const BODY_LEN: usize = 8 * 1024 * 1024;
	/// Long enough that only a genuine wedge trips it.
	const BUDGET: Duration = Duration::from_secs(20);

	/// Reading a response body must not block the caller's thread.
	///
	/// Regression test for a self-deadlock: `into_response` used to run outside
	/// [`blocking::unblock`], so the body read happened on whichever thread polled
	/// [`send_ureq`]. In a build without `bevy_multithreaded` (the deployed
	/// default) that is the world thread, which is also the thread serving the
	/// connection — so a beet process fetching its own http server, exactly what
	/// the TUI image path does over the loopback port, blocked the writer from
	/// inside the reader and neither side could finish. Pre-fix this hangs until
	/// the budget; post-fix the body arrives whole.
	#[beet_core::test(timeout_ms = 40_000)]
	async fn body_read_does_not_block_the_caller() {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let url = server.local_url();
		let (send, recv) = OnceValue::<Result<usize>>::oneshot();

		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			app.world_mut().spawn((server, on_spawn, children![
				exchange_ext::handler(|_| {
					Response::ok().with_body(vec![b'x'; BODY_LEN])
				})
			]));
			// fetch this very server from its own world thread, the shape the TUI
			// image path takes over the loopback port.
			app.world_mut().run_async_local(move |_| async move {
				send.signal(
					async move {
						Request::get(&url).send().await?.body.into_bytes().await
					}
					.await
					.map(|bytes| bytes.len()),
				);
			});
			app.run();
		});

		async_ext::timeout(BUDGET, recv.wait())
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(BODY_LEN);
	}

	/// Sequential requests to one host share a connection: the hyper server
	/// keeps it alive and tags each request with its peer address, which is
	/// the connection's identity server-side.
	#[cfg(feature = "hyper")]
	#[beet_core::test]
	async fn pools_connections() {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_hyper_on);
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, on_spawn, children![exchange_ext::handler(
					|cx| {
						let peer = cx
							.take()
							.headers
							.first_raw(crate::types::PEER_ADDR_HEADER)
							.unwrap_or_default()
							.to_string();
						Response::ok_text(peer)
					}
				)]))
				.run();
		});
		time_ext::sleep_millis(100).await;
		let mut peers = Vec::new();
		for _ in 0..3 {
			peers.push(
				Request::get(&url)
					.send()
					.await
					.unwrap()
					.text()
					.await
					.unwrap(),
			);
		}
		peers[0].is_empty().xpect_false();
		peers.dedup();
		peers.len().xpect_eq(1);
	}

	/// The url of a server answering how a request's body arrived: its
	/// `content-length`, its `transfer-encoding` and its length, else the
	/// error it ended in, each sent to the channel too.
	#[cfg(feature = "hyper")]
	fn measuring_server() -> (String, async_channel::Receiver<String>) {
		let (sender, receiver) = async_channel::unbounded();
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_hyper_on);
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, on_spawn, children![
					exchange_ext::handler_async(move |request| async move {
						let header = |name: &str| {
							request
								.headers()
								.first_raw(name)
								.unwrap_or("none")
								.to_string()
						};
						let (length, encoding) = (
							header("content-length"),
							header("transfer-encoding"),
						);
						let arrived = match request.body.into_bytes().await {
							Ok(bytes) => {
								format!("{length} {encoding} {}", bytes.len())
							}
							Err(_) => "cut short".to_string(),
						};
						sender.try_send(arrived.clone()).ok();
						Response::ok_text(arrived)
					})
				]))
				.run();
		});
		(url, receiver)
	}

	/// `count` chunks of 64 KiB, then `end`.
	#[cfg(feature = "hyper")]
	fn chunks(count: usize, end: Option<BevyError>) -> Body {
		(0..count)
			.map(|_| Ok(bytes::Bytes::from(vec![7; 64 * 1024])))
			.chain(end.map(Err))
			.collect::<Vec<_>>()
			.xmap(futures_lite::stream::iter)
			.xmap(Body::stream)
	}

	/// A streamed body goes out under the length its caller declared, else
	/// chunked.
	#[cfg(feature = "hyper")]
	#[beet_core::test]
	async fn streams_a_request_body() {
		let (url, _) = measuring_server();
		Request::put(&url)
			.with_header::<header::ContentLength>(4u64 * 64 * 1024)
			.with_body(chunks(4, None))
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("262144 none 262144");
		Request::put(&url)
			.with_body(chunks(3, None))
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("none chunked 196608");
	}

	/// A body that fails, or is not the length it declared, fails the request
	/// with its own reason, and the server is never handed the part that was
	/// sent as the whole.
	#[cfg(feature = "hyper")]
	#[beet_core::test]
	async fn a_failed_request_body_fails_the_request() {
		let (url, arrived) = measuring_server();
		let send = async |length: Option<u64>, body: Body| {
			let request = Request::put(&url).with_body(body);
			match length {
				Some(length) => {
					request.with_header::<header::ContentLength>(length)
				}
				None => request,
			}
			.send()
			.await
			.unwrap_err()
			.to_string()
		};
		// far past what a socket buffers, so the server has begun to read
		let failing = || chunks(64, Some(bevyhow!("the disk is gone")));
		send(Some(8 * 1024 * 1024), failing())
			.await
			.xpect_contains("the disk is gone");
		send(None, failing())
			.await
			.xpect_contains("the disk is gone");
		send(Some(8 * 1024 * 1024), chunks(64, None))
			.await
			.xpect_contains("bytes short");
		send(Some(64 * 1024), chunks(2, None))
			.await
			.xpect_contains("longer than its Content-Length");
		// a handler is dropped with its connection or reads the body's error,
		// never a whole body; the next request is the first to arrive as one
		Request::put(&url)
			.with_header::<header::ContentLength>(64u64 * 1024)
			.with_body(chunks(1, None))
			.send()
			.await
			.unwrap();
		while let Ok(arrived) = arrived.try_recv() {
			if arrived != "cut short" {
				arrived.xpect_eq("65536 none 65536");
			}
		}
	}

	/// A server refusing an upload unread, closing on the rest of its body, is
	/// heard, whether the body is held or streamed.
	#[beet_core::test]
	async fn reads_an_answer_sent_before_the_body() {
		use std::io::Read;
		use std::io::Write;
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			for stream in listener.incoming() {
				let mut stream = stream.unwrap();
				// the head and perhaps some body, the rest left unread, so
				// the close is a reset
				stream.read(&mut [0; 1024]).unwrap();
				stream
					.write_all(
						b"HTTP/1.1 401 Unauthorized\r\n\
						DPoP-Nonce: n1\r\n\
						Connection: close\r\n\
						Content-Length: 7\r\n\r\nrefused",
					)
					.unwrap();
			}
		});
		let chunks = (0..128)
			.map(|_| Ok(bytes::Bytes::from(vec![7; 64 * 1024])))
			.collect::<Vec<_>>()
			.xmap(futures_lite::stream::iter)
			.xmap(Body::stream);
		for body in [Body::from(vec![7; BODY_LEN]), chunks] {
			let response =
				Request::post(&url).with_body(body).send().await.unwrap();
			response.status().xpect_eq(StatusCode::UNAUTHORIZED);
			response
				.headers()
				.first_raw("dpop-nonce")
				.unwrap()
				.xpect_eq("n1");
			response.text().await.unwrap().xpect_eq("refused");
		}
	}

	/// A reply is asked for compressed and read as what it holds, one that
	/// decompresses to more than is held at once being streamed, as is said of
	/// any other.
	#[beet_core::test]
	async fn reads_a_compressed_reply() {
		use std::io::Read;
		use std::io::Write;
		let long = vec![b'x'; Body::MAX_BUFFER_SIZE + 7];
		let mut packed = flate2::write::GzEncoder::new(
			Vec::new(),
			flate2::Compression::fast(),
		);
		packed.write_all(&long).unwrap();
		let packed = packed.finish().unwrap();
		// `{"items":[]}`
		let short = vec![
			31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 202, 44, 73, 205, 45,
			86, 178, 138, 142, 173, 5, 0, 29, 31, 67, 234, 12, 0, 0, 0,
		];
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/", listener.local_addr().unwrap());
		let server = std::thread::spawn(move || {
			let cut = short[..20].to_vec();
			// after one cut short and one of nothing, the last is asked for by
			// `HEAD`, which has the headers alone
			[
				(short.clone(), true),
				(packed, true),
				(cut, true),
				(Vec::new(), true),
				(short, false),
			]
			.map(|(body, has_body)| {
				let (mut stream, _) = listener.accept().unwrap();
				let mut head = Vec::new();
				let mut byte = [0u8];
				while !head.ends_with(b"\r\n\r\n") {
					stream.read_exact(&mut byte).unwrap();
					head.push(byte[0]);
				}
				let len = body.len();
				write!(
					stream,
					"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\
						 Content-Length: {len}\r\nConnection: close\r\n\r\n"
				)
				.unwrap();
				if has_body {
					stream.write_all(&body).unwrap();
				}
				String::from_utf8(head).unwrap().to_ascii_lowercase()
			})
		});
		let reply = Request::get(&url).send().await.unwrap();
		// neither is true of what is read
		reply.headers.first_raw("content-encoding").xpect_none();
		reply.headers.first_raw("content-length").xpect_none();
		reply.text().await.unwrap().xpect_eq(r#"{"items":[]}"#);
		let reply = Request::get(&url).send().await.unwrap();
		matches!(reply.body, Body::Stream(_)).xpect_true();
		reply
			.body
			.into_bytes()
			.await
			.unwrap()
			.len()
			.xpect_eq(long.len());
		// what was cut short is no shorter answer
		Request::get(&url).send().await.xpect_err();
		for request in [Request::get(&url), Request::head(&url)] {
			request
				.send()
				.await
				.unwrap()
				.text()
				.await
				.unwrap()
				.xpect_eq("");
		}
		server.join().unwrap()[0]
			.as_str()
			.xpect_contains("\r\naccept-encoding: gzip\r\n");
	}

	/// Header names reach the wire title cased, `Host` and `Content-Length`
	/// included, the casing Samsung's IP Control demands. A raw listener, since every beet
	/// server reads names case-insensitively, as it should.
	#[beet_core::test]
	async fn writes_title_cased_headers() {
		use std::io::Read;
		use std::io::Write;
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/", listener.local_addr().unwrap());
		let server = std::thread::spawn(move || {
			let (mut stream, _) = listener.accept().unwrap();
			let mut head = Vec::new();
			let mut byte = [0u8];
			while !head.ends_with(b"\r\n\r\n") {
				stream.read_exact(&mut byte).unwrap();
				head.push(byte[0]);
			}
			stream
				.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
				.unwrap();
			String::from_utf8(head).unwrap()
		});
		Request::post(&url)
			.with_header_raw("accept", "application/json")
			.with_body("{}")
			.with_content_type(MediaType::Json)
			.send()
			.await
			.unwrap();
		let head = server.join().unwrap();
		head.as_str()
			.xpect_contains("\r\nAccept: application/json\r\n");
		head.as_str()
			.xpect_contains("\r\nContent-Type: application/json\r\n");
		head.as_str().xpect_contains("\r\nContent-Length: 2\r\n");
		head.as_str().xpect_contains(&format!(
			"\r\nHost: {}\r\n",
			url.trim_start_matches("http://").trim_end_matches('/')
		));
	}

	#[beet_core::test]
	fn title_cases_names() {
		super::title_case("content-type").xpect_eq("Content-Type");
		super::title_case("x-amz-date").xpect_eq("X-Amz-Date");
		super::title_case("accept").xpect_eq("Accept");
	}

	/// A method HTTP itself does not define goes out with its body, ie WebDAV's.
	#[cfg(feature = "hyper")]
	#[beet_core::test]
	async fn sends_extension_methods() {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_hyper_on);
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, on_spawn, children![exchange_ext::handler(
					|cx| {
						let request = cx.take();
						let method = request.method().as_str();
						let length = request
							.headers()
							.first_raw("content-length")
							.unwrap_or_default();
						Response::ok_text(format!("{method} {length}"))
					}
				)]))
				.run();
		});
		time_ext::sleep_millis(200).await;
		for (method, said) in [
			(HttpMethod::Propfind, "PROPFIND 11"),
			(HttpMethod::Report, "REPORT 11"),
		] {
			Request::new(method, url.as_str())
				.with_body("<propfind/>")
				.send()
				.await
				.unwrap()
				.text()
				.await
				.unwrap()
				.xpect_eq(said);
		}
	}

	/// An answer longer or slower than it is bounded to is refused.
	#[beet_core::test]
	async fn takes_no_more_than_its_bounds() {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((MinimalPlugins, ServerPlugin))
				.spawn((server, on_spawn, children![exchange_ext::handler(
					|cx| match cx.take().url().path_string().as_str() {
						"/slow" => Response::ok_body(
							Body::stream(futures_lite::stream::pending::<
								Result<bytes::Bytes>,
							>()),
							MediaType::Bytes,
						),
						_ => Response::ok_text("x".repeat(1000)),
					}
				)]))
				.run();
		});
		time_ext::sleep_millis(100).await;
		let ask = async |path: &str, max_bytes: usize| {
			Request::get(format!("{url}{path}"))
				.with_bounds(AnswerBounds {
					max_bytes,
					timeout: Duration::from_millis(500),
				})
				.send()
				.await
		};
		ask("/", 1000)
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.len()
			.xpect_eq(1000);
		ask("/", 999)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("longer than 999 bytes");
		ask("/slow", 1000).await.unwrap_err();
	}

	/// [`Redirects::None`] answers the `3xx` itself, so a caller can carry a
	/// session across a hop the client would otherwise strip it from.
	#[beet_core::test]
	async fn does_not_follow_when_told_not_to() {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, on_spawn, children![exchange_ext::handler(
					|cx| match cx.take().url().path_string().as_str() {
						"/landed" => Response::ok_text("landed"),
						_ => Response::temporary_redirect("/landed"),
					}
				)]))
				.run();
		});
		time_ext::sleep_millis(100).await;

		// followed by default, the way every other caller expects
		Request::get(&url)
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("landed");

		let response = Request::get(&url)
			.with_redirects(Redirects::None)
			.send()
			.await
			.unwrap();
		response.status().as_u16().xpect_eq(307);
		response
			.headers()
			.first_raw("location")
			.xpect_eq(Some("/landed"));
	}
}

#[cfg(test)]
mod reachable_first_test {
	use super::ReachableFirst;
	use beet_core::prelude::*;
	use std::net::SocketAddr;
	use std::net::TcpListener;

	fn addr(text: &str) -> SocketAddr { text.parse().unwrap() }

	/// The families alternate from the system's first choice, each keeping its
	/// own order, so one unreachable family cannot hold every early attempt.
	#[beet_core::test]
	fn interleaves_the_families() {
		ReachableFirst::interleave(&[
			addr("[2606:4700::1]:443"),
			addr("[2606:4700::2]:443"),
			addr("[2606:4700::3]:443"),
			addr("104.19.192.1:443"),
			addr("104.19.192.2:443"),
		])
		.xpect_eq(vec![
			addr("[2606:4700::1]:443"),
			addr("104.19.192.1:443"),
			addr("[2606:4700::2]:443"),
			addr("104.19.192.2:443"),
			addr("[2606:4700::3]:443"),
		]);
	}

	/// The address that accepts wins inside a few staggers, however long the
	/// one ahead of it would have stalled.
	///
	/// REGRESSION: a network advertising an IPv6 route it could not carry hung
	/// every Cloudflare call for two minutes per IPv6 address, since ureq tried
	/// them one at a time with no connect timeout. The documentation address
	/// stands in for the dead route: dropped where there is a route, refused
	/// where there is none, the race goes on either way.
	#[beet_core::test]
	fn races_to_the_reachable_address() {
		let listener = TcpListener::bind("127.0.0.1:0").unwrap();
		let reachable = listener.local_addr().unwrap();
		let start = Instant::now();
		ReachableFirst::race(&[addr("192.0.2.1:443"), reachable])
			.xpect_eq(Some(reachable));
		start.elapsed().xpect_less_than(Duration::from_secs(2));
	}
}
