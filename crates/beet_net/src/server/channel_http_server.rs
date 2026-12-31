//! In-memory HTTP server: transports [`Request`]/[`Response`] over an
//! [`async_channel`] instead of a socket, sharing all of [`HttpServer`]'s
//! boot/park/dispatch machinery.
use crate::prelude::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// A self-contained HTTP server that reads [`Request`]s from a channel and writes
/// [`Response`]s back, sharing all of [`HttpServer`]'s boot/park/dispatch
/// machinery without binding a socket.
///
/// Unlike the singular [`HttpServer::set_backend`] backend (the one bind-a-port
/// selection), this is a per-instance component, so multiple can coexist and each
/// owns its own channel ends. The motivating use is a mock HTTP server inside a
/// browser (a teaching sandbox) with no real listener; it is also the natural
/// deterministic test harness (no ports, no timing).
///
/// Boots exactly like [`HttpServer`]: it adds one facet to its entity's
/// [`RunningSet`](beet_action::prelude::RunningSet), and a call whose `--server`
/// selects `"channel"` starts the serve loop, which holds the entity's
/// [`Running<Response>`] keep-alive open and tears down on its removal.
///
/// Runtime-only: it holds [`async_channel`] ends, which are not [`Reflect`], so
/// (unlike [`HttpServer`]) it is not markup-spawnable. Construct it with
/// [`ChannelHttpServer::new`].
#[derive(Component)]
#[component(on_add = hook_ext::entity_hook(ChannelHttpServer::add_facet))]
#[require(ExchangeStats)]
pub struct ChannelHttpServer {
	/// Inbound requests to dispatch.
	requests: Receiver<Request>,
	/// Outbound responses, one per dispatched request.
	responses: Sender<Response>,
}

/// The user-held end of a [`ChannelHttpServer`]: the "arbitrary user-defined
/// mechanism" that drives the mock server. Send a [`Request`], receive the matching
/// [`Response`].
pub struct ChannelHttpClient {
	/// Requests sent to the server.
	requests: Sender<Request>,
	/// Responses received from the server, one per request.
	responses: Receiver<Response>,
}

impl ChannelHttpServer {
	/// This server's [`RunningSet`](beet_action::prelude::RunningSet) facet,
	/// mirroring [`HttpServer`]: serve the channel when `--server` selects
	/// `"channel"`, until the shutdown signal ends the loop.
	///
	/// There are no bind knobs to read off the start request: whoever constructed
	/// the pair holds the channel ends.
	fn add_facet(entity: &mut EntityCommands) {
		PageServers::declare(entity, "channel");
		RunningSet::<Request, Response>::add(
			entity,
			"channel",
			|request: &Request| BootParams::selects(request, "channel", true),
			|entity, _request, shutdown| {
				Box::pin(serve_channel_http(entity, shutdown))
			},
		);
	}

	/// Creates a paired server and client over fresh channels.
	pub fn new() -> (ChannelHttpServer, ChannelHttpClient) {
		let (req_tx, req_rx) = async_channel::unbounded::<Request>();
		let (res_tx, res_rx) = async_channel::unbounded::<Response>();
		(
			ChannelHttpServer {
				requests: req_rx,
				responses: res_tx,
			},
			ChannelHttpClient {
				requests: req_tx,
				responses: res_rx,
			},
		)
	}
}

impl ChannelHttpClient {
	/// Send a request to the server, to be paired with a later [`Self::recv`] /
	/// [`Self::try_recv`], stamped with its [`Arrival`] as it joins the
	/// server's queue.
	pub async fn send(&self, request: impl Into<Request>) -> Result<()> {
		self.requests
			.send(Arrival::now().stamp(request.into()))
			.await
			.map_err(|_| bevyhow!("channel http server closed"))
	}

	/// Await the next response from the server.
	pub async fn recv(&self) -> Result<Response> {
		self.responses
			.recv()
			.await
			.map_err(|_| bevyhow!("channel http server closed"))
	}

	/// Take a ready response without awaiting, if one has landed.
	pub fn try_recv(&self) -> Option<Response> {
		self.responses.try_recv().ok()
	}

	/// Send a request and await its response: [`Self::send`] then [`Self::recv`],
	/// for when the server is driven elsewhere (eg a background thread or a test
	/// drive loop).
	pub async fn request(
		&self,
		request: impl Into<Request>,
	) -> Result<Response> {
		self.send(request).await?;
		self.recv().await
	}
}

/// The serve loop: drain requests off the channel, dispatch each through the host's
/// `Action<Request, Response>` slot via `entity.exchange`, and write the response
/// back. Holds the run open like [`HttpServer`] (never resolves the parked call);
/// ends when the shutdown signal resolves or the request channel closes.
async fn serve_channel_http(
	entity: AsyncEntity,
	shutdown: OnceValueRx<()>,
) -> Result {
	if !entity.is_alive().await {
		return Ok(());
	}
	// clone the channel ends out of the component; both are cheap handles.
	let (requests, responses) = entity
		.get::<ChannelHttpServer, _>(|server| {
			(server.requests.clone(), server.responses.clone())
		})
		.await?;

	let serve = {
		let entity = entity.clone();
		async move {
			while let Ok(request) = requests.recv().await {
				let response = entity.exchange_child(request).await;
				responses.send(response).await.ok();
			}
			Result::Ok(())
		}
	};
	// race the serve loop against teardown, mirroring `HttpServer::start_mini`.
	beet_core::exports::futures_lite::future::or(serve, async move {
		shutdown.wait().await;
		Result::Ok(())
	})
	.await
}

#[cfg(test)]
mod test {
	use super::*;

	/// Serve a real request/response over the channel transport: spawn a
	/// `ChannelHttpServer` owning the root with its dispatch host (a mirror handler)
	/// as its child, start it, then drive `app` until the client's request
	/// round-trips. Drives to the bounded response condition (via
	/// [`AsyncRunner::poll_and_update`]) rather than settling a parked server, so
	/// it runs on native and wasm alike.
	#[beet_core::test]
	async fn serves_over_channel() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let (server, client) = ChannelHttpServer::new();
		// the server owns the run, its dispatch host is the child: colocating the
		// handler on the server would clobber its parking action
		let entity = app
			.world_mut()
			.spawn((server, children![exchange_ext::handler(|cx| {
				Response::ok().with_body(cx.take().body)
			})]))
			.id();
		// boot through the entity's `RunningSet` (fire-and-forget: it parks)
		app.world_mut().entity_mut(entity).run_async_local(
			|server| async move {
				server.call::<Request, Response>(Request::get("/")).await?;
				Ok(())
			},
		);
		// drive `app` until the posted request round-trips to a response
		let response = AsyncRunner::poll_and_update(
			app.world().resource::<AsyncSpawner>().clone(),
			|| {
				app.update();
			},
			client.request(Request::post("/echo").with_body("hello")),
		)
		.await
		.unwrap();
		response.text().await.unwrap().xpect_eq("hello");
	}
}
