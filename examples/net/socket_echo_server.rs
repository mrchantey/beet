//! A LAN-reachable WebSocket echo server, for testing a remote client (eg an esp
//! device) against beet's `Socket` API. Binds `0.0.0.0` on the `BEET_SOCKET_SERVER`
//! port (default [`DEFAULT_SOCKET_PORT`]) and echoes every text/binary message
//! back, logging the traffic so the device's round-trip is visible on the host.
//!
//! This is the server behind the `beet socket-server` verb (see
//! `beet_micro/crates/beet_esp/main.bsx`); unlike `socket_server.rs` (a loopback demo with a fixed
//! reply), it binds all interfaces and echoes generically.
//!
//! Run with: `cargo run --example socket_echo_server --features tungstenite,action`,
//! adding `secure` to also serve `wss://` with the dev cert, the key a `secure`
//! esp build pins.

use beet::prelude::sockets::*;
use beet::prelude::*;

fn main() -> Result {
	let port = socket_server_port();
	info!("beet socket-server: binding 0.0.0.0:{port} (echo)");
	App::new()
		.add_plugins((
			MinimalPlugins,
			LogPlugin::default(),
			SocketServerPlugin::default(),
		))
		.add_systems(Startup, move |mut commands: Commands| {
			let mut server = commands.spawn((
				SocketServer::new(port).bind_all(),
				OnSpawn::observe(common_handlers::echo_message),
				OnSpawn::observe(common_handlers::echo_close),
				OnSpawn::observe(common_handlers::log_send),
				OnSpawn::observe(common_handlers::log_recv),
				CallOnReady::on_spawn(),
			));
			// wss beside ws on the same port, serving the dev cert
			#[cfg(feature = "secure")]
			server.insert(Tls::default());
			#[cfg(not(feature = "secure"))]
			let _ = &mut server;
		})
		.run();

	Ok(())
}

/// The port from the `BEET_SOCKET_SERVER` (`host:port`) env var, else the
/// [`DEFAULT_SOCKET_PORT`].
fn socket_server_port() -> u16 {
	env_ext::var("BEET_SOCKET_SERVER")
		.ok()
		.and_then(|addr| {
			addr.rsplit_once(':')
				.and_then(|(_, port)| port.parse().ok())
		})
		.unwrap_or(DEFAULT_SOCKET_PORT)
}
