//! Runtime verification that the running binary was compiled with what a
//! document needs: crates declare their compiled surface via
//! [`crate_registration!`], and documents ask about it through the one cfg
//! condition grammar, either by excluding a branch (`bx:cfg`) or by refusing
//! to load at all ([`RequireCfg`]). The other way round, a [`CargoFeature`] marks
//! each type and attribute with the feature it needs, so a runtime's features are read off
//! the documents it runs.
mod build_cfg;
mod cargo_feature;
mod crate_registration;
mod require_cfg;
pub use build_cfg::*;
pub use cargo_feature::*;
pub use crate_registration::*;
pub use require_cfg::*;
