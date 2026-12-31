//! The standalone middleware a router wraps its routes in, the policy every page
//! carries, naming its scripts and the hosts it fetches from, the dispatch guard a subtree declares
//! its required features with, a strict url space's
//! refusal of undeclared params, a mutation route's refusal of another
//! site's page, the refusal of an agent by a route that is its user's alone, a
//! mount's refusal of what its runtime key did not sign, the signed purge of a
//! Worker's cache, and the login of the person running the process with the
//! routes it keeps to them.

mod allowed_hosts_policy;
mod cache_headers;
#[cfg(feature = "scene")]
mod cfg_excluded;
mod cors;
mod interrupt;
mod middleware;
mod no_cache;
mod page_policy;
mod page_sources;
// `OperatorLogin`: a browser known as the person running the process
#[cfg(all(feature = "std", feature = "json", not(target_arch = "wasm32")))]
mod operator_login;
mod redirect;
mod reject_unknown_params;
mod request_logger;
// `RequireRuntimeKey`: a mount refusing what its runtime key did not sign
#[cfg(all(feature = "std", feature = "json"))]
mod require_runtime_key;
// `<PurgeCache/>`: the signed route purging a Worker's cache
#[cfg(all(feature = "std", feature = "json"))]
mod purge_cache;
// `SameOrigin`: a public mutation route refusing another site's page
mod same_origin;
mod user_alone;

pub use allowed_hosts_policy::*;
pub use cache_headers::*;
#[cfg(feature = "scene")]
pub(crate) use cfg_excluded::*;
pub use cors::*;
pub use interrupt::*;
pub use middleware::*;
pub use no_cache::*;
#[cfg(all(
	feature = "std",
	feature = "json",
	not(target_arch = "wasm32")
))]
pub use operator_login::*;
pub(crate) use page_policy::*;
pub use page_sources::*;
#[cfg(all(feature = "std", feature = "json"))]
pub use purge_cache::*;
pub use redirect::*;
pub use request_logger::*;
#[cfg(all(feature = "std", feature = "json"))]
pub use require_runtime_key::*;
pub use same_origin::*;
pub use user_alone::*;
