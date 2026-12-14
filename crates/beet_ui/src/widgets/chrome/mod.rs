//! Page chrome: the document [`Head`], the [`Header`]/[`Footer`] bars, the
//! [`PageLayout`]/[`ContentLayout`] wrappers, the [`Sidebar`] rail and the
//! [`ColorSchemeToggle`].
//!
//! Target-neutral and route-unaware — a request-aware composition (which route
//! is active, what the nav tree holds) belongs to `beet_router`, which feeds
//! these widgets.
mod footer;
mod head;
// the schema.org description the `Head` emits alongside its meta tags
mod header;
mod json_ld;
mod layout;
mod scheme_toggle;
mod sidebar;

pub use footer::*;
pub use head::*;
pub use header::*;
pub(crate) use json_ld::*;
pub use layout::*;
pub use scheme_toggle::*;
pub use sidebar::*;
