//! The rustls side of [`PeerTrust`]: the client config each trust builds, the
//! verifier a [`PublicKeyPin`] is checked by, and the probe that learns one.
use crate::prelude::*;
use beet_core::prelude::*;
use futures_rustls::rustls;
use rustls::DigitallySignedStruct;
use rustls::SignatureScheme;
use rustls::client::danger::HandshakeSignatureValid;
use rustls::client::danger::ServerCertVerified;
use rustls::client::danger::ServerCertVerifier;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::ServerName;
use rustls::pki_types::UnixTime;
use std::sync::Arc;

impl PeerTrust {
	/// The rustls client config this trust connects with, ring-backed as the
	/// rest of the stack is, since several providers enabled as cargo features
	/// panic at runtime: Mozilla's roots from `webpki-roots` for
	/// [`Self::PublicRoots`], the pin alone for [`Self::PinnedKey`].
	pub fn rustls_client_config(&self) -> Result<rustls::ClientConfig> {
		let provider = rustls_ext::ring_provider();
		let builder =
			rustls::ClientConfig::builder_with_provider(provider.clone())
				.with_safe_default_protocol_versions()?;
		match self {
			Self::PublicRoots => {
				let mut root_store = rustls::RootCertStore::empty();
				root_store
					.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
				builder.with_root_certificates(root_store)
			}
			Self::PinnedKey(pin) => builder
				.dangerous()
				.with_custom_certificate_verifier(Arc::new(
					PeerKeyVerifier::new(Some(pin.clone()), &provider),
				)),
		}
		.with_no_client_auth()
		.xok()
	}
}

impl PublicKeyPin {
	/// The pin of the public key a DER certificate carries.
	pub fn of_certificate(der: &[u8]) -> Result<Self> {
		let der = CertificateDer::from(der);
		let cert = webpki::EndEntityCert::try_from(&der)
			.map_err(|err| bevyhow!("unreadable certificate: {err}"))?;
		Self::of_spki(cert.subject_public_key_info().as_ref()).xok()
	}

	/// Learn the key the peer at `host:port` presents, trusting it on first
	/// use: the handshake checks only that the peer holds the private half of
	/// the key its certificate carries, so the pin is as good as the network
	/// it was learned on. Keep it with the peer's other details, and send
	/// every later request pinned to it.
	pub async fn probe(host: &str, port: u16) -> Result<Self> {
		let host = host.to_string();
		blocking::unblock(move || Self::probe_blocking(&host, port)).await
	}

	fn probe_blocking(host: &str, port: u16) -> Result<Self> {
		use std::net::TcpStream;
		use std::net::ToSocketAddrs;
		let provider = rustls_ext::ring_provider();
		let verifier = Arc::new(PeerKeyVerifier::new(None, &provider));
		let config = rustls::ClientConfig::builder_with_provider(provider)
			.with_safe_default_protocol_versions()?
			.dangerous()
			.with_custom_certificate_verifier(verifier.clone())
			.with_no_client_auth();
		// the first address answering wins, the last failure is the error
		let mut connected = Err(bevyhow!("`{host}` resolves to no address"));
		for addr in (host, port).to_socket_addrs()? {
			connected =
				TcpStream::connect_timeout(&addr, Duration::from_secs(10))
					.map_err(BevyError::from);
			if connected.is_ok() {
				break;
			}
		}
		let mut stream = connected?;
		stream.set_read_timeout(Some(Duration::from_secs(10)))?;
		let mut conn = rustls::ClientConnection::new(
			Arc::new(config),
			ServerName::try_from(host.to_string())?,
		)?;
		while conn.is_handshaking() {
			conn.complete_io(&mut stream)?;
		}
		verifier
			.presented
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.take()
			.ok_or_else(|| bevyhow!("`{host}:{port}` presented no certificate"))
	}
}

/// Checks a peer's key against [`Self::expected`], or with none expected
/// trusts it on first use, recording the key [`Self::presented`]. Names,
/// issuer and expiry go unread, while the handshake's signature is checked
/// against the presented key, proving the peer holds its private half:
/// without that check a peer replaying the public certificate would pass.
#[derive(Debug)]
struct PeerKeyVerifier {
	expected: Option<PublicKeyPin>,
	presented: std::sync::Mutex<Option<PublicKeyPin>>,
	algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl PeerKeyVerifier {
	fn new(expected: Option<PublicKeyPin>, provider: &CryptoProvider) -> Self {
		Self {
			expected,
			presented: default(),
			algorithms: provider.signature_verification_algorithms,
		}
	}
}

impl ServerCertVerifier for PeerKeyVerifier {
	fn verify_server_cert(
		&self,
		end_entity: &CertificateDer<'_>,
		_intermediates: &[CertificateDer<'_>],
		_server_name: &ServerName<'_>,
		_ocsp_response: &[u8],
		_now: UnixTime,
	) -> Result<ServerCertVerified, rustls::Error> {
		let presented = PublicKeyPin::of_certificate(end_entity)
			.map_err(|err| certificate_error(err.to_string()))?;
		if let Some(expected) = &self.expected
			&& presented != *expected
		{
			return Err(certificate_error(format!(
				"the peer presented the key `{presented}`, not the pinned `{expected}`"
			)));
		}
		*self.presented.lock().unwrap_or_else(|err| err.into_inner()) =
			Some(presented);
		Ok(ServerCertVerified::assertion())
	}

	fn verify_tls12_signature(
		&self,
		message: &[u8],
		cert: &CertificateDer<'_>,
		dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		rustls::crypto::verify_tls12_signature(
			message,
			cert,
			dss,
			&self.algorithms,
		)
	}

	fn verify_tls13_signature(
		&self,
		message: &[u8],
		cert: &CertificateDer<'_>,
		dss: &DigitallySignedStruct,
	) -> Result<HandshakeSignatureValid, rustls::Error> {
		rustls::crypto::verify_tls13_signature(
			message,
			cert,
			dss,
			&self.algorithms,
		)
	}

	fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
		self.algorithms.supported_schemes()
	}
}

/// A refused certificate, carrying why so the handshake's error says it.
fn certificate_error(message: String) -> rustls::Error {
	rustls::Error::InvalidCertificate(rustls::CertificateError::Other(
		rustls::OtherError(Arc::new(std::io::Error::other(message))),
	))
}

#[cfg(test)]
mod test {
	use super::*;

	/// Building a config names its provider, so several enabled as cargo
	/// features never panic choosing one.
	#[beet_core::test]
	fn builds_with_several_providers_enabled() {
		PeerTrust::PublicRoots.rustls_client_config().unwrap();
	}
}

/// Pinned requests against the mini server serving its generated dev cert,
/// which no public root vouches for.
#[cfg(all(test, feature = "secure", feature = "ureq"))]
mod pinned_test {
	use super::*;

	/// Serve `secure hello` over https on a fresh loopback port.
	async fn serve() -> u16 {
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
		port
	}

	#[beet_core::test]
	async fn trusts_the_pinned_key_alone() {
		let port = serve().await;
		let url = format!("https://127.0.0.1:{port}/");
		let pin = PublicKeyPin::probe("127.0.0.1", port).await.unwrap();

		// the probed key is trusted, whatever names the certificate states
		Request::get(&url)
			.with_trust(PeerTrust::PinnedKey(pin))
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("secure hello");

		// any other key is refused, naming both
		let other = PublicKeyPin::parse(
			"sha256//47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=",
		)
		.unwrap();
		Request::get(&url)
			.with_trust(PeerTrust::PinnedKey(other))
			.send()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("not the pinned");

		// and no public root vouches for the dev cert
		Request::get(&url).send().await.xpect_err();
	}

	/// An upload refused over tls before it is read, the connection closed on
	/// the rest, says why, as one over plain http does.
	#[beet_core::test]
	async fn reads_an_answer_sent_before_the_body() {
		use async_io::Async;
		use futures_lite::AsyncReadExt;
		use futures_lite::AsyncWriteExt;
		let listener =
			Async::<std::net::TcpListener>::bind(([127, 0, 0, 1], 0)).unwrap();
		let port = listener.get_ref().local_addr().unwrap().port();
		let tls = ServerTls::from_component(&Tls::default()).unwrap();
		std::thread::spawn(move || {
			async_ext::block_on(async move {
				while let Ok((stream, _)) = listener.accept().await {
					// else the kernel holds the answer until the handshake's
					// last write is acknowledged, and the close drops it
					stream.get_ref().set_nodelay(true).unwrap();
					// the probe leaves once it has read the certificate
					let Ok(mut stream) = tls.accept(stream).await else {
						continue;
					};
					if stream.read(&mut [0; 1024]).await.unwrap_or(0) == 0 {
						continue;
					}
					stream
						.write_all(
							b"HTTP/1.1 401 Unauthorized\r\n\
							Connection: close\r\n\
							Content-Length: 7\r\n\r\nrefused",
						)
						.await
						.unwrap();
					stream.flush().await.unwrap();
				}
			})
		});
		let pin = PublicKeyPin::probe("127.0.0.1", port).await.unwrap();
		let response = Request::post(format!("https://127.0.0.1:{port}/"))
			.with_trust(PeerTrust::PinnedKey(pin))
			.with_body(vec![7; 8 * 1024 * 1024])
			.send()
			.await
			.unwrap();
		response.status().xpect_eq(StatusCode::UNAUTHORIZED);
		response.text().await.unwrap().xpect_eq("refused");
	}
}
