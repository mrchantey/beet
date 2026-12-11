//! The values style properties take (`Length`, `Paint`), one module per
//! domain mirroring [`properties`](crate::style::properties), with, where the
//! terminal reads a domain whole, its resolved component (`LayoutStyle`).
mod color;
mod diagram;
mod geometry;
mod layout;
mod motion;
mod position;
mod svg;
mod text;
mod typography;
mod visual;
pub use color::*;
pub use diagram::*;
pub use geometry::*;
pub use layout::*;
pub use motion::*;
pub use position::*;
pub use svg::*;
pub use text::*;
pub use typography::*;
pub use visual::*;
