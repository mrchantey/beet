---
name: downstream-sync
description: Refresh every downstream, each repository beside this checkout that depends on beet, with beet's MIT/Apache licenses, shared config files and the CLAUDE.md link. Use after changing the licenses or rustfmt.toml, or to learn what a downstream copies and what it reads in place.
---

# Downstream Sync

A downstream is its own git repository building on beet through a path dependency, `../beet`. It inherits beet's conventions rather than fracturing into its own: beet's instructions and skills are read in place, so a change to them reaches every downstream with no sync, and its licenses and shared config files are copied, which this skill refreshes. `downstream-create` scaffolds a new one.

A downstream is known by its manifests, never by a list or its name: `downstreams.sh` prints each repository beside this checkout with a path dependency into it, the facade or any crate of it, so a new one needs no registering. Every skill that needs the downstreams asks it.

## Run it

```sh
.agents/skills/downstream-sync/sync.sh
```

It prints each downstream it refreshed and exits 1 naming any whose `AGENTS.md` does not direct to beet's. Run twice, the second run changes nothing. It refreshes the repositories beside the checkout it is run from, the operator's from `~/me/beet` and a runner's clones from the runner's.

## What is copied

1. `rustfmt.toml`, `LICENSE-MIT.txt`, `LICENSE-APACHE.txt`: verbatim, so every downstream formats like beet and is dual licensed `MIT OR Apache-2.0` like beet. One that is not open source, ie beetmash, the business built on beet, is named in the script's `unlicensed` and takes `rustfmt.toml` alone.
2. The `CLAUDE.md -> AGENTS.md` symlink.

## What is read in place

Nothing of beet's `AGENTS.md` or its skills is copied. A downstream's `AGENTS.md` opens with its description, then a Context section directing an agent to read `../beet/AGENTS.md` whole and the descriptions of `../beet/.agents/skills/*/SKILL.md`, and to follow them as if working in beet (`downstream-create`'s template is the shape). The rest holds only what differs there, its commands, target quirks and exceptions, and wins where the two conflict. Its `.agents/skills` holds only its own skills, never named like one of beet's.

- Never repeat a beet convention in a downstream's `AGENTS.md`, nor one several downstreams share: state it once in beet's, where every downstream reads it.
- The script never writes an `AGENTS.md`. One it names is written by hand from the template.
- Leave every change unstaged, in each downstream as here.

## Deliberately not copied

- `justfile`, `.cargo/config.toml`, `.gitignore`: package-shaped, they drift for real reasons; `downstream-create` writes their initial shape.
- `Cargo.toml`: package-shaped; its `license = "MIT OR Apache-2.0"` (on the package, or `[workspace.package]` in a workspace) is set once, and `downstream-create`'s template carries it.
- `.github/workflows/test.yml`: revisit when a downstream gains CI.
