//! What a request is matched against: the route tree, the node at each of its
//! paths, the params each route takes, and the per-request context stack.

mod action_node;
mod params_query;
mod request_context;
mod retired;
/// The Rust route constructors: `route::new`, `route::exchange`, `route::fallback`.
pub mod route;
mod route_pattern;
mod route_tree;
mod route_tree_builder;

pub use action_node::*;
pub use params_query::*;
pub use request_context::*;
pub(crate) use retired::*;
pub use route_pattern::*;
pub use route_tree::*;
pub use route_tree_builder::*;
