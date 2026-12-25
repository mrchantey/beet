#!/usr/bin/env bash
# downstreams.sh [LAYOUT]: print the folder of each downstream beside this beet checkout,
# one a line. A downstream is a repository whose Cargo manifest names a path into beet's
# checkout, the facade or any crate of it, whatever it imports it as: never a list or a
# name. LAYOUT is the folder holding them, this checkout's own parent by default.
#
# A repository's manifests are all those git does not ignore where it has one at its root,
# and where it has none those one folder down, each a package of its own (beet_fork). Any
# deeper builds nothing there, ie a plan's spike.
set -euo pipefail

beet=$(git -C "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" rev-parse --show-toplevel)
layout=$(realpath "${1:-$beet/..}")
[[ -z ${1:-} ]] || beet=$layout/beet

for git in "$layout"/*/.git; do
	repo=${git%/.git}
	[[ -e $git && $repo != "$beet" ]] || continue
	mapfile -t manifests < <(git -C "$repo" ls-files --cached --others --exclude-standard -- Cargo.toml '**/Cargo.toml')
	[[ -f $repo/Cargo.toml ]] || mapfile -t manifests < <(printf '%s\n' "${manifests[@]}" | grep -E '^[^/]+/[^/]+$')
	for manifest in "${manifests[@]}"; do
		[[ -f $repo/$manifest ]] || continue
		while read -r path; do
			path=$(realpath -ms "$repo/$(dirname "$manifest")/$path")
			if [[ $path == "$beet" || $path == "$beet"/* ]]; then
				echo "$repo"
				break 2
			fi
		done < <(grep -oP '^[^#]*?\bpath\s*=\s*"\K[^"]+' "$repo/$manifest")
	done
done
