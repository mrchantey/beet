//! Figures of a document's entities and the relationships between them, each
//! drawn as typed shapes beside a list that says the same.
//!
//! - [`NetworkView`] is a network of them, [`StockFlowView`] stocks, the
//!   flows between them and what each should close at, [`CausalLoopView`] what
//!   moves what and the loops that makes, and [`InfluenceView`] who can move a
//!   decision. Each is a declaration naming the components read, what its user
//!   chose carried in the page's address.
//! - [`Graph`], [`GraphLayout`], [`LinkLoop`] and [`Balance`] know nothing of
//!   the world: which nodes are linked, what falls apart without one, where
//!   each box sits, the same every time, what leads round to where it began,
//!   and what is left.
//! - [`LinkRoute`] and [`ArrowShape`] draw a link between two boxes.
//!
//! A figure is read, laid out and drawn again whole as anything it reads
//! changes, everything it draws [`Derived`].
mod balance;
mod causal_loop_draw;
mod causal_loop_view;
mod figure;
mod figure_style;
mod figure_tag;
mod graph;
mod graph_layout;
mod graph_link;
mod influence_draw;
mod influence_view;
mod link_loop;
mod network;
mod network_draw;
mod network_picture;
mod network_state;
mod network_view;
mod relation_reader;
mod stock_flow;
mod stock_flow_draw;
mod stock_flow_view;
mod view_address;
mod word_room;
pub use balance::*;
pub use causal_loop_view::*;
pub use figure::FigureDrawSet;
pub use figure_style::*;
pub use graph::*;
pub use graph_layout::*;
pub use graph_link::*;
pub use influence_view::*;
pub use link_loop::*;
pub use network_state::*;
pub use network_view::*;
pub use stock_flow_view::*;
#[cfg(test)]
mod flow_test;
#[cfg(test)]
mod test;
