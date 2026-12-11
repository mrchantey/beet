//! Instantiating one document in another.
mod inline_record;
pub(crate) mod instance;
mod prefab_cache;
mod reload;
mod scene_target;

pub use inline_record::LayeredRecord;
pub use inline_record::RecordOrphans;
pub use inline_record::RecordWrites;
pub(crate) use instance::Activating;
pub use instance::Activation;
pub use instance::InstanceTemplate;
pub use instance::TransientScene;
pub(crate) use instance::activate_on_insert;
pub use prefab_cache::InstancePrefab;
pub use prefab_cache::PrefabCache;
pub use scene_target::*;
