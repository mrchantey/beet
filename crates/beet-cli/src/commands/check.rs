use crate::prelude::*;
use beet::prelude::*;

/// Lints a package's routes: compiles the package and activates its entry,
/// held inert so its servers stay down, then runs the render-diagnostics pass
/// over every static route, printing a summary and exiting NON-ZERO if any
/// error-level diagnostic fired.
///
/// This is the no-code "type-checker": it recovers the guarantees a markup entry
/// loses without a compiler — an unknown `<Tag/>`, a broken internal `href`, an
/// unknown class — and gates CI on them.
///
/// ```sh
/// beet check examples/beetmania   # exit 0 if clean, non-zero on an error
/// ```
#[action(route = "check/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Check(
	package_params: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let root = package_params
		.load(&cx.caller, &package_arg(&cx.input)?)
		.await?;
	let report = CheckReport::check_routes(&cx.world(), root).await?;

	// surface every diagnostic loudly through the log facade, then summarize.
	report.log();
	let summary = format!(
		"checked {} routes: {} error(s), {} warning(s)\n",
		report.checked.len(),
		report.error_count(),
		report.warn_count(),
	);

	// an error-level diagnostic fails the command (non-zero exit); a clean run (or
	// warnings only) succeeds.
	if report.has_errors() {
		Response::status_text(StatusCode::INTERNAL_SERVER_ERROR, summary).xok()
	} else {
		Response::ok_text(summary).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Render `req` through a host carrying only the [`Check`] route, returning the
	/// response (so a test can assert the status that drives the exit code).
	async fn run(req: Request) -> Response {
		let mut world = crate::commands::render_world();
		let host = world.spawn((Router, children![Check])).id();
		world
			.entity_mut(host)
			.call::<Request, Response>(
				req.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
			.unwrap()
	}

	/// `beet check` over a clean site succeeds (a 2xx status → exit 0) and
	/// reports the routes it scanned.
	#[beet::test]
	async fn checks_clean_site() {
		let site = crate::commands::clean_site();
		let args = CliArgs::parse(&format!("check {}", site.path()));
		let response = run(Request::from_cli_args(args)).await;
		// a clean site is a success status, so the CLI exits 0.
		response.status().is_success().xpect_true();
		response
			.unwrap_str()
			.await
			.as_str()
			.xpect_contains("checked")
			.xpect_contains("0 error(s)");
	}

	/// A no-code site uses the beet_ui widgets (`<Form>`/`<Header>`/`<Sidebar>`/…) as live
	/// tags resolved by name against the template registry at build time. The render
	/// world mirrors `BeetPlugins`, which links the widget library, so each widget tag
	/// resolves to a registered template rather than failing with "no template registered
	/// for tag `Form`". Guards the capability-library gap that left widget sites
	/// unrenderable: without the linked library these lookups return `None` and every
	/// widget page is an error.
	#[beet::test]
	fn render_world_registers_ui_widgets() {
		let world = crate::commands::render_world();
		let registry = world.resource::<AppTypeRegistry>();
		// the widget tags a no-code site relies on each resolve to a registered template
		// (the `Some` the build path needs; `None` is the Finding-A failure). `Button` is
		// deliberately omitted: its short path collides with bevy_ui's `Button` under the
		// `bevy_default` render stack the `winit` feature pulls, a separate ambiguity from
		// this library-registration gap.
		for tag in ["Form", "Header", "Sidebar", "Table", "Footer", "TextField"]
		{
			ValueSchema::template_by_name(registry, tag)
				.is_some()
				.xpect_true();
		}
		// a genuinely unknown tag still resolves to nothing, so the guard is meaningful.
		ValueSchema::template_by_name(registry, "Nonexistent")
			.is_some()
			.xpect_false();
	}
}
