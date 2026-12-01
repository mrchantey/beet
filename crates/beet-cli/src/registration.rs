//! This binary's own compiled surface, as an entry's `<RequireCfg/>` reads it.
use beet::prelude::*;

/// Every `beet-cli` feature this build enabled, so an entry's `<RequireCfg/>`
/// and the `--required-features` knob verify against the running binary.
/// Spawned by every entry driver (the native binary, the wasm binary, the
/// Worker) before the entry loads.
///
/// The PRIMARY registration: an unprefixed requirement resolves here. A
/// downstream binary spawns its own instead, naming its own features, which is
/// why this is beet-cli's and not the launch core's.
pub fn cli() -> CrateRegistration { crate_registration!().with_skip_prefix() }

#[cfg(test)]
mod test {
	use super::*;

	/// The manifest's features reach the registration through the facade,
	/// `default` itself expanded rather than recorded.
	#[beet::test]
	fn registers_default_features() {
		let registration = cli();
		registration.crate_name().xpect_eq("beet-cli");
		registration.skip_prefix().xpect_true();
		registration.has_feature("scene").xpect_true();
		registration.has_feature("cloudflare").xpect_false();
		registration.has_feature("default").xpect_false();
	}
}
