//! This binary's own compiled surface, as an entry's `<RequireCfg/>` reads it.
use beet::prelude::*;

/// Every feature `beet-cli` can be compiled with, each recorded if enabled, so
/// an entry's `<RequireCfg/>` and the `--required-features` knob verify against the
/// running binary. Spawned by every entry driver (the native binary, the wasm
/// binary, the Worker) before the entry loads.
///
/// The PRIMARY registration: an unprefixed requirement resolves here. A
/// downstream binary spawns its own instead, naming its own features, which is
/// why this is beet-cli's and not the launch core's.
pub fn cli() -> CrateRegistration {
	crate_registration!({
		features: [
			"atproto",
			"av",
			"aws",
			"cloudflare",
			"extra",
			"geoip",
			"infra",
			"lambda",
			"ml",
			"net",
			"ooxml",
			"pdf",
			"qrcode",
			"scene",
			"secure",
			"sockets",
			"sqlite",
			"ssh",
			"standard_site_extra",
			"thread",
			"tui",
			"vault",
			"web",
			"web_examples",
			"web_full",
			"web_head",
			"web_min",
			"web_render",
			"web_sw",
			"web_ui",
			"winit",
		]
	})
	.with_skip_prefix()
}
