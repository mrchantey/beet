//! Shared deploy-example scaffolding, ported from the infra examples' `utils.rs`.
//!
//! Everything here is platform-agnostic so the AWS examples differ only in their
//! deploy target: the block and the readiness watch. All the AWS infra examples
//! deploy the same package (`examples/beetmania`), each compute running its
//! release. The `#[template]`s in [`templates`](super::templates) wrap these so a
//! `.bsx` deploy entry composes them.
use beet_core::prelude::*;
use beet_infra::prelude::*;

/// A CloudWatch tail of `target`, with an optional timeout after which the
/// follow is killed. The log group composes from the ancestor [`Stack`] when the
/// tail runs, so a watch verb never restates the app identity.
pub fn watch(target: WatchTarget, timeout: Option<Duration>) -> AwsWatch {
	let watch = AwsWatch::for_target(target);
	match timeout {
		Some(timeout) => watch.with_timeout(timeout),
		None => watch,
	}
}
