//! Hosting an account: [`HostedPds`], a PDS's own copy of a repo and its
//! spaces laid out over one partition of a [`TableStore`](crate::prelude::TableStore).
mod account_move;
mod account_rows;
mod event_log;
mod host_account;
mod host_answer;
mod host_auth;
mod host_oauth;
mod host_repo;
mod host_rows;
mod host_secret;
mod host_settle;
mod host_space;
mod hosted_batch;
mod hosted_move;
mod hosted_pds;
mod oauth_client_metadata;
mod outbound;
mod pds_call;
mod pds_host;
#[cfg(feature = "aws")]
mod kms_signer;
mod pds_limits;
mod pds_service;
mod pds_verbs;
mod plc_operation;
mod repo_car;
mod repo_commit;
mod repo_event;
mod repo_tree;
mod scope_grants;
mod sign_ins;
mod space_policies;
mod space_rows;
#[cfg(all(
	test,
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
pub(crate) mod test_pds;
#[cfg(all(
	test,
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod host_test;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test_plc;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
pub use test_plc::*;
pub use account_move::*;
pub use account_rows::*;
pub use event_log::*;
pub use host_oauth::*;
pub use host_rows::*;
pub use host_secret::*;
pub use host_settle::*;
pub use hosted_pds::*;
pub use oauth_client_metadata::*;
pub use pds_host::*;
#[cfg(feature = "aws")]
pub use kms_signer::*;
pub use pds_limits::*;
pub use pds_service::*;
pub use pds_verbs::*;
pub use plc_operation::*;
pub use repo_car::*;
pub use repo_commit::*;
pub use repo_event::*;
pub use repo_tree::*;
pub use scope_grants::*;
pub use sign_ins::*;
pub use space_policies::*;
pub use space_rows::*;
