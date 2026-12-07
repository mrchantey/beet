//! Integration test for a Lambda function running a package's release.
//! Takes approx 15 mins, most of it the runtime's build.

beet_core::test_main!();

use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_router::prelude::*;

mod runtime_utils;
use runtime_utils::*;

#[beet_core::test(timeout_ms = 1_800_000)]
#[ignore = "deploys resources and takes fifteen minutes"]
async fn lambda_lifecycle() {
	let package = TestPackage::new("lambda-test", &["lambda"]);
	lifecycle(
		"lambda-test",
		&package,
		|| {
			LambdaBlock::default()
				.with_exec_route("serve")
				.with_bootstrap(BootstrapConfig {
					server: Some(ServerFilter::new("http")),
					..default()
				})
		},
		|package| {
			(ExchangeSequence, children![
				TofuApply::for_layer("storage"),
				NativeRuntime::new(package.clone()),
				PackagePush::new(package.clone()),
				TofuApply::default(),
			])
		},
		"main-lambda--function_url",
		|url| format!("{url}version"),
	)
	.await;
}
