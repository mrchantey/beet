//! beet_core's integration tests, one binary. The runner's own suites
//! (`no_tests`, `panic_location`, `stagger_output`, `timeout_params`,
//! `test_test`) assert on their process and stay their own targets.
beet_core::test_main!();

// alias the crate's modules at the test root so the `crate::…` paths the
// `rsx!`, `#[template]` and `#[beet_core::test]` macros emit resolve in this
// integration test (whose `CARGO_PKG_NAME` is `beet_core`).
#[allow(unused_imports)]
use beet_core::exports;
#[allow(unused_imports)]
use beet_core::prelude;
use beet_core::testing;

mod bundle_effect;
mod component_lifecycle;
mod env_ext;
#[cfg(all(feature = "rsx", feature = "serde"))]
mod rsx;
#[cfg(feature = "tokens")]
mod to_tokens;
