#![doc = include_str!("../README.md")]

// the bindings generator names this crate `beet_infra`, here as anywhere
extern crate self as beet_infra;

beet_core::test_main!();

// the deploy verbs: most shell out (tofu, cargo, docker, ssh, wrangler), so
// they are native-only. A wasm consumer gets the definitions without the
// execution.
#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
mod actions;
pub mod bindings;
mod blocks;
// where a runner's process runs, and the engines that provision each kind
#[cfg(all(feature = "environments", not(target_arch = "wasm32")))]
mod environment;
// a package's deploy credentials, one per provider, and the gate a stack's deploy
// and elevated deploy pass through: native, since a converge reads and seals
// the package's secrets document and hands its session to child processes.
#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
mod credentials;
// the mail stack's blocks and their declarative identity inputs. Definitions
// only, so a wasm consumer authors a mail stack like any other.
#[cfg(feature = "mail")]
mod mail;
pub mod terra;
mod types;
// the `build-wasm` route action, a cargo/wasm-bindgen/wasm-opt child process.
#[cfg(all(feature = "beet_router", not(target_arch = "wasm32")))]
mod wasm;

// the terraform-schema-to-Rust code generator, a build-time tool that runs
// `tofu providers schema` and writes source files.
#[cfg(all(feature = "bindings_generator", not(target_arch = "wasm32")))]
pub mod bindings_generator;

pub mod prelude {
	#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
	pub use crate::actions::*;
	pub use crate::bindings;
	#[allow(unused)]
	pub use crate::blocks::*;
	#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
	pub use crate::credentials::*;
	#[cfg(all(feature = "environments", not(target_arch = "wasm32")))]
	pub use crate::environment::*;
	#[cfg(feature = "mail")]
	pub use crate::mail::*;
	pub use crate::terra;
	#[cfg(not(target_arch = "wasm32"))]
	pub use crate::terra::tofu;
	pub use crate::types::*;
	#[cfg(all(feature = "beet_router", not(target_arch = "wasm32")))]
	pub use crate::wasm::*;
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			AsyncPlugin,
			ScenePlugin,
			RecordPlugin,
			InfraPlugin,
		))
		.unwrap();
	}
}
