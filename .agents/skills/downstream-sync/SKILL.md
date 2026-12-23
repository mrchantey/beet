---
name: downstream-sync
description: Refresh every downstream package (beet_adapters, beet_atproto, beet_discord, beet_egress, beet_esp, beet_eval, beet_linux, beet_yoto, beetmash, book-scan) with beet's MIT/Apache licenses, shared config files and the CLAUDE.md link. Use after changing the licenses or rustfmt.toml.
---

# Downstream Sync

Beet has downstream packages (each its own git repo, building on beet via a path dependency, `../beet`). Each inherits beet's conventions rather than fracturing into its own. Instructions are read in place: a downstream's `AGENTS.md` tells an agent to read `../beet/AGENTS.md` and beet's skills before working there, so a change to beet's conventions reaches every downstream with no sync. Beet's licenses and shared config files are copied as-is, which this skill refreshes; `downstream-create` scaffolds a new repo and registers it here.

## Downstream packages

- `/home/pete/me/beet_adapters`
- `/home/pete/me/beet_atproto`
- `/home/pete/me/beet_discord`
- `/home/pete/me/beet_egress`
- `/home/pete/me/beet_esp`
- `/home/pete/me/beet_eval`
- `/home/pete/me/beet_linux`
- `/home/pete/me/beet_yoto`
- `/home/pete/me/beetmash`, the business built on beet, which is not open source and so takes no license files (the `UNLICENSED` array below)
- `/home/pete/me/book-scan`, a phone on a tripod as a book scanner, named for what it does rather than `beet_<name>`

`downstream-create` adds a new package to this list and to the `DOWNSTREAM` array below.

## What is synced

1. `rustfmt.toml`, `LICENSE-MIT.txt`, `LICENSE-APACHE.txt`: verbatim copies of beet's, so every downstream formats like beet and is dual licensed `MIT OR Apache-2.0` like beet. An `UNLICENSED` repo takes `rustfmt.toml` alone.
2. `CLAUDE.md -> AGENTS.md` symlink.

## Instructions and skills are read in place

Nothing of beet's `AGENTS.md` or its skills is copied into a downstream. A downstream `AGENTS.md` opens with its package's description, then a Context section directing an agent to read `../beet/AGENTS.md` whole and the descriptions of `../beet/.agents/skills/*/SKILL.md`, and to follow them as if working in beet (`downstream-create`'s template is the shape). The rest of the file holds only what differs in that package, its commands, target quirks and path-dep notes, and wins where the two conflict. Its `.agents/skills` holds only its own skills (`beet_egress` keeps `download-takeout` there), never named like one of beet's.

## The contract

- Never repeat a beet convention in a downstream `AGENTS.md`: change it in beet, where every downstream reads it.
- Leave all changes unstaged in every package, including this one. Never commit.
- A downstream missing an `AGENTS.md`, or one without the directive, is malformed: the script warns, and its header is written by hand from `downstream-create`'s template.

## Run it

```sh
BEET=/home/pete/me/beet
DOWNSTREAM=(/home/pete/me/beet_adapters /home/pete/me/beet_atproto /home/pete/me/beet_discord /home/pete/me/beet_egress /home/pete/me/beet_esp /home/pete/me/beet_eval /home/pete/me/beet_linux /home/pete/me/beet_yoto /home/pete/me/beetmash /home/pete/me/book-scan)
# not open source: beet's conventions, never its licenses
UNLICENSED=(/home/pete/me/beetmash)

for package in "${DOWNSTREAM[@]}"; do
	[[ -d $package ]] || { echo "$package: not on this machine" >&2; continue; }
	files=(rustfmt.toml)
	[[ " ${UNLICENSED[*]} " == *" $package "* ]] || files+=(LICENSE-MIT.txt LICENSE-APACHE.txt)
	for file in "${files[@]}"; do
		cp "$BEET/$file" "$package/$file"
	done
	grep -qF '../beet/AGENTS.md' "$package/AGENTS.md" 2>/dev/null \
		|| echo "$package/AGENTS.md: missing or not directing to ../beet/AGENTS.md, write its header by hand" >&2
	ln -sfn AGENTS.md "$package/CLAUDE.md"
done
```

Afterwards spot-check one downstream package: `AGENTS.md` directing to beet's, `CLAUDE.md` linking to it, and both license files present, or absent in an `UNLICENSED` repo.

## Candidates deliberately not synced

- `justfile`, `.cargo/config.toml`, `.gitignore`: package-shaped, they drift for real reasons; `downstream-create` writes their initial shape.
- `Cargo.toml`: package-shaped; its `license = "MIT OR Apache-2.0"` (on the package, or `[workspace.package]` in a workspace) is set once, and `downstream-create`'s template carries it.
- `.github/workflows/test.yml`: revisit when a downstream gains CI.
