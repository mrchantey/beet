#	temporarily using just to work with beet
# Eventually all these patterns should be rolled into the cli
#
# ```rust
# cargo binstall just
# just --list
# just test-all
# ```
#
# no `set dotenv-load`: every credential and flag a recipe needs is a record
# of `secrets.toml`, which the beet process loads itself; a recipe that needs
# one in a foreign tool runs it through `just beet secrets/exec -- <command>`.
# `"$@"` in `beet` hands each argument through as typed; `{{args}}` would
# paste them back into the shell line unquoted, splitting a quoted `--note`.
set positional-arguments

# fresh compile of beet is so big it keeps asking for bigger stacks.. this is 1GB 😭

export RUST_MIN_STACK := '1073741824'

# export RUST_MIN_STACK := '268435456'
# min-stack := 'RUST_MIN_STACK=134217728'
# min-stack := 'RUST_MIN_STACK=67108864'
# min-stack := 'RUST_MIN_STACK=33554432'

test-threads := '--test-threads=8'

# `rustfmt.toml` uses nightly-only options, so formatting needs a nightly
# toolchain. Pinned so `just fmt` produces the same output on every machine;
# bumping it is a deliberate act that reformats the workspace. Mirrored as
# `FMT_TOOLCHAIN` in `schema_binding_generator.rs`, which formats the
# generated bindings; bump both together.
fmt-toolchain := 'nightly-2026-07-02'

default:
	just --list --unsorted

#💡 Init

# Install the cli. The dev commands (run-wasm, check, export-pdf, store-sync, ...)
# are wired in beet's own `main.bsx`, discovered at runtime — no scene to load.
init-cli:
	just install-cli

# Set up a fresh checkout: cli, both asset trees, and the ml default model.
# The two trees are separate sources of record: the workspace's own
# (`beet--shared--assets`, what the examples/tests/wasm builds read) and the
# site's (`beet-site--shared--assets`, what the website serves). Neither derives
# from the other, so a fresh checkout pulls both.
init-repo:
	just init-cli
	just beet-shared pull
	just site-shared pull
	mkdir -p crates/beet_ml/assets/ml && cp ./assets/ml/default.bert.json crates/beet_ml/assets/ml/default.bert.json

#💡 CLI

# Run a beet cli command (scene/site/server) with no install step, eg
#   just beet --entry=examples/spatial/seek_3d.bsx
# `--features winit` links winit/wgpu + the example scene templates; the binary
# resolves the assets dir from the workspace root itself (see `winit_default_plugins`),
# so no `BEVY_ASSET_ROOT` is needed. Add `,ml` to run an ml scene (eg `fetch.bsx`).
# Headless verification: prefix BEET_SCREENSHOT=/tmp/x.png BEET_SCREENSHOT_FRAME=N to
# capture a frame to a PNG and exit (see `crates/beet-cli/src/render.rs`).
beet *args:
  cargo run -p beet-cli -- "$@"

# Deploy the beet website: the site entry's package verb `all/deploy`, which
# deploys its stage stack (the Lightsail box), its `shared` assets bucket and
# its `social` handles in that order past one gate; --stage=prod targets prod
# (default dev). Lean headless build (no winit/ml); tofu, aws and s3 all run
# as the AWS deploy pair `secrets.toml` seals, since the machine holds no ambient
# AWS credential.
# `--entry=site`: the SITE entry declares its own resources and deploy verbs, so
# the runtime that runs on them is the thing that provisions them.
# Every recipe below runs beet-cli at its default features, the one tool build
# a bare `cargo run -p beet-cli` makes too, so they share it and everything
# under it: a recipe asking for a set of its own builds the whole graph again.
beet-deploy *args:
  cargo run -p beet-cli -- --entry=site all/deploy "$@"
# Any verb the site entry declares, ie `just beet-site atproto/login beet.org`
# or `just beet-site secrets/ls`.
beet-site *args:
  cargo run -p beet-cli -- --entry=site "$@"
# Every recipe over the site entry carries `atproto` in the default set: a
# build without it drops the social stack's declarations, so an elevated run
# would converge the deploy credential without that stack's grant.
#
# The site entry's STAGE stack alone, the Lightsail box and its stores:
# `just site-stage deploy|plan|destroy|.. [--stage=prod]`, for targeted work.
site-stage *args:
  cargo run -p beet-cli -- --entry=site site "$@"
# Release what changed and roll the box onto it, with no zone or storage layer
# (site assets: `site-shared push`).
beet-sync *args:
  cargo run -p beet-cli -- --entry=site site/sync "$@"
# A shell on the deployed box's management sshd, or one command with
# `--command=..`, logged in through the stack's ssh authority.
beet-ssh *args:
  cargo run -p beet-cli -- --entry=site site/ssh "$@"
# Tail the deployed instance's logs.
beet-watch *args:
  cargo run -p beet-cli -- --entry=site site/watch "$@"
# The object path on a deployed stage: the table conformance suite and an unsigned
# refusal through its Worker's signed mount, signed with the key its stack's
# secret store holds. Never prod. A local Worker's mount is the workspace
# entry's, beside the site's compile lock: `cargo run -p beet-cli --features
# testing -- --stage=local tables/conformance
# --mount=http://127.0.0.1:8787/_tables`. The one tool build apart, since
# `testing` links the conformance suites as verbs no other tool run carries.
beet-conformance *args:
  cargo run -p beet-cli --features testing -- --entry=site --service-access=remote tables/conformance "$@"
# Refresh the files site/assets borrows from the workspace tree (the geoip
# database, the robot faces), and regenerate any of the site's derived files
# that is stale or missing. Every publish does the same into its assembled copy.
beet-assets *args:
  cargo run -p beet-cli -- --entry=site site/assets "$@"
# Tear the deployed stage stack down (pass --stage=prod for the prod stack).
# Stage only: the `shared` stage (the assets bucket) has its own verbs under
# `site-shared`, and the package deploy lists no `destroy`.
beet-destroy *args:
  cargo run -p beet-cli -- --entry=site site/destroy --force "$@"
# Resolve the stage stack's deploy config without touching cloud (safe
# pre-apply check).
beet-validate *args:
  cargo run -p beet-cli -- --entry=site site/validate "$@"
# Show the stage stack's tofu plan without applying (eyeball before deploy).
beet-plan *args:
  cargo run -p beet-cli -- --entry=site site/plan "$@"
# Re-encrypt the stage stack's state under the current `TF_STATE_PASSPHRASE`
# (the record's roll note has the surrounding steps); the shared and social
# stacks take the same verb as args: `just site-shared roll-state`.
beet-roll-state *args:
  cargo run -p beet-cli -- --entry=site site/roll-state "$@"
# The WORKSPACE assets bucket (`beet--shared--assets`), the source of record for
# ./assets: `just beet-shared plan|apply|pull|push|..`. Rooted at the workspace
# entry, since these assets belong to the workspace rather than to the website.
beet-shared *args:
  cargo run -p beet-cli -- shared "$@"
# The stores the live store suites run against (`beet--test--dynamo`,
# `beet--test--store`, `beet--test--table`): `just beet-test deploy` once, then
# `cargo test -p beet_net --features aws,ureq,rustls-tls --lib -- --ignored`.
beet-test *args:
  cargo run -p beet-cli -- test "$@"
# A person's IAM Identity Center sign in: `just sso login` (`--no-browser`
# from an ssh session), `just sso status|logout`, and `just sso invite <email>`
# as `beet admin`. The routes link with the deploy crates, `infra` and `extra`.
sso *args:
  cargo run -p beet-cli -- sso "$@"
# The SITE assets bucket (`beet-site--shared--assets`), the source of record for
# ./site/assets: `just site-shared plan|apply|pull|push|mirror|..` (`mirror` is a
# push that also prunes what `site/assets` no longer holds).
site-shared *args:
  cargo run -p beet-cli -- --entry=site shared "$@"
# The atproto handles under beet.org and the blog's standard.site records (the
# site entry's `social` stack): `just site-social plan|deploy|probe|destroy
# --stage=prod`, and `just site-social publish --only=blog/<slug>`. Prod only for
# the handles: the block's `stage` publishes nothing from any other stage.
# `atproto` with `infra` links the block and the publish sequence.
site-social *args:
  cargo run -p beet-cli -- --entry=site social "$@"
# Diff the beet.org zone against every stack the site entry declares, reporting
# the strays; `--fix` deletes them. Built with `atproto` so the handle records
# are declarations rather than strays.
site-audit *args:
  cargo run -p beet-cli -- --entry=site audit "$@"
# The beetmania example (`examples/beetmania`, https://beetmania.beet.org), every
# command its entry declares: `just beetmania serve --server=http` to serve it,
# `assets` to borrow and derive its icons, cards and images, `deploy|sync|watch
# --stage=prod` for its Worker stack, `social deploy|probe --stage=prod` for its
# handle record and `social publish --only=blog/<slug> --announce=blog/<slug>` for its
# blog. Prod only: its hostname and handle record publish from no other stage.
# `infra` links the deploy verbs and `atproto` the social ones, both in the
# default set.
beetmania *args:
  cargo run -p beet-cli -- --entry=examples/beetmania "$@"
# There is no mint recipe: the deploy credentials (`<AwsDeployCredential/>`,
# `<CloudflareDeployCredential/>`) are kept in line with the declarations by an
# elevated deploy. Any deploy recipe above takes `--elevated`, which asks for the
# code from the phone and the Cloudflare dashboard login only where its
# credentials need them, and `--dry-run`, which says whether they do.

# Build beet-cli in release into the real ./target (full incremental caching) and
# symlink the binary into the cargo bin dir. This is far faster than `cargo install`,
# which rebuilds from scratch in a throwaway target every time. Iterating? Just re-run
# `cargo build --release -p beet-cli --all-features` on its own: the symlink points at
# target/release/beet, so the fresh binary is picked up with no reinstall step.
install-cli *args:
  #!/usr/bin/env bash
  set -euo pipefail
  cargo build --release -p beet-cli --all-features {{ args }}
  bin="$(realpath "${CARGO_TARGET_DIR:-target}/release/beet")"
  dst="${CARGO_HOME:-$HOME/.cargo}/bin/beet"
  ln -sf "$bin" "$dst"
  echo "linked $dst -> $bin"

#💡 Aliases

# Regenerate the committed terraform provider bindings. Reproducible: each
# provider is pinned to its exact `version` in `terra::Provider`, the same
# release every rendered config pins, bumped deliberately; the pinned schema
# export is cached under `target/terra-bindings-generator` so a warm rerun is
# offline and fast.
bindings *args:
  cargo run -p beet_infra --bin bindings --features bindings_generator {{ args }}

# Regenerate and fail if the committed bindings tree changed.
bindings-verify: bindings
  git diff --exit-code -- crates/beet_infra/src/bindings/

# Format every workspace member with the pinned nightly. Never `cargo fmt`.
fmt *args:
  #!/usr/bin/env bash
  set -euo pipefail
  # bare `cargo fmt` formats only the root `beet` package, and on the stable
  # toolchain silently drops every nightly-only option in `rustfmt.toml`
  # (`fn_single_line`, `imports_granularity`, ...), reformatting the whole
  # tree into a huge bogus diff.
  rustup toolchain list | grep -q '^{{ fmt-toolchain }}' \
    || rustup toolchain install {{ fmt-toolchain }} --profile minimal --component rustfmt
  cargo +{{ fmt-toolchain }} fmt --all {{ args }}

#💡 Test

# The steps of a suite: `step` runs a command and carries on past its failure,
# `end_steps` lists the failed and fails if any did.
_steps := '''
	set -uo pipefail
	failed=()
	step() { echo "==> $*"; "$@" || { failed+=("$*"); return 1; }; }
	end_steps() {
		(( ${#failed[@]} )) || return 0
		printf 'failed step: %s\n' "${failed[@]}" >&2
		return 1
	}
'''

# Every suite, browsers included, the full run each night on main. Every step
# runs and every test binary within it (`--no-fail-fast`), so one failure hides
# none after it: the failed steps are listed at the end.
test-all *args:
	#!/usr/bin/env bash
	set -uo pipefail
	if [ ! -d assets ] || [ -z "$(ls -A assets 2>/dev/null)" ]; then
		echo "please download the workspace assets: just beet-shared pull"
		exit 1
	fi
	if [ ! -d site/assets ] || [ -z "$(ls -A site/assets 2>/dev/null)" ]; then
		echo "please download the site assets: just site-shared pull"
		exit 1
	fi
	{{ _steps }}
	step just check-patches
	step just check-released
	step just check-installs
	step just check-embedded
	step just check-runtimes
	step just test-core-native --no-fail-fast {{ args }}
	step just test-core-wasm --no-fail-fast {{ args }}
	step just test-scripting-fallback --no-fail-fast {{ args }}
	# `bevy_default`-enabling crates each run in their own cargo invocation:
	# unifying `bevy/default` across the whole graph has tripped a mold linker bug.
	# A second reason since: `bevy/default` turns on `bevy/reflect_auto_register`,
	# whose inventory pass registers *every* reflected type in the binary, so
	# bevy's own `Button`/`Slider`/`Display`/`Overflow`/`Pointer` join the registry
	# and collide by short type path with beet's. `<Button>` from a Rust `rsx!` then
	# resolves to bevy's component instead of beet_ui's template (the `rsx!`
	# expansion opens with `use beet_core::prelude::*`, which shadows the call
	# site), so `-p beet_ui` co-built with any `bevy/default` crate fails three
	# widget tests. Per-crate, through `_core-features`, is the reliable form.
	for pkg in {{ _extra-pkgs }}; do step just test-crate "$pkg" --no-fail-fast {{ args }}; done
	for pkg in {{ _extra-pkgs-wasm }}; do step just test-crate-wasm "$pkg" --no-fail-fast {{ args }}; done
	step just test-crate beet-cli --no-fail-fast {{ args }}
	step just test-facade-doc --no-fail-fast {{ args }}
	step just test-acceptance --no-fail-fast {{ args }}
	step just test-browser --no-fail-fast {{ args }}
	step just test-video --no-fail-fast {{ args }}
	step just test-window --no-fail-fast {{ args }}
	end_steps

# One crate's tests at its canonical feature set, the set every run of the crate
# shares: hand-picked `--features` build a new variant of the crate and of
# everything above it, so reach for them last (`AGENTS.md`, Testing). Args go to
# `cargo test` before its `--`, ie `just test-crate beet_core --lib my_case`.
# - `beet-cli` is the binary crate, so `_core-features`' enumerate-everything
#   approach would co-enable mutually exclusive target features (`web`/`cloudflare`
#   alongside the native stack). `--all-features` is safe here because its
#   wasm-only deps are already target-gated.
# - `beet`, the facade, is its README's doctests and its acceptance suites.
test-crate pkg *args:
	#!/usr/bin/env bash
	set -euo pipefail
	case "{{ pkg }}" in
		beet-cli) cargo test -p beet-cli --all-features {{ args }} $(just _binary-args {{ args }}) ;;
		beet) just test-facade-doc {{ args }} && just test-acceptance {{ args }} ;;
		*) just _test-pkgs "{{ pkg }}" {{ args }} ;;
	esac

# One crate's wasm tests at its canonical wasm feature set, under deno.
test-crate-wasm pkg *args:
	just _test-pkgs-wasm "{{ pkg }}" {{ args }}

# `--all-features` is never safe workspace-wide: it enables `cuda`, whose
# `cudarc` build script cannot build on every host. Both recipes below therefore
# run the same crate sets `test-all` does, through `_core-features`.

test-all-lib *args:
	just _test-pkgs "{{ _core-pkgs }}" --lib {{ args }}
	for pkg in {{ _extra-pkgs }}; do just _test-pkgs "$pkg" --lib {{ args }} || exit 1; done

# The doc-only pass. `_test-pkgs` already runs each crate's doctests as part of
# `cargo test`, so `test-all` covers these; this is the quick pass when only a
# doc comment changed.
test-all-doc *args:
	just _test-pkgs "{{ _core-pkgs }}" --doc {{ args }}
	for pkg in {{ _extra-pkgs }}; do just _test-pkgs "$pkg" --doc {{ args }} || exit 1; done
	just test-facade-doc {{ args }}

# The `beet` facade's doctests, ie its README (`#![doc = include_str!]`). Like
# beet-cli it is an aggregate crate, so `_core-features`' enumerate-everything
# would co-enable mutually exclusive targets (`web`/`cloudflare`/`embedded`);
# instead run the default surface, then the behavior surface the README's
# example needs (it is `#[cfg(feature = "action")]`-gated, so the default pass
# only compiles it away).
test-facade-doc *args:
	cargo test -p beet --doc {{ args }} -- {{ test-threads }}
	cargo test -p beet --doc --features action {{ args }} -- {{ test-threads }}

# client for the ssh_server example
# the constant debug host key means fingerprints are stable between restarts
ssh-client:
	ssh -p 8339 127.0.0.1

# Regenerate every snapshot, over the crate set and features `test-core` runs.
snap *args:
	#!/usr/bin/env bash
	set -euo pipefail
	feats=$(just _core-features "{{ _core-pkgs }}")
	crates=$(printf -- "-p %s " {{ _core-pkgs }})
	cargo test $crates $feats --lib {{ args }} -- {{ test-threads }} --snap

# The libtest path (`custom_test_frameworks`) and the `nightly` feature are
# nightly-only. On nightly we use `--all-features`; on stable we enable every
# feature *except* `nightly` / `custom_test_frameworks` so the stable
# `inventory` runner is exercised. Validate the libtest path explicitly with:
#   cargo +nightly test -p beet_core --test test_test --features custom_test_frameworks

# Native test crate sets.
_core-pkgs := "beet_core_shared beet_core_macros beet_async beet_av beet_core beet_infra beet_net beet_ui beet_scene beet_router beet_thread beet_action beet_vector beet_browser beet_factory beet_project"

# Wasm test crate sets. beet_infra runs its config/definition tests under deno
# like everywhere else: its work-dir test helper has a wasm arm, and only the two
# `Project::validate` tests (the native tofu cli) are native-gated.
_core-pkgs-wasm := "beet_core beet_av beet_infra beet_net beet_ui beet_scene beet_router beet_thread beet_action beet_vector beet_project"

# Crates that enable `bevy_default` — each runs in its own cargo invocation
# in `test-all` (see comment there). Excluded from `test-core`.
_extra-pkgs := "beet_spatial beet_ml beet_extra"

# Subset of `_extra-pkgs` whose wasm tests pass. beet_ml runs under deno, whose
# WebGPU grants a real wgpu device: the bert forward pass initializes it through
# burn's async setup (`default_device`) and probes first, skipping with a
# warning on a host that grants no adapter (gpu-less CI).
_extra-pkgs-wasm := "beet_spatial beet_ml beet_extra"

# Computes the cargo feature flag for the in-scope crates by enumerating each
# crate's `[features]` and excluding the ones that must not be co-enabled.
# Always excludes:
# - `default`: redundant, cargo keeps default features on without naming them
# - `flex` / `cuda`: beet_ml's alternative burn backends. It runs on one backend,
#   picked by feature priority, so co-enabling either would move its suites off
#   `wgpu` (the default); `cuda`'s `cudarc` build script also cannot build on
#   every host. `--all-features` is never safe here.
# On stable additionally excludes `nightly` / `custom_test_frameworks`, the
# nightly-only test-runner features that stable cannot compile.
# `extra` is a `|`-joined list of additional feature names to exclude; the wasm
# runner passes `cloudflare` (see `_test-pkgs-wasm`).
# Where a crate dev-depends on itself, cargo gives `pkg/feat` to that dependency
# rather than the crate, so a self dev-dependency gated to native alone drops every
# feature on wasm: declare it for every target.
_core-features pkgs extra="":
	#!/usr/bin/env bash
	set -euo pipefail
	base='default|flex|cuda'
	if ! rustc --version | grep -q nightly; then
		base="nightly|custom_test_frameworks|$base"
	fi
	[ -n "{{ extra }}" ] && base="$base|{{ extra }}"
	exclude="/($base)\$"
	feats=$(for c in {{ pkgs }}; do
		# Crates may be nested (e.g. crates/beet_core/macros) — resolve by package name.
		toml=$(grep -lE "^name *= *\"$c\"$" crates/$c/Cargo.toml crates/*/*/Cargo.toml 2>/dev/null | head -1 || true)
		# awk reads stdin for an empty path, ie hangs
		[ -n "$toml" ] || { echo "_core-features: no crate \`$c\` under crates/" >&2; exit 1; }
		# Match only `name = ...` feature lines, skipping comments (`#`) that may
		# themselves contain an `=`.
		awk -v C=$c '/^\[features\]/{f=1;next} /^\[/{f=0} f && /^[A-Za-z0-9_-]+[[:space:]]*=/{key=$0; sub(/[[:space:]]*=.*/,"",key); print C"/"key}' "$toml"
	done | { grep -vE "$exclude" || true; })
	# a crate with no features of its own takes none
	[ -n "$feats" ] && echo "--features $(paste -sd, - <<< "$feats")" || true

# The test binaries' args: `test-threads` unless the caller passes its own after
# a `--`, ie `-- --log-runs --test-threads=1`.
_binary-args *args:
	@case " {{ args }} " in *" -- "*) ;; *) echo "-- {{ test-threads }}" ;; esac

# Shared native cargo test runner over a space-separated list of crates.
_test-pkgs pkgs *args:
	#!/usr/bin/env bash
	set -euo pipefail
	feats=$(just _core-features "{{ pkgs }}")
	crates=$(printf -- "-p %s " {{ pkgs }})
	cargo test $crates $feats {{ args }} $(just _binary-args {{ args }})

# Every wasm test build, debuginfo stripped as each module links: `wasm-bindgen`
# reads the whole module into memory, and `beet_extra`'s is 600MB unstripped
# (400MB stripped) for a peak of 13GB either way, so the strip saves disk more
# than memory. Function names stay, so a panic still reads. Optimized once over,
# since `wasm-bindgen` takes no module of over a million functions: `beet_router`'s
# and `beet_thread`'s had more, and inlining halves them. Every wasm test recipe
# runs this, since a setting on some would split the wasm graph between them.
_wasm-test := "CARGO_PROFILE_TEST_STRIP=debuginfo CARGO_PROFILE_TEST_OPT_LEVEL=1 cargo test --target wasm32-unknown-unknown"

# Shared wasm cargo test runner over a space-separated list of crates.
# Excludes `cloudflare`: it pulls the `worker` SDK, whose module init expects the
# Cloudflare Workers runtime and hangs under the Deno wasm test runner. Excludes
# `sqlite`, which gets `test-wasm-sqlite` below instead: it cannot share a wasm
# binary with `quickjs` while `rusqlite` pins `sqlite-wasm-rs` 0.5 (see there).
# Every other feature is enabled, `testing_embedded` included — its `linkme`
# slice is cfg'd out on wasm, so the feature is inert there rather than
# unbuildable.
_test-pkgs-wasm pkgs *args:
	#!/usr/bin/env bash
	set -euo pipefail
	feats=$(just _core-features "{{ pkgs }}" "cloudflare|sqlite")
	crates=$(printf -- "-p %s " {{ pkgs }})
	{{ _wasm-test }} $crates --lib $feats {{ args }} $(just _binary-args {{ args }})

# `SqliteStore` on wasm, which the combined run above cannot cover.
#
# `sqlite-wasm-rs` 0.5.5 (the version `rusqlite` 0.40.2 pins) ships a `strtod.o`
# in its libc shim that does not validate as wasm. Nothing in SQLite calls
# `strtod`, so the object is inert — until another C library in the same binary
# leaves `strtod` undefined and lld resolves it there. `rquickjs` does exactly
# that, and the module then fails `wasm-bindgen` with "failed to parse code
# section". `sqlite-wasm-rs` 0.6 drops `strtod` from the shim, which fixes it;
# `rusqlite`'s master already widened its range to allow 0.6, so this recipe
# folds back into the one above on its next release.
test-wasm-sqlite *args:
	{{ _wasm-test }} -p beet_net --lib \
		--features beet_net/std,beet_net/json,beet_net/sqlite {{ args }} -- {{ test-threads }}

# The atproto suites that talk to the network: unauthenticated reads of real
# accounts, and writes to the test org `beet_net`'s `atproto` module docs set
# up, skipped with a note naming its secret when it is absent:
# the converge, the whole standard.site publish sequence, then the package
# path: the example compiled into a space, released, published and booted.
test-atproto-live *args:
	cargo test -p beet_net --lib --features atproto,vault,fs,ureq,rustls-tls {{ args }} -- --include-ignored --include '*live_test*'
	cargo test -p beet_router --lib --features atproto,compile,vault,beet_net/fs,beet_net/rustls-tls {{ args }} -- --include-ignored --include '*publishes_to_a_live_repo*'
	cargo test -p beet-cli --lib {{ args }} -- --include-ignored --include '*live_test*'

# Claude's own cases against Anthropic's api: small paid calls, the key the
# `ANTHROPIC_API_KEY` record of `secrets.toml`.
test-anthropic-live *args:
	cargo test -p beet_thread $(just _core-features beet_thread) --test main {{ args }} -- --include-ignored --include '*anthropic*'

# A PDS beet serves among servers beet did not write, Bluesky's PDS and relay and
# the reference directory of dids, all on this machine: the relay reads it, an
# account moves to Bluesky's server and back, and the suite beet's own passes
# runs on theirs. Needs node and go.
test-pds-peers *args:
	#!/usr/bin/env bash
	set -euo pipefail
	fixture=$PWD/crates/beet_router/tests/fixtures/pds_peers
	dir=$PWD/target/pds-peers; data=$dir/data
	rm -rf "$data"; mkdir -p "$data/relay" "$data/pds"
	cp "$fixture"/* "$dir/"
	(cd "$dir" && npm install --no-audit --no-fund)
	# the relay as released, but for the guard keeping it off this machine's own
	# addresses, where every server here is
	indigo=$(cd / && go mod download -json github.com/bluesky-social/indigo@15c6a3782407eab263ca1f42b88a89ab829b18f3 | sed -n 's/.*"Dir": "\(.*\)",/\1/p')
	rm -rf "$dir/indigo"; cp -r "$indigo" "$dir/indigo"; chmod -R u+w "$dir/indigo"
	sed -i '/Control: *PublicOnlyControl,/d' "$dir/indigo/util/ssrf/ssrf.go"
	(cd "$dir/indigo" && go build -o "$dir/relay-bin" ./cmd/relay)
	trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
	node "$dir/servers.mjs" "$data/pds" > "$dir/servers.log" 2>&1 &
	just _await-url http://localhost:2584
	"$dir/relay-bin" --plc-host http://localhost:2582 --admin-password admin serve \
		--db-url "sqlite://$data/relay/relay.sqlite" --persist-dir "$data/relay/persist" \
		--allow-insecure-hosts --bind 127.0.0.1:2470 --metrics-listen 127.0.0.1:2471 \
		> "$dir/relay.log" 2>&1 &
	just _await-url http://localhost:2470
	cargo test -p beet_router $(just _core-features beet_router) --lib {{ args }} -- --include-ignored pds_peers

# A PDS beet serves from a Worker, each account a Durable Object under
# `wrangler dev`: the same suite, and a partition leaving its object for a SQLite
# file and coming back by its rollup alone. Needs node, wrangler and
# worker-build.
test-pds-worker *args:
	#!/usr/bin/env bash
	set -euo pipefail
	fixtures=$PWD/crates/beet_router/tests/fixtures
	dir=$PWD/target/pds-worker
	rm -rf "$dir"; mkdir -p "$dir/data/pds"
	cp "$fixtures"/pds_peers/* "$dir/"
	(cd "$dir" && npm install --no-audit --no-fund)
	worker-build --profile worker-release --no-opt crates/beet-cli -- --no-default-features --features cloudflare,sqlite,pds_host,background,beet/compile,beet/testing
	export BEET_RUNTIME_KEY=$(openssl rand -hex 16 | tr 01 gh) WRANGLER_SEND_METRICS=false
	config=(--config "$fixtures/pds_worker.jsonc" --persist-to "$dir/state")
	wrangler r2 object put package/main.bsx --file "$fixtures/pds_worker.bsx" --local "${config[@]}"
	trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
	node "$dir/servers.mjs" "$dir/data/pds" > "$dir/servers.log" 2>&1 &
	just _await-url http://localhost:2584
	wrangler dev --local --port 8787 "${config[@]}" \
		--var "BEET_RUNTIME_KEY:$BEET_RUNTIME_KEY" \
		--var "PDS_SECRET:$(openssl rand -hex 32)" \
		--var "PDS_ROTATION_KEY:$(openssl rand -hex 32)" \
		--var "PDS_PASSWORD_KEYS:$(openssl rand -hex 32)" \
		> "$dir/worker.log" 2>&1 &
	just _await-url http://127.0.0.1:8787
	runtime=(--config "$fixtures/runtime_worker.jsonc" --persist-to "$dir/runtime")
	wrangler r2 object put runtime-package/main.bsx --file "$fixtures/runtime_worker.bsx" --local "${runtime[@]}"
	wrangler dev --local --port 8788 "${runtime[@]}" \
		--var "BEET_RUNTIME_KEY:$BEET_RUNTIME_KEY" \
		--var "RUNTIME_SECRET:$(openssl rand -hex 32)" > "$dir/runtime.log" 2>&1 &
	just _await-url http://127.0.0.1:8788
	hosting=(--config "$fixtures/runtime_worker.jsonc" --persist-to "$dir/hosting")
	wrangler r2 object put runtime-package/main.bsx --file "$fixtures/hosting_worker.bsx" --local "${hosting[@]}"
	wrangler dev --local --port 8789 "${hosting[@]}" \
		--var "BEET_RUNTIME_KEY:$BEET_RUNTIME_KEY" > "$dir/hosting.log" 2>&1 &
	just _await-url http://127.0.0.1:8789
	cargo test -p beet_router $(just _core-features beet_router) --lib {{ args }} -- --include-ignored pds_worker

# Wait until something answers at `url`, whatever it says.
_await-url url:
	@for _ in $(seq 120); do curl -s -o /dev/null {{ url }} && exit 0; sleep 0.5; done; echo "nothing answers at {{ url }}" >&2; exit 1

# Being in a group against the reference implementation, Bluesky's
# `group-host` and its reference PDS, fetched into `target/group_host`
# (`tests/group_host/setup.sh`, about 900MB) and run on this machine with
# throwaway accounts, never in a default suite: linux amd64, with `jq` and a
# Chromium to sign people in with.
test-group-host *args:
	#!/usr/bin/env bash
	set -euo pipefail
	dir="$PWD/target/group_host"
	cargo test -p beet_net --lib --features atproto,fs,pds_host,server,ureq,rustls-tls --no-run {{ args }}
	tests/group_host/setup.sh "$dir"
	rm -f "$dir/world.json"
	cd "$dir/net"
	coproc WORLD { PATH="$dir/image/usr/local/bin:$PATH" exec node world.mjs ../group-host ../image/app ../world.json; }
	trap 'exec {WORLD[1]}>&-; wait "$WORLD_PID" || true' EXIT
	until read -r line <&"${WORLD[0]}" && [[ $line == 'the world is up' ]]; do
		kill -0 "$WORLD_PID" || { echo "the world never came up" >&2; exit 1; }
	done
	cd ../../..
	cargo test -p beet_net --lib --features atproto,fs,pds_host,server,ureq,rustls-tls {{ args }} -- --include-ignored --include '*group_host_test*'

# The core crates' suites, native then wasm, a failure in one hiding none after it.
test-core *args:
	#!/usr/bin/env bash
	{{ _steps }}
	step just test-core-native {{ args }}
	step just test-core-wasm {{ args }}
	end_steps

test-core-native *args:
	just _test-pkgs "{{ _core-pkgs }}" {{ args }}

test-core-wasm *args:
	#!/usr/bin/env bash
	{{ _steps }}
	step just _test-pkgs-wasm "{{ _core-pkgs-wasm }}" {{ args }}
	step just test-wasm-sqlite {{ args }}
	end_steps

# The facade feature set `beet_esp` builds for the ESP32-S3 must keep every beet
# crate std-free. A host build links std regardless, so a feature that drags in a
# `std` (ie a non-weak `beet_ui/..` forward reaching `beet_ui`'s `std`) only
# fails on bare metal. Two checks, neither needing the esp toolchain:
# - resolving the target graph names a beet crate's `std` turned on (proc macros
#   run on the host, so their std is excluded);
# - compiling for `thumbv7em-none-eabihf`, a bare-metal target with a prebuilt
#   `core`, catches std-only code inside a crate (ie `f64::fract`) and fails on
#   any warning. It compiles the set, and the minimal package (a router serving
#   json over sockets), so a name gated only on a feature the set happens to
#   carry still fails, then `beet_vector`, `beet_ui`'s style and `beet_net`
#   alone, which the set leaves out or unifies features for. `quickjs`/`scripting` are left out: they compile QuickJS's
#   C sources, which need the target's C toolchain, and `beet_esp`'s own
#   `check-all` builds them. getrandom's `custom` backend is selected as the
#   firmware selects it, its entropy symbol only needed at link;
# - `beet_router` alone with no features, on the host, for names gated on none.
# The server runtimes a deploy builds, `beet-cli` with no default features and
# each feature set a `<Runtime platform="linux-x64">` declares (the site's,
# beetmania's, a lambda's), so a name gated on a default feature (ie `tui`) is
# caught here rather than by a deploy's `<NativeRuntime/>`. Then the Workers, each
# feature set a `<CloudflareWorkerBlock>` declares. Add a set when an entry
# declares a new one.
check-runtimes:
	cargo check -p beet-cli --bin beet --no-default-features --features lambda
	cargo check -p beet-cli --bin beet --no-default-features --features lambda,atproto
	cargo check -p beet-cli --bin beet --no-default-features --features infra,extra,lambda
	cargo check -p beet-cli --bin beet --no-default-features --features aws,ssh,geoip,atproto,sqlite
	cargo check -p beet-cli --lib --target wasm32-unknown-unknown --no-default-features --features cloudflare
	cargo check -p beet-cli --lib --target wasm32-unknown-unknown --no-default-features --features cloudflare,atproto
	cargo check -p beet-cli --lib --target wasm32-unknown-unknown --no-default-features --features cloudflare,sqlite,atproto,static_player

# No crate patched in from beet_fork (`Cargo.toml`'s `[patch.crates-io]`) is set
# aside for the released one, as Cargo does with a warning alone wherever the
# lock moves past the patch's version.
check-patches:
	#!/usr/bin/env bash
	set -euo pipefail
	cargo metadata --format-version 1 > /dev/null
	if unused=$(grep -A2 -F '[[patch.unused]]' Cargo.lock); then
		printf 'patches no build uses, move each to the version the lock holds:\n%s\n' "$unused" >&2
		exit 1
	fi
	echo "PASS check-patches"

# Beet builds and passes against the released crates, as one taken from crates.io
# does: a patch may change a crate's speed or size, never what beet calls or
# finds. Checked in a copy of this tree, its files shared with it until written,
# whose manifest has no patches: every crate compiled, and the suites run of the
# two that lean on what the patches change, maps of entities and documents read
# through erased serde.
check-released:
	#!/usr/bin/env bash
	set -euo pipefail
	view=target/released/beet
	rm -rf "$view" && mkdir -p "$view"
	ln -sfn "$(realpath ../beet_fork)" target/released/beet_fork
	for entry in $(git ls-files | cut -d/ -f1 | sort -u); do
		cp -a --reflink=auto "$entry" "$view/$entry"
	done
	awk '/^\[/ { patch = /^\[patch\./ } !patch' Cargo.toml > "$view/Cargo.toml"
	patched=$(awk '/^\[/ { patch = /^\[patch\./ } patch && / = \{ path/ { print $1 }' Cargo.toml)
	feats=$(just _core-features "{{ _core-pkgs }}")
	cd "$view"
	# the released crates, at the versions the patches stand in for rather than
	# whatever is newest
	cargo metadata --format-version 1 > /dev/null
	for crate in $patched; do
		version=$(grep -A1 "^name = \"$crate\"$" "$OLDPWD/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p')
		cargo update --quiet "$crate" --precise "$version"
	done
	cargo check $(printf -- '-p %s ' {{ _core-pkgs }}) $feats
	cargo test -p beet_core -p beet_scene --lib $(just _core-features "beet_core beet_scene") -- {{ test-threads }}
	echo "PASS check-released"

# `beet-cli` installs from its crates as crates.io would serve them, and runs: the
# `publish-crates` skill says what this finds that no build of the workspace does.
check-installs:
	.agents/skills/publish-crates/crates.py check target/installs

check-embedded:
	#!/usr/bin/env bash
	set -euo pipefail
	features=embedded,bevy_color,scene,json,keyboard,net,action,mdns,pixel,quickjs,rand,router_embedded,scripting,sockets,style,template,testing_embedded,ui
	tree="cargo tree -p beet --no-default-features --features $features --target xtensa-esp32s3-none-elf -e features,normal,no-proc-macro"
	if $tree | grep -E 'beet[a-z_]* feature "std"'; then
		echo "the embedded feature set enables a beet crate's std, trace it with: $tree -i <crate>"
		exit 1
	fi
	# fails on an error or any warning but the future-incompat note
	check() {
		log=$("$@" 2>&1) || { echo "$log"; exit 1; }
		if grep -E '^(warning|error)' <<<"$log" | grep -v 'future version of Rust'; then
			echo "$log"
			exit 1
		fi
	}
	export RUSTFLAGS='--cfg getrandom_backend="custom"'
	bare_metal="--no-default-features --target thumbv7em-none-eabihf"
	check cargo check -p beet $bare_metal --features embedded,bevy_color,scene,json,net,action,mdns,rand,router_embedded,sockets,testing_embedded
	check cargo check -p beet $bare_metal --features embedded,router_embedded,sockets,json
	check cargo check -p beet $bare_metal --features embedded,bevy_color,scene,json,bsx,net,pixel
	check cargo check -p beet $bare_metal --features embedded,bevy_color,scene,json,bsx,net,action,rand,router_embedded,scripting,ui,style,template,pixel
	# the same under a finger
	check cargo check -p beet $bare_metal --features embedded,bevy_color,scene,json,bsx,net,action,rand,router_embedded,scripting,ui,style,template,pixel,surface_input
	check cargo check -p beet_net $bare_metal --features action
	check cargo check -p beet_vector $bare_metal
	check cargo check -p beet_vector $bare_metal --features ui
	check cargo check -p beet_ui $bare_metal --features style
	check cargo check -p beet_ui $bare_metal --features pixel
	# a panel under a finger: pixels and the pointer, no terminal
	check cargo check -p beet_ui $bare_metal --features pixel,surface_input
	# and one showing what runs outside its page
	check cargo check -p beet_ui $bare_metal --features pixel,surface_input,views
	# a scene's tags register the widget templates
	check cargo check -p beet_ui $bare_metal --features template,scene
	check cargo check -p beet_ui $bare_metal --features scripting,keyboard
	check cargo check -p beet_vector $bare_metal --features chart
	check cargo check -p beet_vector $bare_metal --features pixel
	check cargo check -p beet_net $bare_metal --features sockets
	check cargo check -p beet_net $bare_metal --features proxy
	check cargo check -p beet_action $bare_metal --features scripting
	unset RUSTFLAGS
	check cargo check -p beet_router --no-default-features
	echo "PASS check-embedded"

# Run a crate's wasm suite inside a headless browser instead of deno: only the
# `#[beet_core::test(browser)]` dom tests run there (everything else skips, and
# vice versa under deno). Needs chromedriver + a chromium on PATH. For a
# WebGPU-granting session append `-- --chrome-args='--enable-unsafe-webgpu --use-angle=gl'`.
test-wasm-browser crate *args:
	BEET_WASM_HOST=browser {{ _wasm-test }} -p {{ crate }} --lib {{ args }}

# Headless-chrome verification of the browser render boot: builds
# beet-render.wasm, serves it at a generated page and asserts the WebGPU boot
# claims a canvas and draws pixels while the GPU-less boot stays surfaceless.
# Needs the test-browser PATH deps.
check-wasm-render *args:
	just build-wasm-render
	cargo test -p beet-cli --lib {{ args }} -- --include-ignored --include '*browser_render_boot*'

# The root crate's acceptance suites: every `[[test]]` but the `webdriver` ones,
# which are `test-browser`'s. Read from the manifest, so a suite joins by being
# declared. Each is checked at exactly its `required-features`, proving it
# compiles with no more than it declares, then they run in as few builds as
# pass: the suites linking `extra` together, apart from the rest (bevy's
# registry collisions, see `test-all`), each group at its features' union.
test-acceptance *args:
	#!/usr/bin/env bash
	set -euo pipefail
	suites=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[]
		| select(.name == "beet") | .targets[]
		| select(.kind == ["test"] and ((.["required-features"] // []) | index("webdriver") | not))
		| (.["required-features"] // []) as $features
		| "\(if ($features | index("extra")) then "extra" else "base" end) \(.name) \($features | join(","))"')
	while read -r group name features; do
		cargo check --test "$name" --features "$features" || exit 1
	done <<<"$suites"
	for group in base extra; do
		names=$(awk -v G=$group '$1 == G { printf "--test %s ", $2 }' <<<"$suites")
		features=$(awk -v G=$group '$1 == G { print $3 }' <<<"$suites" | tr , '\n' | sort -u | paste -sd, -)
		[ -n "$names" ] || continue
		cargo test $names --features "$features" {{ args }} || exit 1
	done

# Browser extensions driven in Chromium and in Firefox, those given the debugger in
# Chromium alone: builds `crates/beet_browser/tests/page_suite`, `guestbook` and `sign_in` into
# `target/extension/<runtime>`, then has each browser install and run them. Needs the test-browser PATH deps and
# `wasm-opt`.
test-extension *args:
	cargo test -p beet_browser --features webdriver --lib {{ args }} -- --include-ignored --test-threads=1

# Headless-chrome verification of the browser bootstrap: builds the runtimes,
# serves them at pages naming an entry through `<Wasm package entry>` and reads
# from the console that the entry resolved through the http package store and ran,
# headless (beet-min.wasm on the `serve-wasm` hello entry) and under
# `--server=dom` (beet-ui.wasm on the scene editor entry, its DOM host painting
# `/`), and the service worker (beet-sw.wasm answering a navigation from the
# example's compiled form). Needs the test-browser PATH deps.
check-wasm-boot *args:
	just build-wasm-min build-wasm-ui build-wasm-sw
	cargo test -p beet-cli --lib {{ args }} -- --include-ignored --include '*wasm_boot_check*'

# beet_av heard on the audio rig (`.agents/skills/audio-rig`): loads its virtual
# PipeWire devices, loops a tone and a sentence through the voice pipeline and
# checks the rig's feedback, keeping recordings and transcripts in
# `.agents/tmp/rig/`. Needs PipeWire, espeak-ng and the operator's
# `transcribe-file.sh`; never touches the session's own devices.
test-av-rig *args:
	cargo test -p beet_av --test rig --features rig,resample,echo,opus {{ args }} -- --include-ignored

# The browser's own speech in headless Chromium, on the audio rig: Chrome's
# recognition records the default source, not the fake device, so it is
# pointed at the rig's microphone (`PULSE_SOURCE`) while a sentence plays into
# it on a loop, and Chrome speaks through the rig's own speech-dispatcher
# (`--speech`, `SPEECHD_ADDRESS`) on the rig's speaker, never the operator's
# own devices.
test-av-speech-browser *args:
	{{ _wasm-test }} -p beet_av --lib --features media_devices,jpeg,resample --no-run
	.agents/skills/audio-rig/rig.sh say "The quick brown fox jumps over the lazy dog." target/av-speech.wav
	.agents/skills/audio-rig/rig.sh with --speech -- sh -c '(while true; do .agents/skills/audio-rig/rig.sh play target/av-speech.wav; sleep 0.5; done) & player=$!; PULSE_SINK=beet-rig-speaker PULSE_SOURCE=beet-rig-mic.monitor BEET_WASM_HOST=browser {{ _wasm-test }} -p beet_av --lib --features media_devices,jpeg,resample {{ args }} -- web_speech --include-ignored --chrome-args=--enable-speech-dispatcher; status=$?; kill $player 2> /dev/null; exit $status'

# Speech and the perceive-act demo heard and seen on the audio rig: Kokoro on
# port 9000, a small paid OpenAI call, and the rig's virtual camera.
test-cli-rig *args:
	cargo test -p beet-cli --test rig --features thread,sockets,extra,av {{ args }} -- --include-ignored

# A timeline's sound on the audio rig: tones in turn played live through the
# live mixer, and lines Kokoro speaks apart (port 9000) derived and played as
# one passage, each recording and transcript kept in `.agents/tmp/rig/`.
test-vector-rig *args:
	cargo test -p beet-cli --test vector_rig --features thread,av,vector {{ args }} -- --include-ignored

# Spoken threads on the audio rig against the live OpenAI Realtime API: turn
# based, semi duplex and full duplex calls in this process on the rig's devices,
# the last two again with the speaker fed back into the microphone, each
# recording, transcript and measurement kept in `.agents/tmp/rig/voice/`. Small
# paid calls.
test-voice-rig *args:
	cargo test -p beet-cli --test voice_rig --features voice_rig {{ args }} -- --include-ignored

# Video export against the `ffmpeg` installed here, each case refused naming
# it where none is: an mp4's streams, sound, words and frames, two exports the
# same bytes, a `<VideoDerivation/>` and `beet export-video`.
test-video *args:
	#!/usr/bin/env bash
	{{ _steps }}
	step cargo test -p beet_vector $(just _core-features beet_vector) --lib {{ args }} -- --include-ignored video
	step cargo test -p beet_router $(just _core-features beet_router) --lib {{ args }} -- --include-ignored video_derivation
	step cargo test -p beet-cli --all-features {{ args }} -- --include-ignored export_video
	end_steps

# A page in a window: the gpu's picture of a page against the painted one, then
# a window of winit's own event loop opened, clicked, typed into, scrolled,
# resized, reloaded and left at rest, then one on a plane of a scene in such a
# window. Needs a gpu adapter, `lavapipe` doing
# (`mesa-vulkan-drivers`), and `xvfb-run`, whose display it opens on.
test-window *args:
	#!/usr/bin/env bash
	{{ _steps }}
	step cargo test -p beet_ui --features plane,template,raster,testing --lib {{ args }} -- --include-ignored --include '*render/window*'
	step env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1600x1000x24' cargo test -p beet --features window,testing --lib {{ args }} -- --include-ignored
	step env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1600x1000x24' cargo test -p beet --features plane,spatial,testing --lib {{ args }} -- --include-ignored plane_test
	end_steps

# What the browser suites build a tab's runtime with beside the features its
# `<Runtime>` declares: every one of theirs, so they boot one build between them.
# Apart from it stay beet.org's, whose engine would take the place of the iframe
# the others' scripts run in, and the two derived from their documents, which hold
# those documents' needs and, for the counter, a size. To boot what a package
# ships, build that and run the suite without its build:
# `just build-wasm-ui build-wasm-sw _test-scene-editor-browser`.
_tab-features := "web_ui,web_thread,web_workspace_test,project,shell,atproto"

# The same for a service worker's, where beet.org's renders a player.
_worker-features := "web_sw,static_player"

# `beet-ui` and `beet-sw` as the browser suites boot them.
_suite-wasm-ui:
	just _extra-features={{ _tab-features }} build-wasm-ui
	just _extra-features={{ _worker-features }} build-wasm-sw

# The browser-driving smoketests: the beet_net webdriver suite against local
# fixtures, in Firefox too where it and geckodriver are installed, the same page
# suite from inside a tab, and the example pages booting the wasm binary in the tab (which
# build it first). Same PATH deps.
test-browser *args:
	#!/usr/bin/env bash
	{{ _steps }}
	step cargo test -p beet_net --features webdriver,testing --lib {{ args }} -- --include-ignored --include '*webdriver*'
	step just test-wasm-browser beet_net --features page {{ args }}
	step just test-sandbox-browser {{ args }}
	step just _test-animated-svg-browser {{ args }}
	step just _test-player-browser {{ args }}
	step just test-narrow-browser {{ args }}
	if step just _suite-wasm-ui; then
		step just _test-beetmania-browser {{ args }}
		step just _test-scene-editor-browser {{ args }}
		step just _test-dynamic-view-browser {{ args }}
		step just _test-live-reload-browser {{ args }}
		step just _test-island-browser {{ args }}
	fi
	step just test-counter-browser {{ args }}
	step just test-dom-browser {{ args }}
	step just test-shell-browser {{ args }}
	step just test-shell-remote
	step just test-thread-browser {{ args }}
	step just _extra-features={{ _tab-features }} build-wasm-records \
		&& step just _test-records-browser {{ args }}
	step just _extra-features={{ _tab-features }} build-wasm-workspace \
		&& step just _test-workspace-browser {{ args }}
	step just test-thin-browser {{ args }}
	step just test-sign-in-browser {{ args }}
	step just test-starters-browser {{ args }}
	step just build-wasm-site \
		&& step just _test-site-browser {{ args }}
	end_steps

# The sandbox a page's script runs in, each of its walls tried in a real browser:
# the frame a script is run in, then the document a site serves it from and the
# rule of which scripts run in the page itself.
test-sandbox-browser *args:
	just test-wasm-browser beet_action {{ args }}
	just test-wasm-browser beet_action --features quickjs {{ args }} -- --include '*quickjs_backend*'
	cargo test -p beet_router --lib --all-features {{ args }} -- --include-ignored --include '*script_sandbox*' --include '*page_policy*'

# Animated svgs seeked in headless Chromium, each instant agreeing with the
# sampler's frame: every ease and every kind of change.
_test-animated-svg-browser *args:
	cargo test -p beet_vector --features webdriver --lib {{ args }} -- --include-ignored --include '*animated_svg/chromium*'

# The static player served and played in headless Chromium, muted: play,
# pause and seek, the picture held to the sound, reduced motion and captions.
_test-player-browser *args:
	cargo test -p beet_vector --features webdriver,player,opus --lib {{ args }} -- --include-ignored --include '*player/chromium*'

# A listing narrowed by its reader in a real browser, its address kept.
test-narrow-browser *args:
	cargo test -p beet_router $(just _core-features beet_router) --lib {{ args }} -- --include-ignored --include '*narrows_and_keeps_the_address*'

# Server islands in a real browser: the island script's own suite against
# hand written fixtures, then a seeded entry whose tab boots a runtime under
# the origin's service worker, fixi owning every island request.
test-island-browser *args:
	just _suite-wasm-ui
	just _test-island-browser {{ args }}

_test-island-browser *args:
	cargo test -p beet_router --lib --all-features {{ args }} -- --include-ignored --include '*island_script*'
	cargo test --test island_browser --features "router style json fs http_server scene compile testing webdriver" {{ args }} -- --include-ignored

# The beetmania example in a real browser: build `beet-ui.wasm` (what its page
# boots), borrow and derive the example's assets (its pages link them, and a
# missing one fails the run), serve the example as the binary does, prove every
# route's served page is adopted untouched and the counter counts in the tab.
# Needs chromedriver + a chromium on PATH, and `./assets` hydrated.
test-beetmania-browser *args:
	just _suite-wasm-ui
	just _test-beetmania-browser {{ args }}

_test-beetmania-browser *args:
	just beetmania assets
	cargo test --test beetmania_browser --features "router style markdown syntax_highlighting fs http_server scene compile testing webdriver project" {{ args }} -- --include-ignored

# The acceptance suites' feature set: every surface, a terminal, pixels and a
# tab.
_surface-features := "router style json fs http_server tui pixel tui_server scene compile testing webdriver"

# The scene editor example's suite, its shared cases and the terminal's own,
# in an in-process terminal and on pixels.
test-scene-editor *args:
	cargo test --test scene_editor --features "{{ _surface-features }}" {{ args }}

# The scene editor example on every surface: build `beet-ui.wasm` and
# `beet-sw.wasm`, then every
# shared case in a terminal, on pixels and in a real tab driven through trusted input
# (opened by its url, the edit loop surviving a reload, an edit discarded, a
# created document followed in world), beside each surface's own: the
# terminal's live entities, and the tab's boot on intent, its invisible
# adoption, its links followed in world while every other link keeps the
# browser's behavior, and the page loads its service worker answers from the
# browser's own store (a returning editor's, a page only the tab holds, a new
# build's, an offline one).
# Needs chromedriver + a chromium on PATH.
test-scene-editor-browser *args:
	just _suite-wasm-ui
	just _test-scene-editor-browser {{ args }}

_test-scene-editor-browser *args:
	cargo test --test scene_editor --features "{{ _surface-features }}" {{ args }} -- --include-ignored

# Live reload in a real browser: a watched site edited on disk, its pages
# reloading themselves, and a runtime booted in the tab (`beet-ui.wasm`)
# following the edit in place.
test-live-reload-browser *args:
	just _suite-wasm-ui
	just _test-live-reload-browser {{ args }}

_test-live-reload-browser *args:
	cargo test --test live_reload_browser --features "router markdown json fs rand client_io scene compile testing webdriver" {{ args }} -- --include-ignored

# A thread posted to from real tabs: `examples/thread/group_chat.bsx`, its tabs
# running `beet-thread.wasm`.
test-thread-browser *args:
	just _extra-features={{ _tab-features }} build-wasm-thread
	just _test-thread-browser {{ args }}

_test-thread-browser *args:
	cargo test --test thread_browser --features "thread factory router json fs http_server tui_server ssh_tui client_io scene compile testing webdriver" {{ args }} -- --include-ignored

# beet.org's suite in an in-process terminal and on pixels: the counter counting through
# its scripts, and each kind of page rendering. One case at a time, since
# every case compiles the one `site/` directory, and a compile retires the
# blobs its own record no longer names.
test-site *args:
	cargo test --test site --features "{{ _surface-features }} markdown quickjs bindings_aws_dynamo sqlite vector_static_player vector_raster vector_chart" {{ args }} -- --test-threads=1

# beet.org on every surface: build the site's runtime, then every shared case
# in a terminal, on pixels and in a tab booting it, beside the tab's own: the counter's
# scripts run with no wasm, and every page swept for its loader, only the ones
# booting a full runtime shipping one that runs. Borrows and derives the site's assets first (its
# pages link them, and a missing one fails the run). Needs chromedriver + a
# chromium on PATH, and `site/assets` hydrated (`just site-shared pull`).
test-site-browser *args:
	just build-wasm-site
	just _test-site-browser {{ args }}

_test-site-browser *args:
	just beet-site site/assets
	cargo test --test site --features "{{ _surface-features }} markdown quickjs bindings_aws_dynamo sqlite vector_static_player vector_raster vector_chart" {{ args }} -- --include-ignored --test-threads=1

# The todo list's cases in an in-process terminal and on pixels.
test-dynamic-view *args:
	cargo test --test dynamic_view --features "{{ _surface-features }}" {{ args }}

# The todo list's cases on every surface: build `beet-ui.wasm`, then each in
# a terminal, on pixels and in a real tab, the tab's adopting the served page untouched.
test-dynamic-view-browser *args:
	just _suite-wasm-ui
	just _test-dynamic-view-browser {{ args }}

_test-dynamic-view-browser *args:
	cargo test --test dynamic_view --features "{{ _surface-features }}" {{ args }} -- --include-ignored

# The records fixture's cases in an in-process terminal and on pixels: one counter document
# placed twice, each instance's count an inline record kept by its place.
test-records *args:
	cargo test --test records --features "{{ _surface-features }} quickjs" {{ args }}

# A runtime built from the documents it runs, booted in a real tab and held to
# its size budget. Needs the test-browser PATH deps.
test-counter-browser *args:
	just build-wasm-counter
	cargo test --test counter_browser --features router,style,json,fs,http_server,scene,testing,webdriver,compile {{ args }} -- --include-ignored

# What a page paints, adopts, follows and hears, under a browser's own layout and
# events. Needs the test-browser PATH deps.
test-dom-browser *args:
	just test-wasm-browser beet_ui $(just _core-features beet_ui "cloudflare|sqlite|rust") {{ args }}

# A shell of this machine worked from two browsers, and an account's: build the
# fixture's runtime, then each case.
test-shell-browser *args:
	just _extra-features={{ _tab-features }} build-wasm-shell
	just _test-shell-browser {{ args }}

_test-shell-browser *args:
	cargo test --test shell --features router,style,json,fs,http_server,scene,testing,webdriver,compile,shell,workspace,atproto,pds_host,sqlite {{ args }} -- --include-ignored --exclude="*a_remote_*"

# The account's case served on a private network's address, so nobody is the
# machine's own person: a network of its own, which nothing outside reaches.
# Its user is whoever runs it, since Chromium refuses to start as root. Needs
# `iproute2` and the fixture's runtime.
test-shell-remote:
	cargo test --test shell --no-run --features router,style,json,fs,http_server,scene,testing,webdriver,compile,shell,workspace,atproto,pds_host,sqlite
	unshare --net --map-current-user --keep-caps sh -c 'ip link set lo up \
		&& ip addr add 10.77.0.1/24 dev lo \
		&& cargo test --offline --test shell --features router,style,json,fs,http_server,scene,testing,webdriver,compile,shell,workspace,atproto,pds_host,sqlite -- --include-ignored --include "*a_remote_*"'

# The records fixture on every surface: build its `beet-ui.wasm`, then each case
# in a terminal, on pixels and in a tab keeping its records in the browser's storage.
test-records-browser *args:
	just _extra-features={{ _tab-features }} build-wasm-records
	just _test-records-browser {{ args }}

_test-records-browser *args:
	cargo test --test records --features "{{ _surface-features }} quickjs" {{ args }} -- --include-ignored

# The workspace package's cases in an in-process terminal and on pixels: test subjects and a
# page opened from their routes, arranged by keys alone, found again on a reload.
test-workspace *args:
	cargo test --test workspace --features "{{ _surface-features }} quickjs workspace" {{ args }}

# The same on every surface, building the fixture's runtime first.
test-workspace-browser *args:
	just _extra-features={{ _tab-features }} build-wasm-workspace
	just _test-workspace-browser {{ args }}

_test-workspace-browser *args:
	cargo test --test workspace --features "{{ _surface-features }} quickjs workspace" {{ args }} -- --include-ignored

# The thin runtime's fixture: build both its runtimes, then each case in a tab
# that asks for no wasm.
test-thin-browser *args:
	just _extra-features={{ _tab-features }} build-wasm-thin
	just _test-thin-browser {{ args }}

_test-thin-browser *args:
	cargo test --test thin --features "{{ _surface-features }} quickjs" {{ args }} -- --include-ignored

# A site's user signed in from its pages: build the fixture's runtime, then each
# case in Chromium and in Firefox (`firefox` and `geckodriver` on the PATH).
test-sign-in-browser *args:
	just build-runtimes tests/sign_in
	just _test-sign-in-browser {{ args }}

_test-sign-in-browser *args:
	cargo test --test sign_in --features "{{ _surface-features }} quickjs pds_host sqlite" {{ args }} -- --include-ignored

# The runtime of the page offering the starters and of each starter
# (`examples/starters/`), which a copy of one boots.
build-starters:
	#!/usr/bin/env bash
	set -euo pipefail
	for entry in examples/starters/main.bsx examples/starters/*/main.bsx; do
		just build-runtimes "$entry"
	done

# A person picks a starter from a page and has a list of their own running, lets
# somebody in and finds it there once its host starts again, in Chromium and
# Firefox against a PDS of beet's own. Needs chromedriver, geckodriver, chromium
# and firefox on PATH; builds the runtimes first.
test-starters-browser *args:
	just build-starters
	just _test-starters-browser {{ args }}

_test-starters-browser *args:
	cargo test --test starters --features "{{ _surface-features }} quickjs pds_host sqlite client_io" {{ args }} -- --include-ignored

# The `Script` backends are mutually exclusive at compile time, so the browser
# fallback needs its own invocation: `test-core`/`test-core-wasm` enumerate
# every feature, which always selects the embedded `quickjs` engine and compiles
# the fallback out. The deno test harness has no DOM, so this drives the
# iframe's protocol twin, a permissionless deno Worker; the iframe itself runs
# under `test-sandbox-browser`.
test-scripting-fallback *args:
	{{ _wasm-test }} -p beet_action --lib --features beet_action/scripting {{ args }} -- {{ test-threads }}


# The runtimes a package declares (`<Runtime name platform features/>` under its
# `<Package>`) are built into it, at `runtime/<name>/<platform>/`, at the features
# the declaration names, which `<ServeRuntimes/>` serves at the same url path and
# a compile lists as files of the package. Build outputs, so gitignored and never
# stored: every consumer (a test, a check, a served example) builds what it boots
# first, and a deploy shipping one builds it (`<WebRuntime/>`). A browser runtime
# builds under the `wasm-release` size profile; a second package taking the same
# build reuses the first's optimized module.

# Features a runtime is built with beside its own, none but where a browser
# suite sets them (`_tab-features`).
_extra-features := ""

# Build the runtimes the package at `entry` declares (an entry document, or the
# directory holding one), `--name=<runtime>` for one of them.
build-runtimes entry *args:
	cargo run -p beet-cli -- build-runtimes {{ entry }} {{ args }} {{ if _extra-features == "" { "" } else { "--extra-features=" + _extra-features } }}

# The floor (`beet-min`): the smallest binary that is still a beet runtime in the
# browser, the `web` base and the compiler. A page whose program uses only the
# core vocabulary boots this.
build-wasm-min: (build-runtimes "examples/wasm" "--name=beet-min")

# The editor middle (`beet-ui`): the browser binary plus the scripting seam, so a
# page edits its own scene and its `bx:<event>` scripts run through the iframe
# backend, with no JavaScript engine compiled in; see the `web_ui` comment in
# crates/beet-cli/Cargo.toml.
build-wasm-ui: (build-runtimes "examples/ui/scene_editor.bsx" "--name=beet-ui") (build-runtimes "examples/beetmania" "--name=beet-ui") (build-runtimes "examples/beetmania" "--name=beet-thin")

# A thread shown in a tab (`beet-thread`): the floor with a thread's records, view
# and composer, the thread itself held by the server; see the `web_thread` comment
# in crates/beet-cli/Cargo.toml.
build-wasm-thread: (build-runtimes "examples/thread/group_chat.bsx" "--name=beet-thread")

# The records acceptance fixture's runtime, `beet-ui` built into `tests/records`.
build-wasm-records: (build-runtimes "tests/records" "--name=beet-ui")

# The workspace fixture's runtime, holding the test subjects.
build-wasm-workspace: (build-runtimes "tests/workspace")

# The thin runtime fixture's two, the full one writing what the thin one shows.
build-wasm-thin: (build-runtimes "tests/thin")

# The counter fixture's runtime, its features derived from its documents and its
# size held to the budget it declares.
build-wasm-counter: (build-runtimes "tests/counter")

# The shell fixture's runtime.
build-wasm-shell: (build-runtimes "tests/shell")

# beet.org's runtimes: `beet-site`, the editor middle with the embedded
# JavaScript engine, so the site's scripts run in the one engine its build
# and its terminal run them in (see the `quickjs` comment in
# crates/beet-cli/Cargo.toml), and `beet-sw`, its service worker answering a
# returning user's pages, beside `beet-thin`, the script serving the pages that
# only set values. A deploy builds each with `<WebRuntime/>`.
build-wasm-site: (build-runtimes "site" "--name=beet-site") (build-runtimes "site" "--name=beet-sw") (build-runtimes "site" "--name=beet-thin")

# The service worker (`beet-sw`): the browser binary answering its origin's
# navigations from the fork its tabs write, linking and rendering and never
# compiling, so it carries no compiler. A package's `<ServiceWorker/>` boots it.
build-wasm-sw: (build-runtimes "examples/ui/scene_editor.bsx" "--name=beet-sw")

# The render middle (`beet-render`): the browser binary plus the windowed render
# stack (wgpu via WebGPU, the spatial + example scenes), so a render scene `.bsx`
# boots in a tab without the full binary's weight; see the `web_render` comment
# in crates/beet-cli/Cargo.toml.
build-wasm-render: (build-runtimes "examples/wasm" "--name=beet-render")

# The ceiling (`beet-full`): every feature a browser binary can boot with, ie the
# example surface, the render stack and ml backend, the perceive-act head, the
# thread runtime, the tui host, infra definitions and the embedded JavaScript
# engine; see the `web_full` comment in crates/beet-cli/Cargo.toml. Slower to
# build (the JS engine compiles its C sources) and several times the floor's
# size, so a page boots it only when its program needs more than it.
build-wasm-full: (build-runtimes "examples/wasm" "--name=beet-full") (build-runtimes "examples/perceive_act/main-v3.bsx" "--name=beet-full")

# Build and serve the browser-wasm example at http://127.0.0.1:8337. Open the page
# to run a headless beet entry (examples/wasm/hello.bsx) in the browser, read out
# of the served package store through the page's `<Wasm runtime package entry>` launch; its
# console output renders on the page via <RenderConsole>. The served examples are
# a store of the workspace's own beside the package, and --watch
# live-reloads on an edit to it. Its /render and /scripting pages boot the render and full
# binaries, so build those first (`just build-wasm-render build-wasm-full`) to
# serve them too.
serve-wasm *args: build-wasm-min
	cargo run -p beet-cli -- --entry=examples/wasm --watch {{ args }}

# Why is my target so big: a cargo profile (`debug`, `wasm32-unknown-unknown/debug`)
# by owner, file kind and crate with each crate's variant count, then each named
# crate's variants (default `beet_core`) by the fingerprint field splitting them,
# ie the features a hand-picked `--features` added.
target-report profile="debug" *crates="beet_core":
	#!/usr/bin/env bash
	set -euo pipefail
	dir="${CARGO_TARGET_DIR:-target}/{{ profile }}"
	members=$(cargo metadata --no-deps --format-version 1 | jq -r '[.packages[].name | gsub("-"; "_")] | join(",")')
	python3 .agents/skills/test-run/target_breakdown.py "$dir" "$members"
	for crate in {{ crates }}; do
		echo "$crate variants:"
		python3 .agents/skills/test-run/variant_reasons.py "$dir/build/$crate"
	done

clear-rust-analyzer:
	rm -rf $CARGO_TARGET_DIR/rust-analyzer

clear-ice:
	rm -f rustc-ice-*

clear-artifacts:
	just clear-ice
	rm -rf target

tree:
	cargo tree --depth=2 -e=no-dev

#💡 Misc

patch:
	cargo set-version --bump patch

# Every crate to crates.io, the forks they depend on first, as the
# `publish-crates` skill says. It cannot be taken back, so `--dry-run` before.
publish *args:
	.agents/skills/publish-crates/crates.py publish {{ args }}

# Cargo search but returns one line
search *args:
	cargo search {{ args }} | head -n 1
