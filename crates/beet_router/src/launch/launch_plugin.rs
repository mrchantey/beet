//! The `Startup` entry loader: resolve the package, compile or read its
//! record, activate its entry onto a root carrying the package store, and let
//! the loaded tree run itself.
//!
//! Added by [`LaunchPlugin`], which is the whole of what makes a binary a beet
//! runtime beyond its chosen capability plugins.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(all(feature = "shell", unix))]
use beet_ui::prelude::*;

/// Adds the [`Startup`] entry loader, ie the half of a beet binary that is not
/// its capabilities.
///
/// A binary is otherwise unopinionated: it links a library of capabilities
/// (registered reflect types) and ships zero behavior, and the entry document
/// decides what runs. This plugin is what finds and builds that document.
///
/// The binary spawns its own [`CrateRegistration`] before `run`, marked
/// [`with_skip_prefix`](CrateRegistration::with_skip_prefix): a load set's
/// requirement naming an unprefixed feature resolves against it, and only the
/// binary knows which cargo features it was compiled with. A binary that
/// spawns none fails any unprefixed check with a message saying so.
///
/// A signal asking the binary to end is an exit like any other
/// (`ExitSignalPlugin`), on unix.
#[derive(Debug, Default, Clone, Copy)]
pub struct LaunchPlugin;

impl Plugin for LaunchPlugin {
	fn build(&self, app: &mut App) {
		#[cfg(unix)]
		app.add_plugins(ExitSignalPlugin);
		app.add_systems(Startup, load_entry);
	}
}

/// `Startup`: resolve the package store and load the entry, all on the async
/// runtime so the compile, the record reads and every fetch go through the
/// one store and PDS without ever blocking the runtime (which is
/// single-threaded on wasm). The runtime loop drives the task; its build fires
/// `Ready` on the root, where the `CallOnReady` verb fans the process request
/// out to the entry's servers. The process then stays alive until something
/// writes `AppExit`, so nothing is held by hand here. A failed resolve or load
/// logs and exits with an error rather than panicking, and a command line with
/// no entry to run answers what the binary is ([`Welcome`]). Target-agnostic: every
/// runtime loads the same way, differing only in how
/// [`entry_build::resolve_entry`] finds the package.
///
/// The binary's own [`CrateRegistration`] is NOT spawned here: it names the
/// binary's cargo features, which only the binary knows, so it spawns its own
/// before `run` (see [`LaunchPlugin`]).
fn load_entry(world: &mut World) {
	// asked of the binary rather than of anything it runs
	let args = CliArgs::parse_env();
	let is_command_line = env_ext::is_command_line() && args.path.is_empty();
	if is_command_line && args.params.contains("version") {
		cross_log!("{}", Welcome::new(world).version_line());
		world.write_message(AppExit::Success);
		return;
	}
	// the process config, parsed strictly once: entry resolution and the build
	// both read it, and a malformed knob fails the launch rather than warning.
	// A command running another program takes that program's flags after a
	// `--`, so none of them is read here.
	let config = match BootstrapConfig::from_env() {
		Ok(config) => config,
		Err(err) => {
			error!("{err}");
			world.write_message(AppExit::error());
			return;
		}
	};
	// the runtime holding its person's PTY sessions, which loads no entry
	#[cfg(all(feature = "shell", unix))]
	match PtyHolder::from_launch(&config) {
		Ok(None) => {}
		Ok(Some(holder)) => {
			world.spawn(holder);
			return;
		}
		Err(err) => {
			error!("{err}");
			world.write_message(AppExit::error());
			return;
		}
	}
	world.run_async_local(async move |world: AsyncWorld| {
		// a browser resolves exactly as every other runtime: its served page's
		// bootstrap named an http package store, which replicates into IndexedDB.
		let resolved = match entry_build::resolve_entry(
			config.package.as_ref(),
			config.replica.as_ref(),
			config.entry.as_deref(),
		)
		.await
		.and_then(|resolved| resolved.pinned(config.package_cid.as_ref()))
		{
			Ok(resolved) => resolved,
			Err(err) => {
				let exit = match err.downcast_ref::<NoEntryFound>() {
					// a command line with nothing to run is told what the
					// binary is
					Some(missing) if is_command_line => {
						let welcome = world.with(Welcome::new).await;
						match args.params.contains("help") {
							true => {
								cross_log_noline!("{}", welcome.for_stdout())
									.ok();
								AppExit::Success
							}
							false => {
								cross_log_error!(
									"{}",
									welcome
										.with_missing(missing.clone())
										.for_stderr()
										.trim_end()
								);
								AppExit::error()
							}
						}
					}
					_ => {
						error!("{err}");
						AppExit::error()
					}
				};
				world.write_message(exit).await;
				return;
			}
		};
		// a panic ends the launch as an error does, never the task alone with
		// the process left waiting for an entry that never comes
		if let Err(err) = world
			.run_async_local_then(async move |world: AsyncWorld| {
				launch(&world, &config, resolved, &args.path).await
			})
			.await
		{
			error!("{err}");
			world.write_message(AppExit::error()).await;
		}
	});
}

/// Load the resolved entry on the async runtime, every fetch kept in the
/// runtime's [`BlobCache::local`]. The entry runs itself: its own
/// `CallOnReady` acts on its `Ready` and boots the servers. Target-agnostic.
///
/// `--watch` is the dev loop, opt-in so a running presentation never reloads
/// underfoot: the entry's directory is watched ([`WatchDir`]), so an edit is
/// the package store's change and the package follows it, compiling again
/// and reloading every instance of what changed; a browser runtime instead
/// watches its store through the channel of the server that served its page
/// ([`ClientIoWatch`]), where that server watches too.
async fn launch(
	world: &AsyncWorld,
	config: &BootstrapConfig,
	resolved: ResolvedEntry,
	command: &[SmolStr],
) -> Result {
	let cache = BlobCache::local();
	let resolved = resolved.kept_in_browser(&cache);
	#[cfg(all(target_arch = "wasm32", feature = "client_io"))]
	if config.watch {
		let watch = ClientIoWatch::page(resolved.package_store.clone())?;
		world
			.with(move |world: &mut World| {
				world.spawn(watch);
			})
			.await;
	}
	// the page a sign in returns to loads no package at all
	if !entry_build::open_user(world).await? {
		return OK;
	}
	entry_build::load_launch(world, &resolved, cache, config.watch, command)
		.await?;
	Ok(())
}
