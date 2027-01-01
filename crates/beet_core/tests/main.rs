//! beet_core's integration tests, one binary. The runner's own suites
//! (`no_tests`, `panic_location`, `stagger_output`, `timeout_params`,
//! `test_test`) assert on their process and stay their own targets.
beet_core::test_main!();

mod bundle_effect;
mod component_lifecycle;
mod env_ext;
#[cfg(all(feature = "rsx", feature = "serde"))]
mod rsx;
#[cfg(feature = "tokens")]
mod to_tokens;
