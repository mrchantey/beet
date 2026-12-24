//! The `Startup` entry loader: resolve the package, compile or read its
//! record, activate its entry onto a root carrying the package store, and let
//! the loaded tree run itself.
//!
//! Added by [`LaunchPlugin`], which is the whole of what makes a binary a beet
//! runtime beyond its chosen capability plugins.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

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
#[derive(Debug, Default, Clone, Copy)]
pub struct LaunchPlugin;

impl Plugin for LaunchPlugin {
	fn build(&self, app: &mut App) { app.add_systems(Startup, load_entry); }
}

/// Positional commands that run ANOTHER program, so the `--entry`, `--package` and
/// `--replica` on this process's argv belong to that program and are forwarded
/// untouched rather than read as this launch's own.
///
/// Absent by default: a binary whose commands all run in-process has nothing to
/// forward. `beet run-wasm <module>` is the one beet ships, and the crate that
/// owns that command is the one that inserts this.
#[derive(Debug, Default, Clone, Resource)]
pub struct ArgvPassthrough(Vec<SmolStr>);

impl ArgvPassthrough {
	/// Declare the commands whose argv belongs to a child program.
	pub fn new(commands: impl IntoIterator<Item = impl Into<SmolStr>>) -> Self {
		Self(commands.into_iter().map(Into::into).collect())
	}

	/// Whether `args` names one of them, ie whether this launch's `--entry`,
	/// `--package` and `--replica` are somebody else's.
	pub fn forwards(&self, args: &CliArgs) -> bool {
		args.path
			.first()
			.is_some_and(|command| self.0.contains(command))
	}
}

/// `Startup`: resolve the package store and load the entry, all on the async
/// runtime so the compile, the record reads and every fetch go through the
/// one store and PDS without ever blocking the runtime (which is
/// single-threaded on wasm). The runtime loop drives the task; its build fires
/// `Ready` on the root, where the `CallOnReady` verb fans the process request
/// out to the entry's servers. The process then stays alive until something
/// writes `AppExit`, so nothing is held by hand here. A failed resolve or load
/// logs and exits with an error rather than panicking. Target-agnostic: every
/// runtime loads the same way, differing only in how
/// [`entry_build::resolve_entry`] finds the package.
///
/// The binary's own [`CrateRegistration`] is NOT spawned here: it names the
/// binary's cargo features, which only the binary knows, so it spawns its own
/// before `run` (see [`LaunchPlugin`]).
fn load_entry(world: &mut World) {
	// the binary consumes only its own args here; the loaded tree re-parses argv.
	let args = CliArgs::parse_env();
	// whether those args belong to a CHILD program this process is only hosting,
	// declared by whichever crate owns such a command.
	let forwards_argv = world
		.get_resource::<ArgvPassthrough>()
		.is_some_and(|passthrough| passthrough.forwards(&args));
	// the process config, parsed strictly once: entry resolution and the build
	// both read it, and a malformed knob fails the launch rather than warning.
	let config = match BootstrapConfig::from_env() {
		Ok(config) => config,
		Err(err) => {
			error!("{err}");
			world.write_message(AppExit::error());
			return;
		}
	};
	world.run_async_local(async move |world: AsyncWorld| {
		// the wasm runner forwards the *module's* flags on this same argv, so a
		// `beet run-wasm <module> --entry=<wasm-entry> --package=fs ...` invocation
		// carries a `--entry`/`--package` meant for the wasm module, not this native
		// runner. When acting as the runner (first positional `run-wasm`), drop
		// them and discover the workspace command entry; the `<RunWasm/>` route
		// forwards the module's own config on via `ChildProcess::with_bootstrap`.
		let (package_uri, replica, entry) = match forwards_argv {
			true => (None, None, None),
			false => (
				config.package.as_ref(),
				config.replica.as_ref(),
				config.entry.as_deref(),
			),
		};
		// a browser resolves exactly as every other runtime: its served page's
		// bootstrap named an http package store, which replicates into IndexedDB.
		let resolved =
			match entry_build::resolve_entry(package_uri, replica, entry)
				.await
				.and_then(|resolved| {
					resolved.pinned(match forwards_argv {
						true => None,
						false => config.package_cid.as_ref(),
					})
				}) {
				Ok(resolved) => resolved,
				Err(err) => {
					error!("{err}");
					world.write_message(AppExit::error()).await;
					return;
				}
			};
		if let Err(err) = launch(&world, &config, resolved).await {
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
) -> Result {
	#[cfg(all(target_arch = "wasm32", feature = "client_io"))]
	if config.watch {
		let watch = ClientIoWatch::page(resolved.package_store.clone())?;
		world
			.with(move |world: &mut World| {
				world.spawn(watch);
			})
			.await;
	}
	// a browser keeps its user's home on the device, under every package
	// it opens
	if let Some(home) = HomeTableStore::device()? {
		world
			.with(move |world: &mut World| {
				world.global_mut().insert(home);
			})
			.await;
	}
	// a browser's user is signed in before the package reads anything of
	// theirs, and the page a sign in returns to loads no package at all
	#[cfg(feature = "atproto")]
	if !UserSignIn::open(world).await {
		return OK;
	}
	entry_build::load_launch(
		world,
		&resolved,
		BlobCache::local(),
		config.watch,
	)
	.await?;
	Ok(())
}
