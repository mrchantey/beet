beet_core::test_main!();

use beet_core::prelude::*;
use beet_core::testing;

/// The workspace root holds this crate, whatever its checkout is named
/// (`beet`, `wt1`).
fn holds_this_crate(root: &str) -> bool {
	env!("CARGO_MANIFEST_DIR").starts_with(root.trim_end_matches('/'))
}

#[beet_core::test]
fn var() {
	env_ext::var("BEET_WORKSPACE_ROOT")
		.unwrap()
		.xmap(|root| holds_this_crate(&root))
		.xpect_true();
}

#[beet_core::test]
fn vars_filtered() {
	// implicitly tests `vars()`
	let filter = GlobFilter::default().with_include("BEET_WORKSPACE_ROOT");
	let vars = env_ext::vars_filtered(filter);
	vars.len().xpect_eq(1);
	vars[0].0.xref().xpect_eq("BEET_WORKSPACE_ROOT");
	holds_this_crate(&vars[0].1).xpect_true();
}
