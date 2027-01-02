//! # Basic Server
//!
//! This example demonstrates creating a basic server in Beet
//! using [`Action::new_pure`], the simplest synchronous exchange pattern.
//! For concurrent request handling see [`spawn_exchange`].
//!
//!
//! ## Running the Example
//!
//! ```sh
//! cargo run --example http_server --features http_server
//! # or with CliServer
//! cargo run --example http_server --features http_server -- --name=billy
//! ```
//!
//! Then test it with:
//! ```sh
//! curl http://localhost:8337
//! curl http://localhost:8337?name=billy
//! ```
//!
//! Try refreshing multiple times to see the visitor count increment!
//!
use beet::prelude::*;

fn main() {
	App::new()
		.add_plugins((
			MinimalPlugins,
			LogPlugin::default(),
			ServerPlugin::default(),
		))
		.add_systems(Startup, |mut commands: Commands| {
			// the server owns the run, its dispatch host is the child
			commands.spawn((
				HttpServer::default(),
				children![(Count::default(), Handler.into_action())],
				CallOnReady::on_spawn(),
			));
		})
		.run();
}

#[derive(Default, Component)]
struct Count(u32);

/// Handler function that processes all incoming requests.
#[action]
fn Handler(
	cx: In<ActionContext<Request>>,
	mut query: Query<&mut Count>,
) -> Result<Response> {
	let caller = cx.id();
	let request = cx.take();
	// only accept `/` routes
	if !request.path().is_empty() {
		let message = format!("Not Found: {}", request.path_string());
		info!(
			"{}: {} - Not Found",
			request.method(),
			request.path_string()
		);
		return Response::from_status_body(
			StatusCode::NOT_FOUND,
			message,
			MediaType::Text,
		)
		.xok();
	}

	// No `Router` is spawned here, so this route's param space is lenient: an
	// undeclared param like `name` is read straight off the request. Under a
	// `Router` the space is strict and each param is declared with `RouteParams`
	// (see the `router` example), which refuses any it was not told to take.
	let name = request.get_param("name").unwrap_or("world");

	// increment visitor count
	let mut count = query.get_mut(caller)?;
	count.0 += 1;

	let message = format!(
		r#"
hello {}
you are visitor number {}

pass the 'name' parameter to receive a warm personal greeting.
"#,
		name, count.0
	);

	info!("{}: {}", request.method(), request.path_string());
	Response::ok_body(message, MediaType::Text).xok()
}
