//! A scene document described at the schema level.
//!
//! The scene is the [`SceneBody`] shape (resources plus file-keyed entities,
//! each a map of component values keyed by def id), and it is an ordinary
//! registry entry rather than a widget's special case: each component value is
//! described by its key ([`MapSchema::Keyed`](crate::prelude::MapSchema)), so
//! a scene is validated, walked and edited as any other value is. What the schema cannot say, a relation's acyclicity, is
//! registered type data ([`RelationMeta`]) checked over the whole document
//! ([`SceneEntities`]), which with its writing twin ([`SceneEntitiesMut`]) is
//! the one place the entity shape is spelled.

mod relation_meta;
mod scene_entities;
mod scene_schema;
pub use relation_meta::*;
pub use scene_entities::*;
