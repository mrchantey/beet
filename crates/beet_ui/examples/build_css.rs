use beet_core::prelude::*;
use beet_ui::prelude::style::*;

fn main() {
	App::new()
		.add_plugins((
			material::MaterialStylePlugin,
			LogPlugin::default(),
			|app: &mut App| {
				GlobalScope::insert(app.world_mut(), material::Theme {
					color: palettes::basic::YELLOW.into(),
					..default()
				});
			},
		))
		.add_systems(Startup, setup)
		.run();
}

fn setup(query: StyleQuery) -> Result {
	let global = query.global()?;
	let ruleset = query.rule_set(global);
	let ruleset_path =
		AbsPath::new_workspace_rel("target/examples/style/ruleset.json")
			.unwrap();

	// write the store for inspection
	let json = MediaType::Json
		.serialize_with_options(&*ruleset, SerializeOptions { pretty: true })?;
	fs_ext::write(&ruleset_path, json)?;
	info!("Ruleset written to: {}", ruleset_path);

	let css = query.build_css(
		global,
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

	let html_path =
		AbsPath::new_workspace_rel("target/examples/style/index.html").unwrap();

	// write the html for inspection
	fs_ext::write(&html_path, &html)?;

	info!("HTML written to: {}", html_path);
	Ok(())
}
