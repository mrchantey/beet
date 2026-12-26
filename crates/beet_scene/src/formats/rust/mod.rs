//! Rust source as a document: its [`Symbol`]s, each with its docs, its
//! signature and its place, a body held as text.
//!
//! [`SymbolOutline`] is any language's, [`RustParser`] the parser that reads
//! Rust into one and [`OutlineDiff`] what a change did to the symbols of many.
#[cfg(all(target_arch = "wasm32", not(no_salsa_async_drops)))]
compile_error!(
	"the `rust` feature on wasm needs `--cfg no_salsa_async_drops` in its \
	rustflags: without it `ra_ap_syntax` drops a parsed file on a thread, \
	which wasm cannot spawn, so the first parse panics"
);

mod outline_diff;
mod rust_parser;
mod symbol;
pub use outline_diff::*;
pub use rust_parser::*;
pub use symbol::*;
