//! beet_infra's integration tests, one binary: each compute's live lifecycle,
//! ignored by default since each deploys real resources.
beet_core::test_main!();

mod fargate;
mod lambda;
mod lightsail;
mod runtime_utils;
