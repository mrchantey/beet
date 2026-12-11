//! Fetch a URL and render it in the terminal through [`DocRenderers`].
//!
//! Combines the HTTP client with [`DocParsers`] and [`DocRenderers`]
//! to load remote content into ECS, then render it with the chosen
//! media type. The `content-type` response header is used to select
//! the parser automatically via [`DocParsers`].
//!
//! ```sh
//! # default: fetch example.com, render as ansi-term
//! cargo run --example pretty_curl --features _pretty_curl
//! # specify a url
//! cargo run --example pretty_curl --features _pretty_curl -- http://example.com
//! # specify a local file
//! cargo run --example pretty_curl --features _pretty_curl -- README.md
//! # render as html
//! cargo run --example pretty_curl --features _pretty_curl -- http://example.com --media-type=text/html
//! # render as markdown
//! cargo run --example pretty_curl --features _pretty_curl -- http://example.com --media-type=text/markdown
//! # render as plain text
//! cargo run --example pretty_curl --features _pretty_curl -- http://example.com --media-type=text/plain
//! ```
use beet::prelude::*;

fn main() {
	App::new()
		.add_plugins((
			MinimalPlugins,
			AsyncPlugin::default(),
			ParsePlugin,
			RenderPlugin,
		))
		.add_systems(Startup, fetch_and_render)
		.run();
}

fn fetch_and_render(async_commands: AsyncCommands) {
	async_commands.run(|world| async move {
		let args = CliArgs::parse_env();
		let url = args
			.path
			.first()
			.cloned()
			.unwrap_or_else(|| "http://example.com".into());

		let output_type = args
			.params
			.get("media-type")
			.or_else(|| args.params.get("t"))
			.map(|val| val.parse().unwrap())
			.unwrap_or(MediaType::AnsiTerm);

		// 1. Fetch the URL
		let input_bytes = Request::get(url.as_str())
			.send()
			.await
			.unwrap()
			// check for 200 status
			.into_result()
			.await
			.unwrap()
			// get body typed by the content-type header
			.into_media_bytes()
			.await
			.unwrap();

		world
			.with(move |world: &mut World| {
				let mut entity = world.spawn_empty();

				// 2. Parse the response body into ECS and render it
				ParseContext::new(&mut entity, &input_bytes)
					.parse()
					.unwrap();

				// 3. Render as the answer to a request accepting that type
				let entity = entity.id();
				let output = DocRenderers::render(
					world,
					entity,
					&RequestParts::default().with_accept(output_type),
				)
				.unwrap()
				.to_string();
				cross_log!("{output}");
			})
			.await;

		world.write_message(AppExit::Success).await;
	});
}
