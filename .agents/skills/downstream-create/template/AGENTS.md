# beet_@name@

@description@

## Context

This repository builds on Beet, which sits beside it at `../beet`. Before working here, read `../beet/AGENTS.md` whole and the descriptions of Beet's skills, `../beet/.agents/skills/*/SKILL.md`, and follow them, and every skill that applies, as if working in Beet, as Beet's own instructions build on the global ones. This file holds only what differs here, and wins where the two conflict.

What differs from Beet's conventions:

- Depend on the `beet` facade, never the individual crates: external `#[action]`/`#[template]` macro expansions emit `beet::` paths, which only resolve against the facade. Direct bevy paths go through `beet::exports::bevy`.
- Tests use `#[beet::test]` and `beet::test_main!()`, the facade re-exports of the beet_core harness; the `test_main!` invocation is `#[cfg(test)]` gated so a plain build does not need the facade's `testing` feature.
- A downstream need alone is no reason to add to beet: upstream only what beet's existing model already wants, saying which concept it extends, in `../beet`, left unstaged there for review.

## Commands

- `just cli <args>`: this repo's beet binary, the stock runner plus `@Name@Plugin`, serving `main.bsx`
- `just test`: the native suite
- `just fmt`: the pinned nightly format, never `cargo fmt`
