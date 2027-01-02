//! The route driver behind `beet check`, `export-pdf` and the `--watch` dev
//! serve: render every static route's content into a persistent tree, run
//! [`render_diagnostics`] over it and check its [`DocMeta`] against the
//! [`DocMetaRules`], and aggregate the results, then, for the
//! whole-document pass, check every derived file the document declares.
//!
//! Each scene route's own `Action<Request, PageRequest>` builds its content
//! through the template substrate, so the built tree, incl any [`TemplateError`]
//! the build rode, is there to scan. Cleanup then mirrors [`LivePage::respond`]:
//! only the route's [`DespawnAfterRender`] ephemerals are despawned, never the
//! `content` entity, which for a [`FixedPage`] is the persistent [`RouteTree`]
//! node that every later request reuses.
//!
//! A [`Layout`] is chrome around every route beneath it, so it is built and
//! scanned once, around the first of the routes checked.

use super::render_diagnostics::DiagnosticsQuery;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::DocMeta;
use beet_core::prelude::DocMetaRules;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::RuleSet;
use beet_ui::style::StyleQuery;
use std::sync::Arc;

/// The outcome of a [`CheckReport::check_routes`] pass: every [`Diagnostic`] collected across
/// the site's routes, with convenience accessors for the gated entry points.
#[derive(Debug, Clone, Default)]
pub struct CheckReport {
	/// Every diagnostic found, route context attached.
	pub diagnostics: Vec<Diagnostic>,
	/// The static route paths that were rendered and scanned.
	pub checked: Vec<FwdPath>,
	/// The release the package would be, made now, or why none can be named,
	/// where [`check_release`](Self::check_release) asked.
	#[cfg(feature = "compile")]
	pub release: Option<Result<NextRelease, String>>,
}

impl CheckReport {
	/// Whether any [`Error`](DiagnosticSeverity::Error)-level diagnostic fired, ie whether a
	/// gated entry point should exit non-zero.
	pub fn has_errors(&self) -> bool {
		self.diagnostics.iter().any(Diagnostic::is_error)
	}

	/// The problems its diagnostics are of, each said once over every place it
	/// is in.
	pub fn problems(&self) -> Vec<Problem<'_>> {
		Problem::of(&self.diagnostics)
	}

	/// The number of error-level [`problems`](Self::problems).
	pub fn error_count(&self) -> usize { self.count(DiagnosticSeverity::Error) }

	/// The number of warning-level [`problems`](Self::problems).
	pub fn warn_count(&self) -> usize { self.count(DiagnosticSeverity::Warn) }

	/// The number of [`problems`](Self::problems) at `severity`.
	fn count(&self, severity: DiagnosticSeverity) -> usize {
		self.problems()
			.iter()
			.filter(|problem| problem.severity() == severity)
			.count()
	}

	/// Log every problem through the `log` facade at its severity level.
	pub fn log(&self) {
		for problem in self.problems() {
			problem.log();
		}
	}
}

/// A check of a package that a plugin adds to [`CheckReport::check_routes`],
/// for a mistake only that plugin can see, installed by value:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_router::prelude::*;
/// # use beet_scene::prelude::*;
/// /// Every package has a readme.
/// fn has_readme(package: &LoadedPackage) -> Vec<String> {
/// 	match package.files().0.contains_key(&fwd_path!("README.md")) {
/// 		true => Vec::new(),
/// 		false => vec!["the package has no `README.md`".into()],
/// 	}
/// }
///
/// let mut app = App::new();
/// app.install(PackageCheck(has_readme));
/// ```
///
/// It answers a message for each mistake, naming the file it is in, each a
/// [`PackageCheck`](DiagnosticKind::PackageCheck) diagnostic. What the
/// package's compile refused is reported already, so is not its to repeat.
#[derive(Debug, Clone, Copy)]
pub struct PackageCheck(pub fn(&LoadedPackage) -> Vec<String>);

/// A check of each page as it was built that a plugin adds to
/// [`CheckReport::check_routes`], for what only a built page shows. It is given
/// the page's root, and answers each thing its author should know in plain
/// words, which the report names the page beside. Installed by value,
/// `app.install(PageCheck(func))`.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_router::prelude::*;
/// fn is_empty(world: &mut World, page: Entity) -> Vec<String> {
/// 	world
/// 		.get::<Children>(page)
/// 		.is_none()
/// 		.then(|| "the page is empty".to_string())
/// 		.into_iter()
/// 		.collect()
/// }
/// # let mut app = App::new();
/// app.install(PageCheck(is_empty));
/// ```
#[derive(Debug, Clone, Copy)]
pub struct PageCheck(pub fn(&mut World, Entity) -> Vec<String>);

/// Every [`PageCheck`] installed, in order.
#[derive(Debug, Default, Clone, Resource)]
struct PageChecks(Vec<PageCheck>);

impl Installer for PageCheck {
	fn install(self, app: &mut App) {
		app.world_mut()
			.get_resource_or_init::<PageChecks>()
			.0
			.push(self);
	}
}

/// Every [`PackageCheck`] installed, in order.
#[derive(Debug, Default, Resource)]
struct PackageChecks(Vec<PackageCheck>);

impl Installer for PackageCheck {
	fn install(self, app: &mut App) {
		app.world_mut()
			.get_resource_or_init::<PackageChecks>()
			.0
			.push(self);
	}
}

/// Triggered once the `--watch` dev loop has logged a pass over every router,
/// after its launch settles and after each package reload, carrying every
/// [`Diagnostic`] the pass found: what a surface naming the loop's problems
/// reads.
#[derive(Debug, Clone, Event)]
pub struct RoutesChecked(pub CheckReport);

/// Which static routes [`CheckReport::check_routes_in`] checks.
#[derive(Debug, Clone)]
pub enum RouteSelection {
	/// Every one.
	All,
	/// Every one with no [`RouteFindings`], the findings of those with some
	/// joining it: a pass over every page going on from where another ended.
	Unchecked,
	/// These alone.
	Only(HashSet<Entity>),
}

/// How many routes a pass checks before it lets a frame end. A rest takes a
/// millisecond or two: after every route of two thousand that is 3 to 5 seconds
/// more on a pass of a minute, and after ten it is lost in the noise.
const ROUTES_A_FRAME: usize = 10;

/// On a route, what its last check found, so a pass over every page that was
/// cancelled goes on rather than starting over
/// ([`RouteSelection::Unchecked`]). A route a reload spawned again has none, and
/// a change backing no page directly takes it from every route.
#[derive(Debug, Clone, Component)]
pub struct RouteFindings(pub Vec<Diagnostic>);

/// Run [`CheckReport::check_routes_in`] over every router in the world, log
/// each [`Diagnostic`] loudly and announce the pass as [`RoutesChecked`], the
/// dev-serve surfacing path: once a watched launch settles and after each
/// package reload, every render problem prints to the console at its
/// severity.
///
/// A best-effort console pass: a router that fails to scan is logged and skipped
/// rather than aborting, so a transient build error never kills the dev loop.
pub(crate) async fn log_all_render_diagnostics(
	world: &AsyncWorld,
	routes: RouteSelection,
) {
	let routers = world
		.with(|world: &mut World| {
			world
				.query_filtered::<Entity, With<RouteTree>>()
				.iter(world)
				.collect::<Vec<_>>()
		})
		.await;
	let mut pass = CheckReport::default();
	for router in routers {
		match CheckReport::check_routes_in(world, router, routes.clone()).await
		{
			Ok(report) => {
				report.log();
				pass.diagnostics.extend(report.diagnostics);
				pass.checked.extend(report.checked);
			}
			Err(error) => error!("render-diagnostics scan failed: {error}"),
		}
	}
	world
		.with(move |world: &mut World| world.trigger(RoutesChecked(pass)))
		.await;
}

impl CheckReport {
	/// Render every static route under `root`, run `render_diagnostics` over each
	/// built content tree, and return the aggregated [`CheckReport`].
	///
	/// `root` is whatever the caller holds: `beet check` and the exports pass the
	/// loaded entry root, the dev serve one router at a time. [`RouteTree::of`]
	/// resolves the tree from either.
	///
	/// A route is checked when its path is fully static and its method is `GET`,
	/// so the scan covers exactly the pages a site serves at a fixed address. The [`RenderDiagnostics`] config is read from the world (defaulting
	/// when absent); the [`RuleSet`] is re-read per route *after* its build, so a
	/// an `inline_class!` rule a route registers at build time is matched rather
	/// than flagged unknown.
	///
	/// The pass opens on `root`'s own structure: an unresolvable tag or spread
	/// loads held in an [`Unregistered`] in every binary, so this, run by a
	/// binary that registers everything, is where the typo it might be surfaces
	/// as an error. It closes on the derived files the document declares, each
	/// missing or stale one a diagnostic, on the files of an output folder
	/// its package names before they are made, and on what its package's
	/// compile warns of, ie a patch whose source changed under it, which a
	/// narrowed pass skips since no page edit changes them, on what each
	/// [`PackageCheck`] finds wrong with that package, on each role a
	/// collection grants a verb to that the package's account lacks, where
	/// that account can be asked, on each folder left without a backup for
	/// who would read it, on the saved entries its lists' fields leave behind
	/// where they are kept on this machine, and on the binary's registry, two stored types naming one def id an error.
	pub async fn check_routes(
		world: &AsyncWorld,
		root: Entity,
	) -> Result<CheckReport> {
		let mut report =
			Self::check_routes_in(world, root, RouteSelection::All).await?;
		report
			.diagnostics
			.extend(world.with(registry_diagnostics).await);
		report
			.diagnostics
			.extend(derived_file_diagnostics(world, root).await?);
		report.diagnostics.extend(
			world
				.with(move |world: &mut World| package_diagnostics(world, root))
				.await?,
		);
		#[cfg(feature = "dag_cbor")]
		report
			.diagnostics
			.extend(role_diagnostics(world, root).await?);
		#[cfg(feature = "dag_cbor")]
		report
			.diagnostics
			.extend(backup_diagnostics(world, root).await?);
		#[cfg(all(feature = "compile", feature = "json", feature = "std"))]
		report
			.diagnostics
			.extend(entry_diagnostics(world, root).await?);
		#[cfg(feature = "dag_cbor")]
		report.diagnostics.extend(
			world
				.with(move |world: &mut World| {
					publication_diagnostics(world, root)
				})
				.await?,
		);
		Ok(report)
	}

	/// Name the release the package linked at `root` would be, made now
	/// ([`PackageReleaser::preview`]), a
	/// [`BreakingRelease`](DiagnosticKind::BreakingRelease) diagnostic where
	/// it breaks from the newest. A release that cannot be named, ie one
	/// whose dependency cannot be reached, is said and is no diagnostic,
	/// since the package serves. A linked release is what it is, so names
	/// none.
	#[cfg(feature = "compile")]
	pub async fn check_release(&mut self, world: &AsyncWorld, root: Entity) {
		let Some((parsers, config, linked)) = world
			.with(move |world: &mut World| {
				let linked = world.get::<LinkedPackage>(root)?.clone();
				let config = world
					.get_resource::<RenderDiagnostics>()
					.cloned()
					.unwrap_or_default();
				(DocParsers::of(world), config, linked).xsome()
			})
			.await
		else {
			return;
		};
		if !matches!(linked.package().variant(), PackageVariant::Branch(_)) {
			return;
		}
		let loader = linked.loader();
		let next = PackageReleaser::new(parsers, loader.pds().clone())
			.with_directory(loader.directory().clone())
			.preview(linked.package().record())
			.await
			.map_err(|err| err.to_string());
		let severity = config.severity(DiagnosticKind::BreakingRelease);
		if severity != DiagnosticSeverity::Off
			&& let Ok(next) = &next
			&& let Some(newest) = next.basis.breaks_from()
		{
			self.diagnostics.push(Diagnostic::new(
				DiagnosticKind::BreakingRelease,
				severity,
				format!(
					"released now it is {next}, which a dependent requiring \
					 `^{newest}` never takes: {}",
					next.basis
						.changes()
						.iter()
						.filter(|change| change.level == ReleaseLevel::Break)
						.map(|change| format!(
							"{} {}",
							change.subject, change.change
						))
						.collect::<Vec<_>>()
						.join("; ")
				),
			));
		}
		self.release = Some(next);
	}

	/// [`Self::check_routes`] narrowed to `routes`: a content reload knows which files changed, so a
	/// markdown edit re-checks its one page rather than the whole site.
	///
	/// Each route is checked by its own world task (see `check_route`), so a
	/// caller cancelled mid-pass (a reload tail superseded by the next reload)
	/// never orphans a build: the route in flight finishes and cleans up on its
	/// own, and the cancellation lands between routes.
	///
	/// It stands aside between routes while a package follows a change to its
	/// store ([`PackageWatchPlugin::settle`]), so an edit made during a long
	/// pass shows as soon as one made after it. It lets a frame end every few
	/// routes too: pages all in memory are awaited at once, and a pass over
	/// thousands of them in one frame holds off every other task, its world
	/// left with room for each component the pages removed.
	pub async fn check_routes_in(
		world: &AsyncWorld,
		root: Entity,
		routes: RouteSelection,
	) -> Result<CheckReport> {
		// the static GET routes worth checking, plus the route tree + config snapshot
		// every per-route scan validates against, the document's own inert tags
		// and the discovered files that failed to become routes.
		let (route_entities, layouts, route_tree, config, unserved) = world
			.with(move |world: &mut World| -> Result<_> {
				let route_tree = RouteTree::of(world, root)?.clone();
				let config = world
					.get_resource::<RenderDiagnostics>()
					.cloned()
					.unwrap_or_default();
				let route_entities = route_tree
					.flatten_nodes()
					.into_iter()
					.filter(|node| {
						checkable(node)
							&& match &routes {
								RouteSelection::Only(routes) => {
									routes.contains(&node.entity)
								}
								_ => true,
							}
					})
					.map(|node| {
						let checked = match &routes {
							RouteSelection::Unchecked => {
								world.get::<RouteFindings>(node.entity).cloned()
							}
							_ => None,
						};
						let path = node.path.annotated_path().clone();
						(node.entity, path, checked)
					})
					.collect::<Vec<_>>();
				let mut unserved = unregistered_tags(world, root, &config);
				unserved.extend(unmounted_actions(world, root, &config));
				let layouts = layouts_around(
					world,
					route_entities
						.iter()
						.map(|(entity, path, _)| (*entity, path)),
				);
				Ok((
					route_entities,
					layouts,
					Arc::new(route_tree),
					config,
					unserved,
				))
			})
			.await?;

		let mut report = CheckReport::default();
		report.diagnostics.extend(unserved);
		for (entity, path, checked) in route_entities {
			if let Some(RouteFindings(diagnostics)) = checked {
				report.diagnostics.extend(diagnostics);
				report.checked.push(path);
				continue;
			}
			PackageWatchPlugin::settle(world).await;
			let diagnostics = check_route(
				world,
				entity,
				path.clone(),
				route_tree.clone(),
				config.clone(),
			)
			.await;
			let checked = RouteFindings(diagnostics.clone());
			world
				.with(move |world: &mut World| {
					// a reload may have taken the route as it was checked
					if let Ok(mut route) = world.get_entity_mut(entity) {
						route.insert(checked);
					}
				})
				.await;
			report.diagnostics.extend(diagnostics);
			report.checked.push(path);
			if report.checked.len() % ROUTES_A_FRAME == 0 {
				// a timer, as the running frame polls a yield again
				time_ext::sleep_millis(1).await;
			}
		}
		for (layout, route, path) in layouts {
			PackageWatchPlugin::settle(world).await;
			let route_tree = route_tree.clone();
			let config = config.clone();
			report.diagnostics.extend(
				scan_apart(world, move |world| async move {
					scan_layout(&world, layout, route, path, route_tree, config)
						.await
				})
				.await,
			);
		}
		// a persistent route's content is reachable from both the document scan
		// and its own route scan; drop the routeless duplicate.
		let routed = report
			.diagnostics
			.iter()
			.filter(|diagnostic| diagnostic.route.is_some())
			.map(|diagnostic| diagnostic.message.clone())
			.collect::<HashSet<_>>();
		report.diagnostics.retain(|diagnostic| {
			diagnostic.route.is_some() || !routed.contains(&diagnostic.message)
		});
		Ok(report)
	}
}

/// A [`MalformedRegistry`](DiagnosticKind::MalformedRegistry) diagnostic
/// when the world's [`DefIds`] refuses to build, two stored types naming one
/// def id.
fn registry_diagnostics(world: &mut World) -> Vec<Diagnostic> {
	let def_ids = world.get_resource_or_init::<DefIds>().clone();
	let registry = world.resource::<AppTypeRegistry>().read();
	match def_ids.all(&registry) {
		Ok(_) => Vec::new(),
		Err(err) => vec![Diagnostic::new(
			DiagnosticKind::MalformedRegistry,
			DiagnosticSeverity::Error,
			err.to_string(),
		)],
	}
}

/// Every component held [`Unregistered`] in `root`'s subtree, as an
/// [`Unregistered`](DiagnosticKind::Unregistered) diagnostic.
///
/// Route *content* is scanned per route by [`render_diagnostics`] once it is
/// built; this covers the document's own structure, which is present from load.
fn unregistered_tags(
	world: &mut World,
	root: Entity,
	config: &RenderDiagnostics,
) -> Vec<Diagnostic> {
	let severity = config.severity(DiagnosticKind::Unregistered);
	if severity == DiagnosticSeverity::Off {
		return Vec::new();
	}
	world.with_state::<DiagnosticsQuery, _>(|query| {
		query.unregistered(root, severity)
	})
}

/// Every action under `root` answering a request at no path, as an
/// [`UnmountedAction`](DiagnosticKind::UnmountedAction) diagnostic.
fn unmounted_actions(
	world: &mut World,
	root: Entity,
	config: &RenderDiagnostics,
) -> Vec<Diagnostic> {
	let severity = config.severity(DiagnosticKind::UnmountedAction);
	if severity == DiagnosticSeverity::Off {
		return Vec::new();
	}
	world.with_state::<(RouteTreeBuilder, SourceQuery), _>(
		|(routes, sources)| {
			routes
				.unmounted(root)
				.into_iter()
				.map(|(entity, name)| {
					let message = match sources.tag(entity) {
						Some(tag) => format!(
							"`<{tag}>` answers a request at no path and no route runs it: mount it, `<Route path=\"..\" {{{tag}}}/>`"
						),
						None => format!(
							"the action `{name}` answers a request at no path and no route runs it: spread it on the route mounting it"
						),
					};
					Diagnostic::new(
						DiagnosticKind::UnmountedAction,
						severity,
						message,
					)
					.with_position(sources.position(entity))
				})
				.collect()
		},
	)
}

/// A [`MissingDerivedFile`](DiagnosticKind::MissingDerivedFile),
/// [`UnwrittenDerivedFile`](DiagnosticKind::UnwrittenDerivedFile) or
/// [`StaleDerivedFile`](DiagnosticKind::StaleDerivedFile) diagnostic for each
/// derived file declared under `root` that is not fresh in the store it
/// resolves by ancestry, naming the verb that writes one when it declares it.
async fn derived_file_diagnostics(
	world: &AsyncWorld,
	root: Entity,
) -> Result<Vec<Diagnostic>> {
	let (config, derivations) = world
		.with(move |world: &mut World| -> Result<_> {
			let config = world
				.get_resource::<RenderDiagnostics>()
				.cloned()
				.unwrap_or_default();
			let derivations = Derivation::declared(world, root)
				.into_iter()
				.map(|entity| {
					world
						.with_state::<(Query<&Derivation>, AncestorQuery<&BlobStore>), _>(
							|(derivations, stores)| {
								(
									entity,
									derivations.get(entity)?.clone(),
									stores.get(entity)?.clone(),
								)
									.xok()
							},
						)
				})
				.collect::<Result<Vec<_>>>()?;
			(config, derivations).xok()
		})
		.await?;
	let mut diagnostics = Vec::new();
	for (entity, derivation, store) in derivations {
		let path = &derivation.path;
		let freshness = Derivation::fresh(world, entity, &store).await?;
		let (kind, message) = match (freshness, &derivation.written_by) {
			(Freshness::Fresh, _) => continue,
			(Freshness::Missing, Some(verb)) => (
				DiagnosticKind::UnwrittenDerivedFile,
				format!(
					"derived file `{path}` is not written yet: `{verb}` writes \
					 it, and the site serves without it until then"
				),
			),
			(Freshness::Missing, None) => (
				DiagnosticKind::MissingDerivedFile,
				format!(
					"derived file `{path}` is missing: `<Derive/>` makes it, \
					 and the site serves without it until then"
				),
			),
			// an incomplete set serves broken links until it is derived again
			(Freshness::OutputMissing(output), _) => (
				DiagnosticKind::MissingDerivedFile,
				format!(
					"derived file `{path}` is incomplete, output `{output}` \
					 is missing: `<Derive/>` makes it again"
				),
			),
			(stale, Some(verb)) => (
				DiagnosticKind::StaleDerivedFile,
				format!(
					"derived file `{path}` is stale: {stale}, `{verb}` refreshes it"
				),
			),
			(stale, None) => (
				DiagnosticKind::StaleDerivedFile,
				format!("derived file `{path}` is stale: {stale}"),
			),
		};
		match config.severity(kind) {
			DiagnosticSeverity::Off => {}
			severity => {
				diagnostics.push(Diagnostic::new(kind, severity, message))
			}
		}
	}
	diagnostics.xok()
}

/// A [`RefusedBackup`](DiagnosticKind::RefusedBackup) diagnostic for each
/// folder of the package at `root` whose backup somebody it refuses would
/// read, saying what to write, and for each of which that cannot be told,
/// which is then backed up no more than those.
#[cfg(feature = "dag_cbor")]
async fn backup_diagnostics(
	world: &AsyncWorld,
	root: Entity,
) -> Result<Vec<Diagnostic>> {
	let severity = world
		.with(|world: &mut World| {
			world
				.get_resource::<RenderDiagnostics>()
				.cloned()
				.unwrap_or_default()
				.severity(DiagnosticKind::RefusedBackup)
		})
		.await;
	let mut diagnostics = Vec::new();
	if severity == DiagnosticSeverity::Off {
		return diagnostics.xok();
	}
	for folder in BackupReaders::of_package(world, root).await? {
		match folder.check().await {
			Err(err)
				if folder.is_kept()
					|| err.downcast_ref::<BackupRefused>().is_some() =>
			{
				diagnostics.push(Diagnostic::new(
					DiagnosticKind::RefusedBackup,
					severity,
					err.to_string(),
				))
			}
			_ => {}
		}
	}
	diagnostics.xok()
}

/// An [`EntriesLeft`](DiagnosticKind::EntriesLeft) diagnostic for each field
/// the saved entries of a list of the package at `root` no longer fit.
#[cfg(all(feature = "compile", feature = "json", feature = "std"))]
async fn entry_diagnostics(
	world: &AsyncWorld,
	root: Entity,
) -> Result<Vec<Diagnostic>> {
	let severity = world
		.with(|world: &mut World| {
			world
				.get_resource::<RenderDiagnostics>()
				.cloned()
				.unwrap_or_default()
				.severity(DiagnosticKind::EntriesLeft)
		})
		.await;
	if severity == DiagnosticSeverity::Off {
		return Ok(Vec::new());
	}
	PackageEntries::check(world, root)
		.await?
		.into_iter()
		.map(|left| {
			Diagnostic::new(
				DiagnosticKind::EntriesLeft,
				severity,
				left.to_string(),
			)
		})
		.collect::<Vec<_>>()
		.xok()
}

/// An [`UnknownRole`](DiagnosticKind::UnknownRole) diagnostic for each role
/// the package linked at `root` grants a verb to and its account lacks. The
/// account is asked, so a package given none, and one whose account is out
/// of reach or lets this runtime read no roles, warns of nothing.
#[cfg(feature = "dag_cbor")]
async fn role_diagnostics(
	world: &AsyncWorld,
	root: Entity,
) -> Result<Vec<Diagnostic>> {
	let (severity, granted, space) = world
		.with(move |world: &mut World| -> Result<_> {
			let severity = world
				.get_resource::<RenderDiagnostics>()
				.cloned()
				.unwrap_or_default()
				.severity(DiagnosticKind::UnknownRole);
			let Some(linked) = world.get::<LinkedPackage>(root) else {
				return Ok((severity, Vec::new(), None));
			};
			let granted = linked
				.package()
				.body()
				.try_get::<Collections>()?
				.unwrap_or_default()
				.0
				.into_iter()
				.filter(CollectionDecl::is_package_kept)
				.flat_map(|decl| {
					decl.grants
						.roles()
						.into_iter()
						.map(move |role| (decl.name.clone(), role))
				})
				.collect::<Vec<_>>();
			// the account is given above the package or, by relation, where
			// it serves its records
			let space =
				world
					.with_state::<(PackageSpaceQuery, Query<Entity, With<RecordsRoute>>), _>(
						|(spaces, routes)| {
							core::iter::once(root)
								.chain(routes.iter())
								.map(|entity| spaces.of_account(entity))
								.find(|space| !matches!(space, Ok(None)))
								.transpose()
								.map(Option::flatten)
						},
					)?;
			Ok((severity, granted, space))
		})
		.await?;
	let (false, Some(space)) = (
		granted.is_empty() || severity == DiagnosticSeverity::Off,
		space,
	) else {
		return Ok(Vec::new());
	};
	let Ok(Some(roles)) = space.space_roles().await else {
		return Ok(Vec::new());
	};
	let held = roles
		.iter()
		.map(|role| format!("`{role}`"))
		.collect::<Vec<_>>()
		.join(", ");
	granted
		.into_iter()
		.filter(|(_, role)| !roles.contains(role))
		.map(|(collection, role)| {
			Diagnostic::new(
				DiagnosticKind::UnknownRole,
				severity,
				format!(
					"`{collection}` grants a verb to `role:{role}`, which {} \
					 has no role of, so nobody holds it by that: its roles \
					 are {held} (`beet roles/set`)",
					space.did()
				),
			)
		})
		.collect::<Vec<_>>()
		.xok()
}

/// A diagnostic for each warning the compile of the package linked at
/// `root` recorded, of the kind it is ([`DiagnosticKind::from`]), ie a
/// [`MovedPatch`](DiagnosticKind::MovedPatch) for every patch whose source
/// changed under it, the count of patches the branch keeps
/// ([`KeptPatches`](DiagnosticKind::KeptPatches)), a
/// [`MissingDerivedFile`](DiagnosticKind::MissingDerivedFile) for every file
/// of an output folder its compile found named but not made yet, and what
/// each [`PackageCheck`] finds.
fn package_diagnostics(
	world: &mut World,
	root: Entity,
) -> Result<Vec<Diagnostic>> {
	let config = world
		.get_resource::<RenderDiagnostics>()
		.cloned()
		.unwrap_or_default();
	let Some(linked) = world.get::<LinkedPackage>(root) else {
		return Ok(Vec::new());
	};
	let mut diagnostics = Vec::new();
	for warning in linked
		.package()
		.body()
		.try_get::<CompileWarnings>()?
		.unwrap_or_default()
		.0
	{
		let kind = DiagnosticKind::from(&warning);
		match config.severity(kind) {
			DiagnosticSeverity::Off => {}
			severity => diagnostics.push(Diagnostic::new(
				kind,
				severity,
				warning.to_string(),
			)),
		}
	}
	let kept = config.severity(DiagnosticKind::KeptPatches);
	if kept != DiagnosticSeverity::Off
		&& let Some(patches) =
			linked.package().body().try_get::<KeptPatches>()?
	{
		diagnostics.push(Diagnostic::new(
			DiagnosticKind::KeptPatches,
			kept,
			format!(
				"the branch keeps {}, held in its space and never in its \
				 sources, so a fresh clone lacks them until they sync (`beet \
				 edits/list`)",
				patches.count()
			),
		));
	}
	let missing = config.severity(DiagnosticKind::MissingDerivedFile);
	if missing != DiagnosticSeverity::Off
		&& let Some(files) =
			linked.package().body().try_get::<MissingDerivedFiles>()?
	{
		diagnostics.extend(files.messages().map(|message| {
			Diagnostic::new(
				DiagnosticKind::MissingDerivedFile,
				missing,
				message,
			)
		}));
	}
	let found = config.severity(DiagnosticKind::PackageCheck);
	if found != DiagnosticSeverity::Off
		&& let Some(checks) = world.get_resource::<PackageChecks>()
	{
		diagnostics.extend(
			checks
				.0
				.iter()
				.flat_map(|PackageCheck(check)| check(linked.package()))
				.map(|message| {
					Diagnostic::new(
						DiagnosticKind::PackageCheck,
						found,
						message,
					)
				}),
		);
	}
	diagnostics.xok()
}

/// Whether a route node is a static `GET` page worth scanning: a fully-static
/// path whose method is `GET` (or unset), and which builds a render tree (a scene
/// route).
fn checkable(node: &ActionNode) -> bool {
	node.path.is_static()
		&& node
			.method
			.map(|method| method == HttpMethod::Get)
			.unwrap_or(true)
		&& node.is_scene()
}

/// Build one route's content into a persistent tree, scan it, then despawn its
/// ephemerals, returning the route's diagnostics.
///
/// Runs as a world task, cancellation-proof by ownership rather than by a
/// guard: the build is the route entity's own action task and completes
/// whatever becomes of this caller, and its [`DespawnAfterRender`] ephemerals
/// are only known once it resolves, so a caller cancelled mid-build (a reload
/// tail superseded by the next reload) would orphan them and no drop guard
/// could release them. The world task always reaches its cleanup instead and
/// hands the diagnostics back over a oneshot: a cancelled caller drops the
/// receiver, the route finishes and cleans up on its own, and its result goes
/// nowhere.
async fn check_route(
	world: &AsyncWorld,
	entity: Entity,
	path: FwdPath,
	route_tree: Arc<RouteTree>,
	config: RenderDiagnostics,
) -> Vec<Diagnostic> {
	scan_apart(world, move |world| async move {
		build_and_scan(&world, entity, path, route_tree, config).await
	})
	.await
}

/// What `scan` finds, run as a world task of its own so a caller cancelled
/// as it runs orphans nothing it built.
async fn scan_apart<Fut>(
	world: &AsyncWorld,
	scan: impl 'static + Send + FnOnce(AsyncWorld) -> Fut,
) -> Vec<Diagnostic>
where
	Fut: 'static + Send + Future<Output = Vec<Diagnostic>>,
{
	let (send, recv) = OnceValue::oneshot();
	world
		.run_async(move |world| async move {
			send.signal(scan(world).await);
		})
		.await;
	recv.wait().await
}

/// Each entity declaring a [`Layout`] around one of `routes`, with the first
/// of them it wraps.
fn layouts_around<'a>(
	world: &mut World,
	routes: impl IntoIterator<Item = (Entity, &'a FwdPath)>,
) -> Vec<(Entity, Entity, FwdPath)> {
	world.with_state::<AncestorQuery<(), With<Layout>>, _>(|query| {
		let mut layouts = Vec::<(Entity, Entity, FwdPath)>::new();
		for (route, path) in routes {
			for layout in query.get_entities(route) {
				if !layouts.iter().any(|(listed, ..)| *listed == layout) {
					layouts.push((layout, route, path.clone()));
				}
			}
		}
		layouts
	})
}

/// What a scan of the [`Layout`] declared at `declarer` finds, built around
/// the page `route` answers `path` with. Of no route, since each it wraps
/// shows the same.
///
/// The page's own faults are its route's to report ([`check_route`]), so one
/// that does not build leaves its layout unscanned.
async fn scan_layout(
	world: &AsyncWorld,
	declarer: Entity,
	route: Entity,
	path: FwdPath,
	route_tree: Arc<RouteTree>,
	config: RenderDiagnostics,
) -> Vec<Diagnostic> {
	let taken = world
		.with(move |world: &mut World| Retired::taken(world, route))
		.await;
	if taken {
		return Vec::new();
	}
	let Ok(PageRequest(content)) = build_page(world, route, &path).await else {
		return Vec::new();
	};
	let request = RenderRequest {
		parts: RequestParts::get(path.with_leading_slash()),
		extensions: default(),
	};
	let built =
		Layout::wrap(&world.entity(declarer), request, route, content).await;
	let layout = match built {
		Ok(layout) => layout,
		Err(error) => {
			return world
				.with(move |world: &mut World| {
					despawn_ephemerals(world, content);
					// a reload took what it was declared at
					if Retired::taken(world, declarer) {
						return Vec::new();
					}
					match config.severity(DiagnosticKind::Unregistered) {
						DiagnosticSeverity::Off => Vec::new(),
						severity => vec![Diagnostic::new(
							DiagnosticKind::Unregistered,
							severity,
							format!("failed to build layout: {error}"),
						)],
					}
				})
				.await;
		}
	};
	// one still arriving is scanned as it stands
	TemplatePending::settle_tree_before(&world.entity(layout), PAGE_DEADLINE)
		.await
		.ok();
	world
		.with(move |world: &mut World| {
			let rule_set = rules_of(world, layout);
			let found = render_diagnostics(
				world,
				layout,
				&route_tree,
				&rule_set,
				&config,
			)
			.into_iter()
			// a class no document wrote is a widget's own, ie a sidebar's
			.filter(|diagnostic| {
				diagnostic.kind != DiagnosticKind::UnknownClass
					|| diagnostic.position.is_some()
			})
			.collect();
			despawn_ephemerals(world, layout);
			found
		})
		.await
}

/// Every style rule in `content`'s scope, each layer as its stylesheet bakes
/// them.
fn rules_of(world: &mut World, content: Entity) -> RuleSet {
	world
		.run_system_cached_with(
			|In(content): In<Entity>, style: StyleQuery| {
				style.rule_set(content).into_owned()
			},
			content,
		)
		.unwrap_or_default()
}

/// The body of [`check_route`]. The route's own `Action<Request, PageRequest>`
/// builds the content without despawning (unlike the full render), so the
/// tree, with any build [`TemplateError`], is present to walk; the scan and the
/// ephemeral cleanup share one world access. A build failure that surfaces as
/// an `Err` (rather than riding `TemplateError`) folds in as an unknown-tag
/// error so it is never silently dropped. A [`PersistentPage`] is scanned as it
/// stands and never requested: its tree is already built, and its action may
/// move what every surface viewing it shares (the scene editor's target).
///
/// A route a reload swapped out since the pass began ([`Retired::taken`]),
/// before its build or during it, is no page to scan and reports nothing: the
/// swap's own pass checks its replacement.
async fn build_and_scan(
	world: &AsyncWorld,
	entity: Entity,
	path: FwdPath,
	route_tree: Arc<RouteTree>,
	config: RenderDiagnostics,
) -> Vec<Diagnostic> {
	let route = world
		.with(move |world: &mut World| {
			(!Retired::taken(world, entity))
				.then(|| world.entity(entity).contains::<PersistentPage>())
		})
		.await;
	let built = match route {
		None => return Vec::new(),
		Some(true) => PageRequest(entity).xok(),
		Some(false) => build_page(world, entity, &path).await,
	};
	match built {
		Ok(PageRequest(content)) => {
			world
				.with(move |world: &mut World| {
					// re-read the rule set *after* the build, so an inline rule this
					// route registered is present and not flagged unknown.
					let rule_set = rules_of(world, content);
					let diagnostics = render_diagnostics(
						world,
						content,
						&route_tree,
						&rule_set,
						&config,
					)
					.into_iter()
					.chain(doc_meta_diagnostics(world, content, &config))
					.chain(page_diagnostics(world, content, &config))
					.map(|diagnostic| diagnostic.with_route(path.clone()))
					.collect::<Vec<_>>();
					despawn_ephemerals(world, content);
					diagnostics
				})
				.await
		}
		// a build that bailed with an `Err` (not riding `TemplateError`) is still a
		// loud, route-attached unregistered error rather than a silent skip,
		// unless a swap took its route mid-build and so interrupted it
		Err(error) => match config.severity(DiagnosticKind::Unregistered) {
			DiagnosticSeverity::Off => Vec::new(),
			_ if world
				.with(move |world: &mut World| Retired::taken(world, entity))
				.await =>
			{
				Vec::new()
			}
			severity => vec![
				Diagnostic::new(
					DiagnosticKind::Unregistered,
					severity,
					format!("failed to build route: {error}"),
				)
				.with_route(path),
			],
		},
	}
}

/// The page the route `entity` answers `path` with, everything it reads
/// landed or failed, so what a scan finds never turns on which came first.
///
/// ## Errors
/// Errors when the route does, or its page is still arriving after
/// [`PAGE_DEADLINE`].
async fn build_page(
	world: &AsyncWorld,
	entity: Entity,
	path: &FwdPath,
) -> Result<PageRequest> {
	let page = world
		.entity(entity)
		.call::<Request, PageRequest>(Request::get(path.with_leading_slash()))
		.await?;
	match TemplatePending::settle_tree_before(
		&world.entity(page.0),
		PAGE_DEADLINE,
	)
	.await
	{
		Ok(()) => page.xok(),
		Err(err) => {
			let content = page.0;
			world
				.with(move |world: &mut World| {
					despawn_ephemerals(world, content)
				})
				.await;
			Err(err)
		}
	}
}

/// How long a page may take to land everything it reads.
const PAGE_DEADLINE: Duration = Duration::from_secs(60);

/// A [`DocMeta`](DiagnosticKind::DocMeta) diagnostic for each way the
/// `content` root's [`DocMeta`] breaks the world's [`DocMetaRules`].
fn doc_meta_diagnostics(
	world: &World,
	content: Entity,
	config: &RenderDiagnostics,
) -> Vec<Diagnostic> {
	let severity = config.severity(DiagnosticKind::DocMeta);
	let Some(meta) = world.get::<DocMeta>(content) else {
		return Vec::new();
	};
	if severity == DiagnosticSeverity::Off {
		return Vec::new();
	}
	let position = world
		.get::<SceneSource>(content)
		.and_then(|source| source.position(content));
	meta.validate(
		&world
			.get_resource::<DocMetaRules>()
			.cloned()
			.unwrap_or_default(),
	)
	.into_iter()
	.map(|violation| {
		Diagnostic::new(
			DiagnosticKind::DocMeta,
			severity,
			format!("page metadata: {violation}"),
		)
		.with_position(position.clone())
	})
	.collect()
}

/// What each [`PageCheck`] says of the page `content`.
fn page_diagnostics(
	world: &mut World,
	content: Entity,
	config: &RenderDiagnostics,
) -> Vec<Diagnostic> {
	let severity = config.severity(DiagnosticKind::PageCheck);
	if severity == DiagnosticSeverity::Off {
		return Vec::new();
	}
	world
		.get_resource::<PageChecks>()
		.cloned()
		.unwrap_or_default()
		.0
		.into_iter()
		.flat_map(|PageCheck(check)| check(world, content))
		.map(|message| {
			Diagnostic::new(DiagnosticKind::PageCheck, severity, message)
		})
		.collect()
}

/// The standard.site publications' diagnostics: a
/// [`DocMeta`](DiagnosticKind::DocMeta) one for each folder index inside a
/// publication with no `description` or no `created`, the text and the date
/// of the folder's announcement, and a [`DeadPublishedUrl`](DiagnosticKind::DeadPublishedUrl)
/// one for each url the site's derived index remembers a document at, its
/// current and former routes, that neither routes nor redirects.
#[cfg(feature = "dag_cbor")]
fn publication_diagnostics(
	world: &mut World,
	root: Entity,
) -> Result<Vec<Diagnostic>> {
	let config = world
		.get_resource::<RenderDiagnostics>()
		.cloned()
		.unwrap_or_default();
	let tree = RouteTree::of(world, root)?.clone();
	let mut diagnostics = Vec::new();
	let severity = config.severity(DiagnosticKind::DocMeta);
	if severity != DiagnosticSeverity::Off {
		let indexes = world.with_state::<FolderPublicationQuery, _>(|query| {
			query.indexes(&tree)
		});
		for (path, meta) in indexes {
			for (missing, field, role) in [
				(meta.description.is_none(), "description", "the text"),
				(meta.created.is_none(), "created", "the date"),
			] {
				if missing {
					diagnostics.push(
						Diagnostic::new(
							DiagnosticKind::DocMeta,
							severity,
							format!(
								"page metadata: a folder index inside a \
								 publication needs a `{field}`, {role} of the \
								 folder's announcement"
							),
						)
						.with_route(path.clone()),
					);
				}
			}
		}
	}
	let severity = config.severity(DiagnosticKind::DeadPublishedUrl);
	if severity != DiagnosticSeverity::Off {
		let mut indexes =
			world.query_filtered::<&StandardSiteIndex, With<StandardSite>>();
		for index in indexes.iter(world) {
			for (route, uri) in index.published_routes()? {
				let segments = FwdPath::new(route.as_str())?;
				if tree.find(&segments.segments()).is_some() {
					continue;
				}
				diagnostics.push(
					Diagnostic::new(
						DiagnosticKind::DeadPublishedUrl,
						severity,
						format!(
							"published url: `/{route}` was published as \
							 `{uri}` and neither routes nor redirects, so a \
							 reader or an announcement holding it finds \
							 nothing: serve the page there, or add a \
							 `<Redirect path=\"{route}\" redirect=..>` to \
							 where it moved"
						),
					)
					.with_route(FwdPath::new(route.as_str())?),
				);
			}
		}
	}
	diagnostics.xok()
}

/// Clean up exactly what a real render would: the route's
/// [`DespawnAfterRender`] ephemerals (a per-request route's whole tree, a scene
/// route's activated page), never `content` itself. For a [`FixedPage`]
/// `content` is the *persistent* route-tree node, so despawning it leaves
/// every [`RouteTree`] entry dangling and 500s the next serve/export.
fn despawn_ephemerals(world: &mut World, content: Entity) {
	let ephemerals = world
		.get_entity(content)
		.ok()
		.and_then(|entity| {
			entity
				.get::<DespawnAfterRender>()
				.map(|despawn| despawn.0.clone())
		})
		.unwrap_or_default();
	for entity in ephemerals {
		if let Ok(entity) = world.get_entity_mut(entity) {
			entity.despawn();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	// the parent imports only `beet_ui::prelude::RuleSet`; the tests also build
	// real rules and the material rule set.
	use beet_ui::prelude::*;

	/// A router world whose `RuleSet` carries a `.page` rule.
	fn check_world() -> World {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.insert_rule(Rule::class("page"));
		world
	}

	/// Run [`CheckReport::check_routes`] over `router` and return the report.
	async fn check(world: &mut World, router: Entity) -> CheckReport {
		world
			.run_async_then(async move |world| {
				CheckReport::check_routes(&world, router).await
			})
			.await
			.unwrap()
	}

	/// The number of render ephemerals still alive, zero once every checked
	/// route has been cleaned up.
	fn ephemerals(world: &mut World) -> usize {
		world
			.query_filtered::<(), With<DespawnAfterRender>>()
			.iter(world)
			.count()
	}

	#[beet_core::test]
	async fn clean_site_has_no_errors() {
		let mut world = check_world();
		let router = world
			.spawn((Router, children![
				render_action::fixed_func_route("", || {
					rsx! { <div class="page"><a href="/about">"about"</a></div> }
				}),
				render_action::fixed_func_route("about", || {
					rsx! { <p>"about"</p> }
				}),
			]))
			.flush();
		let report = check(&mut world, router).await;
		report.has_errors().xpect_false();
		// both static scene routes were scanned.
		report.checked.len().xpect_eq(2);
		ephemerals(&mut world).xpect_eq(0);
	}

	/// A grant to a role the package's account has none of is a warning, a
	/// package given no account and one whose account is out of reach none.
	#[cfg(all(feature = "atproto", feature = "compile"))]
	#[beet_core::test]
	async fn warns_of_a_role_the_account_lacks() {
		let mut world = check_world();
		let router =
			crate::launch::test_package::load_own_files(&mut world, &[(
				"main.bsx",
				r#"<Router>
	<Collection name="org.beet.beetmania.message" owner="package" key="tid"
		read="anyone" create="members" delete="author, role:moderator" set="author">
		<StringField name="text"/>
	</Collection>
</Router>"#,
			)])
			.await;
		let warned = async |world: &mut World| {
			check(world, router)
				.await
				.diagnostics
				.into_iter()
				.filter(|diagnostic| {
					diagnostic.kind == DiagnosticKind::UnknownRole
				})
				.map(|diagnostic| diagnostic.message)
				.collect::<Vec<_>>()
		};
		warned(&mut world).await.xpect_empty();

		let account = Pds::temp();
		let name = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked.get(router).unwrap().package().package().name.clone()
		});
		let space = account.package_space(name.as_str()).unwrap();
		space.create_space().await.unwrap();
		space
			.update_space(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let members = account.group_members(account.did()).unwrap();
		members.create_space().await.unwrap();
		members
			.put(&Rkeyed::new(RoleId::MEMBER.rkey(), RoleRecord::member()))
			.await
			.unwrap();
		world.entity_mut(router).insert(account);
		let messages = warned(&mut world).await;
		messages.len().xpect_eq(1);
		messages[0]
			.as_str()
			.xpect_contains("`role:moderator`")
			.xpect_contains("its roles are `member`");
		members
			.put(&Rkeyed::new(
				RoleId::parse("moderator").unwrap().rkey(),
				RoleRecord::default(),
			))
			.await
			.unwrap();
		warned(&mut world).await.xpect_empty();

		world.entity_mut(router).insert(Pds::new(
			XrpcPds::new(Did::parse("did:web:unreachable.example").unwrap())
				.with_endpoint("http://127.0.0.1:1"),
		));
		warned(&mut world).await.xpect_empty();
	}

	/// A folder left without a backup for who would read it is a warning
	/// saying what to write, and one whose readers cannot be told one saying
	/// why.
	#[cfg(all(feature = "atproto", feature = "compile", feature = "sqlite"))]
	#[beet_core::test]
	async fn warns_of_a_folder_left_without_a_backup() {
		let mut world = check_world();
		let router =
			crate::launch::test_package::load_own_files(&mut world, &[(
				"main.bsx",
				r#"<Router>
	<SqliteStore bx:ref="threads" path="/:memory:/check-threads"/>
	<SqliteStore bx:ref="notes" path="/:memory:/check-notes"/>
	<DocFolder path="threads" store=$entity:threads/>
	<DocFolder path="notes" store=$entity:notes read="members"/>
</Router>"#,
			)])
			.await;
		let warned = async |world: &mut World| {
			check(world, router)
				.await
				.diagnostics
				.into_iter()
				.filter(|diagnostic| {
					diagnostic.kind == DiagnosticKind::RefusedBackup
				})
				.map(|diagnostic| {
					diagnostic.is_error().xpect_false();
					diagnostic.message
				})
				.collect::<Vec<_>>()
		};
		// this runtime's own space is nobody else's to read
		warned(&mut world).await.xpect_empty();

		let account = Pds::temp();
		let members = account.group_members(account.did()).unwrap();
		members.create_space().await.unwrap();
		world.entity_mut(router).insert(account);
		let messages = warned(&mut world).await;
		messages.len().xpect_eq(1);
		messages[0]
			.as_str()
			.xpect_contains("`threads` is not backed up")
			.xpect_contains(r#"backup_read="members""#);

		world.entity_mut(router).insert(Pds::new(
			XrpcPds::new(Did::parse("did:web:unreachable.example").unwrap())
				.with_endpoint("http://127.0.0.1:1"),
		));
		let messages = warned(&mut world).await;
		messages.len().xpect_eq(2);
		messages[0].as_str().xpect_contains("cannot be told");
	}

	/// Two stored types naming one def id are a malformed registry, an error
	/// naming both.
	#[beet_core::test]
	async fn reports_a_malformed_registry() {
		mod first {
			use beet_core::prelude::*;
			#[derive(Component, Reflect)]
			#[reflect(Component)]
			pub struct Twin;
		}
		mod second {
			use beet_core::prelude::*;
			#[derive(Component, Reflect)]
			#[reflect(Component)]
			pub struct Twin;
		}
		let mut world = check_world();
		{
			let mut registry = world.resource::<AppTypeRegistry>().write();
			registry.register::<first::Twin>();
			registry.register::<second::Twin>();
		}
		let router = world
			.spawn((Router, children![render_action::fixed_func_route(
				"",
				|| rsx! { <p class="page">"home"</p> }
			)]))
			.flush();
		let report = check(&mut world, router).await;
		report
			.diagnostics
			.iter()
			.find(|diagnostic| {
				diagnostic.kind == DiagnosticKind::MalformedRegistry
			})
			.unwrap()
			.xmap(|diagnostic| {
				diagnostic.is_error().xpect_true();
				diagnostic.message.clone()
			})
			.xpect_contains("first::Twin")
			.xpect_contains("second::Twin");
	}

	/// A narrowed pass checks only its routes.
	#[beet_core::test]
	async fn narrows_to_the_given_routes() {
		let mut world = check_world();
		let router = world
			.spawn((Router, children![
				render_action::fixed_func_route("", || rsx! { <p>"home"</p> }),
				render_action::fixed_func_route("about", || {
					rsx! { <p>"about"</p> }
				}),
			]))
			.flush();
		let about = world
			.entity(router)
			.get::<RouteTree>()
			.unwrap()
			.find(&["about"])
			.unwrap()
			.entity;
		world
			.run_async_then(async move |world| {
				CheckReport::check_routes_in(
					&world,
					router,
					RouteSelection::Only([about].into_iter().collect()),
				)
				.await
			})
			.await
			.unwrap()
			.checked
			.xpect_eq(vec![fwd_path!("about")]);
	}

	/// A caller cancelled while a route check is in flight (the reload tail
	/// superseded by the next reload) leaves nothing behind: the build finishes
	/// on the route, its ephemerals despawn, and its diagnostics reach nobody.
	#[beet_core::test]
	async fn cancelled_mid_route_leaves_no_ephemerals() {
		let mut world = check_world();
		// a route whose build parks on a gate the test opens after the cancel,
		// logging each side of it
		let (open, gate) = OnceValue::<()>::oneshot();
		let gate = Store::new(Some(gate));
		let log = Store::<Vec<&'static str>>::default();
		let router = world
			.spawn((Router, children![render_action::async_route(
				"",
				move |_cx: ActionContext<Request>| async move {
					log.push("parked");
					if let Some(gate) = gate.take() {
						gate.wait().await;
					}
					log.push("built");
					rsx! { <a href="/does-not-exist">"x"</a> }
				}
			)]))
			.flush();
		let report = Store::<Option<CheckReport>>::default();
		let task = world.run_task(move |world| async move {
			let out = CheckReport::check_routes(&world, router).await.unwrap();
			report.set(Some(out));
		});
		// drive until the pass is parked on the route's build, then cancel it
		// and open the gate
		for _ in 0..100 {
			if log.get() == vec!["parked"] {
				break;
			}
			world.update_local();
			AsyncRunner::tick(&world).await;
		}
		log.get().xpect_eq(vec!["parked"]);
		task.cancel();
		open.signal(());
		AsyncRunner::settle_async_tasks(&mut world).await;
		// the build ran to completion, cleaned up, and reported nothing
		log.get().xpect_eq(vec!["parked", "built"]);
		report.get().xpect_none();
		ephemerals(&mut world).xpect_eq(0);
		world.resource::<AsyncSpawner>().in_flight().xpect_eq(0);
	}

	/// A pass over many pages lets a frame end between them, however little
	/// each awaits.
	///
	/// REGRESSION: a pass over a package already in memory ran whole within one
	/// frame, and a runtime of two thousand pages kept 200 MB for the
	/// components they removed.
	#[beet_core::test]
	async fn a_pass_lets_frames_end() {
		const PAGES: usize = 50;
		let mut world = check_world();
		let router = world.spawn(Router).id();
		for index in 0..PAGES {
			world.spawn((
				ChildOf(router),
				render_action::async_route(
					&format!("page-{index}"),
					async |_cx: ActionContext<Request>| rsx! { <p>"sow"</p> },
				),
			));
		}
		world.flush();
		let task = world.run_task(move |world| async move {
			CheckReport::check_routes(&world, router).await.unwrap();
		});
		let mut checked = 0;
		let mut most_in_a_frame = 0;
		for _ in 0..10_000 {
			world.update_local();
			AsyncRunner::tick(&world).await;
			let found = world.query_once::<&RouteFindings>().len();
			most_in_a_frame = most_in_a_frame.max(found - checked);
			checked = found;
			if checked == PAGES {
				break;
			}
		}
		drop(task);
		checked.xpect_eq(PAGES);
		(most_in_a_frame < PAGES / 2).xpect_true();
	}

	/// A pass a reload's swap overtakes, the route in flight taken mid-build
	/// and a later one before its turn, reports neither, and still reports a
	/// route the swap left.
	#[beet_core::test]
	async fn a_route_a_swap_took_reports_nothing() {
		let mut world = check_world();
		let (open, gate) = OnceValue::<()>::oneshot();
		let gate = Store::new(Some(gate));
		let parked = Store::new(false);
		let broken = || rsx! { <a href="/does-not-exist">"x"</a> };
		let router = world
			.spawn((Router, children![
				render_action::async_route(
					"a",
					move |_cx: ActionContext<Request>| async move {
						parked.set(true);
						if let Some(gate) = gate.take() {
							gate.wait().await;
						}
						broken()
					}
				),
				render_action::fixed_func_route("b", broken),
				render_action::fixed_func_route("c", broken),
			]))
			.flush();
		let tree = RouteTree::of(&world, router).unwrap();
		let taken =
			[&["a"], &["b"]].map(|path| tree.find(path).unwrap().entity);
		let report = Store::<Option<CheckReport>>::default();
		let _task = world.run_task(move |world| async move {
			let out = CheckReport::check_routes(&world, router).await.unwrap();
			report.set(Some(out));
		});
		for _ in 0..100 {
			if parked.get() {
				break;
			}
			world.update_local();
			AsyncRunner::tick(&world).await;
		}
		parked.get().xpect_true();
		for route in taken {
			Retired::retire(&mut world, route);
		}
		world.flush();
		open.signal(());
		AsyncRunner::settle_async_tasks(&mut world).await;
		report
			.get()
			.unwrap()
			.diagnostics
			.into_iter()
			.map(|diagnostic| diagnostic.route.unwrap().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["c".to_string()]);
	}

	#[beet_core::test]
	async fn broken_href_fails() {
		let mut world = check_world();
		let router = world
			.spawn((Router, children![render_action::fixed_func_route(
				"",
				|| rsx! { <a href="/does-not-exist">"x"</a> }
			)]))
			.flush();
		let report = check(&mut world, router).await;
		report.has_errors().xpect_true();
		report
			.diagnostics
			.iter()
			.any(|d| d.kind == DiagnosticKind::BrokenHref && d.is_error())
			.xpect_true();
	}

	#[beet_core::test]
	async fn unknown_class_warns_only() {
		let mut world = check_world();
		let router = world
			.spawn((Router, children![render_action::fixed_func_route(
				"",
				|| rsx! { <div class="zzz-not-real"/> }
			)]))
			.flush();
		let report = check(&mut world, router).await;
		// a lone unknown class warns but does not fail.
		report.has_errors().xpect_false();
		report.warn_count().xpect_eq(1);
	}

	/// An unresolvable tag or spread loads held on its entity in every binary,
	/// so this pass, run by a binary that registers everything, is where each
	/// surfaces as the typo it is, even though it sits in the document rather
	/// than in any route's rendered content.
	#[beet_core::test]
	async fn unregistered_errors() {
		let mut world = check_world();
		let router = world.spawn(Router).id();
		ParseContext::new(
			&mut world.entity_mut(router),
			&MediaBytes::new_bsx(
				r#"<Butonn label="go"/><div {Mispelt{size: 2}}/>"#,
			),
		)
		.parse()
		.unwrap();
		world.flush();
		let report = check(&mut world, router).await;
		report.has_errors().xpect_true();
		for name in ["Butonn", "Mispelt"] {
			report
				.diagnostics
				.iter()
				.any(|diagnostic| {
					diagnostic.kind == DiagnosticKind::Unregistered
						&& diagnostic.message.contains(name)
				})
				.xpect_true();
		}
	}

	/// A tag only a browser or a Worker acts on is known to the native binary
	/// checking the package that names it, where the same tag misspelled is
	/// not.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn knows_another_runtimes_tag() {
		let errors = async |markup: &str| {
			let mut world = check_world();
			let router = world.spawn(Router).id();
			ParseContext::new(
				&mut world.entity_mut(router),
				&MediaBytes::new_bsx(markup),
			)
			.parse()
			.unwrap();
			world.flush();
			check(&mut world, router)
				.await
				.diagnostics
				.into_iter()
				.map(|diagnostic| diagnostic.message)
				.collect::<Vec<_>>()
		};
		errors(
			r#"<IndexedDbStore db_name="todos" {(JsonTableStore{path:".records"}, UserTableStore)}/>
<LocalStorageStore store_name="todos"/>
<R2WorkersStore binding="FILES"/>"#,
		)
		.await
		.xpect_empty();
		errors(r#"<IndexedDbStor db_name="todos"/>"#)
			.await
			.xpect_eq(vec![
				"this runtime has no `IndexedDbStor`, so it does nothing here, did you mean `IndexedDbStore`?"
					.to_string(),
			]);
	}

	/// An action written as a bare tag answers nowhere, which this pass says
	/// of it and of one in a group nothing runs, by the tag written: a mounted
	/// one, a step, a member a route runs and a hidden route are as meant.
	#[beet_core::test]
	async fn an_unmounted_action_errors() {
		let mut world = check_world();
		let router = world.spawn(Router).id();
		ParseContext::new(
			&mut world.entity_mut(router),
			&MediaBytes::new_bsx(
				r#"
<ServePackage/>
<Route path="package" {ServePackage}/>
<Route path="run" {ExchangeSequence}><Status/></Route>
<Route path="hidden" {(ServePackage, RouteHidden)}/>
<Entity {Group}><Status/></Entity>"#,
			),
		)
		.parse()
		.unwrap();
		let audits = world
			.spawn((ChildOf(router), Group, children![Status]))
			.id();
		world.spawn((
			ChildOf(router),
			PathPartial::new("audit"),
			ExchangeGroup::default(),
			RunGroup::<Request, Response>::new(audits),
		));
		world.flush();
		let report = check(&mut world, router).await;
		report
			.diagnostics
			.iter()
			.filter(|diagnostic| {
				diagnostic.kind == DiagnosticKind::UnmountedAction
			})
			.map(|diagnostic| {
				let tag = diagnostic.message.split('`').nth(1).unwrap();
				let line = diagnostic
					.position
					.as_ref()
					.and_then(|position| position.line_col)
					.unwrap()
					.line;
				(line, tag)
			})
			.collect::<BTreeMap<_, _>>()
			.into_iter()
			.collect::<Vec<_>>()
			.xpect_eq(vec![(2, "<ServePackage>"), (6, "<Status>")]);
	}

	/// A scene body naming a component this binary never registered spawns its
	/// entity without it and holds it, which this pass elevates to an error
	/// exactly as it does a tag markup wrote.
	#[cfg(all(feature = "json", feature = "scene"))]
	#[beet_core::test]
	async fn an_unregistered_scene_component_errors() {
		let mut world = check_world();
		let router = world.spawn(Router).id();
		TemplateLoader::new(&mut world)
			.with_entity(router)
			.load(&MediaBytes::new_json(
				r#"{"$type":"org.beet.scene#body","entities":{"0":{"some_plugin::Sparkle":{"amount":3}}}}"#,
			))
			.unwrap();
		let report = check(&mut world, router).await;
		report.has_errors().xpect_true();
		report
			.diagnostics
			.iter()
			.any(|diagnostic| {
				diagnostic.kind == DiagnosticKind::Unregistered
					&& diagnostic.message.contains("some_plugin::Sparkle")
			})
			.xpect_true();
	}

	/// A scene route (a `ScenePage`, as `RoutesFolder` spawns) survives a
	/// `check_routes` pass and still renders afterwards: the scan despawns only
	/// the page it built for the request, never the persistent route node.
	/// Regression for a boot-time check pass that despawned every route node,
	/// 500-ing every later serve request with "entity
	/// despawned, generation N".
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn scene_route_survives_check_and_renders() {
		let mut world = check_world();
		let router =
			post_router(&mut world, &[("post.md", "# Title\n\nbody")]).await;
		// the boot-time diagnostics pass, the despawn hazard.
		check(&mut world, router).await.has_errors().xpect_false();
		// the route node entity is still alive in the tree (not despawned).
		let node = world
			.entity(router)
			.get::<RouteTree>()
			.unwrap()
			.find(&["post"])
			.unwrap()
			.clone();
		world.get_entity(node.entity).is_ok().xpect_true();
		// and it still renders, the symptom a real serve/export would hit.
		world
			.entity_mut(router)
			.exchange(Request::get("post").with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
			.xpect_contains("body");
	}

	/// REGRESSION: a mistyped tag in a site's layout left its part out of every
	/// page and was told of nowhere. Each layout is scanned once, however many
	/// pages it is around, one of a nested route among them.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_layout_is_scanned_once() {
		let mut world = check_world();
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<Router {Layout(Document("Site.bsx"))}><RoutesFolder src="routes"/><Route path="blog" {Layout(Document("Post.bsx"))}><RoutesFolder src="blog"/></Route></Router>"#,
			),
			(
				"Site.bsx",
				"<html>\n<body>\n<RouteSidebr/>\n<a href=\"/lost\">x</a>\n<RouteSidebar/>\n<main><slot/></main>\n</body>\n</html>",
			),
			("Post.bsx", "<article>\n<Bylin/>\n<slot/>\n</article>"),
			("routes/index.md", "home"),
			("routes/about.md", "about"),
			("blog/first.md", "first"),
			("blog/second.md", "second"),
		])
		.await;
		test_package::load(&mut world, &store).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		let mut places = check(&mut world, router)
			.await
			.diagnostics
			.into_iter()
			.map(|diagnostic| {
				format!(
					"{:?} {}",
					diagnostic.kind,
					diagnostic.position.unwrap()
				)
			})
			.collect::<Vec<_>>();
		places.sort();
		places.xpect_eq(vec![
			"BrokenHref Site.bsx:4:1".to_string(),
			"Unregistered Post.bsx:2:1".to_string(),
			"Unregistered Site.bsx:3:1".to_string(),
		]);
		ephemerals(&mut world).xpect_eq(0);
	}

	/// A diagnostic says where the entity it is of was written, in a page's
	/// prose, in markup embedded in it and in a document it instantiates.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_diagnostic_names_its_place() {
		let mut world = check_world();
		let router = post_router(&mut world, &[
			(
				"post.md",
				"+++\ntitle = \"Post\"\n+++\n\n# Title\n\n[gone](/gone)\n\n<div class=\"nope\"><Typo/></div>\n\n<Instance document=\"Card\"/>",
			),
			(
				"Card.bsx",
				"<section>\n\t<a href=\"/lost\">x</a>\n</section>",
			),
		])
		.await;
		let mut places = check(&mut world, router)
			.await
			.diagnostics
			.into_iter()
			.map(|diagnostic| {
				format!(
					"{} {}",
					diagnostic.position.unwrap_or_default(),
					diagnostic.message.split(':').next().unwrap()
				)
			})
			.collect::<Vec<_>>();
		places.sort();
		places.xpect_eq(vec![
			"Card.bsx:2:2 broken internal link `href=\"/lost\"`".to_string(),
			"post.md:7:1 broken internal link `href=\"/gone\"`".into(),
			"post.md:9:1 unknown class `nope`".into(),
			"post.md:9:19 this runtime has no `Typo`, so it does nothing here"
				.into(),
		]);
	}

	/// A page that does not parse compiles to its refusal, its package's
	/// warning saying where.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_malformed_page_names_its_place() {
		let store = test_package::store(&[(
			"post.mdx",
			"# Title\n\n<p>\n<b bx:nope=\"x\"></b>\n</p>",
		)])
		.await;
		let mut world = check_world();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile_documents(&world, &store).await
			})
			.await
			.unwrap()
			.package()
			.body()
			.try_get::<CompileWarnings>()
			.unwrap()
			.unwrap()
			.0
			.iter()
			.map(ToString::to_string)
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_contains("post.mdx:4:1: `bx:nope`");
	}

	/// A page whose metadata breaks the rules fails the check, one
	/// diagnostic per violation, and the vocabulary is the site's to declare.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn doc_meta_violations_fail() {
		let mut world = check_world();
		world.insert_resource(DocMetaRules {
			tags: vec!["ecs".into()],
			..default()
		});
		let router = post_router(&mut world, &[(
			"post.md",
			"+++\ntags = [\"ecs\", \"Web\"]\n+++\n# Title\n\nbody",
		)])
		.await;
		let report = check(&mut world, router).await;
		report.has_errors().xpect_true();
		report
			.diagnostics
			.iter()
			.filter(|diagnostic| diagnostic.kind == DiagnosticKind::DocMeta)
			.map(|diagnostic| diagnostic.message.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"page metadata: tag `Web` is not lowercase kebab, ie `local-first`",
			]);
	}

	/// Write `text` at `path` in `store`, then reload the package linked at
	/// `root`.
	#[cfg(feature = "compile")]
	async fn edit_source(
		world: &mut World,
		store: &BlobStore,
		root: Entity,
		path: &str,
		text: &str,
	) {
		store
			.insert(&FwdPath::new(path).unwrap(), text.to_string())
			.await
			.unwrap();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
	}

	/// Each diagnostic of `kind` in `report`, its severity and message.
	#[cfg(feature = "compile")]
	fn of_kind(
		report: &CheckReport,
		kind: DiagnosticKind,
	) -> Vec<(DiagnosticSeverity, String)> {
		report
			.diagnostics
			.iter()
			.filter(|diagnostic| diagnostic.kind == kind)
			.map(|diagnostic| (diagnostic.severity, diagnostic.message.clone()))
			.collect()
	}

	/// The card package, its card instanced by the `card` route.
	#[cfg(feature = "compile")]
	async fn card_package(
		world: &mut World,
		card: &str,
		instance: &str,
	) -> (BlobStore, Entity) {
		let store = test_package::store(&[
			("Card.bsx", card),
			(
				"main.bsx",
				&format!(
					r#"<Router><Route path="card" {{FixedPage}}>{instance}</Route></Router>"#
				),
			),
		])
		.await;
		let root = test_package::load(world, &store).await;
		(store, root)
	}

	/// A patch whose document's source then changed is reported, a warning
	/// naming the patch and both scenes, until it is discarded, and a second
	/// naming the counted key it reaches its text by, `#text.0`, which the
	/// change can have renumbered.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn reports_a_patch_whose_source_moved() {
		let mut world = check_world();
		let (store, root) = card_package(
			&mut world,
			"<i>one</i>",
			r#"<Instance document="./Card"/>"#,
		)
		.await;
		test_package::edit(&mut world, root, "Card.bsx", "<i>two</i>").await;
		of_kind(&check(&mut world, root).await, DiagnosticKind::MovedPatch)
			.xpect_empty();

		edit_source(&mut world, &store, root, "Card.bsx", "<i>three</i>").await;
		let report = check(&mut world, root).await;
		let moved = of_kind(&report, DiagnosticKind::MovedPatch);
		moved.len().xpect_eq(1);
		moved[0].0.xpect_eq(DiagnosticSeverity::Warn);
		moved[0]
			.1
			.as_str()
			.xpect_contains("the source changed under the patch at `Card.bsx#");
		let positional = of_kind(&report, DiagnosticKind::PositionalPatch);
		positional.len().xpect_eq(1);
		positional[0].0.xpect_eq(DiagnosticSeverity::Warn);
		positional[0]
			.1
			.as_str()
			.xpect_contains("the counted key `#text.0`")
			.xpect_contains("`bx:ref`")
			.xpect_contains("discard the patch");
	}

	/// The patches a branch keeps are counted, a warning naming how many a
	/// fresh clone of the sources would lack, and none counted before.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn counts_the_patches_a_branch_keeps() {
		let mut world = check_world();
		let (_, root) = card_package(
			&mut world,
			"<i>one</i><b>x</b>",
			r#"<Instance document="./Card"/>"#,
		)
		.await;
		of_kind(&check(&mut world, root).await, DiagnosticKind::KeptPatches)
			.xpect_empty();
		test_package::edit(&mut world, root, "Card.bsx", "<i>two</i><b>y</b>")
			.await;
		let kept = of_kind(
			&check(&mut world, root).await,
			DiagnosticKind::KeptPatches,
		);
		kept.len().xpect_eq(1);
		kept[0].0.xpect_eq(DiagnosticSeverity::Warn);
		kept[0]
			.1
			.as_str()
			.xpect_contains("the branch keeps 2 patches")
			.xpect_contains("a fresh clone lacks them");
	}

	/// A patch whose target its source no longer has is reported as
	/// orphaned, and no longer once the target returns.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn reports_an_orphaned_patch() {
		let mut world = check_world();
		let (store, root) = card_package(
			&mut world,
			"<i>one</i>",
			r#"<Instance document="./Card"/>"#,
		)
		.await;
		test_package::edit(&mut world, root, "Card.bsx", "<i>two</i>").await;
		edit_source(&mut world, &store, root, "Card.bsx", "<i/>").await;
		let orphaned = of_kind(
			&check(&mut world, root).await,
			DiagnosticKind::OrphanedPatch,
		);
		orphaned.len().xpect_eq(1);
		orphaned[0].0.xpect_eq(DiagnosticSeverity::Warn);
		orphaned[0]
			.1
			.as_str()
			.xpect_contains("is orphaned")
			.xpect_contains("applies again once its target returns");

		edit_source(&mut world, &store, root, "Card.bsx", "<i>one</i>").await;
		of_kind(
			&check(&mut world, root).await,
			DiagnosticKind::OrphanedPatch,
		)
		.xpect_empty();
	}

	/// A file of a derivation's output folder, named before the first
	/// derive, compiles and is a warning naming the document until the derive
	/// makes it and the package compiles again.
	#[cfg(all(feature = "compile", feature = "quickjs"))]
	#[beet_core::test]
	async fn reports_a_derived_file_named_before_it_is_made() {
		let mut world = check_world();
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<ScriptDerivation src="scripts/swatch.js" call="Swatch.files" folder="art"/><Router/>"#,
			),
			(
				"scripts/swatch.js",
				"const Swatch = { files: () => ({ 'swatch.svg': '<svg/>' }) };",
			),
			("pages/logo.bsx", r#"<InlineSvg src="art/swatch.svg"/>"#),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let unmade = |report: CheckReport| {
			report
				.diagnostics
				.into_iter()
				.filter(|diagnostic| {
					diagnostic.kind == DiagnosticKind::MissingDerivedFile
						&& diagnostic.message.contains(" names ")
				})
				.map(|diagnostic| (diagnostic.severity, diagnostic.message))
				.collect::<Vec<_>>()
		};
		let found = check(&mut world, root).await.xmap(unmade);
		found.len().xpect_eq(1);
		found[0].0.xpect_eq(DiagnosticSeverity::Warn);
		found[0]
			.1
			.as_str()
			.xpect_contains("`pages/logo.bsx` names `art/swatch.svg`");
		let derivation = Derivation::declared(&mut world, root)[0];
		let ensured = store.clone();
		world
			.run_async_local_then(async move |world| {
				Derivation::ensure(&world, derivation, &ensured).await?;
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		check(&mut world, root).await.xmap(unmade).xpect_empty();
	}

	/// A page is checked once what it reads has landed or failed: a file that
	/// is not there is an error every time, and a warning where a derivation
	/// is yet to write it.
	#[cfg(all(feature = "compile", feature = "quickjs"))]
	#[beet_core::test]
	async fn waits_for_what_a_page_reads() {
		let mut world = check_world();
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<ScriptDerivation src="scripts/swatch.js" call="Swatch.files" folder="art"/><Router><RoutesFolder src="routes"/></Router>"#,
			),
			(
				"scripts/swatch.js",
				"const Swatch = { files: () => ({ 'swatch.svg': '<svg/>' }) };",
			),
			("routes/index.bsx", r#"<InlineSvg src="art/swatch.svg"/>"#),
		])
		.await;
		test_package::load(&mut world, &store).await;
		let router = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		let found = check(&mut world, router).await;
		found.has_errors().xpect_false();
		found
			.diagnostics
			.into_iter()
			.filter(|diagnostic| diagnostic.route.is_some())
			.map(|diagnostic| (diagnostic.kind, diagnostic.message))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(
				DiagnosticKind::MissingDerivedFile,
				"names `art/swatch.svg`, a derived file not made yet: \
				 `<Derive/>` makes it"
					.to_string(),
			)]);
	}

	/// A file a page reads that is not there, and that nothing derives, fails
	/// the check every time.
	#[beet_core::test]
	async fn a_file_a_page_cannot_read_is_an_error() {
		let mut world = check_world();
		let router = world
			.spawn((BlobStore::temp(), Router, children![
				render_action::fixed_func_route("", || {
					rsx! { <InlineSvg src="lost.svg"/> }
				})
			]))
			.flush();
		let report = check(&mut world, router).await;
		report.diagnostics.len().xpect_eq(1);
		report.diagnostics[0].is_error().xpect_true();
		report.diagnostics[0]
			.message
			.as_str()
			.xpect_contains("no document at `lost.svg`");
	}

	/// A runtime the package declares and never built is a warning naming
	/// the verb that builds it.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn reports_a_runtime_never_built() {
		let mut world = check_world();
		let store = test_package::store(&[(
			"main.bsx",
			r#"<Package name="beetmania" version="0.1.0"><Runtime name="web" platform="browser"/></Package><Router/>"#,
		)])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let warnings = check(&mut world, root)
			.await
			.diagnostics
			.into_iter()
			.filter(|diagnostic| {
				diagnostic.kind == DiagnosticKind::CompileWarning
			})
			.collect::<Vec<_>>();
		warnings.len().xpect_eq(1);
		warnings[0].severity.xpect_eq(DiagnosticSeverity::Warn);
		warnings[0]
			.message
			.as_str()
			.xpect_contains("`web` for `browser` is declared but not built")
			.xpect_contains("beet build-runtimes");
	}

	/// A document that fails to compile is an error naming it, though the
	/// package compiles.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn reports_a_failed_document() {
		let mut world = check_world();
		let store = test_package::store(&[
			("main.bsx", "<Router/>"),
			("notes.md", "---\nname: notes\n---\n\n# Notes"),
			(
				"post.md",
				"+++\nauthors = [\"actors/moved.md\"]\n+++\n\n# Post",
			),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let failed = check(&mut world, root)
			.await
			.diagnostics
			.into_iter()
			.filter(|diagnostic| {
				diagnostic.kind == DiagnosticKind::FailedDocument
			})
			.collect::<Vec<_>>();
		failed.len().xpect_eq(2);
		for (failed, message) in failed.iter().zip([
			"`notes.md` does not compile",
			"`actors/moved.md` names no file of the package",
		]) {
			failed.severity.xpect_eq(DiagnosticSeverity::Error);
			failed.message.as_str().xpect_contains(message);
		}
	}

	/// What a check a plugin adds finds is an error, unless the site turns
	/// it off.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn reports_what_a_plugin_checks() {
		fn no_drafts(package: &LoadedPackage) -> Vec<String> {
			package
				.files()
				.0
				.keys()
				.filter(|path| path.as_str().contains("draft"))
				.map(|path| format!("{path} is a draft"))
				.collect()
		}
		let mut world = (AsyncPlugin, RouterPlugin, |app: &mut App| {
			app.install(PackageCheck(no_drafts));
		})
			.into_world();
		let store = test_package::store(&[
			("main.bsx", "<Router/>"),
			("draft.txt", "Soon."),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let report = check(&mut world, root).await;
		report.has_errors().xpect_true();
		report
			.diagnostics
			.iter()
			.map(|diagnostic| (diagnostic.kind, diagnostic.message.as_str()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(
				DiagnosticKind::PackageCheck,
				"draft.txt is a draft",
			)]);
		world.insert_resource(RenderDiagnostics {
			package_check: DiagnosticSeverity::Off,
			..default()
		});
		check(&mut world, root)
			.await
			.diagnostics
			.is_empty()
			.xpect_true();
	}

	/// An entry saved under a field since renamed is a warning, counted and
	/// never quoted, and only where it is kept on this machine.
	#[cfg(all(feature = "compile", feature = "json"))]
	#[beet_core::test]
	async fn reports_entries_a_changed_list_leaves() {
		let mut world = check_world();
		let store = test_package::store(&[(
			"main.bsx",
			r#"<Collection name="org.beet.beetmania.bug" owner="package"><StringField name="summary"/></Collection><Router/>"#,
		)])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let tables = TableStore::new(InMemoryTableStore::new());
		let collection = nsid!("org.beet.beetmania.bug");
		let row = StoredRecord {
			key: Rkey::SELF,
			value: value!({ "title": "secret" }),
			author: None,
			labels: Vec::new(),
		}
		.into_row(&collection)
		.unwrap();
		tables
			.put(collection.as_str(), row, Precondition::Absent)
			.await
			.unwrap();
		world.spawn((ChildOf(root), tables, PackageTableStore));
		let report = check(&mut world, root).await;
		report.has_errors().xpect_false();
		report
			.diagnostics
			.iter()
			.find(|diagnostic| diagnostic.kind == DiagnosticKind::EntriesLeft)
			.unwrap()
			.message
			.as_str()
			.xpect_contains("1 entry of `org.beet.beetmania.bug` holds `title`")
			.xnot()
			.xpect_contains("secret");
	}

	/// An instance a branch's patches leave failing is reported, a warning
	/// naming the instance and the field.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn reports_an_instance_patches_leave_failing() {
		let mut world = check_world();
		let (_store, root) = card_package(
			&mut world,
			r#"<StringField name="title"/><i>{$prop:title}</i>"#,
			r#"<Instance document="./Card" props={title:"one"}/>"#,
		)
		.await;
		test_package::edit(
			&mut world,
			root,
			"Card.bsx",
			r#"<BoolField name="title"/><i>{$prop:title}</i>"#,
		)
		.await;
		let failing = of_kind(
			&check(&mut world, root).await,
			DiagnosticKind::FailingInstance,
		);
		failing.len().xpect_eq(1);
		failing[0].0.xpect_eq(DiagnosticSeverity::Warn);
		failing[0]
			.1
			.as_str()
			.xpect_contains("main.bsx at")
			.xpect_contains("Card.bsx takes `title` as a `bool`, not a string");
	}

	/// A router serving `post.md` of a store holding `files` at `post`, its
	/// package linked.
	#[cfg(feature = "compile")]
	async fn post_router(world: &mut World, files: &[(&str, &str)]) -> Entity {
		let store = test_package::store(files).await;
		let linked = test_package::link(world, &store).await;
		world
			.spawn((
				PackageFiles::new(store.clone()),
				store,
				linked,
				Router,
				children![route::new(
					"post",
					ScenePage::new(fwd_path!("post.md"))
				)],
			))
			.flush()
	}

	/// A router over `store` declaring `derivation` of `derived/notes.json`
	/// from `notes.md`.
	fn derived_notes(
		world: &mut World,
		store: &BlobStore,
		derivation: Derivation,
	) -> Entity {
		world
			.spawn((store.clone(), Router, children![
				render_action::fixed_func_route("", || rsx! { <p>"home"</p> }),
				(
					derivation,
					Action::<BlobStore, EntityBody>::new_async(
						async |cx: ActionContext<BlobStore>| {
							let bytes =
								cx.input.get(&fwd_path!("notes.md")).await?;
							EntityBody::default().with_typed(&Provenance::new(
								[ProvenanceSource::file(
									fwd_path!("notes.md"),
									&bytes,
								)],
							))
						}
					)
				)
			]))
			.flush()
	}

	/// The derived file diagnostics `report` carries, by kind and severity.
	fn derived(
		report: CheckReport,
	) -> Vec<(DiagnosticKind, DiagnosticSeverity)> {
		report
			.diagnostics
			.into_iter()
			.filter(|diagnostic| {
				matches!(
					diagnostic.kind,
					DiagnosticKind::MissingDerivedFile
						| DiagnosticKind::StaleDerivedFile
						| DiagnosticKind::UnwrittenDerivedFile
				)
			})
			.map(|diagnostic| (diagnostic.kind, diagnostic.severity))
			.collect()
	}

	/// A declared derived file is a warning while missing, as it is once a
	/// source changes, the next derive making it either way, and silent once
	/// fresh.
	#[beet_core::test]
	async fn reports_missing_and_stale_derived_files() {
		let store = BlobStore::temp();
		store.insert(&fwd_path!("notes.md"), "first").await.unwrap();
		let mut world = check_world();
		let router = derived_notes(
			&mut world,
			&store,
			Derivation::new(fwd_path!("derived/notes.json")),
		);
		check(&mut world, router)
			.await
			.xmap(derived)
			.xpect_eq(vec![(
				DiagnosticKind::MissingDerivedFile,
				DiagnosticSeverity::Warn,
			)]);
		let derivation = Derivation::declared(&mut world, router)[0];
		let ensured = store.clone();
		world
			.run_async_then(async move |world| {
				Derivation::ensure(&world, derivation, &ensured).await
			})
			.await
			.unwrap();
		check(&mut world, router)
			.await
			.xmap(derived)
			.is_empty()
			.xpect_true();
		store
			.insert(&fwd_path!("notes.md"), "second")
			.await
			.unwrap();
		check(&mut world, router)
			.await
			.xmap(derived)
			.xpect_eq(vec![(
				DiagnosticKind::StaleDerivedFile,
				DiagnosticSeverity::Warn,
			)]);
	}

	/// A derived file only its verb writes is a warning while missing, naming
	/// the verb, since the verb not having run yet is no fault.
	#[beet_core::test]
	async fn names_the_verb_of_an_unwritten_derived_file() {
		let store = BlobStore::temp();
		let mut world = check_world();
		let router = derived_notes(
			&mut world,
			&store,
			Derivation::new(fwd_path!("derived/notes.json"))
				.with_written_by("publish"),
		);
		let report = check(&mut world, router).await;
		report
			.diagnostics
			.iter()
			.find(|diagnostic| {
				diagnostic.kind == DiagnosticKind::UnwrittenDerivedFile
			})
			.unwrap()
			.message
			.as_str()
			.xpect_contains("`publish` writes it");
		report.xmap(derived).xpect_eq(vec![(
			DiagnosticKind::UnwrittenDerivedFile,
			DiagnosticSeverity::Warn,
		)]);
	}

	/// A listed folder index inside a publication needs a description and a
	/// `created`, the text and the date of its announcement, whether it
	/// declares the publication or sits beneath one; an index outside every
	/// publication, or unlisted, does not.
	#[cfg(all(
		feature = "compile",
		feature = "markdown",
		feature = "dag_cbor"
	))]
	#[beet_core::test]
	async fn check_requires_what_an_index_announces() {
		let mut world = check_world();
		let store = test_package::store(&[
			("main.bsx", r#"<Router><RoutesFolder src="routes"/></Router>"#),
			(
				"routes/blog/index.md",
				"+++\ntitle = \"Blog\"\n\n[StandardSitePub]\naccount = \"beetmania.beet.org\"\n+++\n\n# Blog",
			),
			("routes/blog/guides/index.md", "+++\ntitle = \"Guides\"\n+++\n\n# Guides"),
			(
				"routes/blog/recipes/index.md",
				"+++\ntitle = \"Recipes\"\ndescription = \"What to cook\"\n+++\n\n# Recipes",
			),
			(
				"routes/blog/seeds/index.md",
				"+++\ntitle = \"Seeds\"\ndescription = \"What to sow\"\ncreated = \"2026-03\"\n+++\n\n# Seeds",
			),
			("routes/blog/post.md", "+++\ntitle = \"Post\"\n+++\n\n# Post"),
			("routes/docs/index.md", "+++\ntitle = \"Docs\"\n+++\n\n# Docs"),
			(
				"routes/blog/drafts/index.md",
				"+++\ntitle = \"Drafts\"\n\n[RouteMeta]\nvisibility = \"unlisted\"\n+++\n\n# Drafts",
			),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let report = check(&mut world, root).await;
		let mut routes = report
			.diagnostics
			.iter()
			.filter(|diagnostic| {
				diagnostic
					.message
					.contains("a folder index inside a publication")
			})
			.map(|diagnostic| {
				let field = match diagnostic.message.contains("`created`") {
					true => "created",
					false => "description",
				};
				format!("{} {field}", diagnostic.route.clone().unwrap())
			})
			.collect::<Vec<_>>();
		routes.sort();
		routes.xpect_eq(vec![
			"blog created".to_string(),
			"blog description".into(),
			"blog/guides created".into(),
			"blog/guides description".into(),
			"blog/recipes created".into(),
		]);
	}

	/// Every url the derived index remembers a document at, current and
	/// former, must route or redirect: a page served there or a `<Redirect>`
	/// passes, anything else is flagged.
	#[cfg(all(feature = "scene", feature = "markdown", feature = "dag_cbor"))]
	#[beet_core::test]
	async fn check_flags_a_dead_published_url() {
		let mut world = check_world();
		let document = |rkey: &str, path: &str, former: &str| {
			format!(
				r#"{{"path":"{path}","uri":"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.document/{rkey}","cid":"bafyreidhjwyllscbkbhc253ap4kbqxfd2e6njoqwh4ugvp6dyxsya5xfqi","former_routes":["{former}"]}}"#
			)
		};
		let index = format!(
			r#"{{"org.beet.router#standardSiteIndex":{{"publications":[{{"path":"blog","publication":{{"uri":"at://did:plc:7bxw2ljdoqcny4rio7oiqsru/site.standard.publication/3n2rvxjq4vvba","cid":"bafyreig6wbjg7my5ofeme6e24jwbr353sn4y2pz234f7ksbp7aruskf42q"}},"documents":[{},{}]}}]}},"org.beet.core#provenance":{{"created":"2026-12-18T00:00:00.000Z","sources":[]}}}}"#,
			document("3n2s2xbamucqa", "/post", "blog/old"),
			document("3n2s2xbamucqb", "/gone", "blog/older"),
		);
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<Router><StandardSite/><RoutesFolder src="routes"/><Redirect path="blog/old" redirect="/blog/post"/></Router>"#,
			),
			(
				"routes/blog/index.md",
				"+++\ntitle = \"Blog\"\ndescription = \"News\"\n\n[StandardSitePub]\naccount = \"beetmania.beet.org\"\n+++\n\n# Blog",
			),
			("routes/blog/post.md", "+++\ntitle = \"Post\"\n+++\n\n# Post"),
			("derived/standard-site.json", index.as_str()),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		let report = check(&mut world, root).await;
		let mut routes = report
			.diagnostics
			.iter()
			.filter(|diagnostic| {
				diagnostic.kind == DiagnosticKind::DeadPublishedUrl
					&& diagnostic.is_error()
			})
			.map(|diagnostic| diagnostic.route.clone().unwrap().to_string())
			.collect::<Vec<_>>();
		routes.sort();
		routes.xpect_eq(vec!["blog/gone".to_string(), "blog/older".into()]);
	}
}
