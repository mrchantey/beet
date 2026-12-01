//! Instantiating one document in another.
pub(crate) mod instance;
mod prefab_cache;
mod reload;
mod reload_check;
mod scene_target;

pub use instance::Activation;
pub use instance::InstanceTemplate;
pub(crate) use instance::activate_on_insert;
pub use prefab_cache::InstancePrefab;
pub use prefab_cache::PrefabCache;
pub use reload::PersistOnReload;
pub use reload_check::*;
pub use scene_target::*;
