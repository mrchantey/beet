---
name: downstream-create
description: Scaffold a new beet downstream package (beet_<name>, a sibling of this checkout depending on the beet facade by path) from the template and run the first downstream-sync. Use when starting a repo that builds on beet.
---

# Downstream Create

A downstream is a separate git repo beside beet, building on it through a path dependency on the `beet` facade, `../beet`, and reading beet's instructions and skills in place. Read `downstream-sync` first: what a downstream inherits and the `AGENTS.md` contract live there. This skill writes the package-shaped part, the files that skill deliberately leaves alone, in their initial shape.

## The shape

`template/` is the scaffold, a single package: a lib whose `@Name@Plugin` registers the types the package defines, a `cli` feature gating the package's own beet binary (`BeetPlugins` + `@Name@Plugin` + `LaunchPlugin`, see `crates/beet-cli/README.md`, Downstream binaries) and the `main.bsx` it serves, one `CliServer` root with a `Router` child.

- Placeholders: `@name@` the snake-case suffix (the package is `beet_@name@`), `@Name@` its Pascal case, `@description@` one line, `@fmt_toolchain@` the nightly pin read from beet's justfile.
- A repo that grows more than one concern splits into a workspace, `crates/*` re-exported by a root facade crate (`beet_atproto`); the template does not pre-empt that.
- The template's `AGENTS.md` directs an agent to beet's instructions and skills and lists the package's commands; its own target quirks and exceptions join them, never a convention beet already states.
- Licensing matches beet's: the package declares `MIT OR Apache-2.0` and `downstream-sync` copies the two license files in.

## Run it

From the root of this checkout, which the new repo is made beside:

```sh
beet=$PWD
name=connect                    # the suffix: the repo is beet_$name
description="A beet downstream" # one line, the package description
package=$(dirname "$beet")/beet_$name
pascal=$(sed -E 's/(^|_)([a-z])/\U\2/g' <<< "$name")
fmt_toolchain=$(sed -nE "s/^fmt-toolchain := '(.*)'/\1/p" "$beet/justfile")
[ -e "$package" ] && echo "$package exists" >&2 || {
	cp -r "$beet/.agents/skills/downstream-create/template" "$package"
	find "$package" -type f -exec sed -i \
		-e "s/@name@/$name/g" -e "s/@Name@/$pascal/g" \
		-e "s|@description@|$description|g" -e "s/@fmt_toolchain@/$fmt_toolchain/g" {} +
	git -C "$package" init -q
}
```

Then:

1. Run `downstream-sync`, which finds it by its manifest: it links `CLAUDE.md` and copies `rustfmt.toml` and the `LICENSE-MIT.txt`/`LICENSE-APACHE.txt` pair.
2. Verify from `$package`: `just test` passes (the harness runs with no cases) and `just cli --help` lists the entry's routes.
3. Nothing is committed, here or there; the user creates the remote (`mrchantey/beet_<name>`).
