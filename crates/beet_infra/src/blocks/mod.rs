#![allow(unused)]
mod block;
pub use block::*;
// The atproto handles a domain publishes: one TXT record per declared account,
// through the Cloudflare zone the dns module emits into, and the probe asking
// the network whether each resolves. The probe is an http read rather than a
// deploy verb that shells out, so it compiles on every target beside the block.
#[cfg(feature = "atproto")]
mod atproto_handle_block;
#[cfg(feature = "atproto")]
mod atproto_handle_probe;
#[cfg(feature = "atproto")]
pub use atproto_handle_block::*;
#[cfg(feature = "atproto")]
pub use atproto_handle_probe::*;
// The lexicons a domain names the publisher of: one `_lexicon` TXT record per
// authority, the publish converging them into the publisher's public repo,
// and the probe resolving each as a stranger does.
#[cfg(feature = "atproto")]
mod atproto_lexicon_block;
#[cfg(feature = "atproto")]
mod atproto_lexicon_probe;
#[cfg(feature = "atproto")]
mod atproto_lexicon_publish;
#[cfg(feature = "atproto")]
pub use atproto_lexicon_block::*;
#[cfg(feature = "atproto")]
pub use atproto_lexicon_probe::*;
#[cfg(feature = "atproto")]
pub use atproto_lexicon_publish::*;
// A block whose resource is a store, its erased half and the generic runtime
// attach; the marker naming which store block is the package store, and the
// block naming a store this deploy does not create. Feature-free, so a lean
// binary reads the same declarations a deploy does.
mod store_block;
pub use store_block::*;
mod package_store_block;
pub use package_store_block::*;
mod store_uri_block;
pub use store_uri_block::*;
// A secret a deployed runtime reads from its stack's secret store, and the
// relation a compute grants read on it through. Feature-free like the store
// declarations: the deployed binary reads the same declaration.
mod secret_block;
pub use secret_block::*;
// The machine-level memory config every box block shares: a swapfile, a ceiling
// on the unit that matters, and a per-minute sampler. Ungated — a box block of
// any provider renders the same three pieces.
mod memory_guards;
pub use memory_guards::*;
#[cfg(feature = "lambda_block")]
mod lambda;
#[cfg(feature = "lambda_block")]
pub use lambda::*;
#[cfg(feature = "lightsail_block")]
mod lightsail;
#[cfg(feature = "lightsail_block")]
pub use lightsail::*;
#[cfg(feature = "fargate_block")]
mod fargate;
#[cfg(feature = "fargate_block")]
pub use fargate::*;
// The AWS IAM lowering every AWS compute block shares. Gated on the bindings
// feature the s3 block (and so every declared grant kind) needs.
#[cfg(feature = "bindings_aws_common")]
mod iam_policy;
#[cfg(feature = "bindings_aws_common")]
pub use iam_policy::*;
// The DNS module is reused by the lambda, fargate and lightsail blocks, and by
// the cloudflare failover (which calls its `ensure_cloudflare_provider`); gate
// it on any of them.
#[cfg(any(
	feature = "lambda_block",
	feature = "fargate_block",
	feature = "lightsail_block",
	feature = "cloudflare_dns"
))]
mod dns;
#[cfg(any(
	feature = "lambda_block",
	feature = "fargate_block",
	feature = "lightsail_block",
	feature = "cloudflare_dns"
))]
pub use dns::*;
// The opt-in Cloudflare LB failover (uses the dns module + cloudflare LB bindings).
#[cfg(feature = "cloudflare_dns")]
mod failover;
#[cfg(feature = "cloudflare_dns")]
pub use failover::*;
// The terraform-created R2 bucket: the off-account cold store. Gated with the
// failover since both ride the cloudflare provider config the dns module owns.
#[cfg(feature = "cloudflare_dns")]
mod r2_bucket_block;
#[cfg(feature = "cloudflare_dns")]
pub use r2_bucket_block::*;
#[cfg(feature = "bindings_aws_common")]
mod s3_bucket_block;
#[cfg(feature = "bindings_aws_common")]
pub use s3_bucket_block::*;
// The network the AWS compute blocks sit in, and the company database inside
// it. Neither is mail-specific: the mail stack is simply their first consumer.
#[cfg(feature = "vpc_block")]
mod vpc_block;
#[cfg(feature = "vpc_block")]
pub use vpc_block::*;
#[cfg(feature = "rds_postgres_block")]
mod rds_postgres_block;
#[cfg(feature = "rds_postgres_block")]
pub use rds_postgres_block::*;
// The account-wide SNS topic a stack's alarms and event streams fire into.
#[cfg(feature = "sns_topic_block")]
mod sns_topic_block;
#[cfg(feature = "sns_topic_block")]
pub use sns_topic_block::*;
#[cfg(feature = "bindings_aws_dynamo")]
mod dynamo_table_block;
#[cfg(feature = "bindings_aws_dynamo")]
pub use dynamo_table_block::*;
// The recurring timer, invoking a `LambdaBlock` or a `CloudflareWorkerBlock`.
// The declaration is feature-free, so a Worker's stack declares one with no AWS
// bindings; its EventBridge lowering is `scheduled_job_block`'s, which pulls the
// lambda block whose function ident it composes.
mod scheduled_job_block;
pub use scheduled_job_block::*;
// Cloudflare blocks are plain config components (wrangler-provisioned, not
// terraform), so they need no bindings feature.
#[cfg(feature = "cloudflare_block")]
mod cloudflare_container;
#[cfg(feature = "cloudflare_block")]
pub use cloudflare_container::*;
#[cfg(feature = "cloudflare_block")]
mod cloudflare_worker;
#[cfg(feature = "cloudflare_block")]
pub use cloudflare_worker::*;
