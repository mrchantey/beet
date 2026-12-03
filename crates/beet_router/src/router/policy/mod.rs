//! The standalone middleware a router wraps its routes in, the dispatch guard
//! a subtree declares its required features with, a strict url space's
//! refusal of undeclared params, and a mutation route's refusal of another
//! site's page.

mod cache_headers;
#[cfg(feature = "scene")]
mod cfg_excluded;
mod cors;
mod interrupt;
mod middleware;
mod no_cache;
mod redirect;
mod reject_unknown_params;
mod request_logger;
// `SameOrigin`: a public mutation route refusing another site's page
mod same_origin;

pub use cache_headers::*;
#[cfg(feature = "scene")]
pub(crate) use cfg_excluded::*;
pub use cors::*;
pub use interrupt::*;
pub use middleware::*;
pub use no_cache::*;
pub use redirect::*;
pub use request_logger::*;
pub use same_origin::*;
