//! Pages a script serves with no world: what the html renderer writes for one,
//! and [`ThinWebRuntime`], the script itself.
//!
//! A page's documents say what it needs ([`RuntimeNeed`]). Where that is no
//! more than showing a record in a text or an attribute, and the package ships
//! a [`Platform::ThinWebRuntime`], the renderer lists each such place in the
//! page's [`PageTable`] as it writes the node ([`NodePath`]). What it finds
//! there that a script would get wrong raises the page to a full runtime
//! instead, so a page is never served by halves.
//!
//! Writing one is what serves pages, so rides the `thin` feature: a build
//! without it writes each such page for a full runtime.
//!
//! [`RuntimeNeed`]: beet_core::prelude::RuntimeNeed
//! [`Platform::ThinWebRuntime`]: beet_core::prelude::Platform::ThinWebRuntime
mod node_path;
pub use node_path::*;
#[cfg(feature = "thin")]
mod page_records;
#[cfg(feature = "json")]
mod page_table;
#[cfg(feature = "json")]
pub use page_table::*;
mod thin_page;
pub use thin_page::*;
#[cfg(feature = "thin")]
mod thin_web_runtime;
#[cfg(feature = "thin")]
pub use thin_web_runtime::*;
