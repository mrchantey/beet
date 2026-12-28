//! [`AcpServer`], a facet serving its entity's held thread as an ACP agent.
use crate::prelude::*;
use agent_client_protocol_schema::v1::ClientCapabilities;
use beet_action::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;

/// Where an [`AcpServer`] reads its lines and writes its own: a factory
/// called once per start, answering the lines read and the sink each written
/// line goes to.
///
/// A closure so a test, or a host owning the process's stdio, drives the
/// server without a terminal, as [`ReplLineSource`] does for a repl.
pub type AcpTransport = Arc<
	dyn Fn() -> (
			async_channel::Receiver<String>,
			async_channel::Sender<String>,
		) + Send
		+ Sync,
>;

/// An agent speaking the Agent Client Protocol, the thread its
/// [`HoldThread`] holds answering an editor over stdio. A facet of its
/// entity's [`RunningSet`], selected by `--server=acp`, which an editor runs
/// as a custom agent's command.
///
/// ```bsx
/// <AcpServer {(MountThreadStore{path:"acp"}, HoldThread{source:Document("templates/AcpAgent.bsx")})}/>
/// ```
///
/// Each session is a window attending the held thread, so a session is a
/// thread and its id the thread's: a prompt is posted by the thread's first
/// User actor, and whatever the thread then holds, an agent's text, its
/// reasoning, its tool calls and the choices it puts, is sent to the client
/// as it is written. The [`acp`](crate::acp) module docs map each method and
/// update.
///
/// Declared on an entity with no [`HoldThread`] it serves nothing, each
/// session refused naming the entity.
#[derive(Component, Reflect)]
#[reflect(Default, Component)]
#[component(on_add = hook_ext::component_hook(AcpServer::add_facet))]
pub struct AcpServer {
	/// Whether a bare `beet` (no `--server`) boots this server, `true` by
	/// default, so an entry serving only ACP needs no flag.
	pub default_boot: bool,
	/// This server's own transport, replacing stdio. `None` (the default)
	/// reads stdin and writes stdout.
	///
	/// Not markup-declarable (it holds a closure), so it is set by whoever
	/// spawns the entity, ie a test driving the server.
	#[reflect(ignore)]
	pub transport: Option<AcpTransport>,
}

impl Default for AcpServer {
	fn default() -> Self {
		Self {
			default_boot: true,
			transport: None,
		}
	}
}

/// The client an [`AcpServer`] answers, as it introduced itself in
/// `initialize`, on the server's entity.
#[derive(Debug, Clone, Component)]
pub struct AcpClient {
	/// What the client can do, ie draw an elicitation form.
	pub capabilities: ClientCapabilities,
}

impl AcpServer {
	/// Read lines from and write lines to `transport` rather than stdio.
	pub fn with_transport<Func>(mut self, transport: Func) -> Self
	where
		Func: 'static
			+ Send
			+ Sync
			+ Fn() -> (
				async_channel::Receiver<String>,
				async_channel::Sender<String>,
			),
	{
		self.transport = Some(Arc::new(transport));
		self
	}

	/// This server's [`RunningSet`] facet: serve the connection until the
	/// client closes it or the shutdown signal resolves.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let default_boot = self.default_boot;
		let transport = self.transport.clone();
		move |entity: &mut EntityCommands| {
			RunningSet::<Request, Response>::add(
				entity,
				"acp",
				move |request: &Request| {
					ServerFilter::selects(request.params(), "acp", default_boot)
				},
				move |entity, _request, shutdown| {
					let transport = transport.clone();
					Box::pin(async move {
						let (lines, outgoing) = match &transport {
							Some(transport) => transport(),
							None => stdio()?,
						};
						futures_lite::future::or(
							Self::serve(entity, lines, outgoing),
							async move {
								shutdown.wait().await;
								Result::Ok(())
							},
						)
						.await
					})
				},
			);
		}
	}

	/// Serve the connection: answer each request in a task of its own, so a
	/// prompt in flight never holds up its cancel, and end the run once the
	/// client has gone.
	async fn serve(
		entity: AsyncEntity,
		lines: async_channel::Receiver<String>,
		outgoing: async_channel::Sender<String>,
	) -> Result {
		let connection = AcpConnection::new(outgoing);
		entity.insert(connection.clone()).await?;
		while let Some(AcpCall { id, method, params }) =
			connection.next(&lines).await
		{
			let Some(id) = id else {
				if let Err(err) = Self::notified(&entity, &method, params).await
				{
					warn!("the ACP notification `{method}` failed: {err}");
				}
				continue;
			};
			let connection = connection.clone();
			entity
				.run_async_local(async move |entity| {
					let answer = Self::answer(&entity, &method, params).await;
					connection.respond(id, answer)
				})
				.await?;
		}
		entity.queue(EndRun(Response::ok())).await?
	}
}

/// Read stdin and write stdout on threads of their own, so the executor is
/// never blocked: each line written is flushed at once, as a client reads a
/// message per line.
#[cfg(not(target_arch = "wasm32"))]
fn stdio() -> Result<(
	async_channel::Receiver<String>,
	async_channel::Sender<String>,
)> {
	use std::io::Write;
	let (out_tx, out_rx) = async_channel::unbounded::<String>();
	std::thread::spawn(move || {
		while let Ok(line) = out_rx.recv_blocking() {
			// locked a line at a time, never while waiting, so the run's own
			// answer reaches stdout once the client has gone
			let mut stdout = std::io::stdout().lock();
			if writeln!(stdout, "{line}")
				.and_then(|_| stdout.flush())
				.is_err()
			{
				break;
			}
		}
	});
	(process_ext::stdin_lines(), out_tx).xok()
}

/// A wasm runtime has no stdio, so an [`AcpServer`] there is given its
/// transport.
#[cfg(target_arch = "wasm32")]
fn stdio() -> Result<(
	async_channel::Receiver<String>,
	async_channel::Sender<String>,
)> {
	bevybail!(
		"an `AcpServer` on wasm has no stdio to serve, so it is given a transport"
	)
}
