//! Everything a beet process resolves *before* a scene exists.
//!
//! [`BootstrapConfig`] is the type: every pre-scene knob, parsed from argv and
//! the `BEET_*` environment, readable from anywhere through
//! [`BootstrapConfig::get`]. The rest of this module is either the grammar one
//! of its fields parses into ([`StoreUri`] and its [`PackageUri`], [`ServerFilter`],
//! [`ServiceAccess`], [`StageName`], [`IpAddress`]),
//! or [`RuntimeConfig`], the resource describing *this build* rather than
//! *this launch* (the package's identity, usually from
//! [`pkg_config!`](crate::pkg_config)). [`OperatorPrompt`] is how the process
//! asks the person who launched it for anything, and whether one is there.

mod bootstrap_config;
mod child_process;
mod ip_address;
mod package_uri;
#[cfg(all(feature = "fs", target_os = "linux"))]
mod pid_fd;
mod pty;
mod server_filter;
mod service_access;
#[cfg(all(feature = "fs", target_os = "linux"))]
mod session_leader;
mod stack_name;
mod stage_name;
mod store_uri;
pub use bootstrap_config::*;
pub use child_process::*;
pub use ip_address::*;
pub use package_uri::*;
#[cfg(all(feature = "fs", target_os = "linux"))]
pub use pid_fd::*;
pub use pty::*;
pub use server_filter::*;
pub use service_access::*;
pub use stack_name::*;
pub use stage_name::*;
pub use store_uri::*;

// the operator, asked through one seam: std, for its blocking terminal read
#[cfg(feature = "std")]
mod operator_prompt;
#[cfg(feature = "std")]
pub use operator_prompt::*;
mod runtime_config;
pub use runtime_config::*;
