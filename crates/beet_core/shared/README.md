# beet_core_shared

The def id rule and token-manipulation utilities shared by `beet_core` and the `beet_core_macros` proc-macro crate.

A proc-macro crate cannot share modules with a regular library crate, so what both need lives here. You should not depend on this crate directly: `def_name_ext` is always reached through `beet_core`, and the `syn`/`quote` helpers are re-exported through `beet_core` behind its `tokens` feature.

Contents:

- `def_name_ext` - the rule a stored type's def id is computed by, which the `LexiconDef` derive and `beet_core`'s runtime index share
- `AttributeGroup` / `AttributeMap` - parse and validate `syn` attributes
- `NamedField` - struct fields and function parameters with attribute parsing
- `TokenizeSelf` - tokenize a value back into its constructing source
- `pkg_ext` - Cargo.toml helpers for resolving internal vs external crate paths
- `synbail!` / `synhow!` - ergonomic `syn::Error` construction
