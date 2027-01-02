//! The router's half of a strict url space ([`RejectUnknownParams`]): refusing,
//! of a command line, a param the matched route does not take, a path stopping short of a route's
//! positionals and a path misspelling a route.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

impl ActionNode {
	/// Refuse, as a `400`, `params` this route cannot take under
	/// `validation`, before it runs: of a command line ([`TypedAddress`]) in a
	/// strict url space ([`RejectUnknownParamsQuery::governs`]) a param it does
	/// not declare, named beside the declared one it most plausibly misspells,
	/// and of any request a value no declaration's type reads, named as `--help` lists it; each
	/// pointing at the route's help. What it takes is its [`ParamsPattern`],
	/// so a route taking [`AnyParams`] refuses no key.
	///
	/// A required param left out is the extractor's to refuse when the route
	/// runs, since middleware may answer first, as `--help` does.
	pub(crate) fn validate_params(
		&self,
		parts: &RequestParts,
		validation: ParamsValidation,
	) -> Result {
		match self.params.refusal(parts, validation) {
			Some(refusal) => Err(HttpError::bad_request(format!(
				"{refusal}\n{}\n",
				self.help_hint()
			))
			.into()),
			None => Ok(()),
		}
	}

	/// The `400` for a path in a strict url space that stops short of this
	/// route ([`RouteTree::incomplete`]), so `secrets/get` answers that it
	/// takes a `:name` rather than not found. A param refused whatever the
	/// path, a positional spelled as a flag among them, is named instead.
	pub(crate) fn missing_positional(&self, parts: &RequestParts) -> HttpError {
		let refusal = self
			.params
			.refusal(parts, ParamsValidation::Strict)
			.unwrap_or_else(|| {
				let positionals = self
					.params
					.path_params()
					.iter()
					.map(|param| format!("\n{}", param.meta.summary()))
					.collect::<String>();
				format!("the route is `{}`{positionals}", self.path)
			});
		HttpError::bad_request(format!("{refusal}\n{}\n", self.help_hint()))
	}
}

impl RouteTree {
	/// The `400` for an unmatched `path` in a strict url space, naming the
	/// route it means rather than not found: the one taking the rest of it
	/// after a `--` ([`before_tail`](Self::before_tail)), else the one it most
	/// plausibly misspells ([`closest`](Self::closest)), so `serv` answers `did
	/// you mean serve?`. One that [`asks_help`](RouteTree::serves_help) of a
	/// tree serving none is told so, whatever its path.
	pub(crate) fn unreachable(
		&self,
		path: &[SmolStr],
		asks_help: bool,
	) -> Option<HttpError> {
		if asks_help && !self.serves_help() {
			return HttpError::bad_request(format!(
				"unknown param `--help`\n{}\n",
				ActionNode::NO_HELP
			))
			.xsome();
		}
		if let Some(node) = self.before_tail(path) {
			let route = node.path.annotated_path();
			return HttpError::bad_request(format!(
				"`{route}` takes what follows it after a `--`, ie `{route} -- ..`\n{}\n",
				node.help_hint()
			))
			.xsome();
		}
		let near = self.closest(path)?;
		let help = match self.serves_help() {
			true => "`--help` lists the routes",
			false => ActionNode::NO_HELP,
		};
		HttpError::bad_request(format!(
			"unknown route `{}`, did you mean `{near}`?\n{help}\n",
			path.join("/")
		))
		.xsome()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	#[cfg(feature = "scene")]
	use beet_scene::prelude::*;

	/// The flag a step of the `audit` sequence reads.
	#[derive(Reflect)]
	#[allow(dead_code)]
	struct AuditParams {
		fix: bool,
	}

	/// Stands in for a command whose params a typo must not silently skip.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Deploy(
		#[param] elevated: bool,
		#[param] dry_run: bool,
	) -> Result<String> {
		let _ = (elevated, dry_run);
		Ok("deployed".into())
	}

	/// Stands in for a command with a short flag.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Fix(#[param(short = 'f')] fix: bool) -> Result<String> {
		Ok(fix.to_string())
	}

	/// Stands in for a command with a required typed param.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Retry(#[param] times: u32) -> Result<String> {
		Ok(times.to_string())
	}

	/// Stands in for a command forwarding every param to a program it runs.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Forward(any: AnyParams) -> Result<String> {
		Ok(any.to_argv().join(" "))
	}

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// A CLI-shaped root: `server` over a router with help, a `deploy` command
	/// taking `--elevated --dry-run`, an `audit` sequence whose step declares
	/// [`AuditParams`] and a `forward` command taking any param.
	fn spawn_cli(world: &mut World, server: impl Bundle) -> Entity {
		let audit_step =
			Action::<Request, Outcome<Request, Response>>::new_pure(
				|cx: ActionContext<Request>| Outcome::Pass(cx.take()).xok(),
			);
		world
			.spawn((server, children![(
				(Router, HelpHandler::default()),
				children![
					route::exchange("deploy", Deploy),
					route::exchange("retry", Retry),
					route::exchange("fix", Fix),
					route::exchange("forward", Forward),
					(PathPartial::new("audit"), ExchangeSequence, children![(
						audit_step,
						RouteParams::new::<AuditParams>()
					)]),
				]
			)]))
			.flush()
	}

	/// The router beneath the server root, the entity a server dispatches to.
	fn router(world: &World, root: Entity) -> Entity {
		world.entity(root).get::<Children>().unwrap()[0]
	}

	async fn send(world: &mut World, root: Entity, args: &str) -> Response {
		let router = router(world, root);
		world
			.entity_mut(router)
			.exchange(Request::from_cli_str(args))
			.await
	}

	/// A command line is strict of its help too, whatever server it asks: an
	/// entry listing nothing refuses it, rather than running its root route.
	#[beet_core::test]
	async fn help_nobody_lists_is_refused() {
		let ran = Store::<Vec<&'static str>>::default();
		let (served, routed) = (ran.clone(), ran.clone());
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, RouterPlugin));
		app.world_mut().spawn((
			CliServer {
				help: false,
				..default()
			},
			HttpServer::default().with_backend(move |_, _| {
				served.push("served");
				Box::pin(async { Ok(()) })
			}),
			OnSpawn::new_async_local(|entity| {
				CallOnReady::call(entity, Request::from_cli_str("--help"))
			}),
			children![(Router, children![(
				PathPartial::new(""),
				exchange_ext::handler(move |_| {
					routed.push("routed");
					Response::ok()
				})
			)])],
		));
		app.run_async().await.is_error().xpect_true();
		ran.get().xpect_empty();
	}

	/// A router serving no help never sends a person to `--help`, which it
	/// would refuse too: each refusal names what adds it.
	#[beet_core::test]
	async fn points_at_no_help_nobody_serves() {
		let mut world = router_world();
		let root = world
			.spawn((
				CliServer {
					help: false,
					..default()
				},
				children![(Router, children![route::exchange(
					"deploy", Deploy
				)])],
			))
			.flush();
		for args in ["--help", "deploy --help", "deploy --elevate", "deplo"] {
			send(&mut world, root, args)
				.await
				.text()
				.await
				.unwrap()
				.xpect_contains("`<Router {HelpHandler}>` adds")
				.xnot()
				.xpect_contains("--help` lists");
		}
	}

	#[beet_core::test]
	async fn rejects_an_unknown_param_naming_the_closest() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		let response = send(&mut world, root, "deploy --elevate").await;
		response.status().xpect_eq(StatusCode::BAD_REQUEST);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains(
				"unknown param `--elevate`, did you mean `--elevated`?",
			)
			.xpect_contains("`deploy --help`");
	}

	/// A misspelt route is the same mistake as a misspelt flag, a different
	/// command run (here none at all), so it is refused naming the route;
	/// a path near nothing is still not found.
	#[beet_core::test]
	async fn rejects_a_misspelt_route_naming_the_closest() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		let response = send(&mut world, root, "depoy --elevated").await;
		response.status().xpect_eq(StatusCode::BAD_REQUEST);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("unknown route `depoy`, did you mean `deploy`?")
			.xpect_contains("`--help`");
		send(&mut world, root, "nonesuch")
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// Stands in for a command running another.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Exec(
		#[param] nested_args: Vec<String>,
		_cx: ActionContext<RequestParts>,
	) -> Result<String> {
		nested_args.join(" ").xok()
	}

	/// What a command takes after a `--`, given without one, is refused
	/// showing where it goes.
	#[beet_core::test]
	async fn names_the_tail_a_positional_belongs_in() {
		let mut world = router_world();
		let root = world
			.spawn((CliServer::default(), children![(
				(Router, HelpHandler::default()),
				children![(PathPartial::new("exec"), Exec)]
			)]))
			.flush();
		let response = send(&mut world, root, "exec ./app.wasm").await;
		response.status().xpect_eq(StatusCode::BAD_REQUEST);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("after a `--`, ie `exec -- ..`")
			.xpect_contains("`exec --help`");
		send(&mut world, root, "exec -- ./app.wasm")
			.await
			.unwrap_str()
			.await
			.xpect_contains("./app.wasm");
	}

	/// Stands in for a command taking a positional.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Fetch(
		/// The record to fetch.
		#[param(path)]
		name: String,
	) -> Result<String> {
		Ok(name)
	}

	/// A command missing its positional says what it takes, and where the
	/// positional was spelled as a flag says that, rather than answering that
	/// the command is not found. A folder of commands still is.
	#[beet_core::test]
	async fn names_a_missing_positional() {
		let mut world = router_world();
		let root = world
			.spawn((CliServer::default(), children![(
				(Router, HelpHandler::default()),
				children![(PathPartial::new("records"), children![
					route::new("get", Fetch)
				])]
			)]))
			.flush();
		for (args, expected) in [
			("records/get", "the route is `records/get/:name`"),
			("records/get", "The record to fetch."),
			("records/get", "`records/get --help`"),
			("records/get --name=ada", "`--name` is positional"),
		] {
			let response = send(&mut world, root, args).await;
			response.status().xpect_eq(StatusCode::BAD_REQUEST);
			response.text().await.unwrap().xpect_contains(expected);
		}
		// its help needs no positional to be asked for
		send(&mut world, root, "records/get --help")
			.await
			.unwrap_str()
			.await
			.xpect_contains("The record to fetch.");
		send(&mut world, root, "records")
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A url space no strict server heads tolerates what it does not read.
	#[beet_core::test]
	async fn accepts_an_unknown_param_where_not_strict() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, ());
		send(&mut world, root, "deploy --elevate")
			.await
			.unwrap_str()
			.await
			.xpect_contains("deployed");
		send(&mut world, root, "depoy")
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// The route's own params, a param the router's middleware declares and
	/// those the server declares all pass.
	#[beet_core::test]
	async fn accepts_params_declared_along_the_path() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		send(
			&mut world,
			root,
			"deploy --elevated --dry_run --server=cli --accept=text/plain",
		)
		.await
		.unwrap_str()
		.await
		.xpect_contains("deployed");
		send(&mut world, root, "deploy --help")
			.await
			.unwrap_str()
			.await
			.xpect_contains("Available routes");
	}

	/// A sequence route runs its steps, so a param a step declares is the
	/// route's: accepted, listed by its help, and named beside a misspelling.
	#[beet_core::test]
	async fn accepts_a_param_a_step_declares() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		send(&mut world, root, "audit --fix")
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		send(&mut world, root, "audit --help")
			.await
			.unwrap_str()
			.await
			.xpect_contains("fix");
		send(&mut world, root, "audit --fx")
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("unknown param `--fx`, did you mean `--fix`?");
		// a step's param is its route's alone
		send(&mut world, root, "deploy --fix")
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
	}

	/// A routed request is refused exactly when its route's pattern refuses
	/// its params as a complete request, and with the pattern's message:
	/// the validation a stored request is held to before it is sent.
	#[beet_core::test]
	async fn validate_agrees_with_a_routed_request() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		let router = router(&world, root);
		for args in [
			"deploy --elevated",
			"deploy --elevate",
			"deploy --dry-run=maybe",
			"retry --times=3",
			"retry --times=three",
			"retry",
			"retry --times=3 --time=4",
			"forward --anything",
		] {
			let request = Request::from_cli_str(args);
			let refusal = RouteTree::of(&world, router)
				.unwrap()
				.find(request.path())
				.unwrap()
				.params
				.refusal(request.request_parts(), ParamsValidation::Complete);
			let response = send(&mut world, root, args).await;
			let status = response.status();
			let text = response.text().await.unwrap();
			match refusal {
				Some(refusal) => {
					status.xpect_eq(StatusCode::BAD_REQUEST);
					text.xpect_starts_with(refusal);
				}
				None => {
					status.xpect_eq(StatusCode::OK);
				}
			}
		}
	}

	/// A short flag is an alias the strict check accepts and the read reads,
	/// in occurrence order with its long spelling.
	#[beet_core::test]
	async fn short_flags_are_read() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		for (args, expected) in [
			("fix -f", "true"),
			("fix -f --fix=false", "false"),
			("fix", "false"),
		] {
			send(&mut world, root, args)
				.await
				.unwrap_str()
				.await
				.xpect_contains(expected);
		}
	}

	/// A route taking any param refuses nothing, even in a strict url space,
	/// and receives every occurrence in order, each input untouched.
	#[beet_core::test]
	async fn any_params_refuses_nothing() {
		let mut world = router_world();
		let root = spawn_cli(&mut world, CliServer::default());
		send(&mut world, root, "forward --nocapture --test-threads=1")
			.await
			.unwrap_str()
			.await
			.xpect_contains("--nocapture --test-threads=1");
		send(&mut world, root, "forward --zz:= --yy --xx=")
			.await
			.unwrap_str()
			.await
			.xpect_contains("--zz:= --yy --xx=");
	}

	/// A router nested beneath a governed one is a url space of its own: the
	/// site a strict CLI serves keeps accepting whatever it is linked with.
	#[beet_core::test]
	async fn a_nested_router_is_not_governed() {
		let mut world = router_world();
		let outer = world.spawn((Router, RejectUnknownParams)).id();
		world.spawn((ChildOf(outer), route::exchange("deploy", Deploy)));
		let mount = world
			.spawn((ChildOf(outer), PathPartial::new("serve")))
			.id();
		let inner = world
			.spawn((ChildOf(mount), Router, children![route::exchange(
				"deploy", Deploy
			)]))
			.flush();
		world
			.entity_mut(outer)
			.exchange(Request::from_cli_str("deploy --utm-source=feed"))
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
		world
			.entity_mut(inner)
			.exchange(Request::from_cli_str("deploy --utm-source=feed"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("deployed");
	}

	/// A link is no command line: over http a page opens whatever its address
	/// adds, in the short form, one router behind the command line and the
	/// server, and in the long, the pages in a router of their own beneath a
	/// command. A route still names the param it needs.
	#[beet_core::test]
	async fn a_link_holds_what_it_likes() {
		let mut world = router_world();
		let servers = || {
			(
				CliServer::default(),
				HttpServer::default()
					.with_backend(|_, _| Box::pin(async { Ok(()) })),
			)
		};
		let pages = || {
			(Router, HelpHandler::default(), children![
				route::exchange("deploy", Deploy),
				route::exchange("retry", Retry),
			])
		};
		let short = world.spawn((servers(), children![pages()])).flush();
		let long = world
			.spawn((CliServer::default(), children![(Router, children![(
				PathPartial::new("serve"),
				children![pages()]
			)])]))
			.flush();
		let commands = router(&world, long);
		let mount = router(&world, commands);
		for router in [router(&world, short), router(&world, mount)] {
			let mut visit = async |url: &str| {
				let request = Arrival::now().stamp(Request::get(url));
				let response = world.entity_mut(router).exchange(request).await;
				let status = response.status();
				(status, response.text().await.unwrap())
			};
			// the string answers as plain text, without quotes
			visit("deploy?utm_source=feed")
				.await
				.xpect_eq((StatusCode::OK, "deployed".to_string()));
			visit("depoy?utm_source=feed")
				.await
				.0
				.xpect_eq(StatusCode::NOT_FOUND);
			// what a route needs it still says plainly
			let (status, text) = visit("retry?utm_source=feed").await;
			status.xpect_eq(StatusCode::BAD_REQUEST);
			text.xpect_contains("--times");
		}
		// the same router holds a command line to what it takes
		send(&mut world, short, "deploy --utm_source=feed")
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
	}

	/// A feed's filter, a component a scene binds to a launch param.
	#[cfg(feature = "scene")]
	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct LaunchFilter {
		text: Option<String>,
	}

	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct LaunchArgs {
		args: Vec<String>,
	}

	/// The strict CLI of [`spawn_cli`] launched with `args`, beneath it a
	/// scene binding `LaunchFilter.text` to `$param:filter`, returning the
	/// root and the filter's entity.
	#[cfg(feature = "scene")]
	fn launch_scene(world: &mut World, args: &str) -> (Entity, Entity) {
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<LaunchFilter>();
		world.insert_resource(LaunchParams::parse(args));
		let root = spawn_cli(world, CliServer::default());
		let body =
			BsxParser::body(world, r#"<LaunchFilter text=$param:filter/>"#)
				.unwrap();
		world.spawn(ChildOf(root)).insert_template(body).unwrap();
		world.update_local();
		let filter = world
			.query_filtered::<Entity, With<LaunchFilter>>()
			.single(world)
			.unwrap();
		(root, filter)
	}

	/// A scene's `$param:` binding reads its launch param into the field, is
	/// listed by `--help`, and is a param the strict server accepts.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	async fn a_launch_param_binding_is_declared() {
		let mut world = router_world();
		let (root, filter) = launch_scene(&mut world, "--filter=bevy");
		world
			.entity(filter)
			.get::<LaunchFilter>()
			.unwrap()
			.text
			.clone()
			.xpect_eq(Some("bevy".to_string()));
		let router = router(&world, root);
		world
			.entity_mut(router)
			.exchange(
				Request::from_cli_str("deploy --help")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<td>filter");
		send(&mut world, root, "deploy --filter=bevy")
			.await
			.unwrap_str()
			.await
			.xpect_contains("deployed");
		let response = send(&mut world, root, "deploy --filtre=bevy").await;
		response.status().xpect_eq(StatusCode::BAD_REQUEST);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("did you mean `--filter`?");
	}

	/// A launch param bound inside a list replaces its item alone, a tag's
	/// attribute and a spread's field alike, and an absent one leaves the
	/// `=init`.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn a_launch_param_binds_a_list_item() {
		let args = |launch: &str, markup: &str| {
			let mut world = router_world();
			world
				.resource_mut::<AppTypeRegistry>()
				.write()
				.register::<LaunchArgs>();
			world.insert_resource(LaunchParams::parse(launch));
			let root = spawn_cli(&mut world, CliServer::default());
			let body = BsxParser::body(&world, markup).unwrap();
			world.spawn(ChildOf(root)).insert_template(body).unwrap();
			world.update_local();
			world
				.query::<&LaunchArgs>()
				.single(&world)
				.unwrap()
				.args
				.join(" ")
		};
		for markup in [
			r#"<LaunchArgs args=["build", $param:board="alvik", "now"]/>"#,
			r#"<Entity {LaunchArgs{args: ["build", $param:board="alvik", "now"]}}/>"#,
		] {
			args("--board=stick", markup).xpect_eq("build stick now");
			args("", markup).xpect_eq("build alvik now");
		}
	}

	/// An absent launch param leaves the bound field its default.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn an_absent_launch_param_keeps_the_default() {
		let mut world = router_world();
		let (_, filter) = launch_scene(&mut world, "");
		world
			.entity(filter)
			.get::<LaunchFilter>()
			.unwrap()
			.text
			.clone()
			.xpect_none();
	}
}
