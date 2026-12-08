//! Integration test for a Fargate service running a package's release.
//! Takes approx 25 mins, most of it the runtime's build and the service roll.

beet_core::test_main!();

use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_router::prelude::*;

mod runtime_utils;
use runtime_utils::*;

#[beet_core::test(timeout_ms = 2_400_000)]
#[ignore = "deploys resources and takes twenty five minutes"]
async fn fargate_lifecycle() {
	let package = TestPackage::new("fargate-test", &["aws", "scene"]);
	lifecycle(
		"fargate-test",
		&package,
		|| {
			FargateBlock::default()
				.with_exec_route("serve")
				.with_bootstrap(BootstrapConfig {
					server: Some(ServerFilter::new("http")),
					..default()
				})
		},
		|package| {
			(ExchangeSequence, children![
				// the stores first: the ECR repo the push targets and the
				// bucket the release lands in
				TofuApply::for_layer("storage"),
				NativeRuntime::new(package.clone()),
				PackagePush::new(package.clone()),
				// the image of the release's runtime, then the service rolled
				// onto it
				BuildDockerImage::default(),
				TofuApply::default(),
			])
		},
		"load_balancer_dns",
		|dns| format!("http://{dns}/version"),
	)
	.await;
}

/// What a failed lifecycle left standing, torn down by hand:
/// `cargo test -p beet_infra --all-features --test fargate -- --ignored fargate_teardown`.
#[beet_core::test(timeout_ms = 1_800_000)]
#[ignore = "destroys resources"]
async fn fargate_teardown() {
	teardown(
		"fargate-test",
		FargateBlock::default().with_exec_route("serve"),
	)
	.await;
}
