//! Integration test for a Lightsail box running a package's release.
//! Takes approx 40 mins: the runtime's build, then four rolls of the box.

beet_core::test_main!();

use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_router::prelude::*;

mod runtime_utils;
use runtime_utils::*;

#[beet_core::test(timeout_ms = 3_000_000)]
#[ignore = "deploys resources and takes forty minutes"]
async fn lightsail_lifecycle() {
	let package = TestPackage::new("lightsail-test", &["aws", "scene"]);
	lifecycle(
		"lightsail-test",
		&package,
		|| {
			LightsailBlock::default()
				.with_exec_route("serve")
				.with_bootstrap(BootstrapConfig {
					server: Some(ServerFilter::new("http")),
					..default()
				})
		},
		|package| {
			(ExchangeSequence, children![
				EnsureSshAuthority::default(),
				TofuApply::for_layer("storage"),
				NativeRuntime::new(package.clone()),
				PackagePush::new(package.clone()),
				TofuApply::default(),
				LightsailRelease::default(),
			])
		},
		LightsailBlock::ADDRESS_OUTPUT,
		|address| format!("http://{address}/version"),
	)
	.await;
}

/// What a failed lifecycle left standing, torn down by hand:
/// `cargo test -p beet_infra --all-features --test lightsail -- --ignored lightsail_teardown`.
#[beet_core::test(timeout_ms = 1_800_000)]
#[ignore = "destroys resources"]
async fn lightsail_teardown() {
	teardown(
		"lightsail-test",
		LightsailBlock::default().with_exec_route("serve"),
	)
	.await;
}
