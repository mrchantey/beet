//! Instantiating one document in another.
pub(crate) mod instance;
mod prefab_cache;
mod reload;
mod scene_target;

pub(crate) use instance::Activating;
pub use instance::Activation;
pub use instance::InstanceTemplate;
pub(crate) use instance::activate_on_insert;
pub use prefab_cache::InstancePrefab;
pub use prefab_cache::PrefabCache;
pub use reload::PersistOnReload;
pub use scene_target::*;
