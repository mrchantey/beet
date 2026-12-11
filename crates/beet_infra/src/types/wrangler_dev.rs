//! A verb run against a local `wrangler dev` rather than Cloudflare.
use beet_core::prelude::*;

/// Runs the Cloudflare steps beneath it against a local `wrangler dev`, ie
/// `<Route path="local" {(ExchangeSequence, WranglerDev)}>`. A push beneath
/// it reaches an R2 package store as the local bucket's directory
/// ([`bucket_dir`](Self::bucket_dir)) rather than R2's S3 api, so it needs no
/// account or token, and [`WranglerDevServe`](crate::prelude::WranglerDevServe)
/// loads that directory into the dev server's bucket as the Worker starts.
/// The Worker then boots the release through its binding, pinned to its cid,
/// exactly as a deployed one does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct WranglerDev;

impl WranglerDev {
	/// The directory holding the local bucket `bucket`, every release ever
	/// pushed to it, ie `target/wrangler-dev/beet-hello-site`.
	pub fn bucket_dir(bucket: &str) -> Result<AbsPath> {
		AbsPath::new_workspace_rel("target/wrangler-dev")?
			.join(bucket)
			.xok()
	}
}
