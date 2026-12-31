//! Turning a load into a run: the [`CallOnReady`] verb calls an entity's action
//! when its template's [`Ready`] sweep reaches it, streaming the response and
//! writing the matching [`AppExit`].
//!
//! The canonical load signature is `Request -> Response`: argv/env is the
//! request ([`Request::from_cli_args`]), stdout and the exit code are the
//! response, and a failure is reported once, on stderr. Two fallbacks let a
//! behavior scene load with no adapter, see [`CallOnReady::call`]. It is the
//! request-shaped adapter over `beet_action`'s [`RunOnReady`]: the same
//! [`LoadGate`] and behavior call, plus argv in and an exit out.
//!
//! The verb fires on every load, so a document says exactly what happens when
//! it is loaded, wherever it is loaded. A loader building a document to render
//! or inspect rather than run (`check`, `export-pdf`, the wasm Worker)
//! holds the subtree [`Inert`] by inserting it on its root. A
//! synthesized request (serve forwarding a route, `export-pdf`) never rides the
//! sweep; it goes through the explicit [`CallOnReady::call`].
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Load verb: on this entity's [`Ready`], call its action with the process
/// request and stream the one-shot response (see [`CallOnReady::call`]).
///
/// Sits directly on the action it drives, so an entry root, a behavior root or a
/// script element each declares its own:
///
/// ```bsx
/// <CliServer always=true {CallOnReady}>     // a dispatcher root, exiting on resolve
///     <Router>..</Router>                   // the dispatch host, a child
/// </CliServer>
/// <Sequence {CallOnReady}> .. </Sequence>   // a behavior, exiting on resolve
/// <CallOnReady {(CliServer, HttpServer)}>   // a multi-server host root
///     <Router>..</Router>
/// </CallOnReady>
/// ```
///
/// It fires on every load: a scene carrying the verb runs wherever it is
/// loaded, so the file alone says what loading it does. A render-only build
/// (`check`, `export-pdf`) holds its subtree [`Inert`]; a failed build
/// exits with an error and never runs.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::observe(on_ready_call))]
pub struct CallOnReady;

impl CallOnReady {
	/// Call this entity's action with the process request on spawn, as the load
	/// path would on [`Ready`].
	///
	/// The code counterpart of the markup load path, for a runtime that spawns
	/// its server directly instead of loading a document:
	///
	/// ```ignore
	/// world.spawn((
	///     HttpServer::default(),
	///     CallOnReady::on_spawn(),
	///     children![exchange_ext::handler(|req| req.mirror())],
	/// ));
	/// ```
	pub fn on_spawn() -> OnSpawn {
		OnSpawn::new_async_local(|entity| {
			Self::call(entity, Self::cli_request())
		})
	}

	/// The process request: argv/env as a [`Request`], less the launch only
	/// knobs the launch already consumed ([`BootstrapConfig::strip`]), so a
	/// strict server sees only what its routes and servers read.
	///
	/// The one sanctioned ambient read, made at a process boundary (an
	/// `on_spawn` boot, an armed load's [`Ready`]).
	fn cli_request() -> Request {
		let mut args = CliArgs::parse_env();
		BootstrapConfig::strip(&mut args.params);
		Request::from_cli_args(args)
	}

	/// Call the entity's action with `request` and, once the call resolves,
	/// stream the response and write the matching [`AppExit`].
	///
	/// Three shapes serve a load, tried in order, so a behavior scene needs no
	/// adapter component:
	///
	/// - `Request -> Response`, the canonical one (itself resolving the entity's
	///   canonical action then any [`ActionOverload`]): the status is the exit
	///   code
	/// - `() -> Outcome`, a behavior: zero once the call resolves, whatever the
	///   outcome, since an [`Outcome`] is a branch rather than an error; a scene
	///   whose outcome *is* its status says so with [`OutcomeOverload`]'s
	///   `error_on_fail`
	/// - `() -> ()`, a plain action, always zero
	///
	/// A command line asking a server for its help (`--help`) is answered by the
	/// server's dispatch and exits, no server having started: an entry says what
	/// it takes without binding a port, polling a feed or opening a browser.
	///
	/// One naming a route is answered by the entry's [`CliServer`] alone, where
	/// it has one ([`RouteCommand`]), so `beet list` runs beside the process
	/// already serving the entry.
	///
	/// A long-running action (a parked [`RunningSet`], an endless `Repeat`)
	/// never resolves, so the await parks here and the process stays up; a
	/// one-shot resolves, streams, and exits.
	///
	/// A failed call is the process's result too: it is reported once and
	/// exits nonzero rather than raising into the world's error handler, since
	/// there is no caller above a load to hear it (see [`Self::report_failure`]).
	///
	/// EVERY path below reaches an [`AppExit`], a panic included. A load's
	/// parked call IS the process: nothing above it resolves it, so an unwind
	/// that merely ended this task (which is what the async runtime does with
	/// one) would leave a one-shot alive forever with nobody left to answer.
	pub async fn call(entity: AsyncEntity, request: Request) -> Result {
		let command = request.path_string();
		match async_ext::catch_panic(Self::call_inner(
			&entity, &command, request,
		))
		.await
		{
			Ok(()) => Ok(()),
			// a run ended by whoever removed its `Running` (a driver stopping the
			// server it booted) is neither a result nor a fault: the exit is theirs
			Err(err) if ControlFlowError::is_interrupted(&err) => Ok(()),
			Err(err) => {
				let code = core::num::NonZeroU8::MIN;
				Self::report_failure(&command, code, ErrorReport::new(&err));
				entity.world().write_message(AppExit::Error(code)).await;
				Ok(())
			}
		}
	}

	/// The call itself: resolve the response, then stream it and exit.
	async fn call_inner(
		entity: &AsyncEntity,
		command: &str,
		request: Request,
	) -> Result {
		let response = Self::response(entity, request).await?;
		// reached only for a one-shot; a long-running action parks the await.
		Self::stream_and_exit(entity, command, response).await
	}

	/// Stream a one-shot's [`Response`] and write the matching [`AppExit`].
	///
	/// A success's body is the program's answer, streamed to stdout, as is
	/// an answer's whatever its status ([`Answer`], ie a
	/// diff's differences), which exits with the status's code. A failure is
	/// reported once, on stderr: the [`FailureReport`] an internal error
	/// carries, claimed so nothing else logs it (its body is the redacted text
	/// a remote client reads), else the body, which for a usage error or a
	/// refusal IS the report.
	async fn stream_and_exit(
		host: &AsyncEntity,
		command: &str,
		response: Response,
	) -> Result {
		let (parts, body) = response.into_parts();
		let exit = match parts.status_to_exit_code() {
			Ok(()) => {
				Self::stream_answer(body).await?;
				AppExit::Success
			}
			Err(code) if parts.is_answer() => {
				Self::stream_answer(body).await?;
				AppExit::Error(code)
			}
			Err(code) => {
				let report = match parts
					.report
					.as_ref()
					.and_then(FailureReport::claim)
				{
					Some(report) => report.to_string(),
					None => body.into_string().await?,
				};
				let report = match report.trim().is_empty() {
					true => parts.status().to_string(),
					false => report.trim_end().to_string(),
				};
				Self::report_failure(command, code, report);
				AppExit::Error(code)
			}
		};
		host.world().write_message(exit).await;
		Ok(())
	}

	/// Stream a one-shot's answer to stdout: a pipe gets its bytes and nothing
	/// else, a terminal the end of its last line too, so neither the prompt nor
	/// the next log line runs on from it.
	async fn stream_answer(body: Body) -> Result {
		let last = stream_body_to_stdout(body).await?;
		// a console ends each line it is given
		if cfg!(not(target_arch = "wasm32"))
			&& last.is_some_and(|last| last != b'\n')
			&& terminal_ext::is_stdout_terminal()
		{
			cross_log!("");
		}
		Ok(())
	}

	/// The one report of a failed command, on stderr: what failed, the exit
	/// code it ends with, and why.
	fn report_failure(
		command: &str,
		code: core::num::NonZeroU8,
		report: impl core::fmt::Display,
	) {
		#[cfg(feature = "std")]
		let report = PrettyTracing::told(report);
		error!("`{command}` failed with exit code {code}: {report}");
	}

	/// The load call itself, resolving whichever of the three shapes the entity
	/// serves: the request shape, else [`RunOnReady::call`]'s behavior shapes.
	async fn response(
		entity: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		let is_server =
			entity.contains::<RunningSet<Request, Response>>().await;
		if is_server && Self::asks_for_help(&request) {
			return CliServer::answer_help(entity, request).await;
		}
		// a command naming a route starts the command line's server alone,
		// where the entry has one
		let request = match entity.contains::<CliServer>().await {
			true => RouteCommand::stamp(request),
			false => request,
		};
		if entity
			.get(|meta: &ActionMeta| meta.matches::<Request, Response>())
			.await
			.unwrap_or(false)
		{
			let asked = ServerFilter::from_params(request.params())
				.or_else(|| BootstrapConfig::get().server.clone());
			match entity.call::<Request, Response>(request).await {
				Err(err) => Self::unmatched_servers(&err, asked)
					.map(Ok)
					.unwrap_or(Err(err)),
				response => response,
			}
		} else {
			RunOnReady::call(entity).await?;
			Response::ok().xok()
		}
	}

	/// The refusal of a start `asked` of servers the entity does not declare, ie
	/// a misspelt `--server`, naming those it does. `None` for any other `err`.
	fn unmatched_servers(
		err: &BevyError,
		asked: Option<ServerFilter>,
	) -> Option<Response> {
		let servers = ControlFlowError::none_started(err)?
			.iter()
			.map(|server| format!("`{server}`"))
			.collect::<Vec<_>>()
			.join(", ");
		Response::status_text(
			StatusCode::BAD_REQUEST,
			format!(
				"`--server={}` names none of the servers this entry declares: \
				 {servers}",
				asked?
			),
		)
		.xmap(Some)
	}

	/// Whether `request` is a command line asking what an entry takes. A browser
	/// tab's request is its page's address, so a `?help` there is a page to open.
	fn asks_for_help(request: &Request) -> bool {
		env_ext::is_command_line() && request.has_param("help")
	}
}

/// On the entity's [`Ready`], queue [`CallOnReady::call`] with the process
/// request if its [`LoadGate`] opens. A failed build exits with an error code,
/// the process's answer; an [`Inert`] subtree owes nothing, nor does a tree
/// built apart from the runtime ([`ScopeOf`]), ie an entry served as a page,
/// which is a request's and never the process's load.
fn on_ready_call(
	ev: On<Ready>,
	gate: LoadGateQuery,
	parents: Query<&ChildOf>,
	scopes: Query<(), With<ScopeOf>>,
	errors: Query<&TemplateError>,
	mut exit: MessageWriter<AppExit>,
	mut commands: Commands,
) {
	if parents
		.iter_ancestors_inclusive(ev.entity)
		.any(|entity| scopes.contains(entity))
	{
		return;
	}
	match gate.gate(ev.entity) {
		LoadGate::Run => {}
		LoadGate::Inert => return,
		LoadGate::Failed => {
			// the process ends here, so it says why here
			for entity in parents.iter_ancestors_inclusive(ev.entity) {
				if let Ok(failed) = errors.get(entity) {
					error!("the load of {entity} failed: {}", failed.error);
				}
			}
			exit.write(AppExit::error());
			return;
		}
	}
	let request = CallOnReady::cli_request();
	commands
		.entity(ev.entity)
		.queue_async_local(|entity| CallOnReady::call(entity, request));
}

/// Streams a [`Response`] body to stdout chunk-by-chunk, its bytes as they
/// are, so a binary body (a slide deck, a picture) pipes to a file intact.
/// Returns the last byte written, `None` for an empty body.
///
/// A stdout that will not take a chunk (`| head`, a closed terminal) is the
/// ordinary end of a piped program's output, not a fault: stop reading the
/// body and let the response's own status decide the exit code. A body that
/// fails to produce a chunk IS a fault and fails the load.
pub(crate) async fn stream_body_to_stdout(
	mut body: Body,
) -> Result<Option<u8>> {
	let mut last = None;
	while let Some(chunk) = body.next().await? {
		if beet_core::CrossLog::bytes(&chunk).is_err() {
			break;
		}
		last = chunk.last().copied().or(last);
	}
	last.xok()
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::exports::bytes::Bytes;

	/// Sweep a load over `entity`'s subtree, as a booting binary's build does.
	fn load(world: &mut World, entity: Entity) {
		world
			.entity_mut(entity)
			.trigger_target(|entity| Ready { entity });
	}

	/// A one-shot behavior action, recording into `ran` when it runs.
	fn recording_action(ran: Store<bool>) -> Action<(), Outcome> {
		Action::new_pure(move |_: ActionContext| -> Result<Outcome> {
			ran.set(true);
			Outcome::PASS.xok()
		})
	}

	/// End to end through the load path: `CallOnReady` calls the entity's parked
	/// action, whose `RunningSet` reaches `CliServer`; it routes the request
	/// through its dispatch child and resolves the parked call, and
	/// `CallOnReady::call` exits with the status's code.
	#[beet_core::test]
	#[cfg(feature = "http")]
	async fn one_shot_resolves_and_exits() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin)).add_systems(
			Startup,
			|mut commands: Commands| {
				let entity = commands
					.spawn((CliServer::default(), CallOnReady, children![
						exchange_ext::handler(|_| {
							Response::ok().with_body("hi")
						})
					]))
					.id();
				commands.queue(move |world: &mut World| load(world, entity));
			},
		);
		app.run_async().await.xpect_eq(AppExit::Success);
	}

	/// A command line naming a route starts the command line's server alone,
	/// so it runs beside a process already serving the entry, and one naming
	/// none, or the server it wants, starts what it did.
	///
	/// REGRESSION: `beet list` beside a running `beet` tried to listen on the
	/// port the first held, and failed.
	#[beet_core::test]
	#[cfg(feature = "http")]
	async fn a_route_command_starts_the_cli_alone() {
		for (args, expected) in [
			("list", vec!["listed"]),
			("list --server=http", vec!["served"]),
			("--server=cli", vec!["listed"]),
			("", vec!["listed", "served"]),
		] {
			let log = Store::<Vec<&'static str>>::default();
			let (served, listed) = (log.clone(), log.clone());
			let is_alone = args.contains("http");
			let mut app = App::new();
			app.add_plugins((MinimalPlugins, ServerPlugin));
			app.world_mut().spawn((
				CliServer::default(),
				HttpServer::default().with_backend(move |entity, _| {
					served.push("served");
					Box::pin(async move {
						// a real one listens on, so alone it is what ends
						if is_alone {
							entity
								.world()
								.write_message(AppExit::Success)
								.await;
						}
						Ok(())
					})
				}),
				OnSpawn::new_async_local(move |entity| {
					CallOnReady::call(entity, Request::from_cli_str(args))
				}),
				children![exchange_ext::handler(move |_| {
					listed.push("listed");
					Response::ok()
				})],
			));
			app.run_async().await.xpect_eq(AppExit::Success);
			let mut log = log.get();
			log.sort();
			log.xpect_eq(expected);
		}
	}

	/// An entry with no command line server is opened at the route by those it
	/// has.
	#[beet_core::test]
	#[cfg(feature = "http")]
	async fn a_route_command_without_a_cli_starts_the_rest() {
		let log = Store::<Vec<&'static str>>::default();
		let served = log.clone();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		app.world_mut().spawn((
			HttpServer::default().with_backend(move |entity, _| {
				served.push("served");
				Box::pin(async move {
					entity.world().write_message(AppExit::Success).await;
					Ok(())
				})
			}),
			OnSpawn::new_async_local(|entity| {
				CallOnReady::call(entity, Request::from_cli_str("list"))
			}),
		));
		app.run_async().await.xpect_eq(AppExit::Success);
		log.get().xpect_eq(vec!["served"]);
	}

	/// A server's own `accept` is the negotiation a request with no
	/// `--accept` carries, ie color kept through a pipe.
	#[beet_core::test]
	#[cfg(feature = "http")]
	async fn carries_the_servers_accept() {
		let seen = Store::<Vec<MediaType>>::default();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let entity = app
			.world_mut()
			.spawn((
				CliServer {
					accept: vec![MediaType::AnsiTerm],
					..default()
				},
				CallOnReady,
				children![exchange_ext::handler(move |cx| {
					seen.set(
						cx.input
							.parts()
							.headers
							.get_or_default::<header::Accept>()
							.unwrap_or_default(),
					);
					Response::ok()
				})],
			))
			.id();
		load(app.world_mut(), entity);
		app.run_async().await.xpect_eq(AppExit::Success);
		seen.get().xpect_eq(vec![MediaType::AnsiTerm]);
	}

	/// Runs `test` again as a child process whose CLI server answers
	/// `request` with `respond`, returning the child's output: the binary
	/// path, so stdout and the exit code are the process's own.
	#[cfg(all(unix, feature = "http"))]
	async fn child_output(
		test: &str,
		request: &'static str,
		respond: fn() -> Response,
	) -> std::process::Output {
		const CHILD: &str = "--call-on-ready-child";
		if env_ext::args().iter().any(|arg| arg == CHILD) {
			PrettyTracing {
				interactive: false,
				..default()
			}
			.init();
			let mut app = App::new();
			app.add_plugins((MinimalPlugins, ServerPlugin));
			app.world_mut().spawn((
				CliServer::default(),
				OnSpawn::new_async_local(move |entity| {
					CallOnReady::call(entity, Request::from_cli_str(request))
				}),
				children![exchange_ext::handler(move |_| respond())],
			));
			let code = match app.run_async().await {
				AppExit::Success => 0,
				AppExit::Error(code) => code.get() as i32,
			};
			process_ext::exit_child(code);
		}
		process_ext::this_test([test, "--quiet", CHILD])
			.unwrap()
			.output()
			.unwrap()
	}

	/// The CLI path: a command whose route fails is reported once, on stderr,
	/// with its cause and its exit code, and writes nothing to stdout. It was
	/// three reports: the error logged where the `500` was built, its body
	/// (with a footer meant for a remote client) streamed to stdout, and a
	/// `Command failed` line naming the status.
	#[cfg(all(unix, feature = "http"))]
	#[beet_core::test]
	async fn a_failed_command_reports_once() {
		let output =
			child_output("a_failed_command_reports_once", "burn", || {
				Response::from(bevyhow!("disk on fire"))
			})
			.await;
		output.status.code().xpect_eq(Some(70));
		output.stdout.is_empty().xpect_true();
		let stderr = String::from_utf8_lossy(&output.stderr).to_string();
		stderr.matches("disk on fire").count().xpect_eq(1);
		stderr
			.xpect_contains("`/burn` failed with exit code 70: disk on fire")
			.xnot()
			.xpect_contains("will *not* be returned");
	}

	/// An answer exiting non-zero, ie a diff's differences, is still the
	/// program's answer: on stdout, so `beet diff .. > review.md` writes it,
	/// with the status's exit code and no failure report. It went to stderr
	/// as a failure, leaving the pipe empty.
	#[cfg(all(unix, feature = "http"))]
	#[beet_core::test]
	async fn an_answer_exiting_nonzero_streams_to_stdout() {
		let output = child_output(
			"an_answer_exiting_nonzero_streams_to_stdout",
			"diff",
			|| {
				Response::ok_text("two differences\n")
					.with_answer_status(StatusCode::UNPROCESSABLE_CONTENT)
			},
		)
		.await;
		output.status.code().xpect_eq(Some(1));
		String::from_utf8_lossy(&output.stdout)
			.to_string()
			.xpect_eq("two differences\n");
		String::from_utf8_lossy(&output.stderr)
			.to_string()
			.xnot()
			.xpect_contains("failed");
	}

	/// REGRESSION: a misspelt `--server` is told which servers there are. It
	/// read `declared facets [cli] all declined this start`.
	#[cfg(all(unix, feature = "http"))]
	#[beet_core::test]
	async fn a_misspelt_server_names_the_declared_ones() {
		let output = child_output(
			"a_misspelt_server_names_the_declared_ones",
			"--server=clu",
			Response::ok,
		)
		.await;
		output.status.code().xpect_eq(Some(64));
		String::from_utf8_lossy(&output.stderr)
			.to_string()
			.xpect_contains(
				"`--server=clu` names none of the servers this entry declares: `cli`",
			);
	}

	/// A pipe gets an answer's bytes alone: only a terminal has its last line
	/// ended.
	#[cfg(all(unix, feature = "http"))]
	#[beet_core::test]
	async fn a_piped_answer_gains_no_newline() {
		child_output("a_piped_answer_gains_no_newline", "list", || {
			Response::ok_text("[]")
		})
		.await
		.stdout
		.xpect_eq(b"[]".to_vec());
	}

	/// An inert build loads the tree and stops: [`Inert`] on the root is what
	/// every render-only command inserts.
	#[beet_core::test]
	#[cfg(feature = "http")]
	async fn an_inert_build_never_runs() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin, TemplatePlugin));
		let entity = app
			.world_mut()
			.spawn_template(Snippet::from_bundle((
				Inert,
				CliServer::default(),
				CallOnReady,
				children![exchange_ext::handler(|_| {
					Response::ok().with_body("hi")
				})],
			)))
			.unwrap()
			.id();
		for _ in 0..16 {
			app.update();
			AsyncRunner::tick(app.world()).await;
		}
		app.world()
			.entity(entity)
			.contains::<Running<Response>>()
			.xpect_false();
	}

	/// The code boot: `CallOnReady::on_spawn` calls a hand-spawned server exactly
	/// as a loaded scene's verb would, so a `main.rs` runtime needs no template.
	#[beet_core::test]
	#[cfg(feature = "http")]
	async fn on_spawn_resolves_and_exits() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin)).add_systems(
			Startup,
			|mut commands: Commands| {
				commands.spawn((
					CliServer::default(),
					CallOnReady::on_spawn(),
					children![exchange_ext::handler(|_| {
						Response::ok().with_body("hi")
					})],
				));
			},
		);
		app.run_async().await.xpect_eq(AppExit::Success);
	}

	/// A long-running server parks the load call: its `Running<Response>`
	/// keep-alive stays and no `AppExit` is written, so the process persists.
	/// The `Running` is inserted by the entity's `RunningSet` before any facet
	/// runs, so the park holds regardless of what the backend does.
	#[beet_core::test]
	async fn server_parks_and_stays_up() {
		let log = Store::<Vec<&'static str>>::default();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		let entity = app
			.world_mut()
			.spawn((
				crate::server::http_server::tests::stub_server(0, log),
				CallOnReady,
			))
			.id();
		load(app.world_mut(), entity);
		// drive until the parking `Running` lands (a bounded condition, unlike
		// settling a parked server to the frame cap).
		app_ext::update_until(&mut app, |world| {
			world.entity(entity).contains::<Running<Response>>()
		})
		.await
		.xpect_true();
		app.world_mut()
			.run_system_once(|mut exits: MessageReader<AppExit>| {
				exits.read().count()
			})
			.unwrap()
			.xpect_eq(0);
	}

	/// Asked for its help, a server says what its dispatch does and starts
	/// nothing, a dispatch inside a store included. It booted all the same, so
	/// listing an entry's routes bound a port, or opened a browser at a site.
	#[beet_core::test]
	async fn help_starts_no_server() {
		let started = Store::<Vec<&'static str>>::default();
		let asked = Store::<Vec<bool>>::default();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		app.world_mut().spawn((
			crate::server::http_server::tests::stub_server(0, started.clone()),
			OnSpawn::new_async_local(|entity| {
				CallOnReady::call(entity, Request::from_cli_str("--help"))
			}),
			children![(Name::new("a store"), children![
				exchange_ext::handler({
					let asked = asked.clone();
					move |cx| {
						asked.push(cx.input.has_param("help"));
						Response::ok()
					}
				})
			])],
		));
		app.run_async().await.xpect_eq(AppExit::Success);
		asked.get().xpect_eq(vec![true]);
		started.get().xpect_empty();
	}

	/// REGRESSION: an entry served as a page is a request's, so building it
	/// calls nothing, and one that does not build never ends the process.
	#[beet_core::test]
	fn a_page_never_ends_its_server() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ServerPlugin));
		let called = Store::<Vec<&'static str>>::default();
		let route = app.world_mut().spawn_empty().id();
		let answers = exchange_ext::handler({
			let called = called.clone();
			move |_| {
				called.push("called");
				Response::ok()
			}
		});
		let page = app.world_mut().spawn(ScopeOf(route)).id();
		app.world_mut()
			.spawn((ChildOf(page), CallOnReady, answers))
			.trigger(|entity| Ready { entity });
		let broken = app
			.world_mut()
			.spawn((ScopeOf(route), TemplateError::new(bevyhow!("broken"))))
			.id();
		app.world_mut()
			.spawn((ChildOf(broken), CallOnReady))
			.trigger(|entity| Ready { entity });
		for _ in 0..5 {
			app.update();
		}
		called.get().xpect_empty();
		app.should_exit().xpect_none();
	}

	/// The exit an `entity`'s load ends with.
	async fn exit_of(entity: impl Bundle) -> AppExit {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ActionPlugin));
		app.world_mut()
			.spawn_template(Snippet::from_bundle(entity))
			.unwrap();
		app.run_async().await
	}

	/// A behavior's outcome is a branch, not the process's result: a failing
	/// `() -> Outcome` load still exits zero once it resolves.
	#[beet_core::test]
	async fn a_failing_behavior_exits_zero() {
		exit_of((
			CallOnReady,
			Action::<(), Outcome>::new_pure(|_: ActionContext| {
				Outcome::FAIL.xok()
			}),
		))
		.await
		.xpect_eq(AppExit::Success);
	}

	/// [`OutcomeOverload::error_on_fail`] is the opt-in that makes the outcome
	/// the status, so the same failing load exits nonzero.
	#[beet_core::test]
	async fn error_on_fail_makes_a_fail_nonzero() {
		exit_of((
			CallOnReady,
			OutcomeOverload::error_on_fail(),
			Action::<(), Outcome>::new_pure(|_: ActionContext| {
				Outcome::FAIL.xok()
			}),
		))
		.await
		.xpect_eq(AppExit::error());
	}

	/// `CallOnReady` on a behavior entity converts the load call through the
	/// `() -> Outcome` conversion: a one-shot behavior resolves (recorded here)
	/// and the process exits.
	#[beet_core::test]
	async fn runs_behavior() {
		let ran = Store::new(false);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ActionPlugin));
		app.world_mut()
			.spawn_template(Snippet::from_bundle((
				CallOnReady,
				recording_action(ran),
			)))
			.unwrap();
		// the `Ready` observer queues `CallOnReady::call` onto the AsyncWorld;
		// `update_until` ticks the runtime between frames so the queued call runs.
		app_ext::update_until(&mut app, |_world| ran.get())
			.await
			.xpect_true();
	}

	/// The sweep reaches every entity of the loaded tree, so a behavior nested in
	/// a scene runs on its entry's load exactly as a root one does, with no
	/// ancestor lookup.
	#[beet_core::test]
	async fn runs_a_nested_behavior() {
		let ran = Store::new(false);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ActionPlugin));
		app.world_mut()
			.spawn_template(Snippet::from_bundle(children![(
				CallOnReady,
				recording_action(ran)
			)]))
			.unwrap();
		app_ext::update_until(&mut app, |_world| ran.get())
			.await
			.xpect_true();
	}

	/// A later load under a live root runs itself too: a scene composing a
	/// runnable sub-scene boots it on the sub-scene's own `Ready`, no
	/// declaration required.
	#[beet_core::test]
	async fn a_nested_load_under_a_live_root_runs() {
		let ran = Store::new(false);
		let nested_ran = Store::new(false);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ActionPlugin));
		let root = app
			.world_mut()
			.spawn_template(Snippet::from_bundle((
				CallOnReady,
				recording_action(ran),
			)))
			.unwrap()
			.id();
		app_ext::update_until(&mut app, |_world| ran.get())
			.await
			.xpect_true();

		// a second load under the running root.
		app.world_mut()
			.spawn(ChildOf(root))
			.insert_template(Snippet::from_bundle((
				CallOnReady,
				recording_action(nested_ran),
			)))
			.unwrap();
		app_ext::update_until(&mut app, |_world| nested_ran.get())
			.await
			.xpect_true();
	}

	/// A load under an inert root is inert through ancestry: a render command
	/// marks its entry root once, and everything loaded under it later (a
	/// route page) stays dormant with no further bookkeeping.
	#[beet_core::test]
	async fn a_nested_load_under_an_inert_root_stays_dormant() {
		let nested_ran = Store::new(false);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ActionPlugin));
		let root = app.world_mut().spawn(Inert).id();
		app.world_mut()
			.spawn(ChildOf(root))
			.insert_template(Snippet::from_bundle((
				CallOnReady,
				recording_action(nested_ran),
			)))
			.unwrap();
		for _ in 0..16 {
			app.update();
			AsyncRunner::tick(app.world()).await;
		}
		nested_ran.get().xpect_false();
	}

	/// A one-shot streaming two chunks, the second produced by `second`, which
	/// is where a body fails or panics.
	fn streaming_load(
		second: impl 'static + Send + Sync + Clone + Fn() -> Result<Bytes>,
	) -> impl Bundle {
		(
			CallOnReady,
			Action::<Request, Response>::new_pure(
				move |_: ActionContext<Request>| {
					let second = second.clone();
					Response::ok()
						.with_body(Body::stream(
							futures_lite::stream::iter(0..2).map(
								move |index| match index {
									0 => Ok(Bytes::from_static(b"one")),
									_ => second(),
								},
							),
						))
						.xok()
				},
			),
		)
	}

	/// A body that fails to produce a chunk IS a fault, unlike a stdout that
	/// will not take one: the load exits nonzero rather than reporting the
	/// success its status alone would have said.
	#[beet_core::test]
	async fn a_failing_body_exits_nonzero() {
		exit_of(streaming_load(|| bevybail!("the body broke")))
			.await
			.xpect_eq(AppExit::error());
	}

	/// A panic while streaming resolves the load too. Nothing above a one-shot's
	/// parked call can resolve it, so an unwind that merely ended the task would
	/// leave the process alive forever, which is what a broken pipe used to do.
	///
	/// Unwinding only: `wasm32-unknown-unknown` is `panic="abort"`, so there is
	/// no unwind to catch and a panic ends the module instead.
	#[cfg(panic = "unwind")]
	#[beet_core::test]
	async fn a_panic_mid_stream_still_exits() {
		exit_of(streaming_load(|| panic!("mid-stream")))
			.await
			.xpect_eq(AppExit::error());
	}

	/// A failed build never runs and exits nonzero, so a broken entry fails the
	/// process rather than serving a half-built tree.
	#[beet_core::test]
	async fn a_failed_build_exits_nonzero() {
		let ran = Store::new(false);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, TemplatePlugin, ActionPlugin));
		let root = app.world_mut().spawn(CallOnReady).id();
		app.world_mut()
			.entity_mut(root)
			.insert(recording_action(ran))
			.insert(TemplateError::new(bevyhow!("boom")))
			.trigger_target(|entity| Ready { entity });
		app.world_mut()
			.run_system_once(|mut exits: MessageReader<AppExit>| {
				exits.read().any(AppExit::is_error)
			})
			.unwrap()
			.xpect_true();
		ran.get().xpect_false();
	}
}
