#!/usr/bin/env bash
# Fetches what `just test-group-host` runs beet against, into the directory
# given and pinned here: Bluesky's `group-host` as its published image holds it
# (linux amd64, the host, its console and the node both run on), its own
# harness at the same release, and the reference PDS at the spaces alpha that
# harness is written for. Nothing is installed outside the directory, and what
# is there already is kept.
set -euo pipefail

RELEASE=0.16.0
COMMIT=df9a0ee
ALPHA=0.0.0-spaces-alpha-20261124235736
PLAYWRIGHT=1.58.2

here=$(dirname "$(readlink -f "$0")")
dir=$1
mkdir -p "$dir"
cd "$dir"

# the image, a layer over a layer, which needs no container runtime
if [[ $(cat image/.release 2>/dev/null) != "$RELEASE" ]]; then
	registry=https://ghcr.io/v2/bluesky-social/group-host
	token=$(curl -fsS "https://ghcr.io/token?scope=repository:bluesky-social/group-host:pull" | jq -r .token)
	ask() {
		curl -fsSL -H "Authorization: Bearer $token" \
			-H "Accept: application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json" \
			"$registry/$1"
	}
	rm -rf image && mkdir image
	amd64=$(ask "manifests/$RELEASE" | jq -r '.manifests[] | select(.platform.architecture == "amd64") | .digest')
	for layer in $(ask "manifests/$amd64" | jq -r '.layers[].digest'); do
		ask "blobs/$layer" | tar xz -C image --no-same-owner --exclude='dev/*'
	done
	echo "$RELEASE" >image/.release
fi

# its harness, which finds the host where a build of its own would be
if [[ ! -d group-host ]]; then
	git clone -q --filter=blob:none https://github.com/bluesky-social/group-host.git group-host
fi
git -C group-host checkout -q "$COMMIT"
mkdir -p group-host/target/debug
ln -sfn "$PWD/image/usr/local/bin/group-host" group-host/target/debug/group-host

# the PDS, and the browser driver that signs people in on its pages
export PATH="$PWD/image/usr/local/bin:$PATH"
if [[ $(cat net/.release 2>/dev/null) != "$ALPHA $PLAYWRIGHT" ]]; then
	rm -rf net && mkdir net
	echo '{ "private": true, "type": "module" }' >net/package.json
	npm install --prefix net --no-audit --no-fund --loglevel=error \
		"@atproto/dev-env@$ALPHA" "playwright-core@$PLAYWRIGHT"
	echo "$ALPHA $PLAYWRIGHT" >net/.release
fi
cp "$here/world.mjs" net/world.mjs
