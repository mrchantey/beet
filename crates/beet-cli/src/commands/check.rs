use crate::prelude::*;
use beet::prelude::*;

/// Lints a package's routes: compiles the package and activates its entry,
/// held inert so its servers stay down, then runs the render-diagnostics pass
/// over every static route, answering every diagnostic it found and exiting
/// NON-ZERO if any is an error.
///
/// This is the no-code "type-checker": it recovers the guarantees a markup entry
/// loses without a compiler, an unknown `<Tag/>`, a broken internal `href`, an
/// unknown class, and gates CI on them.
///
/// It names the version `beet release` would take now and each change to what
/// a dependent relies on, warning where that is a break from the newest
/// release this package's `.beet/pds/` holds, in its space or published.
///
/// The report is the answer, on stdout in the format the request accepts
/// ([`DataPage`]): markdown piped, a terminal's ANSI, and with
/// `--accept=application/json` the list of [`Diagnostic`]s, each `{ kind,
/// severity, message, position, route }`, an empty list for a clean package.
/// It is said there alone, a command line logging none of it
/// ([`AnswersMistakes`]).
///
/// ```sh
/// beet check examples/beetmania                           # exit 0 if clean, non-zero on an error
/// beet check examples/beetmania --accept=application/json # the diagnostics as data
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
#[require(AnswersMistakes)]
pub async fn Check(
	package: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<DataPage<Vec<Diagnostic>>> {
	let root = package.load(&cx.caller).await?;
	let mut report = CheckReport::check_routes(&cx.world(), root).await?;
	report.check_release(&cx.world(), root).await;
	// an error-level diagnostic fails the command (non-zero exit); a clean
	// run, or warnings only, succeeds
	let status = match report.has_errors() {
		true => StatusCode::UNPROCESSABLE_CONTENT,
		false => StatusCode::OK,
	};
	let scene = summary(&report);
	DataPage::new(&cx.caller, scene, report.diagnostics)
		.await?
		.with_answer_status(status)
		.xok()
}

/// The report as a person reads it: a count, each problem on a line of its own
/// over every place it is in, then the release the package would be.
fn summary(report: &CheckReport) -> impl Bundle {
	let summary = format!(
		"checked {} routes: {} error(s), {} warning(s)",
		report.checked.len(),
		report.error_count(),
		report.warn_count(),
	);
	let lines = report
		.problems()
		.iter()
		.map(|problem| {
			let places = problem
				.places()
				.into_iter()
				.map(|place| rsx! { <li>{place}</li> })
				.collect::<Vec<_>>();
			match places.is_empty() {
				true => rsx! { <li>{problem.heading()}</li> }.any_bundle(),
				false => rsx! { <li>{problem.heading()}<ul>{places}</ul></li> }
					.any_bundle(),
			}
		})
		.collect::<Vec<_>>();
	let release = report.release.as_ref().map(|release| match release {
		Ok(next) => next_release(next).any_bundle(),
		Err(why) => {
			rsx! { <p>{format!("no version to release it at: {why}")}</p> }
				.any_bundle()
		}
	});
	rsx! {
		<>
			<p>{summary}</p>
			<ul>{lines}</ul>
			{release}
		</>
	}
}

/// The release a package would be, made now, then each change to what a
/// dependent relies on.
pub(crate) fn next_release(next: &NextRelease) -> impl Bundle + use<> {
	let changes = next
		.basis
		.changes()
		.iter()
		.map(|change| rsx! { <li>{change.to_string()}</li> })
		.collect::<Vec<_>>();
	rsx! {
		<>
			<p>{format!("if released now: {next}")}</p>
			<ul>{changes}</ul>
		</>
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Render `req` through a host carrying only the [`Check`] route, returning the
	/// response (so a test can assert the status that drives the exit code).
	async fn run(req: Request) -> Response {
		let mut world = crate::commands::render_world();
		let host = world
			.spawn((Router, children![route::new("check", Check)]))
			.id();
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

	/// REGRESSION: a build without the `factory` feature called every file
	/// holding an `[AgentSession]` wrong. A name of a feature left out is said
	/// once over its files, as no mistake of theirs, and a misspelled one says
	/// what it means.
	#[beet::test]
	async fn tells_a_feature_left_out_from_a_mistake() {
		let site = crate::commands::clean_site();
		for (path, table) in [
			("about", "Lantern"),
			("index", "Lantern"),
			("typo", "DocMta"),
		] {
			fs_ext::write(
				site.path().join(format!("routes/{path}.md")),
				format!("+++\ntitle = \"Page\"\n\n[{table}]\n+++\n\n# Page"),
			)
			.unwrap();
		}
		let mut world = crate::commands::render_world();
		world.spawn(
			CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
				.with_graph(&[("default", &[]), ("lamps", &[])])
				.with_names("lamps Lantern")
				.with_skip_prefix(),
		);
		let host = world
			.spawn((Router, children![route::new("check", Check)]))
			.id();
		let response = call_tokens(
			&mut world,
			host,
			&["check", &site.path().to_string()],
			MediaType::Text,
		)
		.await;
		response.status().is_success().xpect_false();
		let answer = response.text().await.unwrap();
		answer
			.as_str()
			.xpect_contains("2 error(s)")
			.xpect_contains("The name is right: it needs the feature `lamps`")
			.xpect_contains("`cargo install --locked app --features=lamps`")
			.xpect_contains("[/about] routes/about.md:")
			.xpect_contains("[/] routes/index.md:")
			.xpect_contains(
				"this runtime has no `DocMta`, so it does nothing here, did you mean `DocMeta`?",
			);
		answer.matches("no `Lantern`").count().xpect_eq(1);
	}

	/// REGRESSION: a mistake was said as its package loaded and again as it was
	/// checked, beside the answer. A launch for `check` logs none of them, and
	/// one for any other command still does.
	#[beet::test]
	async fn a_command_answering_mistakes_logs_none() {
		let site = crate::commands::clean_site();
		fs_ext::write(
			site.path().join("main.bsx"),
			r#"<Router>
	<Route path="check" {Check}/>
	<RoutesFolder src="routes"/>
</Router>"#,
		)
		.unwrap();
		for (command, is_held) in [("check/.", true), ("about", false)] {
			let mut world = crate::commands::render_world();
			world
				.resource::<AppTypeRegistry>()
				.write()
				.register::<Check>();
			let store = BlobStore::new(FsStore::new(site.path().clone()));
			let command =
				command.split('/').map(SmolStr::new).collect::<Vec<_>>();
			world
				.run_async_local_then(async move |world: AsyncWorld| {
					entry_build::load_launch(
						&world,
						&ResolvedEntry::source(store, fwd_path!("main.bsx")),
						BlobCache::new(BlobStore::temp()),
						false,
						&command,
					)
					.await
				})
				.await
				.unwrap();
			world.resource::<MistakeLog>().is_held().xpect_eq(is_held);
		}
	}

	/// `check` of `site` answering JSON: its status and its diagnostics.
	async fn check_json(site: &TempDir) -> (StatusCode, Value) {
		let mut world = crate::commands::render_world();
		let host = world
			.spawn((Router, children![route::new("check", Check)]))
			.id();
		check_json_on(&mut world, host, site).await
	}

	/// `check` of `site` on `host` answering JSON: its status and its
	/// diagnostics.
	async fn check_json_on(
		world: &mut World,
		host: Entity,
		site: &TempDir,
	) -> (StatusCode, Value) {
		let response = call_tokens(
			world,
			host,
			&["check", &site.path().to_string()],
			MediaType::Json,
		)
		.await;
		let status = response.status();
		let json = response.text().await.unwrap();
		(status, Value::parse_json(&json).unwrap())
	}

	/// Run `tokens` on `host` accepting `accept`, answering the response.
	async fn call_tokens(
		world: &mut World,
		host: Entity,
		tokens: &[&str],
		accept: MediaType,
	) -> Response {
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse_tokens(
					tokens.iter().map(|token| SmolStr::from(*token)),
				))
				.with_header::<header::Accept>(vec![accept]),
			)
			.await
			.unwrap()
	}

	/// A clean package answers an empty list as JSON, and exits 0.
	#[beet::test]
	async fn answers_a_clean_package_as_an_empty_list() {
		let (status, diagnostics) =
			check_json(&crate::commands::clean_site()).await;
		status.is_success().xpect_true();
		diagnostics.xpect_eq(Value::List(default()));
	}

	/// A broken internal href answers as JSON on stdout, naming where it was
	/// written, and fails the command.
	#[beet::test]
	async fn answers_a_broken_href_as_json() {
		let site = crate::commands::clean_site();
		fs_ext::write(
			site.path().join("routes/about.md"),
			"+++\ntitle = \"About\"\n+++\n\n# About\n\nSee [nowhere](/nowhere).",
		)
		.unwrap();
		let (status, diagnostics) = check_json(&site).await;
		status.is_success().xpect_false();
		let diagnostic = diagnostics.as_list().unwrap()[0].as_map().unwrap();
		diagnostic
			.get("kind")
			.unwrap()
			.xpect_eq(Value::str("BrokenHref"));
		diagnostic
			.get("position")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_starts_with("routes/about.md:7:");
	}

	/// A patch reaching its entity by the counted key `Router.0`, its source
	/// then moved, answers `PositionalPatch` as JSON at `Warn`, and exits 0.
	#[beet::test]
	async fn answers_a_positional_patch_as_a_warning() {
		let site = crate::commands::clean_site();
		let main = site.path().join("main.bsx");
		let source = format!(
			r#"<Package name="clean"/>{}"#,
			fs_ext::read_to_string(&main).unwrap()
		);
		fs_ext::write(&main, &source).unwrap();
		let (mut world, host) =
			crate::commands::compile::test::package_world(site.path());
		call_tokens(
			&mut world,
			host,
			&[
				"edits/set",
				"main.bsx#0/Router.0/org.beet.ui#theme",
				r##"--value={"color":"#1f4a9c"}"##,
			],
			MediaType::Text,
		)
		.await
		.status()
		.is_success()
		.xpect_true();
		fs_ext::write(&main, source.replace("Clean Site", "Moved Site"))
			.unwrap();

		let (status, diagnostics) =
			check_json_on(&mut world, host, &site).await;
		status.is_success().xpect_true();
		let positional = diagnostics
			.as_list()
			.unwrap()
			.iter()
			.map(|diagnostic| diagnostic.as_map().unwrap())
			.find(|diagnostic| {
				diagnostic.get("kind").ok()
					== Some(&Value::str("PositionalPatch"))
			})
			.unwrap();
		positional
			.get("severity")
			.unwrap()
			.xpect_eq(Value::str("Warn"));
		positional
			.get("message")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_contains("the counted key `Router.0`");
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

	/// Every reflected relationship the binary's capabilities register is
	/// marked `#[reflect(Relationship)]`, which a scene resolves a removal by:
	/// an unmarked one leaves the entities related to a removed one behind.
	#[beet::test]
	fn every_reflected_relationship_is_marked() {
		use beet::exports::bevy::ecs::relationship::RelationshipAccessor;
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, BsxDefaultsPlugin, RouterPlugin));
		#[cfg(feature = "thread")]
		app.add_plugins(ThreadUiPlugin);
		#[cfg(feature = "infra")]
		app.add_plugins(InfraPlugin);
		let world = app.world_mut();
		let reflected = world
			.resource::<AppTypeRegistry>()
			.read()
			.iter()
			.filter_map(|registration| {
				let path = registration.type_info().type_path();
				let component = registration.data::<ReflectComponent>()?;
				path.starts_with("beet").then(|| {
					(
						path,
						component.clone(),
						registration.data::<ReflectRelationship>().is_some(),
					)
				})
			})
			.collect::<Vec<_>>();
		// all registered before any is read: a relationship knows itself only
		// once its target is registered too
		let ids = reflected
			.iter()
			.map(|(_, component, _)| component.register_component(world))
			.collect::<Vec<_>>();
		let (marked, unmarked): (Vec<_>, Vec<_>) = reflected
			.into_iter()
			.zip(ids)
			.filter(|(_, id)| {
				matches!(
					world
						.components()
						.get_info(*id)
						.unwrap()
						.relationship_accessor(),
					Some(RelationshipAccessor::Relationship { .. })
				)
			})
			.map(|((path, _, is_marked), _)| (path, is_marked))
			.partition(|(_, is_marked)| *is_marked);
		unmarked
			.into_iter()
			.map(|(path, ..)| path)
			.collect::<Vec<_>>()
			.xpect_eq(Vec::<&str>::new());
		// registered before its target, so the reading above misses none for its
		// order
		marked
			.iter()
			.any(|(path, ..)| path.ends_with("::ControlOf"))
			.xpect_true();
	}
}
