//! Interface-oriented schema for [`Value`](crate::types::Value)s.
//!
//! Loosely parallels bevy's [`TypeInfo`](bevy::reflect::TypeInfo), but is
//! designed for driving dynamic UIs, validation and form generation.
//!
//! Convert from a bevy reflect type with [`ValueSchema::from_type_info`], the
//! one reflection interpretation: JSON Schema is exported from what it produced
//! ([`JsonSchema::try_from_schema`](crate::types::JsonSchema::try_from_schema)),
//! not walked separately.
//! Run validation with [`ValueSchema::validate`].
//!
//! A string's [`StringConstraint`]s say what it holds beyond its length: an
//! email address, or a hex colour ([`StringConstraint::HexColor`], `#` and 3,
//! 4, 6 or 8 hex digits), which a generated form edits with a colour picker.
//! A bevy `Color` is a hex string in a document, as markup authors one
//! ([`DocumentSerde`](crate::prelude::DocumentSerde) writes and reads it),
//! so its schema, inline in any type and by name in the
//! [`SchemaRegistry`], is a string carrying the constraint, and every colour
//! field of every type gets a picker.

mod construction;
mod model;
mod resolution;
mod scene;
mod schema_commit;
mod validation;
pub use model::*;
pub use resolution::*;
pub use scene::*;
pub use schema_commit::*;
pub use validation::*;
