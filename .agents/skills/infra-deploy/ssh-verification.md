# Verify the SSH terminal

The public terminal listens on port 22 in the cloud. Connect to `app.dev.beet.org` or `app.beet.org`, not the proxied HTTP hostname. For local, use `127.0.0.1` and the SSH port shown by `serve` (normally 8339). The box's management SSH is port 2222, reached through `just beet-ssh --stage=<stage>` and verified by the stack's SSH authority. It is not the terminal under test.

## Check the fingerprint and terminal

Compare the presented ED25519 fingerprint to the site record before running the disposable PTY probes. The fingerprint helper reads the key privately and only prints its fingerprint:

```sh
just beet-site secrets/exec --only=BEET_SSH_HOST_KEY -- sh .agents/skills/infra-deploy/host_key_fingerprint.sh
ssh-keyscan -t ed25519 -p <port> <host> 2>/dev/null | ssh-keygen -lf -
.agents/skills/infra-deploy/ssh.sh <host> <port>
```

Run the third command only if the first two match. The driver does not update or use your known hosts. Its tests cover navigation and history, isolation of two live sessions, an unlisted counter opened by URL, redirects and not-found pages, the no-PTY hint and exit status, and Kitty image transfer and cropping. If outbound port 22 is blocked, record the cloud firewall and instance status, but mark SSH verification incomplete.

## Diagnose a failed check

- [`ssh.sh`](ssh.sh) is the full check; [`ssh_pty.py`](ssh_pty.py) is the Python stdlib driver for replaying one session. Use `t:<label>` for clicks that depend on content. The hamburger at `m:3,1` is the exception. Use `PTY_RULER=1` to inspect the reconstructed frame and `PTY_PATH` to open a URL directly. The driver allows extra settling time on remote hosts, and on a local box whose tables are a local Worker's with `SSH_TIMING=remote`, since such a box waits on that Worker as a deployed one does.
- For image failures, check the raw stream, not the VT frame. `PTY_TERM=xterm-kitty` enables graphics; the test scrolls the image into view at the default 80×24 and waits for a transmit and a cropped placement. A stream ending mid-chunk may need more time, not a larger viewport.
- A no-PTY session should exit `1` with the `add -t` hint on stderr and nothing on stdout. Exit `255` with no hint indicates the SSH session did not close cleanly. Scanner handshake refusals at INFO are normal; investigate SSH errors at ERROR.
- For a reset or hang on concurrent sessions, check `systemctl show beet-site -p NRestarts` over management SSH. If the process crashed, collect the coredump before restarting it. The optional local stress test is `cargo test -p beet_router --features ssh_stress --lib -- --ignored ssh_stress`; it exercises connection churn, not the large image transfer path.

## Handle the host key without exposing it

All targets serve the `BEET_SSH_HOST_KEY` fingerprint. Local reads the site record. Cloud reads `/beet-site/<stage>/ssh-host-key`, a write-only parameter populated by the full apply, at every runtime start. A missing or malformed declared key should fail the server, not fall back to a random fingerprint. A restart should not change the fingerprint unless the record was deliberately rolled. Do not read the parameter to compare values.

After rendering, run the scan below. The expected result is `0 holding key material`. Re-render the stage stack first if a package verb left the shared stack's config in the work directory. The scan reports filenames only; don't print raw renders or state. Treat a hit as an exposed secret and remove the unsafe dump after investigating.

```sh
just beet-site secrets/exec --only=BEET_SSH_HOST_KEY -- python3 .agents/skills/infra-deploy/host_key_scan.py target/infra .agents/tmp/render
```

For an authorized rotation, follow the record's `roll` note in `just beet-site secrets/ls`. Preserve role, note, and roll metadata when resealing the record. Deploy each live stage with a full apply, then compare fingerprints again. The plan should update `value_wo_version` in place; rotation alone does not replace the box. Clients pinning the old fingerprint must verify the new fingerprint before updating their known hosts.
