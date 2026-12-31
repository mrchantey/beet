//! Minimal HTTP/1.1 server over `async-io` TCP or unix sockets.
//!
//! This is a lightweight alternative to the hyper-based server that
//! requires no additional dependencies beyond `async-io` and
//! `futures-lite`. It parses raw HTTP/1.1 requests, dispatches them
//! through the entity's action pipeline, and writes raw HTTP responses
//! back to the connection.
//!
//! Selected automatically when the `server` feature is enabled but
//! neither `hyper` nor `lambda` features are active.
use super::incoming_body::*;
use crate::prelude::*;
use beet_core::prelude::*;
use http_ext::ResponseFraming;

impl HttpServer {
	/// Start a mini HTTP server on the entity's [`HttpServer::listen_addr`], a
	/// TCP port or a unix socket.
	///
	/// This async function mirrors the signature of `HttpServer::start_hyper` and
	/// `HttpServer::start_lambda` so the `HttpServer` component can swap
	/// backends via feature flags.
	pub async fn start_mini(
		entity: AsyncEntity,
		shutdown: OnceValueRx<()>,
	) -> Result {
		let addr = entity.get::<HttpServer, _>(HttpServer::listen_addr).await?;
		let listener = AsyncIoListener::bind(addr)?;
		HttpServer::start_mini_on(entity, listener, shutdown).await
	}
}
impl HttpServer {
	/// Start a mini HTTP server on a pre-bound listener.
	///
	/// This variant accepts an already-bound listener, which eliminates
	/// port race conditions in tests. See [`HttpServer::start_mini`] for
	/// the convenience wrapper that binds its own listener.
	pub async fn start_mini_on(
		entity: AsyncEntity,
		listener: AsyncIoListener,
		shutdown: OnceValueRx<()>,
	) -> Result {
		let addr = listener.local_addr()?;
		// build the TLS acceptor (if any) before logging so the printed scheme is real
		let tls = MaybeTls::resolve(&entity).await?;
		info!(
			"Mini HTTP server listening on {}://{addr}",
			tls.http_scheme()
		);
		// the bound address as data on the entity, and the process loopback port
		// when canonical
		Listening::register(&entity, addr.clone()).await?;

		// the declared caps and their shared permits, resolved once: every
		// connection below is served under this one guard
		let guard = ServerGuard::resolve(&entity).await?;

		// race the accept loop against the shutdown signal: when teardown signals,
		// the loop future is dropped, releasing the listener so the port closes. The
		// per-connection tasks are spawned, so this is a minimal drain — in-flight
		// requests finish on their own (or are cut by process exit when nothing else
		// holds the process up).
		let served = beet_core::exports::futures_lite::future::or(
			accept_loop(entity, listener, tls, guard),
			async move {
				shutdown.wait().await;
				Result::Ok(())
			},
		)
		.await;
		debug!("Mini HTTP server on {addr} shut down");
		served
	}
}
/// The accept loop: dispatch each connection on its own task, spawned on the
/// server entity. Diverges (only [`HttpServer::start_mini_on`]'s
/// shutdown race ends it).
///
/// A connection task is entity-scoped, so it is cancelled when the server
/// entity despawns and its stream closes with it: a browser's idle
/// preconnect, reused for the request after a live-reload rebuild, sees EOF
/// and retries on the rebuilt listener rather than being answered by the
/// torn-down entity with a 500.
async fn accept_loop(
	entity: AsyncEntity,
	listener: AsyncIoListener,
	tls: MaybeTls,
	guard: ServerGuard,
) -> Result {
	let local = listener.local_addr()?;
	loop {
		let (stream, peer) = match listener.accept_with_peer().await {
			Ok(pair) => pair,
			Err(err) => {
				error!("Failed to accept connection: {err}");
				continue;
			}
		};
		let accepted = Accepted {
			peer,
			listener: local.clone(),
		};

		let tls = tls.clone();
		let guard = guard.clone();
		entity
			.run_async(async move |entity| {
				if let Err(err) =
					serve_sniffed(entity, stream, accepted.clone(), tls, guard)
						.await
				{
					error!("Error handling connection from {accepted}: {err}");
				}
			})
			.await
			.ok();
	}
}

/// Classify the connection's first bytes and dispatch: TLS is accepted onto
/// the regular handler, plaintext is served for loopback peers (localhost is
/// already a secure context, and the reload watcher connects there) and
/// `307`-redirected to https for remote peers. Without [`Tls`] every
/// connection takes the plaintext path untouched.
async fn serve_sniffed(
	entity: AsyncEntity,
	stream: AsyncIoStream,
	accepted: Accepted,
	tls: MaybeTls,
	guard: ServerGuard,
) -> Result {
	use stream_sniff::SecureProtocol;
	let (protocol, replay) = SecureProtocol::sniff(stream).await?;
	match protocol {
		SecureProtocol::Empty => Ok(()),
		SecureProtocol::PlainHttp => {
			if tls.is_active() && !accepted.is_local() {
				let response =
					stream_sniff::https_redirect_response(replay.prefix())
						.unwrap_or_else(stream_sniff::tls_required_response);
				return stream_sniff::write_and_close(replay, response).await;
			}
			handle_connection(entity, replay, accepted, guard).await
		}
		SecureProtocol::Tls => {
			#[cfg(feature = "secure")]
			if let Some(server_tls) = tls.get() {
				let tls_stream = server_tls.accept(replay).await?;
				return handle_connection(entity, tls_stream, accepted, guard)
					.await;
			}
			debug!("TLS ClientHello on a plaintext listener, dropping");
			Ok(())
		}
	}
}

/// How much of a request's head [`handle_connection`] reads per step.
const HEAD_READ_CHUNK: usize = 8192;

/// The longest head a request may have, past which it is answered `431`.
const MAX_HEAD: usize = 64 * 1024;

/// How long a client still sending a body no route read is listened to once
/// it is answered, see [`linger`].
const LINGER: Duration = Duration::from_secs(1);

/// Handle a single HTTP connection: read the request, dispatch it,
/// and write the response. Generic over the transport so the sniffed
/// plaintext ([`stream_sniff::ReplayStream`]) and TLS streams land here alike.
///
/// A body that fits a buffer ([`Body::MAX_BUFFER_SIZE`]) is read before the
/// route is called, which then has it whole. A longer one is the route's to
/// read as it arrives, so a file passes through without being held.
async fn handle_connection<S>(
	entity: AsyncEntity,
	mut stream: S,
	accepted: Accepted,
	guard: ServerGuard,
) -> Result
where
	S: 'static
		+ Send
		+ Unpin
		+ futures_lite::AsyncRead
		+ futures_lite::AsyncWrite,
{
	use futures_lite::AsyncReadExt;

	// 1. the head, which may take several packets, and whatever of the body
	// came with it
	let mut buf = Vec::new();
	let mut arrival = None;
	let body_start = loop {
		let filled = buf.len();
		buf.resize(filled + HEAD_READ_CHUNK, 0);
		let read_count = stream.read(&mut buf[filled..]).await?;
		buf.truncate(filled + read_count);
		if read_count == 0 {
			return Ok(());
		}
		// the request arrived with its first bytes, before its body is read
		// or it waits for a dispatch permit
		arrival.get_or_insert_with(Arrival::now);
		if let Some(body_start) = http_ext::find_header_end(&buf) {
			break body_start;
		}
		if buf.len() > MAX_HEAD {
			let status = StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE;
			return write_response(
				&mut stream,
				HttpError::from_status(status).into(),
				false,
			)
			.await;
		}
	};
	let arrived = buf.split_off(body_start);

	// Parse the raw HTTP request into our Request type, tagging the direct peer
	// address so a router middleware (eg analytics) can read the client
	// address, and the listener it arrived on.
	let request = http_ext::parse_http_request(&buf)?
		.xmap(|request| accepted.stamp(request));
	let request = match arrival {
		Some(arrival) => arrival.stamp(request),
		None => request,
	};

	// 2. the body, as far as one buffer
	let buffer = Body::MAX_BUFFER_SIZE.min(guard.max_body_bytes());
	let mut incoming = match IncomingBody::new(&buf, arrived) {
		Ok(incoming) => incoming,
		Err(err) => {
			let response =
				stream_sniff::malformed_body_response(&bevyhow!("{err}"));
			return stream_sniff::write_and_close(stream, response).await;
		}
	};
	let declared = incoming.remaining();
	let mut first = bytes::BytesMut::new();
	let is_whole = loop {
		// one that will not fit is not begun
		let expected = incoming.remaining().unwrap_or(0);
		if first.len() as u64 + expected > buffer as u64 {
			break false;
		}
		match incoming.next(&mut stream).await {
			Ok(Some(chunk)) => first.extend_from_slice(&chunk),
			Ok(None) => break true,
			// there is nobody to answer, and what arrived is no request: a
			// `PUT` cut short would otherwise store the part that made it
			Err(IncomingBodyError::HungUp) => {
				debug!("{accepted} hung up {} bytes into a body", first.len());
				return Ok(());
			}
			Err(IncomingBodyError::Malformed(err)) => {
				let response =
					stream_sniff::malformed_body_response(&bevyhow!("{err}"));
				return stream_sniff::write_and_close(stream, response).await;
			}
			Err(IncomingBodyError::Io(err)) => return Err(err.into()),
		}
	};
	if is_whole {
		let request = request.with_body(first.freeze());
		return respond(entity, stream, request, accepted, guard).await;
	}

	// 3. or the route reads the rest as it arrives, holding no more of it
	// than the limit
	let mut stream = SharedStream::new(stream);
	let (body, end) = incoming.into_body(first.freeze(), stream.clone());
	let request = request
		.with_body(body.with_buffer_limit(guard.max_body_bytes(), declared));
	respond(entity, stream.clone(), request, accepted, guard).await?;
	if !end.is_reached() {
		linger(&mut stream).await;
	}
	Ok(())
}

/// Read and discard what a client is still sending, for up to [`LINGER`].
///
/// A connection closed with bytes unread is reset, which can take the answer
/// just written with it, so a client refused part way through a file is given
/// the time to read why.
async fn linger(stream: &mut (impl futures_lite::AsyncRead + Unpin)) {
	use futures_lite::AsyncReadExt;
	let mut discarded = vec![0; IncomingBody::READ_CHUNK];
	async_ext::timeout(LINGER, async {
		while stream.read(&mut discarded).await.is_ok_and(|len| len > 0) {}
	})
	.await
	.ok();
}

/// Dispatch `request` and write its response to `stream`.
async fn respond<S>(
	entity: AsyncEntity,
	mut stream: S,
	request: Request,
	accepted: Accepted,
	guard: ServerGuard,
) -> Result
where
	S: 'static
		+ Send
		+ Unpin
		+ futures_lite::AsyncRead
		+ futures_lite::AsyncWrite,
{
	let is_head = request.method() == &HttpMethod::Head;

	// Dispatch through the router child, holding one of the server's permits
	// for as long as the build runs: a page build is megabytes while it is in
	// flight, so this is what bounds peak memory to
	// [`ServerLimits::max_in_flight`] times the cost of the dearest route,
	// whatever concurrency a client chooses. Taken HERE rather than around the
	// connection, so a client slow to send its request line queues nothing.
	let Some(permit) = guard.dispatch().await else {
		warn!("{accepted} waited out the dispatch limit, answering 503");
		return stream_sniff::write_and_close(
			stream,
			stream_sniff::service_unavailable_response(),
		)
		.await;
	};
	let response: Response = entity.exchange_child(request).await;
	drop(permit);

	// A `101 Switching Protocols` (a route returning `WebSocketUpgrade`) means we
	// write the handshake then keep the raw stream as a `Socket`, instead of
	// closing after the body.
	#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
	if http_ext::is_websocket_response(&response) {
		return upgrade_connection(entity, stream, response).await;
	}

	write_response(&mut stream, response, is_head).await
}

/// Write `response` to `stream`, a streamed body as it is read.
///
/// ## Errors
/// Errors, leaving the response unfinished, where a streamed body fails or is
/// not the length its `content-length` says, so a client never takes a part
/// for the whole.
async fn write_response(
	stream: &mut (impl futures_lite::AsyncWrite + Unpin),
	response: Response,
	is_head: bool,
) -> Result {
	use futures_lite::AsyncWriteExt;
	let (parts, mut body) = response.into_parts();
	let framing = ResponseFraming::of(&parts, &body, is_head);
	stream
		.write_all(&http_ext::serialize_response_head(&parts, framing))
		.await?;
	// a HEAD is a GET whose body is dropped: the route may have answered as
	// for a GET, and a body on the wire would corrupt the client's parse
	if is_head {
		stream.flush().await?;
		return Ok(());
	}
	let mut written = 0;
	while let Some(chunk) = body.next().await? {
		written += chunk.len() as u64;
		match framing {
			// an empty chunk is what ends a chunked body
			ResponseFraming::Chunked if chunk.is_empty() => continue,
			ResponseFraming::Chunked => {
				let size = format!("{:x}\r\n", chunk.len());
				stream.write_all(size.as_bytes()).await?;
				stream.write_all(&chunk).await?;
				stream.write_all(b"\r\n").await?;
			}
			ResponseFraming::Length(length) if written > length => {
				bevybail!("a body outran its content-length of {length}")
			}
			_ => stream.write_all(&chunk).await?,
		}
		stream.flush().await?;
	}
	match framing {
		ResponseFraming::Chunked => stream.write_all(b"0\r\n\r\n").await?,
		ResponseFraming::Length(length) if written < length => {
			bevybail!("a body of {length} bytes ended after {written}")
		}
		_ => {}
	}
	stream.flush().await?;
	Ok(())
}

/// Complete a WebSocket upgrade on a raw connection: write the `101` handshake
/// bytes, wrap the stream as a [`Socket`] (`Role::Server`, no re-handshake), and
/// hand it on ([`Socket::land_upgraded`]).
///
/// The whole hand-off runs `_local` on the world-owning thread, where the
/// `Socket`'s thread-bound `SendWrapper` reader is created and polled, mirroring
/// the side-port [`SocketServer::start_tungstenite`](crate::sockets) accept loop.
#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
async fn upgrade_connection<S>(
	entity: AsyncEntity,
	stream: S,
	response: Response,
) -> Result
where
	S: 'static
		+ Send
		+ Unpin
		+ futures_lite::AsyncRead
		+ futures_lite::AsyncWrite,
{
	use std::io::Write;
	// write the handshake by hand: a `101` keeps the connection open, so it must
	// not get the `content-length`/`connection: close` `serialize_http_response`
	// appends for a normal body.
	let parts = response.into_parts().0;
	let adopter = parts
		.extensions
		.get::<crate::sockets::SocketAdopter>()
		.cloned();
	let mut handshake = Vec::new();
	write!(
		handshake,
		"HTTP/1.1 {} {}\r\n",
		parts.status().as_u16(),
		parts.status().message()
	)?;
	for (key, values) in parts.headers().iter_all() {
		for value in values {
			write!(handshake, "{key}: {value}\r\n")?;
		}
	}
	write!(handshake, "\r\n")?;
	entity
		.run_async_local(async move |entity| -> Result {
			use futures_lite::AsyncWriteExt;
			let mut stream = stream;
			stream.write_all(&handshake).await?;
			stream.flush().await?;
			crate::sockets::socket_from_upgraded(stream, adopter.as_ref())
				.await
				.land_upgraded(entity.world(), adopter)
				.await
		})
		.await?;
	Ok(())
}

/// The mini server behind an active [`Tls`]: https served, plaintext loopback
/// exempt from the redirect (the reload watcher path).
#[cfg(all(test, feature = "secure"))]
mod secure_test {
	use super::*;
	use crate::tls::test_client;

	#[beet_core::test]
	async fn serves_https_and_plaintext_loopback() {
		let server = HttpServer::bind_loopback(HttpServer::start_mini_on);
		let port = server.0.port.unwrap();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, Tls::default(), children![
					exchange_ext::handler(|_| {
						Response::ok().with_body("secure hello")
					})
				]))
				.run();
		});
		time_ext::sleep_millis(300).await;
		let addr: std::net::SocketAddr = ([127, 0, 0, 1], port).into();

		// https: a TLS client trusting the dev cert
		let tls_stream = test_client::connect(addr).await.unwrap();
		test_client::raw_get(tls_stream, "/")
			.await
			.unwrap()
			.xpect_contains("200")
			.xpect_contains("secure hello");

		// plaintext from loopback stays served beside TLS
		let plain = async_io::Async::<std::net::TcpStream>::connect(addr)
			.await
			.unwrap();
		test_client::raw_get(plain, "/")
			.await
			.unwrap()
			.xpect_contains("200")
			.xpect_contains("secure hello");
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_action::prelude::Action;

	// -- integration test via shared suite --
	// (pure parse/serialise unit tests live with the shared helpers in
	// `crate::types::http_ext`.)

	/// A bound listener is data on its entity: a `port: 0` server records the
	/// OS-assigned address as [`Listening`], which is where a harness reads its
	/// url rather than being told it.
	#[beet_core::test]
	async fn records_listening() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let entity = app
			.world_mut()
			.spawn(
				HttpServer {
					port: Some(0),
					canonical: false,
					..default()
				}
				.with_backend(|entity, shutdown| {
					Box::pin(HttpServer::start_mini(entity, shutdown))
				}),
			)
			.id();
		super::super::http_server::tests::call_and_park(
			&mut app,
			entity,
			Request::get("/"),
		);
		app_ext::update_until_timeout(
			&mut app,
			|world| world.entity(entity).contains::<Listening>(),
			Duration::from_secs(5),
		)
		.await
		.xpect_true();
		let listening = app
			.world()
			.entity(entity)
			.get::<Listening>()
			.unwrap()
			.clone();
		let port = listening.socket_addr().unwrap().port();
		port.xpect_not_eq(0);
		listening
			.local_url()
			.xpect_eq(Some(format!("http://127.0.0.1:{port}")));
	}

	/// A connection ends with its server entity: an idle keep-alive (a browser's
	/// preconnect) is cancelled by the despawn and its stream dropped, so the
	/// client's next read sees EOF and it retries on the rebuilt listener, rather
	/// than being answered by the torn-down entity with a 500.
	#[beet_core::test]
	async fn despawn_closes_connections() {
		use futures_lite::AsyncReadExt;
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let addr: std::net::SocketAddr =
			([127, 0, 0, 1], server.port.unwrap()).into();
		let entity = app
			.world_mut()
			.spawn((server, on_spawn, children![exchange_ext::handler(|_| {
				Response::ok()
			})]))
			.id();
		// an idle connection: accepted, its task parked on the first read. The
		// accept loop is the one task in flight until the connection's joins it.
		let mut client = async_io::Async::<std::net::TcpStream>::connect(addr)
			.await
			.unwrap();
		app_ext::update_until_timeout(
			&mut app,
			|world| world.resource::<AsyncSpawner>().in_flight() == 2,
			Duration::from_secs(5),
		)
		.await
		.xpect_true();
		app.world_mut().entity_mut(entity).despawn();
		// the cancelled task drops its stream, so the client reads EOF
		let mut buf = [0u8; 1];
		let spawner = app.world().resource::<AsyncSpawner>().clone();
		AsyncRunner::poll_and_update(
			spawner,
			|| app.update(),
			client.read(&mut buf),
		)
		.await
		.unwrap()
		.xpect_eq(0);
	}

	/// Serve `handler` under `limits` on its own thread, returning the port a
	/// raw client can speak bytes at. Shared by the limit cases below, which
	/// assert on the wire rather than through a client that would normalise it.
	fn serve_with(
		limits: ServerLimits,
		handler: Action<Request, Response>,
	) -> u16 {
		let (server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		let port = server.port.unwrap();
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			app.world_mut()
				.spawn((server, on_spawn, limits, children![handler]));
			app.run();
		});
		port
	}

	/// A route answering the body it was sent, held whole.
	fn holding() -> Action<Request, Response> {
		exchange_ext::handler_async(async |request| {
			match request.body.into_bytes().await {
				Ok(body) => Response::ok().with_body(body),
				Err(err) => Response::from(err),
			}
		})
	}

	/// Write `request` on a fresh connection and read the whole reply, which the
	/// mini server terminates by closing.
	async fn raw_exchange(port: u16, request: &[u8]) -> String {
		use futures_lite::AsyncReadExt;
		use futures_lite::AsyncWriteExt;
		let mut client = async_io::Async::<std::net::TcpStream>::connect((
			[127, 0, 0, 1],
			port,
		))
		.await
		.unwrap();
		client.write_all(request).await.unwrap();
		client.flush().await.unwrap();
		let mut reply = Vec::new();
		client.read_to_end(&mut reply).await.unwrap();
		String::from_utf8_lossy(&reply).to_string()
	}

	/// A declared body length over the cap is answered `413` to a route that
	/// would hold it, before a byte of the body is read or allocated.
	///
	/// The read used to `resize` its buffer to whatever `content-length` said,
	/// so one request carrying `Content-Length: 2000000000` and no body at all
	/// allocated and zeroed two gigabytes. Live, `beet.org` had 1913 MB and no
	/// swap, which made that a one-request kill. The client here sends no body,
	/// so being answered at all is the proof.
	#[beet_core::test]
	async fn an_oversized_body_length_is_refused_unread() {
		let port = serve_with(
			ServerLimits {
				max_body_bytes: 64,
				..default()
			},
			holding(),
		);
		raw_exchange(
			port,
			b"POST / HTTP/1.1\r\nhost: x\r\ncontent-length: 2000000000\r\n\r\n",
		)
		.await
		.xpect_starts_with("HTTP/1.1 413");
	}

	/// A body inside the cap still arrives whole, so the incremental read that
	/// replaced the declared-length `resize` did not break the body path.
	#[beet_core::test]
	async fn a_body_inside_the_cap_arrives_whole() {
		let port = serve_with(
			ServerLimits::default(),
			exchange_ext::handler(|cx| {
				Response::ok().with_body(cx.take().body)
			}),
		);
		raw_exchange(
			port,
			b"POST / HTTP/1.1\r\nhost: x\r\ncontent-length: 11\r\n\r\nhello world",
		)
		.await
		.xpect_ends_with("hello world");
	}

	/// A chunked body arrives decoded and under the same cap, and one that is
	/// no chunked body is refused.
	#[beet_core::test]
	async fn a_chunked_body_arrives_whole() {
		let port = serve_with(
			ServerLimits {
				max_body_bytes: 64,
				..default()
			},
			holding(),
		);
		let head =
			"POST / HTTP/1.1\r\nhost: x\r\ntransfer-encoding: chunked\r\n\r\n";
		let exchange = async |body: &str| {
			raw_exchange(port, format!("{head}{body}").as_bytes()).await
		};
		exchange("5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n")
			.await
			.xpect_ends_with("\r\n\r\nhello world");
		exchange(&format!("41\r\n{}\r\n0\r\n\r\n", "a".repeat(65)))
			.await
			.xpect_starts_with("HTTP/1.1 413");
		exchange("hello world\r\n")
			.await
			.xpect_starts_with("HTTP/1.1 400");
	}

	/// A length that is no number is refused, never read as no body.
	#[beet_core::test]
	async fn a_malformed_length_reaches_no_route() {
		let port = serve_with(ServerLimits::default(), holding());
		raw_exchange(
			port,
			b"PUT / HTTP/1.1\r\nhost: x\r\ncontent-length: many\r\n\r\nhello",
		)
		.await
		.xpect_starts_with("HTTP/1.1 400");
	}

	/// A client hanging up part way through the body it declared reaches no
	/// route, so an interrupted upload is never handled as a short one.
	#[beet_core::test]
	async fn a_body_cut_short_reaches_no_route() {
		use futures_lite::AsyncReadExt;
		use futures_lite::AsyncWriteExt;
		let (sender, handled) = async_channel::unbounded();
		let port = serve_with(
			ServerLimits::default(),
			exchange_ext::handler(move |_| {
				sender.try_send(()).ok();
				Response::ok()
			}),
		);
		let mut client = async_io::Async::<std::net::TcpStream>::connect((
			[127, 0, 0, 1],
			port,
		))
		.await
		.unwrap();
		client
			.write_all(
				b"PUT / HTTP/1.1\r\nhost: x\r\ncontent-length: 11\r\n\r\nhello",
			)
			.await
			.unwrap();
		client
			.get_ref()
			.shutdown(std::net::Shutdown::Write)
			.unwrap();
		// the server closes its end in turn, having answered nothing
		let mut reply = Vec::new();
		client.read_to_end(&mut reply).await.unwrap();
		reply.xpect_empty();
		handled.is_empty().xpect_true();
	}

	/// A request's head may take several packets, and has an end.
	#[beet_core::test]
	async fn a_head_arrives_in_pieces() {
		use futures_lite::AsyncReadExt;
		use futures_lite::AsyncWriteExt;
		let port = serve_with(ServerLimits::default(), holding());
		let mut client = async_io::Async::<std::net::TcpStream>::connect((
			[127, 0, 0, 1],
			port,
		))
		.await
		.unwrap();
		for piece in [
			"POST / HTTP/1.1\r\nhost: x\r\ncontent-le",
			"ngth: 11\r\n\r",
			"\nhello",
			" world",
		] {
			client.write_all(piece.as_bytes()).await.unwrap();
			client.flush().await.unwrap();
			time_ext::sleep_millis(20).await;
		}
		let mut reply = Vec::new();
		client.read_to_end(&mut reply).await.unwrap();
		String::from_utf8(reply)
			.unwrap()
			.xpect_ends_with("\r\n\r\nhello world");
		// one past a packet, and one past the limit
		let get = |len: usize| {
			format!(
				"GET / HTTP/1.1\r\nhost: x\r\npad: {}\r\n\r\n",
				"a".repeat(len)
			)
		};
		raw_exchange(port, get(20_000).as_bytes())
			.await
			.xpect_starts_with("HTTP/1.1 200");
		let endless = "a".repeat(MAX_HEAD + 1);
		raw_exchange(port, endless.as_bytes())
			.await
			.xpect_starts_with("HTTP/1.1 431");
	}

	/// A remote client of a failed route reads a `500` whose body is the
	/// report and, in a debug build, the reminder that a release build
	/// withholds it: the report the server logs is not the client's to claim.
	#[beet_core::test]
	async fn a_remote_client_reads_an_internal_error() {
		let port = serve_with(
			ServerLimits::default(),
			exchange_ext::handler(|_| Response::from(bevyhow!("disk on fire"))),
		);
		let reply =
			raw_exchange(port, b"GET / HTTP/1.1\r\nhost: x\r\n\r\n").await;
		reply.clone().xpect_starts_with("HTTP/1.1 500");
		#[cfg(debug_assertions)]
		reply
			.xpect_contains("Internal Error: disk on fire")
			.xpect_contains("will *not* be returned to the client");
	}

	/// A wait for a permit that expires is answered `503` rather than hanging.
	///
	/// The valve on the one way the cap could wedge a server: a handler that
	/// calls its own server holds a permit while it waits for a second one, so
	/// the wait has to end in an answer. Here the first client holds the only
	/// permit for longer than the second will wait.
	#[beet_core::test]
	async fn a_request_that_waits_out_the_cap_is_answered() {
		let port = serve_with(
			ServerLimits {
				max_in_flight: 1,
				dispatch_timeout: Duration::from_millis(100),
				..default()
			},
			exchange_ext::handler_async(|_| async move {
				time_ext::sleep_millis(1500).await;
				Response::ok()
			}),
		);
		// zipped, not awaited in turn: a future does nothing until polled, so
		// awaiting the first to completion would hand the second a free permit
		let (first, second) = futures_lite::future::zip(
			raw_exchange(port, b"GET / HTTP/1.1\r\nhost: x\r\n\r\n"),
			raw_exchange(port, b"GET / HTTP/1.1\r\nhost: x\r\n\r\n"),
		)
		.await;
		// whichever wins the permit is answered `200` and the other `503`, so
		// assert on the pair rather than on an order the scheduler picks
		let mut answers = vec![first, second];
		answers.sort();
		let [served, refused] = answers.try_into().unwrap();
		served.xpect_starts_with("HTTP/1.1 200");
		refused.xpect_starts_with("HTTP/1.1 503");
	}

	/// At most [`ServerLimits::max_in_flight`] requests are dispatched at once,
	/// whatever concurrency the client chooses. This is what bounds peak memory,
	/// since a page build holds megabytes for as long as it runs: around a
	/// hundred concurrent requests for one unmatched path killed `beet.org`, and
	/// is what an ordinary vulnerability scanner does by default.
	#[beet_core::test]
	async fn the_dispatch_cap_bounds_concurrent_builds() {
		use futures_lite::AsyncReadExt;
		use futures_lite::AsyncWriteExt;
		const CAP: usize = 3;
		const CLIENTS: usize = 12;
		// one entry per handler currently inside the dispatch, and the count
		// each entry saw on the way in
		let live = Store::<Vec<()>>::default();
		let seen = Store::<Vec<usize>>::default();
		let (entered, observed) = (live.clone(), seen.clone());
		let port = serve_with(
			ServerLimits {
				max_in_flight: CAP,
				..default()
			},
			exchange_ext::handler_async(move |_| {
				let (entered, observed) = (entered.clone(), observed.clone());
				async move {
					entered.push(());
					observed.push(entered.len());
					// held long enough that an unbounded server would have
					// every client inside the handler at once
					time_ext::sleep_millis(50).await;
					entered.pop();
					Response::ok()
				}
			}),
		);

		// every request on the wire before any reply is read, so the server is
		// offered all of them at once
		let mut clients = Vec::new();
		for _ in 0..CLIENTS {
			let mut client = async_io::Async::<std::net::TcpStream>::connect((
				[127, 0, 0, 1],
				port,
			))
			.await
			.unwrap();
			client
				.write_all(b"GET / HTTP/1.1\r\nhost: x\r\n\r\n")
				.await
				.unwrap();
			client.flush().await.unwrap();
			clients.push(client);
		}
		for mut client in clients {
			let mut reply = Vec::new();
			client.read_to_end(&mut reply).await.unwrap();
			String::from_utf8_lossy(&reply).xpect_starts_with("HTTP/1.1 200");
		}
		// every client was served, and never more than the cap at a time
		seen.len().xpect_eq(CLIENTS);
		seen.get().into_iter().max().xpect_eq(Some(CAP));
	}

	#[cfg(feature = "ureq")]
	#[beet_core::test]
	async fn roundtrip() {
		super::super::http_server::test::test_server(HttpServer::start_mini_on)
			.await;
	}

	#[cfg(feature = "ureq")]
	#[beet_core::test]
	async fn large_bodies() {
		super::super::http_server::test::test_large_bodies(
			HttpServer::start_mini_on,
		)
		.await;
	}

	#[cfg(all(unix, feature = "ureq"))]
	#[beet_core::test]
	async fn serves_a_unix_socket() {
		super::super::http_server::test::test_unix_socket(
			HttpServer::start_mini_on,
		)
		.await;
	}

	/// The same-port upgrade: a route returning [`WebSocketUpgrade`] hands the
	/// raw stream to the socket layer as a [`Socket`] entity, and the channel
	/// echoes over it. This is the seam `client_io` rides off the side port.
	#[cfg(feature = "tungstenite")]
	#[beet_core::test]
	async fn upgrades_to_socket() {
		use crate::sockets::*;

		let server = HttpServer::bind_loopback(HttpServer::start_mini_on);
		let port = server.0.port.unwrap();
		// records each landed socket entity so the test can assert the upgrade
		let landed = Store::<Vec<Entity>>::default();
		let captor = landed.clone();

		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			// a route that upgrades any request to a websocket
			app.world_mut()
				.spawn((server, children![exchange_ext::handler(|cx| {
					WebSocketUpgrade::from_request(&cx).into()
				})]));
			// record landed sockets
			app.world_mut()
				.add_observer(move |ev: On<OnWebSocketUpgrade>| {
					captor.push(ev.event().socket);
				});
			// a global recv observer echoes text back; global (not per-socket)
			// so it is always installed before the socket reader fires, avoiding
			// a deferred-registration race
			app.world_mut().add_observer(
				|ev: On<MessageRecv>, mut commands: Commands| {
					if let Message::Text(text) = ev.event().inner() {
						commands.entity(ev.original_target()).trigger_target(
							MessageSend(Message::text(text.clone())),
						);
					}
				},
			);
			app.run();
		});
		time_ext::sleep_millis(200).await;

		// a real client connects over the main HTTP port and upgrades
		let mut client = Socket::connect(format!("ws://127.0.0.1:{port}"))
			.await
			.unwrap();
		client
			.send(Message::text("over-the-upgrade"))
			.await
			.unwrap();

		// the server echoes the message back over the upgraded channel
		let mut echoed = None;
		for _ in 0..40 {
			if let Some(Ok(Message::Text(text))) = client.next().await {
				echoed = Some(text);
				break;
			}
		}
		echoed.xpect_eq(Some("over-the-upgrade".to_string()));
		// exactly one socket entity landed for the one connection
		landed.get().len().xpect_eq(1usize);
		client.close(None).await.ok();
	}
}
