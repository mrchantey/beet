---
name: infra-deploy
description: Deploy, verify, or tear down the beet website. Prove the same release locally and on dev before publishing to prod, and always verify that dev was removed. Load the linked checklists for live verification, teardown, or recovery.
---

# Deploy the beet website

Run Local, Dev, and Prod in that order, one sub-agent per step. Give each agent its target and the same [verification checklist](verification.md). Local must pass before Dev starts. Dev must pass **and be torn down** before Prod starts. Never leave dev running, even after a failure or an abandoned deploy. A stage may be used on its own for targeted verification or teardown, but do not skip gates on a release.

[`site/main.bsx`](../../../site/main.bsx) declares the site and its stacks. Use the existing `just` recipes from the workspace root so the site and social declarations are both loaded. See [Deploy, and deploy elevated](../../../crates/beet_infra/README.md#deploy-and-deploy-elevated) for credential rules.

## Topology

Each stage is two computes over one package store and one database:

- **The Worker** (`beet-site--<stage>--site`) serves the web at the stage's names (`beet.org` and `www.beet.org` on prod, `dev.beet.org` on dev), each a custom domain. The edge answers `www` with a `301` to the apex before the Worker runs. The Worker reads the release from the R2 package bucket through its `PACKAGE` binding, pinned by its `vars`, and caches pages in Workers Cache, keyed per version. It holds the tables, one Durable Object per partition in the `TABLES` namespace, and it runs the nightly rollup from a cron trigger at 03:00 UTC, writing cold days to the R2 `cold-archive` bucket.
- **The box** (one Lightsail instance) serves the ssh terminal at the DNS-only `app.beet.org` / `app.dev.beet.org` on port 22, with its management sshd on 2222. It boots the same release from the package bucket through its parked R2 read pair, and reads and writes the tables through the Worker's signed `<ServeTables/>` mount. Caddy still answers the apex it no longer publishes (`<CaddyHost/>`), so a rollback that moves the apex's record back finds it serving.

`<RuntimeKey/>` signs the box's requests to the mount and an operator's to the Worker's `<PurgeCache/>`. An unsigned request to either answers `401`. The previous backend (the `events` Dynamo table, the S3 `package` and `archive` buckets) stays declared beside the new one, read only as a migration source and reached by the box's `Reaches` until its data has moved and been verified.

## Before deploying

1. Hydrate both asset trees with `just beet-shared pull` and `just site-shared pull`. The release publishes what the checkout holds, and stale source assets ship silently. The deploy builds its own runtimes, so a pull is not a substitute for a build.
2. Check for changes against the source of the last deployed release, not just against this branch. If the infra code or deploy render changed, [compare the rendered configs](operations.md#compare-rendered-configs) before applying. Recheck the baseline against prod before the prod step.
3. **Know whether the stage has been cut over to the Worker.** A stage whose apex is still a proxied `A` record at the box's static IP has not been. Its next deploy or `beet-sync` from a checkout holding the Worker declarations is the cutover itself: it replaces the box, moves the web names to the Worker and switches every writer to the objects. Run it only as the `workers-deploy` plan's migration (its `migration.md`), never as a routine release, and never on a Tuesday morning in Wollongong, when the week's post is published and synced.
4. Run the chosen deploy command with `--dry-run` before applying. If it requires `--elevated`, relay the refusal verbatim and let the operator run the command it prints. Do not handle MFA or dashboard login for them. Destroy uses the same credential gate, so confirm the operator can help if dev teardown is refused. The site uses `site/secrets.toml`, not a `.env` file.

## 1. Local

Run `just beet-assets` after pulling shared assets to refresh borrowed and derived files, then `just build-wasm-site` so the browser test exercises this checkout.

**Natively.** Start `cargo run -p beet-cli -- --entry=site serve --server=http,ssh` in the background and record its PID and bound ports (normally HTTP 8337, SSH 8339). Its tables are a `PartitionHost` over SQLite files under `target/stores/TABLES`, and its archive is the cold archive's local stand-in. Optionally [prebuild the native runtime](operations.md#prebuild-the-native-runtime) while verifying. Run checks a to e and h against `http://localhost:<http_port>` and `127.0.0.1:<ssh_port>`. Also confirm that `serv --server=http` and `serve --sever=http` on the same entry exit `64` naming the typo. Stop the server by PID, not by matching its argv with `pkill -f`, which can match the calling shell.

**Through a Worker.** Serve the same package from the site's Worker under `wrangler dev` on 8787 with the stage stack's `local` verb at the local stage (`just site-stage local --stage=local`), with a local bucket and local objects, and a native runtime reaching it through the signed mount in the box's role, every command at `--stage=local`. The Worker's runtime key is the launch's `BEET_RUNTIME_KEY`, so export one in the shell that starts both (`export BEET_RUNTIME_KEY=$(tr -dc 'a-km-zA-HJ-NP-Z2-9' < /dev/urandom | head -c 32)`). Run checks a to h against `http://127.0.0.1:8787`. Only one checkout on the machine, a runner's clone included, runs `wrangler dev` at a time, since it binds 8787.

## 2. Dev

Use the **stage stack alone**. The package deploy also applies shared and social resources that the stage destroy does not remove.

```sh
just beet-validate --stage=dev
just site-stage deploy --stage=dev --dry-run
just beet-plan --stage=dev
just site-stage deploy --stage=dev
```

Review the plan. Dev touches only dev's names, `dev.beet.org` and `app.dev.beet.org`. On a fully torn-down dev, a missing `ssh-user-ca-public` is expected since the deploy provisions the stack's SSH authority. In that case, inspect the [stage state](operations.md#inspect-stage-state) after applying and confirm it names only dev resources. Any other plan error blocks the apply. The first dev deploy in an account needs the operator to run it elevated to create its runtime boundary, and the first after a change to what the deploy token needs (new Worker or R2 groups, a new bucket's parked pair) needs it again.

Allow a fresh box time for cloud-init, then run checks a to h against `https://dev.beet.org` and `app.dev.beet.org:22`. Use the [detached apply pattern](operations.md#run-a-long-apply) so a tool timeout does not interrupt the apply.

**Always run `just beet-destroy --stage=dev`, then [verify teardown](operations.md#verify-dev-teardown).** Do this after success, failure, or abandonment. Removing dev's R2 buckets is elevated, so expect the plain run to refuse naming `--elevated`, and relay it to the operator as it reads. If destroy refuses or inventory still shows resources, treat cleanup as incomplete and block prod.

## 3. Prod

```sh
just beet-validate --stage=prod
just beet-deploy --stage=prod --dry-run
just beet-site all/plan --stage=prod
just beet-deploy --stage=prod
```

Review the [prod plan](operations.md#review-the-prod-plan) before applying. This deploy applies the stage, shared, and social stacks through one credential gate. Use the [detached apply pattern](operations.md#run-a-long-apply) and check the real exit status.

Run checks a to h against `https://beet.org`, `www.beet.org` and `app.beet.org:22`, prod's read-only forms where the checklist names them. A deploy exit of zero proves the box's loopback check, not public HTTP or SSH. Leave prod up. Never run `just beet-destroy --stage=prod` unless the operator explicitly requests production teardown.

## On-demand references

- [Verification checklist](verification.md), checks a to h: HTTP, browser, screenshots, SSH, analytics, the rollup, the object path and the PDS boundary.
- [SSH verification](ssh-verification.md), host-key checks, driver diagnostics, and rotation.
- [Operations](operations.md), render diffs, plan review, dev teardown inventory, rollback, and recovery.
