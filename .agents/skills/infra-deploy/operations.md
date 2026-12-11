# Deploy operations and recovery

[`site/main.bsx`](../../../site/main.bsx) is the source of truth for the stage resources, names, and deploy order. The [infra README](../../../crates/beet_infra/README.md) covers stack and credential invariants. Use this guide when reviewing a render or plan, confirming teardown, or investigating a failed deploy.

## Compare rendered configs

Find `pushing from <commit>[-dirty]` in the last successful deploy log for the stage. Before prod, run `git diff <deployed-commit> -- crates/beet_infra crates/beet_extra/src/infra site/main.bsx` and include any uncommitted deploy inputs. A non-empty diff or any other change to the render requires a before/after comparison. The stage's deployed source is the baseline, even when deploying from another worktree. A `-dirty` marker means the commit alone does not reproduce that baseline; account for the deployed edits or report that the baseline could not be reproduced.

```sh
.agents/skills/infra-deploy/render_all.sh before
.agents/skills/infra-deploy/render_all.sh after .agents/tmp/render/before
```

Run `before` in the baseline checkout and pass its dump directory to `after` in the candidate checkout. Use a clean worktree or export of the deployed source when necessary. The helper normalizes checkout paths and needs the deploy credentials even for rendering, since remote backend resolution calls STS. Keep dumps private and disposable. Scan both sets for host-key material as described in [SSH verification](ssh-verification.md#handle-the-host-key-without-exposing-it), particularly when rendering older source. Do not paste raw output into a transcript.

`HASH-ONLY` means only a runtime's `source_code_hash` moved. For `DIFFERS`, review every changed resource and `user_data` line; `tf_diff.py` prints those differences. Nonzero status can also mean `RENDER FAILED` or `UNCOMPARED`; neither is a verified diff. Do not rename or replace existing resources unintentionally.

## Review the prod plan

Compare against the declared DNS and resource set. Existing buckets should refresh or change in place, not be replaced. Do not replace DNS records unless the migration calls for it. Dev publishes only `dev.beet.org` and `app.dev.beet.org`; prod publishes `beet.org`, `www.beet.org`, and `app.beet.org`. HTTP is proxied by Cloudflare, and the `app.*` records are DNS-only. Shared and social should show no changes on an unchanged deploy.

A code-only release updates the bootstrap pointer rather than replacing the Lightsail box. A plan without a resolved release can show `lambda/rollup/unreleased.zip` or missing package env values; the deploy must prepare the Lambda zip for the release it just published. A rolled SSH host key changes the write-only parameter version in place. A deliberate machine `user_data` change replaces the box and rolls its runtime access key. In that case, confirm the plan also reapplies the instance firewall and static IP attachment, and allow for cloud-init and a brief outage.

## Run a long apply

A full deploy can take 10–15 minutes. Run the chosen apply detached if the tool deadline could kill it, then monitor the log until it records the real exit code. For example, from the workspace root during the prod step:

```sh
mkdir -p .agents/tmp
setsid nohup sh -c 'just beet-deploy --stage=prod > .agents/tmp/deploy-prod.log 2>&1; printf "EXIT=%s\n" "$?" >> .agents/tmp/deploy-prod.log' </dev/null >/dev/null 2>&1 &
```

Use a unique log per run. Do not pipe the deploy into a filter and then treat the filter's status as the deploy's status. Never run a second apply, teardown, or site-entry command against the same checkout while the first is still running. On failure, inspect the reported cause before retrying. If an interruption left a lock, use [the recovery steps below](#recover-an-interrupted-apply).

## Inspect stage state

`site` and `shared` can use the same `target/infra/beet-site` work directory. After a package verb, re-render the stage with `just beet-validate --stage=<stage>` before inspecting state. Confirm the backend key in `main.tf.json` is `beet-site--<stage>--tofu-tfstate` before using Tofu directly. Open encrypted state through `secrets/exec` rather than printing the passphrase:

```sh
just beet-site secrets/exec -- sh -c 'TF_VAR_tf_state_passphrase=$TF_STATE_PASSPHRASE tofu -chdir=target/infra/beet-site state list'
```

On dev, check for dev resource addresses and exactly the two dev DNS records. If pulling private state for diagnosis, redirect inside the child shell and never paste the state into the transcript. For a passphrase roll, follow the `TF_STATE_PASSPHRASE` record's roll note and use the stack's `roll-state` verb.

## Verify dev teardown

`just beet-destroy --stage=dev` only removes the stage stack. Its exit status and state cleanup log do not prove that the resources are gone. Use the authoritative cloud inventory to confirm all of the following:

| Service | Must be absent |
| --- | --- |
| Lightsail | Dev instance and static IP (`get-instances`, `get-static-ips`) |
| S3 | `beet-site--dev--package`, `beet-site--dev--archive`, `beet-site--dev--main-lightsail-machine` |
| DynamoDB | `beet-site--dev--events` |
| Scheduler and Lambda | `beet-site--dev--rollup-daily` and `beet-site--dev--rollup-function` (one dash before `function`) |
| CloudWatch Logs | `/beet-site/main-lightsail/dev` and `/aws/lambda/beet-site--dev--rollup-function` |
| SSM | All parameters under `/beet-site/dev/`, including `ssh-host-key` |
| IAM | `beet-site--dev--main-lightsail-runtime-user`, `beet-site--dev--rollup-lambda-role`, `beet-site--dev--rollup-daily-invoke-role` |
| Cloudflare | `dev.beet.org` and `app.dev.beet.org` DNS records |

Use `beet aws --account=beet -- <service> <verb>` with a working Identity Center session, or run AWS inventory under the site deploy pair with `just beet-site secrets/exec --only=AWS_ACCESS_KEY_ID,AWS_SECRET_ACCESS_KEY -- aws --region us-west-2 ...`. The deploy pair cannot list all buckets, users, or roles. Probe S3 with `s3api head-bucket --bucket <name>` (`404` absent; `403` is not proof) and IAM with `get-user` or `get-role` (`NoSuchEntity` absent). For SSM, list `describe-parameters --parameter-filters Key=Name,Option=BeginsWith,Values=/beet-site/dev/ --query 'Parameters[].Name'` without reading values. For Cloudflare, check `success` on a zone DNS records query before trusting an empty match; cached DNS is not inventory. Leave prod, shared asset buckets, the account state bucket, and the reusable dev runtime boundary alone.

If teardown is blocked by credentials, relay the refusal verbatim. If resources remain after a successful exit, record which ones and resolve cleanup before prod. A surviving Lightsail log group may have been recreated by the old box during destroy; first confirm the box is gone.

## Diagnose a bad origin

One Lightsail box per stage runs the runtime, with Caddy terminating TLS and Cloudflare in Full-strict mode. `release.env` in the machine bucket pins the package release and its runtime. The release step verifies the running CID, a successful loopback request, and stable `NRestarts`; it cannot see Caddy, DNS, or the edge certificate state. A single failed loopback probe followed by a pass is not a failure; repeated 5xx responses or climbing restart counts are.

- For Cloudflare `521` or `522`, inspect the origin listener and the Lightsail firewall. A rebuilt box needs the port rules reapplied, including 443 and management SSH on 2222. For `525` or `526`, inspect Caddy's TLS logs and hostname certificates. Certificates back up to the machine bucket's `caddy/` prefix and restore on rebuild. Check for a Let's Encrypt validation outage before restarting Caddy repeatedly; retries consume the hostname's validation budget.
- Use `just beet-ssh --stage=<stage>`, then check `systemctl is-active caddy beet-site`, `ss -lntp`, `journalctl -u beet-site`, `journalctl -u caddy`, and `/var/log/cloud-init-output.log`. A first boot can take several minutes after Lightsail says `running`. If the runtime is serving on loopback but Caddy is missing, inspect the Caddy install in cloud-init before touching the runtime.
- For an IAM boot audit, expect `rpm -q amazon-ssm-agent` to report it is not installed. First-boot denials before cloud-init removes it are possible; look for `AccessDenied` after the agent's stop time and separately in `/opt/aws/amazon-cloudwatch-agent/logs/amazon-cloudwatch-agent.log`.
- If a release is bad, `just site-stage rollback --stage=<stage>` moves the package pointer and rolls the box onto the previous release. It is not automatic. Re-run public verification after rollback.

## Recover an interrupted apply

An interrupted apply can leave both a stale lock and resources created before state persisted. First confirm no apply is active locally or elsewhere. Check the backend and stage, then `tofu -chdir=target/infra/<stack-name> force-unlock -force <LOCK_ID>` using the ID from the error; do not delete the lock directly. Compare state with live inventory, import confirmed orphans into their declared addresses, and re-plan before retrying. Prefer import over deleting a live resource. Common import IDs are the resource name, `<role>:<policy>` for an inline IAM role policy, `<role>/<policy-arn>` for an attachment, and `<group>/<name>` for a schedule.

## Change a DNS record type

Only use this procedure for a deliberate migration that changes a hostname's record type. Cloudflare rejects an `A` record while a conflicting `CNAME` exists (error `81054`), and Tofu can race their deletion and creation. With the operator's outage approval, [prebuild the runtime](#prebuild-the-native-runtime), delete only the confirmed conflicting records through the Cloudflare API, then immediately apply the stage stack with `just site-stage deploy --stage=prod`. Deletion starts the outage. If your resolver caches `NXDOMAIN`, verify from a public resolver or use `curl --resolve` before calling it a deploy failure. Run browser verification once normal resolution returns.

## Prebuild the native runtime

Use the `beet-site-server` target and feature list in [`site/main.bsx`](../../../site/main.bsx). The prebuild only saves time if it matches what `NativeRuntime` builds. The current command is:

```sh
cargo-zigbuild build --package beet-cli --bin beet --release --target x86_64-unknown-linux-gnu --no-default-features --features aws,ssh,geoip,atproto,lambda,sqlite
```
