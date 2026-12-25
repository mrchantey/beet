# beet_@name@

@description@

## Context

This repository builds on Beet, which sits beside it at `../beet`. Before working here, read `../beet/AGENTS.md` whole and the descriptions of Beet's skills, `../beet/.agents/skills/*/SKILL.md`, and follow them, and every skill that applies, as if working in Beet, as Beet's own instructions build on the global ones. This file holds only what differs here, and wins where the two conflict.

## Commands

- `just cli <args>`: this repo's beet binary, the stock runner plus `@Name@Plugin`, serving `main.bsx`
- `just test`: the native suite
- `just fmt`: the pinned nightly format, never `cargo fmt`
