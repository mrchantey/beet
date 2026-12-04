//! # Material Design Style Example
//!
//! This example demonstrates the Material Design 3 styling system in Beet:
//! the theme seeds a rule set whose built CSS is served with a minimal page,
//! and also written to `target/examples/style/index.html` for inspection.
//!
//! ## Running the Example
//!
//! ```sh
//! cargo run --example style --features http_server,style
//! ```
//!
//! Then open your browser to:
//! ```
//! http://localhost:8337
//! ```
//!
use beet::prelude::style::*;
use beet::prelude::*;

fn main() {
	App::new()
		.add_plugins((
			MinimalPlugins,
			LogPlugin::default(),
			ServerPlugin::default(),
			material::MaterialStylePlugin,
			|app: &mut App| {
				GlobalScope::insert(app.world_mut(), material::Theme {
					color: palettes::basic::YELLOW.into(),
					..default()
				});
			},
		))
		.add_systems(Startup, |mut commands: Commands| {
			// the server owns the run, its dispatch host is the child
			commands.spawn((
				HttpServer::default(),
				children![Handler.into_action()],
				CallOnReady::on_spawn(),
			));
		})
		.run();
}

/// Handler function that generates a Material Design 3 styled page.
#[action]
fn Handler(
	cx: In<ActionContext<Request>>,
	query: StyleQuery,
) -> Result<Response> {
	// the sheet of the theme the handler's scope resolves, the root's here
	let css = query.build_css(
		cx.id(),
		&CssBuilder::default()
			// .with_format_variables(FormatVariables::Full),
			// .with_format_variables(FormatVariables::Hash { min_len: 1 }),
			.with_format_variables(FormatVariables::short()),
	)?;

	let html = format!(
		r#"<!DOCTYPE html>
<html>
<head>
	<meta charset="utf-8">
	<meta name="viewport" content="width=device-width, initial-scale=1">
	<title>Beet Style</title>
	<link
		rel="stylesheet"
		href="https://unpkg.com/tailwindcss@4/preflight.css"
	/>
	<style>{css}</style>
</head>
<body>
	<header>Hello World!</header>
</body>
</html>"#
	);

	// write the html for inspection
	fs_ext::write(
		AbsPath::new_workspace_rel("target/examples/style/index.html")?,
		&html,
	)?;

	Response::ok_body(html, MediaType::Html).xok()
}
