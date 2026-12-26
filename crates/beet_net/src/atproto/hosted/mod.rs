//! Hosting accounts: a PDS any atproto app, relay or other host speaks to,
//! made of a [`TableStore`](crate::prelude::TableStore), a
//! [`BlobStore`](crate::prelude::BlobStore) and three secrets, natively or in a
//! Worker with each account a Durable Object.
//!
//! ```mermaid
//! flowchart TD
//!     serve["ServePds, the network"] --> host[PdsHost]
//!     verbs["PdsVerbs, the operator"] --> host
//!     service["PdsService, the declaration"] --> host
//!     host --> account["an account's partition: HostedPds, its keys and sign ins"]
//!     host --> own["the host's partition: handles, standings, EventLog"]
//!     account --> files["its files, in a BlobStore"]
//!     account --> owed["what it owes: events, news of a space"]
//!     owed -->|"settled, once the write is kept"| own
//!     own --> relays[relays and syncers]
//! ```
//!
//! - [`PdsService`] declares one, [`PdsVerbs`] are its
//!   operator's commands and [`ServePds`] the routes the network calls, on
//!   any server.
//! - [`HostedPds`] is one account's repo and spaces, a
//!   [`PdsProvider`](crate::prelude::PdsProvider), so code in the process
//!   writes to it as to any [`Pds`](crate::prelude::Pds).
//! - A write lands with a note of what it owes. Whoever serves it settles at
//!   once, and `<PdsService/>` natively, or a schedule calling the `tend` verb
//!   in a Worker, settles whatever a stopped host left.
//! - Nothing is told of a write before the partition's rollup holds it
//!   ([`TableStore::kept`](crate::prelude::TableStore::kept)), so a machine
//!   lost takes nothing back that anyone has seen.
//! - [`AccountMove`] moves an account between any two hosts, its spaces'
//!   files included, and leaves it open at one of them at a time.
//! - A person signs up, gets back in and lets an app in on the pages
//!   beet_router's `<PdsPages/>` serves, by a password kept as a
//!   [`PasswordVerifier`](crate::prelude::PasswordVerifier) keeps one and
//!   codes sent by a [`MailSender`](crate::prelude::MailSender).
//! - [`AccountVerbs`] are that person's own commands, at any host: a key only
//!   they hold ([`OwnKey`]), a copy of everything ([`AccountCopy`]), an undo,
//!   a move, and a restore once the host is gone.
//! - Whoever calls is known before a file or an archive of theirs is read,
//!   and what others name, a did's document or an app's, is read within
//!   bounds, never from a private address.
//! - An atmosphere group is an account whose members act as it, each within
//!   their roles, which every write keeps ([`GroupHost`] founds them, lets
//!   people join and moves them between hosts).
//! - A space's rules are a [`SpacePolicyProvider`] chosen by the policy's `$type`,
//!   checked inside the write.
//!
//! A test runs one over [`TestPlc`], a directory of dids on this machine, and
//! `just test-pds-peers` and `just test-pds-worker` run it among Bluesky's
//! own servers and as a Worker.
mod account_copy;
mod account_login;
mod account_mail;
mod account_move;
mod account_rows;
mod account_verbs;
mod event_log;
mod group_login;
mod host_account;
mod host_answer;
mod host_auth;
mod host_browser;
mod host_elsewhere;
mod host_group;
mod host_move;
mod host_oauth;
mod host_repo;
mod host_rows;
mod host_secret;
mod host_settle;
mod host_space;
#[cfg(all(
	test,
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod host_test;
mod hosted_batch;
mod hosted_group;
mod hosted_moderation;
mod hosted_move;
mod hosted_pds;
#[cfg(feature = "aws")]
mod kms_signer;
#[cfg(all(
	test,
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod login_test;
mod oauth_client_metadata;
mod own_key;
mod pds_call;
mod pds_host;
mod pds_limits;
mod pds_service;
mod pds_verbs;
mod plc_operation;
mod private_collections;
mod published_set;
mod repo_car;
mod repo_commit;
mod repo_event;
mod repo_export;
mod repo_tree;
mod scope_grants;
mod sign_ins;
mod space_policies;
mod space_rows;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test_group;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test_pds;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test_plc;
pub use account_copy::*;
pub use account_login::*;
pub use account_mail::*;
pub use account_move::*;
pub use account_rows::*;
pub use account_verbs::*;
pub use event_log::*;
pub use group_login::*;
pub use host_browser::*;
pub use host_elsewhere::*;
pub use host_group::*;
pub use host_oauth::*;
pub use host_rows::*;
pub use host_secret::*;
pub use host_settle::*;
pub use hosted_pds::*;
#[cfg(feature = "aws")]
pub use kms_signer::*;
pub use oauth_client_metadata::*;
pub use own_key::*;
pub use pds_host::*;
pub use pds_limits::*;
pub use pds_service::*;
pub use pds_verbs::*;
pub use plc_operation::*;
pub use private_collections::*;
pub use published_set::*;
pub use repo_car::*;
pub use repo_commit::*;
pub use repo_event::*;
pub use repo_tree::*;
pub use scope_grants::*;
pub use sign_ins::*;
pub use space_policies::*;
pub use space_rows::*;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
pub use test_pds::*;
#[cfg(all(
	any(test, feature = "testing"),
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
pub use test_plc::*;
