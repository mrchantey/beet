use crate::ssh::*;
use beet_core::prelude::*;
use bytes::Bytes;
use russh::client::KeyboardInteractiveAuthResponse;
use russh::keys::PrivateKeyWithHashAlg;
use std::sync::Arc;
use std::time::Duration;

/// Connects to an SSH server, sets up the entity data flow, and triggers
/// [`SshRecv`]`(`[`SshEvent::Connect`]`)` when ready.
pub(crate) async fn connect_and_setup_entity(
	entity: AsyncEntity,
	addr: String,
	user: Option<String>,
	password: Option<String>,
	key: Option<SshHostKey>,
) -> Result {
	let (to_server_tx, to_server_rx) = async_channel::unbounded::<SshEvent>();
	let (from_server_tx, from_server_rx) =
		async_channel::unbounded::<SshEvent>();

	// Phase 1: connect and authenticate on the shared tokio runtime.
	async_ext::on_tokio(async move {
		let (session, channel) =
			connect_inner(&addr, user.as_deref(), password.as_deref(), key)
				.await?;
		// Phase 2: fire-and-forget the data loop on tokio so we can return.
		tokio::spawn(run_data_loop(
			session,
			channel,
			to_server_rx,
			from_server_tx,
		));
		Ok(())
	})
	.await?;

	// Phase 3: wire up the bevy entity with inline data flow.
	let to_server_obs = to_server_tx.clone();
	entity
		.with(move |mut entity| {
			entity
				.observe_any(
					move |ev: On<SshSend>, commands: AsyncCommands| -> Result {
						let to_server = to_server_obs.clone();
						let data = ev.event().clone();
						commands.run_local(async move |_| {
							to_server
								.send(data.take())
								.await
								.unwrap_or_else(|err| error!("{:?}", err));
						});
						Ok(())
					},
				)
				.run_async_local(async move |entity| {
					while let Ok(event) = from_server_rx.recv().await {
						entity.trigger_target(SshRecv(event)).await.ok();
					}
					// channel closed — session ended without an explicit Close event
				})
				.trigger_target(SshRecv(SshEvent::Connect));
		})
		.await?;

	Ok(())
}

/// Low-level connect helper — just connects and authenticates, returns Ok/Err.
///
/// Used in tests to verify credential rejection without entity setup.
pub(crate) async fn test_connect(
	addr: impl AsRef<str>,
	user: Option<&str>,
	password: Option<&str>,
	key: Option<SshHostKey>,
) -> Result<()> {
	let addr = addr.as_ref().to_owned();
	let user = user.map(str::to_owned);
	let password = password.map(str::to_owned);
	async_ext::on_tokio(async move {
		connect_inner(&addr, user.as_deref(), password.as_deref(), key)
			.await
			.map(|_| ())
	})
	.await
}

/// How long a server has to let a client in.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Connects and authenticates, returning the session and an open channel, or
/// an error where the server has not answered within [`CONNECT_TIMEOUT`].
async fn connect_inner(
	addr: &str,
	user: Option<&str>,
	password: Option<&str>,
	key: Option<SshHostKey>,
) -> Result<(
	russh::client::Handle<BeetClientHandler>,
	russh::Channel<russh::client::Msg>,
)> {
	tokio::time::timeout(
		CONNECT_TIMEOUT,
		open_session(addr, user, password, key),
	)
	.await
	.map_err(|_| {
		bevyhow!("SSH connect failed: {addr} did not answer in time")
	})?
}

/// Connects and authenticates, waiting on the server for as long as it takes.
async fn open_session(
	addr: &str,
	user: Option<&str>,
	password: Option<&str>,
	key: Option<SshHostKey>,
) -> Result<(
	russh::client::Handle<BeetClientHandler>,
	russh::Channel<russh::client::Msg>,
)> {
	// how long a session may sit unread is the server's to say
	// ([`SshServer::idle_timeout`]), and an ssh keepalive would count as its
	// user being there
	let config = Arc::new(russh::client::Config {
		inactivity_timeout: None,
		..Default::default()
	});

	let mut session = russh::client::connect_stream(
		config,
		connect_tcp(addr).await?,
		BeetClientHandler,
	)
	.await
	.map_err(|e| bevyhow!("SSH connect failed: {}", e))?;

	// Offer the key as `ssh` does, once refused with nothing, then attempt
	// password auth if credentials supplied, otherwise try anonymous.
	if let Some(key) = key {
		let user = user.unwrap_or("");
		let key =
			PrivateKeyWithHashAlg::new(Arc::new(key.private_key()?), None);
		if !session.authenticate_none(user).await?.success()
			&& !session.authenticate_publickey(user, key).await?.success()
		{
			bevybail!("SSH key rejected for user '{user}'");
		}
	} else if let (Some(u), Some(p)) = (user, password) {
		let result = session
			.authenticate_password(u, p)
			.await
			.map_err(|e| bevyhow!("SSH auth error: {}", e))?;
		if !result.success() {
			bevybail!("SSH authentication rejected for user '{}'", u);
		}
	} else {
		// Try anonymous / no-auth (server must accept with no credentials).
		let result = session
			.authenticate_none(user.unwrap_or(""))
			.await
			.map_err(|e| bevyhow!("SSH auth error: {}", e))?;
		// a server that asks for a key lets one with none in by this, asking
		// nothing
		if !result.success()
			&& !matches!(
				session
					.authenticate_keyboard_interactive_start(
						user.unwrap_or(""),
						None,
					)
					.await
					.map_err(|e| bevyhow!("SSH auth error: {}", e))?,
				KeyboardInteractiveAuthResponse::Success
			) {
			bevybail!("SSH anonymous authentication rejected");
		}
	}

	let channel = session
		.channel_open_session()
		.await
		.map_err(|e| bevyhow!("Failed to open SSH channel: {}", e))?;

	Ok((session, channel))
}

/// Connects to `addr`, its tcp keepalive finding within minutes a server that
/// has gone without a word, which the server's idle timeout never sees.
async fn connect_tcp(addr: &str) -> Result<tokio::net::TcpStream> {
	let stream = tokio::net::TcpStream::connect(addr)
		.await
		.map_err(|err| bevyhow!("SSH connect failed: {err}"))?;
	socket2::SockRef::from(&stream).set_tcp_keepalive(
		&socket2::TcpKeepalive::new()
			.with_time(Duration::from_secs(30))
			.with_interval(Duration::from_secs(10)),
	)?;
	stream.xok()
}

/// Bidirectional data loop — runs until disconnect.
async fn run_data_loop(
	session: russh::client::Handle<BeetClientHandler>,
	mut channel: russh::Channel<russh::client::Msg>,
	to_server_rx: async_channel::Receiver<SshEvent>,
	from_server_tx: async_channel::Sender<SshEvent>,
) {
	loop {
		tokio::select! {
			// bevy → SSH server
			result = to_server_rx.recv() => {
				match result {
					Ok(SshEvent::Data(bytes)) => {
						channel.data(bytes.as_ref()).await.ok();
					}
					Ok(SshEvent::RequestPty(pty)) => {
						channel.request_pty(
							true,
							&pty.terminal,
							pty.window.cells.x,
							pty.window.cells.y,
							pty.window.pixels.x,
							pty.window.pixels.y,
							&[],
						).await.ok();
					}
					Ok(SshEvent::Resize(size)) => {
						channel.window_change(
							size.cells.x,
							size.cells.y,
							size.pixels.x,
							size.pixels.y,
						).await.ok();
					}
					Ok(SshEvent::RequestShell) => {
						channel.request_shell(true).await.ok();
					}
					Ok(SshEvent::RequestExec(command)) => {
						channel.exec(true, command.as_bytes()).await.ok();
					}
					Ok(SshEvent::Close(_)) | Err(_) => break,
					_ => {}
				}
			},
			// SSH server → bevy
			msg = channel.wait() => {
				use russh::ChannelMsg;
				match msg {
					Some(ChannelMsg::Data { data }) => {
						from_server_tx
							.send(SshEvent::Data(Bytes::copy_from_slice(&data)))
							.await
							.ok();
					}
					Some(ChannelMsg::ExtendedData { data, ext })
						if ext == SshEvent::STDERR_EXTENDED_DATA =>
					{
						from_server_tx
							.send(SshEvent::Stderr(Bytes::copy_from_slice(&data)))
							.await
							.ok();
					}
					Some(ChannelMsg::ExitStatus { exit_status }) => {
						from_server_tx
							.send(SshEvent::Close(Some(SshCloseFrame {
								code: exit_status,
								reason: default(),
							})))
							.await
							.ok();
						break;
					}
					Some(ChannelMsg::Eof)
					| Some(ChannelMsg::Close)
					| None => {
						from_server_tx
							.send(SshEvent::Close(None))
							.await
							.ok();
						break;
					}
					_ => {}
				}
			},
		}
	}

	session
		.disconnect(russh::Disconnect::ByApplication, "", "English")
		.await
		.ok();
}

/// Minimal client handler — accepts all server keys (demo only).
pub(crate) struct BeetClientHandler;

impl russh::client::Handler for BeetClientHandler {
	type Error = russh::Error;

	async fn check_server_key(
		&mut self,
		_server_public_key: &russh::keys::ssh_key::PublicKey,
	) -> std::result::Result<bool, Self::Error> {
		Ok(true)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A connection asks after its server while nothing is said.
	#[beet_core::test]
	async fn notices_a_server_gone() {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let addr = listener.local_addr().unwrap().to_string();
		async_ext::on_tokio(async move {
			let stream = connect_tcp(&addr).await?;
			socket2::SockRef::from(&stream).keepalive()?.xok()
		})
		.await
		.unwrap()
		.xpect_true();
	}
}
