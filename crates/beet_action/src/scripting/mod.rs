// What a script is granted, what it is evaluated as and the document a page
// runs it in: plain data and text, so a runtime with no script engine still
// renders a page whose tab runs one.
mod component_ident;
mod script_body;
mod script_config;
mod script_sandbox;
pub use component_ident::*;
pub use script_body::*;
pub use script_config::*;
pub use script_sandbox::*;

// The `Script`/`ScriptAction` types marshal their `Input`/`Output` through
// serde, and JSON is the wire currency of every backend, so the `scripting`
// feature pulls both (`serde` + `json`) and one gate serves them.
#[cfg(feature = "scripting")]
mod drawing_script;
#[cfg(feature = "scripting")]
mod script;
#[cfg(feature = "scripting")]
mod script_action;
#[cfg(feature = "scripting")]
pub use drawing_script::*;
#[cfg(feature = "scripting")]
pub use script::*;
#[cfg(feature = "scripting")]
pub use script_action::*;

// The behavior-tree front-end: the `OutcomeScript` marker every `RunScript`
// requires, which is all it takes to make a script a leaf.
#[cfg(feature = "scripting")]
mod outcome_script;
#[cfg(feature = "scripting")]
pub use outcome_script::*;

#[cfg(all(test, feature = "scripting"))]
pub(crate) mod test_ext;

// The world bridge. Pure data and world work, so it needs no engine: which
// backend evaluates the script is a separate question, answered below.
#[cfg(feature = "scripting")]
mod dynamic;
#[cfg(feature = "scripting")]
pub use dynamic::*;

// The wire format, compiled with the host-realm backend that speaks it and no
// wider: the embedded engine calls the engine directly and needs none of it.
// It is also not part of beet's surface: a consumer names `Script`, never a
// `ScriptRequest`, so the re-export is crate-internal.
#[cfg(all(
	feature = "scripting",
	feature = "std",
	not(feature = "quickjs"),
	target_arch = "wasm32"
))]
pub(crate) mod protocol;
#[cfg(all(
	feature = "scripting",
	feature = "std",
	not(feature = "quickjs"),
	target_arch = "wasm32"
))]
pub(crate) use protocol::*;

// The embedded engine: a separate axis from `scripting`, and a target-agnostic
// one. `quickjs` compiles it in everywhere, wasm included.
#[cfg(feature = "quickjs")]
mod quickjs_backend;
#[cfg(feature = "quickjs")]
pub(crate) use quickjs_backend::run_quickjs;
#[cfg(feature = "quickjs")]
mod quickjs_engine;
#[cfg(feature = "quickjs")]
pub(crate) use quickjs_engine::EngineGlobals;
#[cfg(feature = "quickjs")]
pub use quickjs_engine::SpareEngine;
#[cfg(feature = "quickjs")]
pub use quickjs_engine::SpareEnginePlugin;

// The browser fallback, compiled only when the embedded engine is absent: a
// worker in a sandboxed iframe borrows its isolation from the browser, so a
// browser binary runs scripts with no engine compiled in.
#[cfg(all(
	feature = "scripting",
	feature = "std",
	not(feature = "quickjs"),
	target_arch = "wasm32"
))]
mod iframe_backend;
#[cfg(all(
	feature = "scripting",
	feature = "std",
	not(feature = "quickjs"),
	target_arch = "wasm32"
))]
pub(crate) use iframe_backend::run_iframe;
// The wasm test harness runs under deno, which has no DOM to host the iframe, so
// the iframe's protocol twin, a permissionless deno Worker, stands in for it
// there and nowhere else.
#[cfg(all(
	test,
	feature = "scripting",
	feature = "std",
	not(feature = "quickjs"),
	target_arch = "wasm32"
))]
mod deno_worker_backend;
#[cfg(all(
	test,
	feature = "scripting",
	feature = "std",
	not(feature = "quickjs"),
	target_arch = "wasm32"
))]
pub(crate) use deno_worker_backend::run_deno_worker;
