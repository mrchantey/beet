---
name: infra-deploy
description: Deploy, verify, or tear down the beet website. Prove the same release locally and on dev before publishing to prod, and always verify that dev was removed. Load the linked checklists for live verification, teardown, or recovery.
---

# Deploy the beet website

Run Local, Dev, and Prod in that order, one sub-agent per step. Give each agent its target and the same [verification checklist](verification.md). Local must pass before Dev starts. Dev must pass **and be torn down** before Prod starts. Never leave dev running, even after a failure or an abandoned deploy. A stage may be used on its own for targeted verification or teardown, but do not skip gates on a release.

[`site/main.bsx`](../../../site/main.bsx) declares the site and its stacks. Use the existing `just` recipes from the workspace root so the site and social declarations are both loaded. See [Deploy, and deploy elevated](../../../crates/beet_infra/README.md#deploy-and-deploy-elevated) for credential rules.

## Before deploying

1. Hydrate both asset trees with `just beet-shared pull` and `just site-shared pull`. The release publishes what the checkout holds; stale source assets ship silently. The deploy builds its own runtimes, so a pull is not a substitute for a build.
2. Check for changes against the source of the last deployed release, not just against this branch. If the infra code or deploy render changed, [compare the rendered configs](operations.md#compare-rendered-configs) before applying. Recheck the baseline against prod before the prod step.
3. Run the chosen deploy command with `--dry-run` before applying. If it requires `--elevated`, relay the refusal verbatim and let the operator run the command it prints. Do not handle MFA or dashboard login for them. Destroy uses the same credential gate, so confirm the operator can help if dev teardown is refused. The site uses `site/secrets.toml`, not a `.env` file.
4. Read the [rollup check](verification.md#f-nightly-rollup) before a cloud deploy. The current Dynamo-backed rollup is unsupported. Ask the operator to accept that limitation before proceeding; do not report it as a successful rollup.

## 1. Local

Run `just beet-assets` after pulling shared assets to refresh borrowed and derived files, then `just build-wasm-site` so the browser test exercises this checkout. Start `cargo run -p beet-cli -- --entry=site serve --server=http,ssh` in the background and record its PID and bound ports (normally HTTP 8337, SSH 8339). Optionally [prebuild the native runtime](operations.md#prebuild-the-native-runtime) while verifying.

Run checks a–e against `http://localhost:<http_port>` and `127.0.0.1:<ssh_port>`. Also confirm that `serv --server=http` and `serve --sever=http` on the same entry exit `64` naming the typo. Stop the server by PID, not by matching its argv with `pkill -f`, which can match the calling shell.

## 2. Dev

Use the **stage stack alone**. The package deploy also applies shared and social resources that the stage destroy does not remove.

```sh
just beet-validate --stage=dev
just site-stage deploy --stage=dev --dry-run
just beet-plan --stage=dev
just site-stage deploy --stage=dev
```

Review the plan. On a fully torn-down dev, a missing `ssh-user-ca-public` is expected since the deploy provisions the stack's SSH authority. In that case, inspect the [stage state](operations.md#inspect-stage-state) after applying and confirm it names only dev resources. Any other plan error blocks the apply. The first dev deploy in an account needs the operator to run it elevated to create its runtime boundary.

Allow a fresh box time for cloud-init, then run the same checks against `https://dev.beet.org` and `app.dev.beet.org:22`, including the cloud-only rollup check or its accepted limitation. Use the [detached apply pattern](operations.md#run-a-long-apply) so a tool timeout does not interrupt the apply.

**Always run `just beet-destroy --stage=dev`, then [verify teardown](operations.md#verify-dev-teardown).** Do this after success, failure, or abandonment. If destroy refuses or inventory still shows resources, treat cleanup as incomplete and block prod.

## 3. Prod

```sh
just beet-validate --stage=prod
just beet-deploy --stage=prod --dry-run
just beet-site all/plan --stage=prod
just beet-deploy --stage=prod
```

Review the [prod plan](operations.md#review-the-prod-plan) before applying. This deploy applies the stage, shared, and social stacks through one credential gate. Use the [detached apply pattern](operations.md#run-a-long-apply) and check the real exit status.

Run the same checks against `https://beet.org` and `app.beet.org:22`. Also verify `https://www.beet.org/blog?x=1` returns `301` to `https://beet.org/blog?x=1`. A deploy exit of zero proves the runtime's loopback check, not public HTTP or SSH. Leave prod up; never run `just beet-destroy --stage=prod` unless the operator explicitly requests production teardown.

## On-demand references

- [Verification checklist](verification.md), HTTP, browser, screenshots, SSH, analytics, and rollup.
- [SSH verification](ssh-verification.md), host-key checks, driver diagnostics, and rotation.
- [Operations](operations.md), render diffs, plan review, dev teardown inventory, and recovery.
