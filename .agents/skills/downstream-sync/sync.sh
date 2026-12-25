#!/usr/bin/env bash
# sync.sh [LAYOUT]: refresh every downstream beside this beet checkout with what is copied
# rather than read in place, its `rustfmt.toml`, licenses and `CLAUDE.md` link. An
# `AGENTS.md` is only checked, never written. Idempotent, and commits nothing.
#
# A downstream is a repository whose root Cargo manifest names the beet beside it,
# `../beet`, whatever it imports it as. LAYOUT is the folder holding them, this
# checkout's own parent by default.
set -euo pipefail

beet=$(git -C "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" rev-parse --show-toplevel)
layout=$(realpath "${1:-$beet/..}")
# not open source: beet's conventions, never its licenses
unlicensed=(beetmash)

status=0
for manifest in "$layout"/*/Cargo.toml; do
	grep -qE '^[^#]*path *= *"\.\./beet"' "$manifest" || continue
	downstream=$(dirname "$manifest")
	name=${downstream##*/}
	files=(rustfmt.toml)
	[[ " ${unlicensed[*]} " == *" $name "* ]] || files+=(LICENSE-MIT.txt LICENSE-APACHE.txt)
	for file in "${files[@]}"; do
		cp "$beet/$file" "$downstream/$file"
	done
	ln -sfn AGENTS.md "$downstream/CLAUDE.md"
	if ! grep -qF '../beet/AGENTS.md' "$downstream/AGENTS.md" 2>/dev/null; then
		echo "$name: its AGENTS.md is missing or does not direct to ../beet/AGENTS.md, write its Context by hand" >&2
		status=1
	fi
	echo "$name"
done
exit $status
