//! One client for a vendor's api: authorized, paced, read and retried one way.
//!
//! - [`ApiClient`]: sends a request under a base url through a
//!   [`RequestAuth`], sending it again only where its [`Resend`] says a lost
//!   answer allows it. [`ApiShaper`] is its hook for what a caller adds to
//!   every request before it is authorized.
//! - [`ApiResponse`]: an answer its [`ReplyReader`] found no refusal in.
//! - [`ApiError`], [`ApiFailure`], [`ApiFailureKind`]: what a product said, or
//!   did not say, quoting its code and message and never its body, a url or a
//!   credential.
//! - [`Pace`]: how fast a product lets itself be called, held to by every
//!   clone of a client together.
//! - [`GraphQlClient`]: a GraphQL api over an [`ApiClient`].
mod api_client;
mod api_error;
mod api_response;
mod credential_scrub;
mod graph_ql_client;
mod pace;
mod reply_reader;
pub use api_client::*;
pub use api_error::*;
pub use api_response::*;
pub(crate) use credential_scrub::SentCredential;
use credential_scrub::*;
pub use graph_ql_client::*;
pub use pace::*;
pub use reply_reader::*;
