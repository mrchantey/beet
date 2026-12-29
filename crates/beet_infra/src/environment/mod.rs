//! Environments: where a process runs, ie a runner's, and the engines that
//! provision them.
//!
//! An environment is an entity: its [`Environment`] declaration, the
//! [`Fragment`]s beneath it that it shares with other environments, the
//! hosts it and everything inside it declare they reach ([`AllowedHosts`],
//! refused at provision where its network is closed), and an
//! engine component beside it or on an ancestor. Each engine component lands
//! the erased [`EnvironmentEngine`] on its entity, which verifies or builds
//! the environment and starts a process in it with a live two-way stream,
//! killed with all it started when its handle drops or this process ends,
//! however it ends. On Linux each process runs in a scope of its own
//! ([`EnvironmentUnit`]), holding the environment's memory ceiling: a systemd
//! unit beneath the slice this process runs in, ie its runner's, or where no
//! user is logged in, ie an image's machine, a cgroup beneath the service this
//! process is ([`ScopeParent`]). What an engine cannot carry it refuses by name
//! ([`EngineLimits`]):
//!
//! | Engine | Kind | Provisioned by | Refuses |
//! | --- | --- | --- | --- |
//! | [`DirectEngine`] | `direct`, the machine as it is | verifying its tools | a closed network, a read only share, a mask. Each process has the runtime's variables, which is no refusal |
//! | [`HakoniwaEngine`] | `sandbox`, linked | verifying its tools | nothing |
//! | [`PodmanEngine`] | `container`, driven as a binary | building its image | subordinate ids, a terminal |
//!
//! A PTY session opened beneath an environment, ie a `<Shell/>`'s, runs in it
//! on a pseudoterminal ([`EnvironmentEngine::start_pty`]).
//!
//! [`ProvisionEnvironment`] and [`RunInEnvironment`] are the routes over
//! whichever environment they sit beneath, resolved by [`EnvironmentQuery`],
//! so a runner's environments are a route each with the same two verbs
//! beneath: `sandbox provision`, `container run -- cargo test`. Each is
//! declared as markup, `examples/infra/environments.bsx` declaring a
//! runner's three.
mod direct;
mod environment;
mod environment_actions;
mod environment_engine;
mod environment_query;
mod environment_unit;
mod fragment;
#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
mod hakoniwa;
mod image_build_dir;
mod podman;

pub use direct::*;
pub use environment::*;
pub use environment_actions::*;
pub use environment_engine::*;
pub use environment_query::*;
pub use environment_unit::*;
pub use fragment::*;
#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
pub use hakoniwa::*;
pub use image_build_dir::*;
pub use podman::*;
