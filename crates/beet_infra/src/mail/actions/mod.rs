//! The deploy steps a mail stack takes around its apply.
//!
//! A snapshot gates the apply; then the apply builds a box, its persistent data
//! volume and a zone full of records before stopping at the edge of systems with
//! their own state: the mail server's data store, AWS's PTR service and live DNS.
//! These are verbs rather than resources: idempotent, safe to re-run, and
//! reporting what they converged.
mod account_filters;
pub use account_filters::*;
mod cold_store;
pub use cold_store::*;
mod comail_deliverability;
pub use comail_deliverability::*;
mod comail_enroll;
pub use comail_enroll::*;
mod dkim_key;
pub use dkim_key::*;
mod eip_reverse_record;
pub use eip_reverse_record::*;
mod jmap_client;
pub use jmap_client::*;
mod jmap_list;
pub use jmap_list::*;
mod mail_cold_probe;
pub use mail_cold_probe::*;
mod mail_cold_push;
pub use mail_cold_push::*;
mod mail_credentials;
pub use mail_credentials::*;
mod mail_dane;
pub use mail_dane::*;
mod mail_health;
pub use mail_health::*;
mod mail_probe;
pub use mail_probe::*;
mod mail_reports;
pub use mail_reports::*;
mod mail_restore_drill;
pub use mail_restore_drill::*;
mod mail_stack;
pub use mail_stack::*;
mod mta_sts_policy_host;
pub use mta_sts_policy_host::*;
mod stalwart_plan;
pub use stalwart_plan::*;
mod stalwart_provision;
pub use stalwart_provision::*;
mod stalwart_snapshot;
pub use stalwart_snapshot::*;
mod zone_audit;
pub use zone_audit::*;
