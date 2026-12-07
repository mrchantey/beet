//! Integration test for a Lightsail box running a package's release.
//! Takes approx 20 mins, most of it the runtime's build.

beet_core::test_main!();

use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_router::prelude::*;

mod runtime_utils;
use runtime_utils::*;

#[beet_core::test(timeout_ms = 1_800_000)]
#[ignore = "deploys resources and takes twenty minutes"]
async fn lightsail_lifecycle() {
	let package = TestPackage::new("lightsail-test", &["aws"]);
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
