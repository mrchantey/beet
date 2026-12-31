//! The one-shot CLI server: routes the boot request and resolves the parked call.
//!
//! ## Accept Header
//!
//! Use `--accept` to specify preferred response media types:
//! ```sh
//! cargo run --example router -- --accept=text/html
//! cargo run --example router -- --accept=text/html,text/plain
//! ```
//! When omitted the server's own [`accept`](CliServer::accept) applies, and
//! when that is empty the preference is `text/ansi-term, text/plain,
//! text/markdown, application/json` for a terminal, less the ansi where
//! `NO_COLOR` is set, and `text/markdown,
//! text/plain, application/json` when stdout is not one, ie piped to an agent
//! or a file, so a one-shot pipes clean.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// The entrypoint server: adds a one-shot facet to its entity's [`RunningSet`]
/// that routes the start request through the host's dispatch (see
/// [`exchange`](AsyncExchangeExt::exchange)) and resolves the parked call with
/// the response.
///
/// This is how every beet binary boots by default: it owns the entry root with
/// the dispatch host as its child, and the load path (no `--server`, or
/// `--server=cli`) reaches it. A command line naming a route, ie `beet list`,
/// starts it alone, whatever servers sit beside it ([`RouteCommand`]).
///
/// ```bsx
/// <CliServer always=true {CallOnReady}>
///     <Router>..</Router>
/// </CliServer>
/// ```
///
/// It dispatches once its scene settles ([`Self::SETTLE_DEADLINE`]), so a
/// reader's first answer is in what it renders.
///
/// Being a one-shot it resolves the call rather than holding it, so the process
/// exits once [`CallOnReady::call`] has streamed its response. Resolving removes
/// the entity's `Running<Response>`, which signals any co-resident facet: a bare
/// start of an entity carrying both a `CliServer` and an [`HttpServer`]
/// dispatches once and exits.
///
/// It answers `--help` for every route beneath it unless its [`help`](Self::help)
/// is cleared, a router's `HelpHandler` or not.
///
/// Its request is this process's argv, strict by requirement
/// ([`RejectUnknownParams`]): a param nothing on the dispatched route's path
/// declares is refused, since a misspelt flag silently skipped is a different
/// command run. It declares its own `--accept` and the `--server` selection
/// ([`BootParams`]) from [`ServerPlugin`]; the launch only knobs (`--entry`,
/// `--stage`, ..) never reach it, stripped from the process request
/// ([`BootstrapConfig::strip`]).
#[derive(Component, Reflect)]
#[reflect(Component, Default)]
#[require(RejectUnknownParams)]
#[component(on_add = hook_ext::component_hook(CliServer::add_facet))]
pub struct CliServer {
	/// Dispatch on every boot, ignoring `--server`.
	///
	/// A site's default `CliServer` only acts when `--server` selects `cli`, so
	/// `--server=http` serves http rather than streaming once to stdout. A
	/// command-dispatcher root sets this, because `--server` names the transports
	/// of whichever route it dispatches INTO, never its own: `beet --entry=site
	/// serve --server=http` has to reach the `serve` route before the `http`
	/// selection means anything, so the dispatch itself cannot be subject to it.
	pub always: bool,
	/// The `Accept` a request carries when `--accept` is unset, in the
	/// spelling it takes, ie `accept="text/ansi-term"` keeps color through a
	/// pipe. Empty for ANSI to a terminal and markdown when stdout is none.
	pub accept: Vec<MediaType>,
	/// Whether a bare `beet` (no `--server`) dispatches through this server.
	/// `true` by default; clear it beside a long-lived server, ie
	/// `{(HttpServer, CliServer{default_boot:false})}`, so a bare run serves
	/// and `--server=cli` renders once.
	pub default_boot: bool,
	/// Whether `--help` lists the entry's routes, and `<route> --help` what one
	/// takes, whatever its router declares. `true` by default; clear it for an
	/// entry that would rather not say, which then refuses `--help` as it does
	/// any param nothing declares.
	pub help: bool,
}

impl Default for CliServer {
	fn default() -> Self {
		Self {
			help: true,
			always: false,
			accept: Vec::new(),
			default_boot: true,
		}
	}
}

impl CliServer {
	/// How long a dispatch waits for its scene to settle, every
	/// [`TemplatePending`] drained and [`Loading`] reader landed, before it
	/// fails rather than answering with a scene still arriving.
	pub const SETTLE_DEADLINE: Duration = Duration::from_secs(30);

	/// This server's [`RunningSet`] facet: dispatch the start request, resolve the
	/// parked call with the response, and complete. There is no listener to close,
	/// so it holds nothing open across the shutdown signal.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		// an `always` dispatcher (the workspace command entry) acts on every
		// start; otherwise `--server` decides, defaulting to acting.
		let always = self.always;
		let default_boot = self.default_boot;
		let accept = self.accept.clone();
		move |entity: &mut EntityCommands| {
			OperatorServers::declare(entity, "cli");
			RunningSet::<Request, Response>::add(
				entity,
				"cli",
				move |request: &Request| {
					always
						|| BootParams::selects(
							request,
							RouteCommand::SERVER,
							default_boot,
						)
				},
				move |entity, request, _shutdown| {
					// the future owns its dispatch, so nothing borrows the input
					// past this call. `--body` puts a real body on an argv-shaped
					// request, so the copy has to carry it; a stream cannot be
					// replayed and there is none on this path.
					let dispatch = Request::from_parts(
						request.request_parts().clone(),
						request.body.try_clone().unwrap_or_default(),
					);
					Box::pin(route_and_end(entity, dispatch, accept.clone()))
				},
			);
		}
	}

	/// Answer a command line asking `server` for its help, as a [`CliServer`]
	/// would whichever servers it holds: once, strictly, starting none of them.
	pub(crate) async fn answer_help(
		server: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		// an entry of other servers alone is asked as one with a `CliServer`,
		// which says whether it lists anything and is strict where it does not
		if !server.contains::<Self>().await {
			server.insert(Self::default()).await?;
		}
		let accept = server
			.get(|cli: &CliServer| cli.accept.clone())
			.await
			.unwrap_or_default();
		Self::answer(server, request, accept).await
	}

	/// Route the request through the host's dispatch once its scene settles,
	/// negotiating `--accept`, else `accept`, else what stdout is.
	async fn answer(
		server: &AsyncEntity,
		request: Request,
		accept: Vec<MediaType>,
	) -> Result<Response> {
		// `--accept` may repeat, each value a comma separated list, so gather
		// every value's media types.
		let requested = request
			.parse_params::<CliParams>()?
			.accept
			.iter()
			.flat_map(|value| MediaType::from_accepts(value))
			.collect::<Vec<_>>();
		let accept = [requested, accept]
			.into_iter()
			.find(|accept| !accept.is_empty())
			.unwrap_or_else(default_accept);
		// a one-shot answers with what its scene settles to, ie a reader's first
		// answer landed, rather than what it shows the instant it loads; one
		// never settling fails the run, naming what it waited on
		#[cfg(feature = "std")]
		if let Err(err) = TemplatePending::settle_before(
			server.world(),
			Self::SETTLE_DEADLINE,
		)
		.await
		{
			return Response::from(err).xok();
		}
		// a server holds no dispatch of its own: hop down to the router child.
		server
			.exchange_child(Operator::stamp(
				request.with_header::<header::Accept>(accept),
			))
			.await
			.xok()
	}
}

/// The params a [`CliServer`] reads off its request.
#[derive(Reflect)]
pub(crate) struct CliParams {
	/// The media types to answer in, highest priority first, eg
	/// `--accept=text/html,text/plain`. Defaults to ANSI for a terminal and
	/// markdown when stdout is not one.
	accept: Vec<String>,
}

/// The negotiation when neither `--accept` nor the server's `accept` is set:
/// ANSI for a terminal, plain text for one that takes no color
/// ([`env_ext::allows_color`]), markdown first when stdout is not one.
fn default_accept() -> Vec<MediaType> {
	match (terminal_ext::is_stdout_terminal(), env_ext::allows_color()) {
		(true, true) => vec![
			MediaType::AnsiTerm,
			MediaType::Text,
			MediaType::Markdown,
			MediaType::Json,
		],
		(true, false) => {
			vec![MediaType::Text, MediaType::Markdown, MediaType::Json]
		}
		(false, _) => {
			vec![MediaType::Markdown, MediaType::Text, MediaType::Json]
		}
	}
}

/// Route the request through the host's dispatch, then resolve the parked call
/// with the response so [`CallOnReady::call`] streams it and exits.
///
/// Awaited inline by the facet rather than detached: the driver polls every
/// selected facet concurrently, so a dispatched route that parks (a `serve`
/// command) holds nothing else up.
async fn route_and_end(
	server: AsyncEntity,
	request: Request,
	accept: Vec<MediaType>,
) -> Result {
	let response = CliServer::answer(&server, request, accept).await?;
	server.queue(EndRun(response)).await?
}

#[cfg(test)]
mod tests {
	use super::*;

	#[beet_core::test]
	fn into_request_simple_path() {
		Request::from_cli_str("foo bar")
			.path_string()
			.xpect_eq("/foo/bar");
	}

	#[beet_core::test]
	fn into_request_with_query() {
		let req = Request::from_cli_str("api users --id=123");
		req.path_string().xpect_eq("/api/users");
		req.get_param("id").xpect_some();
	}

	#[beet_core::test]
	fn into_request_empty() {
		Request::from_cli_str("").path_string().xpect_eq("/");
	}

	/// The facet receives `&Request` and has to hand a copy onward, which used to
	/// drop the body: `--body` reached the request and then vanished one hop
	/// later, so every argv-driven write route saw `null`.
	#[beet_core::test]
	fn a_cli_body_survives_the_dispatch_copy() {
		let request = Request::from_cli_str("sign --body=hello");
		let dispatch = Request::from_parts(
			request.request_parts().clone(),
			request.body.try_clone().unwrap_or_default(),
		);
		match dispatch.body {
			Body::Bytes(bytes) => {
				bytes.to_vec().xpect_eq(b"hello".to_vec());
			}
			Body::Stream(_) => panic!("an argv body is never a stream"),
		}
	}

	/// A `CliServer` cleared of `default_boot` dispatches only when
	/// `--server=cli` names it, so it sits beside a long-lived server a bare
	/// run boots.
	#[beet_core::test]
	async fn default_boot_waits_to_be_named() {
		for (args, dispatched) in [("", 0), ("--server=cli", 1)] {
			let log = Store::<Vec<&'static str>>::default();
			let mut app = App::new();
			app.add_plugins((MinimalPlugins, ServerPlugin));
			let entity = app
				.world_mut()
				.spawn((
					CliServer {
						default_boot: false,
						..default()
					},
					children![exchange_ext::handler(move |_| {
						log.push("dispatched");
						Response::ok()
					})],
				))
				.id();
			app.world_mut().flush();
			app.world_mut()
				.entity_mut(entity)
				.call_with(
					Request::from_cli_str(args),
					OutHandler::<Response>::new(|_, _| Ok(())),
				)
				.unwrap();
			for _ in 0..16 {
				app.update();
				AsyncRunner::tick(app.world()).await;
			}
			log.len().xpect_eq(dispatched);
		}
	}

	/// A one-shot waits for its scene to settle, so a reader still loading
	/// holds the dispatch until its answer lands.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn dispatches_once_settled() {
		let log = Store::<Vec<&'static str>>::default();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let reader = app.world_mut().spawn(Loading::InFlight).id();
		let entity = app
			.world_mut()
			.spawn((CliServer::default(), children![exchange_ext::handler(
				move |_| {
					log.push("dispatched");
					Response::ok()
				}
			)]))
			.id();
		app.world_mut().flush();
		app.world_mut()
			.entity_mut(entity)
			.call_with(
				Request::from_cli_str(""),
				OutHandler::<Response>::new(|_, _| Ok(())),
			)
			.unwrap();
		let pump = async |app: &mut App| {
			for _ in 0..16 {
				app.update();
				AsyncRunner::tick(app.world()).await;
				time_ext::sleep_millis(2).await;
			}
		};
		pump(&mut app).await;
		log.len().xpect_eq(0);
		app.world_mut().entity_mut(reader).remove::<Loading>();
		pump(&mut app).await;
		log.len().xpect_eq(1);
	}
}
