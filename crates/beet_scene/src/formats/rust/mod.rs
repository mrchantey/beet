//! Rust source as a document: its [`Symbol`]s, each with its docs, its
//! signature and its place, a body held as text.
//!
//! [`SymbolOutline`] is any language's, [`RustParser`] the parser that reads
//! Rust into one and [`OutlineDiff`] what a change did to the symbols of many.
mod outline_diff;
mod rust_parser;
mod symbol;
pub use outline_diff::*;
pub use rust_parser::*;
pub use symbol::*;
