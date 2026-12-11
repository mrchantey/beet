//! The basic markup-node data types: [`Element`], [`Comment`], [`Doctype`],
//! [`CData`] and [`ProcessingInstruction`]. Authored by every front-end and
//! read by the renderers; pure data, no rendering. An element's attributes are the
//! [`Attribute`](crate::prelude::Attribute) nodes in the snippet module;
//! [`ElementTraverseQuery`] is the structural ancestry walk bridging the
//! `ChildOf` and `AttributeOf` trees, and [`ElementTextQuery`] is its descendant
//! counterpart for an element's text content. [`ElementQuery`] reads an
//! element whole as an [`ElementView`], its attributes by name, and
//! [`ElementQueryMut`] writes them, as [`ElementWorldMut`] does with a world.
mod class_name;
mod element;
mod element_mut;
mod element_query;
mod element_state;
mod element_text;
mod element_traverse;
mod element_view;
pub use class_name::*;
pub use element::*;
pub use element_mut::*;
pub use element_query::*;
pub use element_state::*;
pub use element_text::*;
pub use element_traverse::*;
pub use element_view::*;
