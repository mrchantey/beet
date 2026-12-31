//! What `--help` answers a command line, whatever the entry's router declares.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Answers `--help` for each command line a [`CliServer`] dispatches, as a
/// router's [`HelpHandler`] does for every request: declared on each by
/// [`declare`](Self::declare), unless its [`help`](CliServer::help) is
/// cleared.
///
/// A request arriving over http is not this one's to answer, so a public site
/// lists nothing it did not ask to.
#[action]
#[derive(Default, Clone, Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub(crate) async fn CliHelp(
	/// List the routes beneath this one and the params each takes, rather
	/// than calling it.
	#[param]
	help: bool,
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	match help && request.arrived_by() == ArrivedBy::CommandLine {
		true => HelpHandler::respond(&caller, &request).await,
		false => next.call(request).await,
	}
}

impl CliHelp {
	/// Observer declaring it on a [`CliServer`] that lists its routes.
	pub(crate) fn declare(
		ev: On<Insert<CliServer>>,
		servers: Query<&CliServer, Without<CliHelp>>,
		mut commands: Commands,
	) {
		if servers.get(ev.entity).is_ok_and(|server| server.help) {
			commands.entity(ev.entity).try_insert(Self::default());
		}
	}
}

/// What a command line asking an entry for `--help` reads: each route on a
/// line, then each flag, where a route's own `--help` says all it takes
/// ([`RouteList`]).
#[derive(Debug, Clone)]
pub(crate) struct CliHelpPage {
	/// Each route's path beside what it does.
	routes: Vec<(String, String)>,
	/// Each flag any route takes, then those the binary launches with.
	flags: Vec<(String, String)>,
}

impl CliHelpPage {
	/// Whether `parts` asks for this page: a command line, of the whole entry
	/// and as text.
	pub fn is_asked(parts: &RequestParts) -> bool {
		parts.path().is_empty()
			&& parts.arrived_by() == ArrivedBy::CommandLine
			&& matches!(
				parts.accept().first(),
				None | Some(
					MediaType::AnsiTerm | MediaType::Text | MediaType::Markdown
				)
			)
	}

	/// The page of every route in `tree`, its pages described by `metas`.
	pub fn new(tree: &RouteTree, metas: &Query<&DocMeta>) -> Self {
		let nodes = HelpListing::routes(tree);
		let mut flags = Vec::<(String, String)>::new();
		let root = nodes
			.iter()
			.filter(|node| node.path.iter().next().is_none())
			.filter(|node| !node.is_scene())
			.flat_map(|node| node.params.own_flags());
		let inherited = nodes
			.iter()
			.flat_map(|node| node.params.inherited())
			.flat_map(|(_, fields)| fields)
			.filter(|field| field.flag() != "help");
		let taken = root
			.chain(inherited)
			.map(|field| {
				(
					format!("--{}", field.flag()),
					str_ext::first_sentence(
						field.description().unwrap_or_default(),
					),
				)
			})
			.chain(Welcome::launch_flags());
		for (name, text) in taken {
			if !flags.iter().any(|(listed, _)| *listed == name) {
				flags.push((name, text));
			}
		}
		Self {
			routes: nodes
				.iter()
				// one a runtime's own pages call, ie `__client_io`
				.filter(|node| {
					node.path
						.annotated_path()
						.last_segment()
						.is_none_or(|segment| !segment.starts_with("__"))
				})
				.map(|node| {
					let path = node.path.annotated_path().to_string();
					let path = if path.is_empty() { "/".into() } else { path };
					(path, Self::summary(node, metas.get(node.entity).ok()))
				})
				.collect(),
			flags,
		}
	}

	/// What the route does in a sentence: its own description, else its
	/// page's, else its handler's.
	fn summary(node: &ActionNode, meta: Option<&DocMeta>) -> String {
		let page = || {
			meta.and_then(|meta| {
				meta.description.as_deref().or(meta.title.as_deref())
			})
		};
		let handler = || match node.is_scene() {
			// what renders a page says nothing of the page
			true => Some("A page."),
			false => node.meta.description(),
		};
		node.description
			.as_deref()
			.or_else(page)
			.or_else(handler)
			.map(str_ext::first_sentence)
			.unwrap_or_default()
	}

	/// The response to `parts`, laid out to the terminal's width.
	pub fn respond(self, program: &str, parts: &RequestParts) -> Response {
		let is_colored = parts.accept().first() == Some(&MediaType::AnsiTerm);
		let page = TermPage::new(terminal_ext::size().x as usize)
			.with_color(is_colored);
		Response::ok_body(self.write(program, page), match is_colored {
			true => MediaType::AnsiTerm,
			false => MediaType::Text,
		})
	}

	/// Write the routes and flags onto `page`.
	fn write(self, program: &str, mut page: TermPage) -> String {
		page.heading("Routes")
			.rows(self.routes)
			.gap()
			.paragraph(&format!(
				"`{program} <route> --help` says all that a route takes."
			))
			.heading("Flags")
			.rows(self.flags);
		page.finish()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Greets whoever is named. Waves, too.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Greet(
		/// Who to greet.
		#[param]
		name: Option<String>,
		_cx: ActionContext<RequestParts>,
	) -> Result<String> {
		name.unwrap_or_default().xok()
	}

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// A `server` over a router asking for no help, with a page and a command.
	fn spawn_entry(world: &mut World, server: impl Bundle) -> Entity {
		let root = world
			.spawn((server, children![(Router, children![
				(
					render_action::fixed_func_route(
						"",
						|| rsx! { <p>"Welcome in"</p> }
					),
					DocMeta {
						title: Some("Guestbook".into()),
						..default()
					}
				),
				(PathPartial::new("greet"), Greet),
				(PathPartial::new("__greet"), Greet),
			])]))
			.flush();
		world.entity(root).get::<Children>().unwrap()[0]
	}

	async fn text(
		world: &mut World,
		router: Entity,
		request: Request,
	) -> String {
		world
			.entity_mut(router)
			.exchange(request)
			.await
			.text()
			.await
			.unwrap()
	}

	/// Each route is one line, whether or not the router asks for help, and
	/// neither its handler's docs nor the ways to render a page are in it.
	#[beet_core::test]
	async fn lists_each_route_on_a_line() {
		let mut world = router_world();
		let router = spawn_entry(&mut world, CliServer::default());
		let help =
			text(&mut world, router, Request::from_cli_str("--help")).await;
		help.clone()
			.xpect_contains("  /      Guestbook\n")
			.xpect_contains("  greet  Greets whoever is named.\n")
			.xpect_contains(" <route> --help` says all that a route takes.")
			.xnot()
			.xpect_contains("__greet")
			.xpect_contains("--entry")
			.xnot()
			.xpect_contains("Waves, too")
			.xnot()
			.xpect_contains("media-ingest");
		text(&mut world, router, Request::from_cli_str("greet --help"))
			.await
			.xpect_contains("Who to greet");
	}

	/// The router's own help reads the same to a command line, once.
	#[beet_core::test]
	async fn is_the_routers_help_too() {
		let mut world = router_world();
		let router = spawn_entry(&mut world, CliServer::default());
		world
			.entity_mut(router)
			.insert(HelpHandler::default())
			.flush();
		text(&mut world, router, Request::from_cli_str("--help"))
			.await
			.matches("  greet  Greets whoever is named.\n")
			.count()
			.xpect_eq(1);
	}

	/// A request over http is told nothing the router did not ask to tell.
	#[beet_core::test]
	async fn answers_the_command_line_alone() {
		let mut world = router_world();
		let router = spawn_entry(&mut world, CliServer::default());
		text(&mut world, router, Request::get("?help"))
			.await
			.xpect_contains("Welcome in");
		text(&mut world, router, Request::get("nonesuch"))
			.await
			.xpect_contains("not found")
			.xnot()
			.xpect_contains("See the routes");
		text(&mut world, router, Request::from_cli_str("nonesuch"))
			.await
			.xpect_contains(" --help")
			.xpect_contains("lists the routes");
	}

	/// An entry that would rather not say refuses the param.
	#[beet_core::test]
	async fn is_turned_off() {
		let mut world = router_world();
		let router = spawn_entry(&mut world, CliServer {
			help: false,
			..default()
		});
		text(&mut world, router, Request::from_cli_str("--help"))
			.await
			.xpect_contains("unknown param `--help`");
	}
}
