//! Instantiating one document in another.
mod address_target;
mod draft;
mod followed_collection;
#[cfg(feature = "records")]
mod held_verb;
mod hold_reload;
mod inline_record;
pub(crate) mod instance;
mod named_record;
mod permission_request;
mod prefab_cache;
mod record_params;
#[cfg(feature = "records")]
mod record_recovery;
mod record_rows;
mod reload;
mod scene_layers;
mod scene_target;
#[cfg(feature = "records")]
mod space_verbs;
mod user_fields;
mod user_saved;

pub use address_target::*;
pub use draft::Draft;
pub use followed_collection::FollowedCollection;
#[cfg(feature = "records")]
pub(crate) use held_verb::HeldVerbs;
pub use hold_reload::HoldReload;
pub(crate) use hold_reload::release_held_reloads;
pub use inline_record::LayeredRecord;
pub use inline_record::RecordFailures;
pub use inline_record::RecordOrphans;
pub use inline_record::RecordWrites;
pub(crate) use instance::Activating;
pub use instance::Activation;
pub use instance::ActivationQuery;
pub use instance::InstanceTemplate;
pub use instance::TransientScene;
pub(crate) use instance::activate_on_insert;
pub(crate) use instance::scope_slotted;
pub(crate) use named_record::NamedRecords;
pub use named_record::PackageCollections;
pub use permission_request::*;
pub use prefab_cache::InstancePrefab;
pub use prefab_cache::PrefabCache;
pub use prefab_cache::SceneMemory;
pub(crate) use record_params::RecordParamsBinder;
#[cfg(feature = "records")]
pub(crate) use record_recovery::RecordRecovery;
pub use record_rows::*;
pub use scene_layers::LayeredPatch;
pub use scene_layers::LayeredScene;
pub use scene_layers::SceneLayers;
pub use scene_target::*;
#[cfg(feature = "records")]
pub(crate) use space_verbs::SpaceVerbs;
pub use user_fields::*;
pub use user_saved::UserSaveFailed;
pub use user_saved::UserSaved;
