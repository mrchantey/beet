//! The BSX (no-code markup) styling surface: the runtime bridge that lets a
//! markup author declare styles the typed Rust API expresses through types.
//!
//! - [`rule_markup`]: the `<Rule>` tag, a named [`Rule`](crate::token::Rule)
//!   declared at runtime;
//! - [`inline_tokens_literal`]: the literal of an
//!   [`InlineTokens`](crate::prelude::InlineTokens), what `bx:token` rewrites to;
//! - [`token_names`]: every token by the name markup writes it with,
//!   bridging markup strings to the typed tokens.
mod inline_tokens_literal;
mod rule_markup;
mod token_names;
pub use rule_markup::DeclaredRule;
pub(crate) use rule_markup::*;
pub use token_names::*;
