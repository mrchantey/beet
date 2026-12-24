//! Networks: a document's entities and the relationships between them drawn
//! as typed shapes, beside a list that says the same.
//!
//! - [`NetworkView`] is the declaration, naming the components read, and
//!   [`NetworkState`] what its user chose, carried in the page's address.
//! - [`Graph`] and [`GraphLayout`] know nothing of the world: which nodes
//!   are linked, what falls apart without one, and where each box sits, the
//!   same every time.
//! - [`LinkRoute`] and [`ArrowShape`] draw a link between two boxes.
//!
//! A view is read, laid out and drawn again whole as anything it reads
//! changes, everything it draws [`Derived`].
mod graph;
mod graph_layout;
mod graph_link;
mod network;
mod network_draw;
mod network_picture;
mod network_state;
mod network_style;
mod network_view;
pub use graph::*;
pub use graph_layout::*;
pub use graph_link::*;
pub use network_state::*;
pub use network_style::*;
pub use network_view::*;
#[cfg(test)]
mod test;
