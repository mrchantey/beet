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
use ureq::unversioned::transport::DefaultConnector;
use ureq::unversioned::transport::NextTimeout;

pub(super) async fn send_ureq(req: Request) -> Result<Response> {
	super::send::check_https_features(&req)?;

	// read before the parts are taken: the policy rides the request, not its
	// parts, since a server never follows anything
	let max_redirects = req.redirects.max();
	let agent = match &req.trust {
		PeerTrust::PublicRoots => agent().clone(),
		PeerTrust::PinnedKey(pin) => pinned_agent(pin)?,
	};
	let (parts, body) = req.into_parts();

	// Convert to http::Request
	let http_parts: http::request::Parts = parts.try_into()?;
	let body = Vec::from(body.into_bytes().await?);
	// the redirect budget is the one setting a request overrides, so every
	// policy shares the agent's connection pool
	let http_req = agent
		.configure_request(title_cased(http_parts, body)?)
		// `0` answers the `3xx` to the caller rather than erroring:
		// `max_redirects_do_error` is `max_redirects > 0 && ..`
		.max_redirects(max_redirects)
		.build();

	// Run the whole blocking exchange on a thread pool, the body read included:
	// `agent.run` resolves only the status and headers, handing back a reader that
	// pulls the body straight off the socket. Reading it on the caller's thread
	// blocks it, and without `bevy_multithreaded` that thread is the world thread
	// every system, every connection and every other task also runs on (see
	// [`AsyncSpawner`]). The sharp case is a beet process fetching its own server
	// over the loopback port: the blocked thread is the one that owes it the body,
	// so neither side can finish. Only [`create_streaming_body`] may cross back,
	// and it does its reads on the same pool.
	blocking::unblock(move || {
		agent
			.run(http_req)
			.map_err(transport_error)
			.and_then(into_response)
	})
	.await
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
/// headers it generates in lowercase.
fn title_cased(
	parts: http::request::Parts,
	body: Vec<u8>,
) -> Result<http::Request<Vec<u8>>> {
	use http::Method;
	use http::header;
	let host = parts
		.uri
		.authority()
		.filter(|_| !parts.headers.contains_key(header::HOST))
		.map(|authority| authority.as_str().to_owned());
	let sized = (!body.is_empty()
		|| matches!(parts.method, Method::POST | Method::PUT | Method::PATCH))
		&& !parts.headers.contains_key(header::CONTENT_LENGTH)
		&& !parts.headers.contains_key(header::TRANSFER_ENCODING);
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
	if sized {
		builder = ureq_proto::client::header_raw(
			builder,
			"Content-Length",
			body.len().to_string().as_bytes(),
		);
	}
	builder.body(body)?.xok()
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
				DefaultConnector::new(),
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

/// A request pinned to a peer's key ([`PeerTrust::PinnedKey`]) runs on an
/// agent of its own, its tls ureq's rustls connector over a config ureq's
/// `TlsConfig` cannot express.
#[cfg(feature = "rustls-tls")]
mod pinned {
	use super::*;
	use futures_rustls::rustls;
	use std::io::Write;
	use ureq::unversioned::transport::Buffers;
	use ureq::unversioned::transport::ConnectionDetails;
	use ureq::unversioned::transport::Connector;
	use ureq::unversioned::transport::Either;
	use ureq::unversioned::transport::LazyBuffers;
	use ureq::unversioned::transport::TcpConnector;
	use ureq::unversioned::transport::Transport;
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
			TcpConnector::default().chain(PinnedTlsConnector {
				config: Arc::new(tls),
			}),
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
	} else if #[cfg(feature = "rustls-tls")] {
		fn with_tls(config: AgentConfig) -> AgentConfig {
			config.tls_config(
				ureq::tls::TlsConfig::builder()
					.provider(ureq::tls::TlsProvider::Rustls)
					.build(),
			)
		}
	} else {
		fn with_tls(config: AgentConfig) -> AgentConfig { config }
	}
}

fn into_response(res: http::Response<ureq::Body>) -> Result<Response> {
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

	let should_stream = is_event_stream || is_chunked;

	// Build ResponseParts with headers
	let mut parts = ResponseParts::new(res.status().into());
	for (key, value) in res.headers().iter() {
		if let Ok(value_str) = value.to_str() {
			parts.headers.set_raw(key.to_string(), value_str);
		}
	}

	let body = if should_stream {
		// Create a streaming body for SSE/chunked responses
		create_streaming_body(res.into_body())
	} else {
		// `Body::read_to_vec` caps at 10MB; bypass via the unlimited reader.
		let mut bytes_vec = Vec::new();
		res.into_body().into_reader().read_to_end(&mut bytes_vec)?;
		Body::Bytes(Bytes::from(bytes_vec))
	};

	Ok(Response::from_parts(parts, Bytes::new()).with_body(body))
}

/// Creates a streaming body from a ureq body reader.
/// Spawns blocking reads on a thread pool and sends chunks through a channel.
fn create_streaming_body(ureq_body: ureq::Body) -> Body {
	use futures_lite::stream;

	let (sender, receiver) = async_channel::bounded::<Result<Bytes>>(16);

	// Spawn the blocking reader on a thread pool
	blocking::unblock(move || {
		let mut reader = ureq_body.into_reader();
		let mut buf = vec![0u8; 8192];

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
			app.add_plugins((MinimalPlugins, ServerPlugin));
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
				.add_plugins((MinimalPlugins, ServerPlugin))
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
				.add_plugins((MinimalPlugins, ServerPlugin))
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

	/// [`Redirects::None`] answers the `3xx` itself, so a caller can carry a
	/// session across a hop the client would otherwise strip it from.
	#[beet_core::test]
	async fn does_not_follow_when_told_not_to() {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((MinimalPlugins, ServerPlugin))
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
