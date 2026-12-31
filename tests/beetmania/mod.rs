//! Shared loader for the on-disk `examples/beetmania` no-code example, used by the
//! project-level `beetmania` render, `beetmania_tui` live-terminal and
//! `beetmania_browser` test suites.
//!
//! Files in a `tests/` subdirectory are not compiled as their own test target, so
//! this module is `#[path]`-included by both suites rather than run on its own.
use beet::prelude::*;

/// Build the on-disk `examples/beetmania` site into a router root on `world`,
/// returning it. The launch the `beet` binary runs: the package compiled into
/// its `.beet/pds/`, its record linked and the entry activated onto a root
/// carrying the store and the linked package (which `<RoutesFolder>` spawns its
/// rows from), then settled so every route and document is there
/// before the first request.
///
/// The load declares no run, so the entry's declared servers stay
/// dormant: callers render or navigate the site rather than boot it.
/// `RouterPlugin` registers the spread server/middleware types (`CliServer`,
/// `TuiServer`, `Layout`, ...); `SshTuiServer` needs the ssh transport and is
/// absent, so its spread is skipped, exactly as a lean serve build would.
pub async fn build_site(world: &mut World) -> Entity {
	world.insert_resource(pkg_config!());
	// beet's binary, whose graph says what the browser runtime the entry
	// declares does build
	world.spawn(
		crate_registration!()
			.with_graph(&[("web_ui", &["web"]), ("web", &[]), ("project", &[])])
			.with_skip_prefix(),
	);
	let store = BlobStore::new(FsStore::new(
		AbsPath::new_workspace_rel("examples/beetmania").unwrap(),
	));
	let root = world
		.run_async_local_then(async move |world| {
			entry_build::load_entry(
				&world,
				&ResolvedEntry::source(store, fwd_path!("main.bsx")),
				BlobCache::new(BlobStore::temp()),
				(),
			)
			.await
		})
		.await
		.unwrap();
	AsyncRunner::settle_async_tasks(world).await;
	root
}
