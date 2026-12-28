//! Shared fixtures for the [`Script`] tests.
use crate::prelude::*;
pub(crate) use crate::scripting::dynamic::test_ext::test_world;
use beet_core::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Run `script` against a throwaway async world under the default
/// [`ScriptConfig`].
pub(crate) async fn run_script<Input, Output>(
	script: &str,
	input: Input,
) -> Result<Output>
where
	Input: 'static + Send + Sync + Serialize,
	Output: 'static + Send + Sync + DeserializeOwned,
{
	run_script_with(script, input, ScriptConfig::default()).await
}

/// [`run_script`], under a config other than the default.
///
/// Drives its own world to completion, since every evaluation is handed to a
/// local task and resolves at a sync point.
pub(crate) async fn run_script_with<Input, Output>(
	script: &str,
	input: Input,
	config: ScriptConfig,
) -> Result<Output>
where
	Input: 'static + Send + Sync + Serialize,
	Output: 'static + Send + Sync + DeserializeOwned,
{
	let script = Script::<Input, Output>::new(script);
	AsyncPlugin::world()
		.run_async_local_then(move |world| async move {
			script.run(input, world, &config).await
		})
		.await
}

/// Spawn a scripted leaf on `world` and call it as a behavior tree would, the
/// shape every world-bridge test takes.
pub(crate) async fn run_leaf(
	world: &mut World,
	script: &str,
) -> Result<Outcome> {
	run_leaf_with(world, script, ScriptConfig::default()).await
}

/// [`run_leaf`], under a config other than the default.
pub(crate) async fn run_leaf_with(
	world: &mut World,
	script: &str,
	config: ScriptConfig,
) -> Result<Outcome> {
	world
		.spawn((RunScript, Value::Str(script.into()), config))
		.call::<(), Outcome>(())
		.await
}

/// The value a script left on `entity`.
pub(crate) fn read_value(
	world: &mut World,
	entity: Entity,
	ident: &str,
) -> Value {
	WorldRead::get(world, entity, ident, &ScriptConfig::default())
		.unwrap()
		.unwrap()
}

/// A script answering the globals it holds, sorted, less those every backend
/// installs for it.
pub(crate) const SCRIPT_GLOBALS: &str = r#"{
	const names = new Set();
	for (
		let scope = globalThis;
		scope && scope !== Object.prototype;
		scope = Object.getPrototypeOf(scope)
	) {
		for (const name of Object.getOwnPropertyNames(scope)) names.add(name);
	}
	return [...names]
		.filter((name) => name !== "console" && name !== "input" && !name.startsWith("__"))
		.sort();
}"#;

/// The sandbox's worker with every host global left in place.
#[cfg(all(feature = "std", not(feature = "quickjs"), target_arch = "wasm32"))]
pub(crate) fn open_worker() -> String {
	let open = SandboxDocument::worker().replace("!KEEP.has(name)", "false");
	open.as_str().xpect_not_eq(SandboxDocument::worker());
	open
}

/// The globals [`SandboxDocument::worker`] keeps, sorted, read from its source.
pub(crate) fn kept_globals() -> Vec<String> {
	let (_, rest) = SandboxDocument::worker().split_once("new Set(").unwrap();
	let mut names = rest
		.split('"')
		.nth(1)
		.unwrap()
		.split(' ')
		.map(str::to_string)
		.collect::<Vec<_>>();
	names.sort();
	names
}

/// Reaching for a host's global fails alike on every backend, an ordinary
/// `ReferenceError` naming it, so a script never works on one and not another.
pub(crate) async fn host_globals_are_reference_errors() {
	for global in ["fetch", "setTimeout", "Worker", "location", "self"] {
		run_script::<(), ()>(&format!("{global}('/')"), ())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("ReferenceError")
			.xpect_contains(&format!("{global} is not defined"));
	}
}
