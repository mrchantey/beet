//! The template spawn substrate: the single path for instantiating entity
//! hierarchies from a Bevy [`Template`](bevy::ecs::template::Template).
//!
//! [`spawn_template`](WorldTemplateExt::spawn_template) and
//! [`insert_template`](EntityWorldMutTemplateExt::insert_template) are the only
//! instantiation entrypoints. Each drives a synchronous build walker that
//! builds the template into its entity, resolves positional slot markers
//! ([`SlotTarget`]/[`SlotChild`]), then fires the lifecycle events
//! ([`SpawnTemplate`] then [`Ready`]). A failed root rides
//! [`TemplateError`] rather than panicking.
//!
//! `app.install_types::<T>()` installs the [`ReflectTemplate`] bridge so a
//! template resolves by name.
//!
//! This is the no_std core; async helpers sit behind the `bevy_async` feature,
//! never on the core path.

#[cfg(feature = "bevy_asset")]
mod asset;
mod build_scope;
mod entity_build;
mod entity_map;
// the parts of a document's schema
mod fields;
// templates held unbuilt, built on demand by their holder
mod held;
mod instance;
mod lifecycle;
// the mark on an entity whose content is still arriving
mod loading;
mod prefab;
mod registry;
#[cfg(feature = "serde")]
mod scene_body_builder;
mod scene_widget;
mod slot;
mod spawn_template;
mod template_plugin;

#[cfg(feature = "bevy_asset")]
pub use asset::*;
pub use build_scope::*;
pub use entity_build::*;
pub use entity_map::*;
pub use fields::*;
pub use held::*;
pub use instance::*;
pub use lifecycle::*;
pub use loading::*;
pub use prefab::*;
pub use registry::*;
#[cfg(feature = "serde")]
pub use scene_body_builder::*;
pub use scene_widget::*;
pub use slot::*;
pub use spawn_template::*;
pub use template_plugin::*;
