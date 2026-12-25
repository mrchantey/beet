//! Typed request params: the ordered [`RequestParams`] every transport reads
//! and writes, and their resolution under a [`ParamContract`] into a typed
//! value.
//!
//! A request's params are its occurrences in order, each a key and what
//! followed it ([`ParamInput`]). A consumer declares what it reads as a
//! [`ParamContract`], its params' schemas, aliases and parsers, and
//! [`ParamContract::resolver`] applies the occurrences, in order, to a base
//! value under it. The raw occurrences stay for forwarding, inspection and a
//! consumer reading no contract, never as a fallback after a typed read
//! fails.
//!
//! ```
//! # use beet_core::prelude::*;
//! #[derive(Debug, PartialEq, Reflect)]
//! struct Params {
//! 	name: String,
//! 	verbose: bool,
//! 	tags: Vec<String>,
//! 	limit: Option<u32>,
//! }
//!
//! let params = CliArgs::parse("--name=x --verbose --tags=a --tags=b")
//! 	.params
//! 	.parse::<Params>()
//! 	.unwrap();
//! assert_eq!(params, Params {
//! 	name: "x".into(),
//! 	verbose: true,
//! 	tags: vec!["a".into(), "b".into()],
//! 	limit: None,
//! });
//! ```

#[cfg(test)]
mod conformance;
mod decode;
mod encode;
pub mod field_name_ext;
mod param_contract;
mod param_error;
mod path_pattern_modifier;
mod request_params;
mod resolve;
mod value_reflect;

pub use param_contract::*;
pub use param_error::*;
pub use path_pattern_modifier::*;
pub use request_params::*;
pub use resolve::*;
