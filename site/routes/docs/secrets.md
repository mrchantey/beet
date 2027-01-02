+++
title = "Secrets"
description = "From nothing to a checked secrets document: one age identity per person, a sealed document beside your entry, and the verbs that keep it honest."

[RouteMeta]
visibility = "unlisted"
+++

# Secrets

In this tutorial we will make an age identity, seal a secret into a document beside a beet entry, prove the launch loads it with no `.env` anywhere, let a second person and an agent read it, and open it with nothing but the `age` command line. By the end you will have a `secrets.toml` that `beet secrets/check` passes, that is safe to commit, and that you can read on any laptop without beet.

Two things before we start. Beet's secrets have no third-party service in them: the trust root is a per-person [age](https://age-encryption.org) identity, and every ciphertext beet writes is a plain age file. And the identity is per *person*, not per project or machine: the one you make here opens every document you are ever listed in, so you make it once and restore it everywhere else.

## What you need

The `beet` binary, which 64-bit Linux can [download](/docs/crates/beet-cli) and any other machine compiles, and the `age` command line for the last section:

```sh
cargo install --locked beet-cli
```

Install `age` from your package manager (`pacman -S age`, `brew install age`, `apt install age`).

## Write the entry

Make a directory and move into it:

```sh
mkdir secrets-lesson
cd secrets-lesson
```

Create `main.bsx` with this in it:

```jsx
<CallOnReady {CliServer}>
<Router {HelpHandler}>
	<Secrets/>
	<Route path="vault"><VaultRoutes/></Route>
	<Route path="secrets"><SecretsRoutes/></Route>
</Router>
</CallOnReady>
```

`<Secrets/>` declares the document, `secrets.toml` beside the entry. `<VaultRoutes/>` mounts the identity verbs and `<SecretsRoutes/>` the document verbs; `beet --help` lists them all.

## Make your identity

If you have already made one on another machine, restore it instead of making a second (the backup section says how); otherwise:

```sh
beet vault/keygen
```

```text
recipient: age1e6ngn99kzl9g77y3q2j72xv8m6a389zy6taphqyzvxh7z6k4laesyvr5zn
identity file: /home/you/.config/beet/age/keys.txt (1 identities)

Next:
1. back it up: `beet vault/backup --qr` onto a stick, and remember the passphrase
2. add the recipient wherever it should read: a secrets document's groups, or `--recipients` on `vault/encrypt` and `vault/rekey`
3. `beet secrets/check`
```

Notice that the *recipient* was printed and the identity was not. The recipient (`age1..`) is the public half, safe in any file; the identity (`AGE-SECRET-KEY-1..`) is the private half and stays in the identity file, which was created readable by you alone. Nothing you do from here on passes it in: every beet process finds it at that path.

Now run the check:

```sh
beet secrets/check
```

```text
✓ identity: 1 identities, recipients age1e6ngn9..
✗ document `secrets` (secrets.toml): not written yet (`secrets/set` writes a document, `<SecretsExport>` an export)
```

The identity resolves and the document does not exist yet. We will fix the second line in a moment; first, the backup.

## Back it up

An identity that exists on one disk is one disk failure from unreadable documents. Back it up now, before anything depends on it:

```sh
beet vault/backup --qr
```

```text
passphrase:
passphrase (again):
wrote `beet-identity-2026-09-21.age` (1 identities). Keep it on a stick in a drawer and remember the passphrase: nothing else can open it.
```

Followed by the same file as a QR code. Type a passphrase you will remember; it is never echoed and never on the command line. Copy the file onto a USB stick, print the QR code if you like paper, and delete the local copy. You have done the one step no verb can do for you: the stick goes in a drawer and the passphrase in your head.

On every machine after this one, you *restore* rather than generate. With beet installed that is `beet vault/restore-identity --file=<the backup>`, which asks for the passphrase and appends the identity to the machine's file, owner-only; before beet is installed it is `age -d -o ~/.config/beet/age/keys.txt <the backup>` into a directory you made first, then `chmod 600` on the file, since `age -d` writes it readable by everyone and beet refuses an identity file that is. A second `keygen` would make a second identity that can read nothing.

## Seal a secret

```sh
beet secrets/set DEMO_API_KEY --role=env_var --note="a demo key, made up for the tutorial" --roll="manual:https://example.com/keys > New key"
```

```text
value:
INFO creating group `default` with this identity file's 1 recipient(s); edit its list in the document to add readers
set `DEMO_API_KEY` in group `default` of `secrets` (secrets.toml) (1 recipient(s))
```

Type any value at the prompt (it is not echoed) and press enter. Notice what went on the command line and what did not: the value is the only secret, and it was typed. The `note` and `roll` are plaintext, which is the point of them: a year from now `ls` should say what this key is for and where a new one comes from, without anyone opening anything.

Now look at what you have:

```sh
beet secrets/ls
```

```text
`secrets` (secrets.toml): 1 group(s), 1 record(s)
group `default` (1 recipient(s)): opens
  DEMO_API_KEY  env_var  2026-09-21T04:29:39.992Z
      a demo key, made up for the tutorial
      manual:https://example.com/keys > New key
```

And at the file itself:

```sh
cat secrets.toml
```

```toml
[groups.default]
recipients = ["age1e6ngn99kzl9g77y3q2j72xv8m6a389zy6taphqyzvxh7z6k4laesyvr5zn"]

[groups.default.secrets.DEMO_API_KEY]
role = "env_var"
note = "a demo key, made up for the tutorial"
modified = "2026-09-21T04:29:39.992Z"
roll = "manual:https://example.com/keys > New key"

[sealed]
default = """
-----BEGIN AGE ENCRYPTED FILE-----
YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSBvYnh6Umw4eDJIN0x6QXFG
..
-----END AGE ENCRYPTED FILE-----
"""
```

Read it top to bottom. The `default` group lists who may read it, which is you. Under it the *index*: one table per record with everything about it except the value. At the bottom, one age file per group holding the values. Everyone who can see this file can see which secrets exist, who reads them and when each last changed; only a listed recipient can open the blob. That is why the file is committed.

Run the check again and watch the second line change:

```sh
beet secrets/check
```

```text
✓ identity: 1 identities, recipients age1e6ngn9..
✓ document `secrets` (secrets.toml): 1 group(s), 1 record(s)
✓   group `default`: opens (1 recipient(s))
```

## Mint one

Some secrets are never typed anywhere, because nobody needs to know them: a state encryption passphrase, a database password. Make one:

```sh
beet secrets/set DEMO_PASSPHRASE --generate --role=env_var --note="a generated passphrase, nobody has ever seen it"
```

```text
set `DEMO_PASSPHRASE` in group `default` of `secrets` (secrets.toml) (1 recipient(s))
```

Thirty-two unambiguous alphanumerics from the platform's entropy source, sealed and never printed. This is how beet's own `TF_STATE_PASSPHRASE` was born.

Some are minted by signing in, and kept outside the document altogether. An atproto account's credential is an OAuth session, never an app password, which reaches no space, and its refresh token is single use: a copy in a committed document would dirty every commit as it rotates, and each worktree's copy would be spent by another's refresh. So an `<AtprotoAccount/>` declaring `session_store="User"` keeps its session in this machine's per-user store, one file per secret under `~/.local/share/beet/secrets/`, sealed to your own identity:

```sh
beet atproto/login beetmania.beet.org
```

```text
signed in beetmania.beet.org, the session kept in user (/home/you/.local/share/beet/secrets)
```

Each machine signs in once. Each refresh writes the rotated session back under a lock on that store, so two processes, in any worktree, never redeem one token: the second reads the first's rotation. The document keeps what never rotates, ie the confidential client's key. An account without `session_store="User"` reads its session through the nearest store, ie a deployed stack's parameter or a test's memory store, and a session set by hand in the process environment lasts the process that refreshed it.

## Use it, with no `.env`

Both records carry `role = "env_var"`. Run a command in their environment:

```sh
beet secrets/exec -- sh -c 'echo "DEMO_API_KEY is ${#DEMO_API_KEY} characters long"'
```

```text
INFO document `secrets` (secrets.toml): opened 1 of 1 group(s), 2 record(s), 2 env var(s) set
DEMO_API_KEY is 12 characters long
```

The count is whatever you typed. Notice the first line, which every beet command in this directory logs: the launch read `<Secrets/>` and set both records into the process environment *before* the entry built. Any verb you write here, and any tool it runs (`tofu`, `aws`, `curl`), finds them set, and there is no `.env` for them to have come from. A variable already in your shell wins over the document, so you can override one for a single run by exporting it.

Beet's test runner does the same: it loads the nearest `secrets.toml` above the crate under test, so a test that needs a credential finds it with nothing configured.

When you do need a value in front of you:

```sh
beet secrets/get DEMO_API_KEY
```

This is the one deliberate print. It goes to stdout so you can pipe it; mind what is recording your terminal.

## Change a note

Open `secrets.toml` in an editor, change the `note` line under `DEMO_API_KEY` to anything else, save, and run:

```sh
beet secrets/check
```

```text
✗   group `default` does not match the index (a document is edited through `secrets/set`, never by hand): `DEMO_API_KEY`: the index entry differs from its sealed copy
```

Every record's metadata is sealed inside the blob beside its value, and the index is only a mirror of it, so a hand edit of the index is caught rather than obeyed: nothing can promote a secret into the environment by editing a plaintext line. Put the line back as it was. The way to change a note or a roll is to write the record again, with the value the launch just loaded:

```sh
beet secrets/set DEMO_API_KEY --from-env --note="a demo key, with a better note"
```

`--from-env` reads the value out of the process environment, where the launch put it, and re-seals it unchanged with the new text, keeping its `modified`, since the value did not change. A re-set states only what changes, so the record keeps its role, its roll and its group. Run `beet secrets/ls` and see the new note. The only lines you ever edit by hand are the `recipients` lists, which is the next step.

## Roll a value

A key gets revoked, leaked or simply expires. Mint a new one where the record's `roll` says (`beet secrets/ls` shows it), then set the record with nothing but its name:

```sh
beet secrets/set DEMO_API_KEY
```

Type the new value at the prompt. The note, roll, role and group stay as they were, and `modified` moves, since the value did. An `expires` belonged to the old value, so it goes: pass `--expires` again if the new one has a lifetime.

## Add a second reader

A second person makes their own identity on their own machine with `beet vault/keygen` and sends you the `age1..` line it printed. For this lesson we will stand in for them with a second identity file:

```sh
beet vault/keygen --out=/tmp/alice-keys.txt
```

```text
recipient: age1lk2scs0jagmlg4fus4edsuk5vvncz74u75xrlklzedj3gvczy3vsv24lxk
identity file: /tmp/alice-keys.txt (1 identities)
```

See the document as Alice sees it. `BEET_AGE_IDENTITY` names an identity file for one process, which is how an agent or a CI runner is handed one:

```sh
BEET_AGE_IDENTITY=/tmp/alice-keys.txt beet secrets/ls
```

```text
group `default` (1 recipient(s)): 🔒 not a member
  DEMO_API_KEY  env_var  2026-09-21T04:31:59.870Z
      a demo key, with a better note
      manual:https://example.com/keys > New key
```

She can see everything but the values. Now open `secrets.toml` and add her recipient to the list:

```toml
[groups.default]
recipients = ["age1e6ngn9..", "age1lk2scs0.."]
```

Run the check:

```sh
beet secrets/check
```

```text
✗   group `default`: opens, but its list changed since it was sealed: run `secrets/rekey` (2 recipient(s))
```

The list is the truth for the *next* seal; the blob is still sealed to the old one, and both you and `check` can tell. Re-seal:

```sh
beet secrets/rekey
```

```text
rekeyed `secrets` (secrets.toml): 1 group(s) re-sealed (default)
```

And prove Alice reads:

```sh
BEET_AGE_IDENTITY=/tmp/alice-keys.txt beet secrets/get DEMO_API_KEY
```

That is the whole ceremony for adding a human: their recipient into the list, one `rekey`, commit. Removing one is the same edit in reverse plus a roll of everything they could read, since git history keeps the old ciphertext; the stack section below has the verb for it.

## Give an agent its own group

Humans are listed in every group. A non-human identity, an agent that deploys or reads one API, is listed only in the groups it is granted. Make its identity the same way, then seal a record into a new group:

```sh
beet vault/keygen --out=/tmp/agent-keys.txt
beet secrets/set DEMO_AGENT_TOKEN --group=agents --role=env_var --note="a token the agent may read"
```

```text
value:
INFO creating group `agents` with this identity file's 1 recipient(s); edit its list in the document to add readers
set `DEMO_AGENT_TOKEN` in group `agents` of `secrets` (secrets.toml) (1 recipient(s))
```

Add the agent's recipient to the `agents` list only, `rekey`, and look at the document through its eyes:

```sh
beet secrets/rekey
BEET_AGE_IDENTITY=/tmp/agent-keys.txt beet secrets/ls
```

```text
group `agents` (2 recipient(s)): opens
  DEMO_AGENT_TOKEN  env_var  2026-09-21T04:30:25.838Z
      a token the agent may read
group `default` (2 recipient(s)): 🔒 not a member
  DEMO_API_KEY  env_var  2026-09-21T04:31:59.870Z
  ..
```

One file, two readerships. A process launched with the agent's identity in `BEET_AGE_IDENTITY` gets exactly `DEMO_AGENT_TOKEN` in its environment and nothing from `default`.

## Open it without beet

Everything above is a plain age file, so the disaster-day tool is the `age` binary and your identity file. Copy the `default` blob out of `secrets.toml`, from `-----BEGIN AGE ENCRYPTED FILE-----` to `-----END AGE ENCRYPTED FILE-----`, into a file; this does it in one line:

```sh
sed -n '/^default = """/,/^"""/p' secrets.toml | sed '1d;$d' > /tmp/default.age
age -d -i ~/.config/beet/age/keys.txt /tmp/default.age
```

```toml
recipients = ["age1e6ngn9..", "age1lk2scs0.."]

[secrets.DEMO_API_KEY]
value = "the value you typed"
role = "env_var"
note = "a demo key, with a better note"
modified = "2026-09-21T04:31:59.870Z"
roll = "manual:https://example.com/keys > New key"

[secrets.DEMO_PASSPHRASE]
value = "iM3cNW72rnX2PPZDH5pxMjcBwN6vEye3"
..
```

The plaintext is the group as toml: every value beside the metadata you already saw, and the list it was sealed to. The same command opens your backup (`age -d beet-identity-2026-09-21.age`, with the passphrase) and any age file beet wrote by path. To make one of those, the `vault` verbs take a file rather than a record:

```sh
echo "a private key or a certificate" > cert.pem
beet vault/encrypt --vault=cert.pem.age --file=cert.pem
beet vault/decrypt --vault=cert.pem.age
age -d -i ~/.config/beet/age/keys.txt cert.pem.age
```

Both print the line back. `--group=agents` on `vault/encrypt` borrows a document's recipient list instead of retyping it.

## You have built

A per-person identity with a backup it can be restored from, a committed document whose index anyone can read and whose values only its listed recipients can, one group for humans and one for an agent, and the launch loading the records into every process that runs beside it. `beet secrets/check` passes for you and for Alice, and `age -d` opens everything with beet uninstalled. Delete `/tmp/alice-keys.txt` and `/tmp/agent-keys.txt` when you are done with them.

## The same document on a stack

Everything a deploy mints (a relay credential, a bucket token, a mailbox password, a DKIM key) lives in the stack's *secret store*, parameter store on AWS, behind one seam, and is never in a document by hand. What the document does for a stack is three verbs, each a route in the stack's entry.

**Export.** A deploy ends by writing the whole store into a document of the same type, sealed to the recipients of the entry's own `secrets.toml`, so the humans are listed once. The three, mounted beside the stack's other verbs (the export is a step other groups share, the other two answer a report and ride their routes):

```jsx
<Route path="secrets/export" {ExchangeSequence}>
	<SecretsExport document=$entity:mail_secrets/>
	<SecretsExport document=$entity:mail_cold dated=true/>
</Route>
<Route path="secrets/restore" {SecretsRestore}/>
<Route path="secrets/revoke" {SecretsRevoke}/>
..
<Secrets bx:ref="mail_secrets" label="mail-prod" path="infra/secrets/mail--prod.toml"/>
<Secrets bx:ref="mail_cold" label="mail-cold" path="secrets/export.toml" {StoreRef($entity:cold_backups)}/>
```

The first is a committed file, overwritten only when a secret changed, so git holds the history; the second is a dated series in a bucket at another vendor. An export's records are named by label (`dkim-example-com`) with the provider's `address`, the `note` the mint wrote and its `roll` (`replace:<resource>` for what an apply derives, `remint` for what a create-if-missing step mints, `manual:<how>` for what only a hand rolls), so `beet secrets/ls --document=mail-prod` reads as a ledger of what the stack holds and how each rolls.

**Restore.** `<SecretsRestore/>` is the inverse: `beet mail/secrets/restore --document=mail-prod --stage=prod` writes every record back into the store by label, which is how a fresh account or a rebuilt stack starts with the DKIM key its published selector expects rather than a new one. It refuses where the store already holds a label unless you pass `--force`. An older export whose `[origin]` names `app` rather than `stack_name` no longer reads: download it, rename that one key, and restore the copy with `--document=<its path>`. The origin is plain text beside the sealed records, so nothing is decrypted.

**Write-only.** A record the *deployed* process needs, rather than the deployer, must never ride the box's own config: `user_data`, a task definition, the tofu state, a plan and every rendered `main.tf.json` are readable by more than the box. Declare it under the stack instead, and name it from both the consumer and the compute that runs it:

```jsx
<Route path="serve" {(HttpServer, SshTuiServer, SshHostKeyRef($entity:ssh_host_key))}>..</Route>
<Stack>
	<SecretBlock bx:ref="ssh_host_key" label="ssh-host-key" env="BEET_SSH_HOST_KEY"/>
	<LightsailBlock allow_ssh=true {ReadsSecrets([$entity:ssh_host_key])}/>
</Stack>
```

The declaration is a parameter of the stack's tofu config, `/beet-site/<stage>/ssh-host-key`, so the stack owns its creation, its updates and its removal with everything else. Its value is *write-only*: tofu reads it from an ephemeral variable that only an apply fills, from the launch's `BEET_SSH_HOST_KEY` record, and hands it to AWS without recording it in the config, the plan or the state, so a `plan` or a `validate` never needs the record at all. The box is granted read on exactly that one parameter and boots after it exists, and the deployed binary reads it at every start, failing rather than inventing a key when it is missing. A local `serve` reads the same record from `secrets.toml`, through the same seam with the launch's environment as the store, so both present one fingerprint and the server never knows which it read.

Because tofu never sees the value again, it cannot tell when the value changes; it rewrites the parameter when its *version* moves, and the version is the record's `modified` time from the document's index. Rolling it is therefore `beet secrets/set` of a new value on the record, which stamps a new `modified`, then a deploy of each stage; a re-set of the same value (a reworded note through `--from-env`) keeps its `modified`, so it rewrites nothing.

**Revoke.** Removing a person is their recipient out of every list by hand, then `beet mail/secrets/revoke --recipient=age1.. --stage=prod --dry-run` to read the ledger and the same without `--dry-run` to act: every document is re-sealed, every `replace` secret is replaced by an apply, every `remint` one is deleted and re-minted by the deploy, and the `manual` residue is printed with its reason. It never claims a roll it did not perform.

[Self-hosted mail](/docs/mail) section 9 is where these run for real, and the [`beet_infra` README](https://github.com/mrchantey/beet/blob/main/crates/beet_infra/README.md#secrets) covers the stack side of the seam, `SecretStore` (`beet_core::secrets`): the providers that ship (the launch's environment for a local read, `{SsmSecrets}` for parameter store, reached as signed requests with no `aws` cli, `{DocumentSecrets{path:".."}}` for a document as a stack's store), and what a downstream provider (1Password, a KMS) implements, which is one trait, one declaration and one attach observer.

## One runtime to another

Some of a package's routes are for its own runtimes alone: its tables served over the wire to its box, or the cache purge its publish calls on its Worker. Those runtimes prove themselves with a *runtime key*, one key they share, declared once under the stack and minted by the deploy:

```jsx
<Router>
	<DurableObjectStore binding="TABLES" mounts=[{url:"https://beet.org/_tables"}] {PackageTableStore}>
		<Route path="_tables" {ServeTables}/>
	</DurableObjectStore>
	<Stack>
		<RuntimeKey bx:ref="runtime_key"/>
		<LightsailBlock {ReadsSecrets([$entity:runtime_key])}/>
		<Group bx:ref="up">
			<EnsureRuntimeKey/>
			<TofuApply/>
			..
		</Group>
	</Stack>
</Router>
```

Nothing else names it. `{ServeTables}` refuses any request the key did not sign, and a table client reaching a mount over http signs every request it sends: the box reaches the Worker's tables through the store's `mount`, so the box writing them, and the Worker answering, never see the key in their own code. A request is signed rather than carrying the key: an HTTP message signature over its method, host, path, query and a digest of its body, with the time and a fresh nonce, so a captured request proves nothing a minute later and the key itself never crosses the wire. A refused request is told why and what to fix.

`<EnsureRuntimeKey/>` mints the key into the stack's secret store before the apply, the box is granted read on exactly that one secret, and the Worker reads it from its secret binding `BEET_RUNTIME_KEY` (under `wrangler dev`, `--var BEET_RUNTIME_KEY:..`). Run locally there is nothing to do: a launch reads `BEET_RUNTIME_KEY` from `secrets.toml` if you sealed one, and otherwise makes one up for itself and every process it starts. Two launches started separately need the same record, which `beet secrets/set BEET_RUNTIME_KEY --generate --role=env_var` seals once for both.

**Rolling it** must not cut the box off from the Worker halfway through a deploy, so the store holds up to two keys, newest first, and every runtime accepts either. `beet site/runtime-key/roll` puts a fresh key in front, marked as not yet delivered so nothing signs with it, the next deploy hands both keys to every runtime and starts signing with the new one, and the deploy after drops the old one. Neither step asks you for a code or a login. Revoking it is harsher on purpose: `secrets/revoke` deletes the key outright, every runtime is refused until the next deploy mints a fresh one. A visitor's browser runs the same package but is never one of its runtimes, so it never holds the key, and a visitor's own writes go through the package's routes, never its tables.

## Who holds what: the credential model

Every credential beet deploys with, at AWS and at Cloudflare, sits on one line: **power and frequency are inversely related, and the line between them is a human factor.** A thing that happens constantly is low power; a thing that is high power is rare and needs something an automated process cannot supply. The corollary is what makes the design tractable: "requires a human" and "an agent cannot reach it" are the same sentence, because an agent cannot type a six-digit code off a phone or log in to a dashboard.

That line is two commands per stack, and the same two per package. **`<stack>/deploy`** runs constantly and never asks a person for anything; **`<stack>/deploy --elevated`** runs rarely and asks for the human factor. A package with several stacks lists them under one verb, **`all/deploy`**, which checks once for all of them, refuses once, and with `--elevated` asks for each human factor at most once. The credentials an entry deploys with are infrastructure like its buckets: derived from what its stacks declare, sealed in its own document, and kept in line with the declarations by the elevated deploy, so nobody mints one by hand. A document holding a deploy credential belongs to exactly one entry, so two entries of one package (a site and an example beside it) each keep their own, and neither's credentials reach the other's resources. A plain deploy that needs more than its stored credentials allow stops before it writes anything and says to add `--elevated`.

The two providers reach the line by different routes. AWS caps a credential with a permissions boundary, puts the escalating one behind an mfa condition, and gives each package an account of its own: a member of the operator's Organization, named for the package and declared as `<AwsAccount/>`, so one package's credentials reach nothing of another's. Cloudflare offers neither boundary nor accounts by api, so its deploy token is capped by its scope at creation, its packages share one account kept apart by their tokens, and the one token that can mint another is kept in no file at all.

```mermaid
flowchart TB
    subgraph you["what the operator physically holds"]
        phone["📱 phone: two MFA entries,<br/>their own login's and beet-agent's"]
        age["🔑 one age key<br/>~/.config/beet/age/keys.txt<br/>restored by hand, never committed"]
        login["🌐 the Cloudflare dashboard login"]
    end

    subgraph sealed["what the age key opens · all of it recoverable"]
        global["~/.config/beet/secrets.toml<br/>the global document, one per person<br/>beet-agent's pair, the account base email"]
        doc["each entry's secrets.toml<br/>beside its main.bsx, committed, public"]
        ledger["a stack's export<br/>the sealed ledger of its secret store"]
    end

    age --> global
    age --> doc
    age --> ledger

    subgraph management["the management account · the Organization, and no workload"]
        agent["beet-agent · tier 0c<br/>ViewOnlyAccess + assume beet-admin<br/>+ each member's read role"]
        admin["beet-admin · tier 0a<br/>AdministratorAccess<br/>a session, 1h default, on tmpfs<br/>stored NOWHERE"]
        person["your own login<br/>console only: password + MFA<br/>permanent administrator, no access key<br/>break-glass, on no automation path"]
    end

    subgraph member["a package's own account · one member per package, named for it"]
        read["beet-agent-read · tier 0c<br/>ViewOnlyAccess"]
        orgrole["OrganizationAccountAccessRole · tier 0a<br/>what beet-admin chains into, an hour"]
        deploy["entry-deploy · tier 1<br/>deploy one entry's stacks at AWS<br/>capped by each stack name's boundary"]
        runtime["runtime identities · tier 2<br/>lightsail user, SES user, lambda roles<br/>each wears its stack name and stage's boundary"]
        rbin["Recycle Bin rules · LOCKED<br/>a deleted snapshot or data volume<br/>stays restorable for the declared days"]
    end

    global --> agent
    doc --> deploy
    doc --> cfdeploy["entry-deploy · tier 1<br/>deploy one entry's stacks at Cloudflare<br/>exactly the groups its declarations ask for"]
    doc --> other["TF_STATE_PASSPHRASE,<br/>package secrets, third-party api keys"]

    agent -->|"deploy --elevated<br/>+ code from the phone"| admin
    phone -.-> admin
    agent -->|"beet aws --account"| read
    admin -->|"chains into"| orgrole
    orgrole -->|"creates and locks"| rbin
    orgrole -->|"converges it"| deploy
    login -.->|"deploy --elevated:<br/>roll, then paste"| mint["beet-mint · tier 0a<br/>Account API Tokens Write alone<br/>stored NOWHERE"]

    deploy -->|"tofu apply mints"| runtime
    mint -->|"converges it"| cfdeploy
    mint -->|"converges it"| bucket["an R2 bucket's token · tier 2<br/>its own bucket's objects<br/>under the bucket's lock"]
    mint -->|"when the plan changes a bucket"| elevated["entry-elevated · one deploy<br/>the deploy groups + R2 Storage Write<br/>deleted when the deploy exits"]
    ledger -->|"the pairs a store parks"| runtime
    ledger --> bucket

    phone -.-> person
```

**A dotted edge is the human factor**, and it is the only thing on the diagram an agent cannot traverse. Every one lands on a credential that can mint any other: two come off the phone onto an AWS administrator, and one comes off the Cloudflare dashboard login onto the mint token. An elevated deploy is the run that crosses them, for the providers that need it and no others.

| tier | who | how often | credential | worst case |
| --- | --- | --- | --- | --- |
| 0a admin | the operator, and any agent on the machine for the session after | when a deploy needs `--elevated` | an AWS session a code buys (1h default, up to 12h), by an elevated deploy or `beet admin`, chained into a package's account as `OrganizationAccountAccessRole` for an hour at a time | unrecoverable, hence the phone |
| 0a mint | the operator, and the one elevated deploy the value is pasted into | when a deploy needs `--elevated` at Cloudflare | `beet-mint`, holding `Account API Tokens Write` alone: rolled on the dashboard for each elevated deploy | mints any token the account can hold, hence the login |
| 0b person | the operator and anyone invited, from the terminal and the AWS access portal | each working day | an IAM Identity Center sign in (`beet sso login`, behind the instance's own MFA), kept on tmpfs: `beet-read` in every assigned account freely, `beet-admin` only in the hour after the interactive sign in | read everywhere it is assigned; admin for the hour a human just opened |
| 0c read | agents, constantly | constantly | `beet-agent`, sealed in the global document, and `beet-agent-read` inside each package's account, which it assumes | metadata disclosure |
| 1 deploy | the operator and CI | every deploy | `<package>-deploy` (ie `beetmania-deploy`) at AWS, inside the package's own account, and at Cloudflare, both named for the entry and sealed in that entry's own document with what they were converged to grant | its own entry's stacks, recoverably |
| 2 runtime | the servers | continuous | minted by an apply, by a deploy (a runtime key), or by an elevated deploy for an R2 bucket, or written from the entry's document by an apply as a write-only parameter (a `<SecretBlock/>`); parked in the stack's store, and in its sealed export where it has one | its own stack name's data; for a bucket's token, nothing younger than the bucket's lock |
| break-glass | the operator, in the console | when 0a is broken | their own IAM user: password + MFA, no key | full admin, behind a phone and a browser |

**The invariant: the age key unlocks everything that is recoverable, and nothing that is not.** Recoverable is a claim about every credential a document holds: it cannot mint a credential wider than itself, and the worst it can destroy is rebuilt from the declarations, a version or a backup. What it can read is a separate question, settled by holding the key at all: whoever holds it reads everything it opens, which is why the key belongs to one person and is backed up rather than shared.

That is what decides which box a credential goes in. The AWS deploy credential cannot delete one of its stack name's buckets, delete an object version, suspend versioning, rewrite a bucket's lifecycle or delete a data volume outside the disposable `dev` stage without the code from the phone, so a bucket's history and a box's disk survive it; a deleted snapshot or volume stays restorable in the Recycle Bin for the days its account declares, under rules that are locked and that the credential may not unlock; a permissions boundary stops it creating anything more powerful than itself; and living in its package's own account, it reaches nothing of any other package. The Cloudflare deploy token holds exactly the groups its package's declarations ask for, at the scope Cloudflare grants each: one zone's records and settings, for a package that deploys a Worker the account's Workers, all of which the next deploy rebuilds, and for one that syncs into a bucket, that one bucket's objects. A bucket's configuration is the exception, since the group that writes it also lifts the bucket's lock, over every bucket in the account. So the deploy token only reads bucket configuration, and a deploy that would change it, or a bucket's history at AWS, is refused before it writes anything and runs elevated instead, under a credential that also holds the write, made for that one deploy behind the human factor and deleted when it exits. `beet-agent` can read metadata and nothing else.

Administrator rights and the power to mint a Cloudflare token are not recoverable in that sense, so they live in no document at all. An elevated deploy, or `beet admin`, buys the first from a code, keeps it on tmpfs or in the one child process, and it dies with the session. The second is the mint token, which an elevated deploy asks for at the terminal after showing where to roll it: each roll kills the value from last time, and the fresh one is written to no file, so an agent holding the age key opens every document and still cannot mint. Your own IAM user is the break-glass, never on an automation path, and it holds no access key, so nothing on the machine can pick it up by accident.

Cloudflare offers two more terms for a deploy token, a lifetime and an address filter. Neither is a boundary, and both are off unless an entry declares them, since each costs an elevated deploy by hand; the [`beet_infra` README](https://github.com/mrchantey/beet/blob/main/crates/beet_infra/README.md#the-cloudflare-deploy-token) says when each is worth it.

This is also why the sealed documents may live in public repositories. age's security rests entirely on the private key, so the question is never "is ciphertext safe" but "what does that one key unlock", and the answer is bounded by construction.

Seven flows, day to day:

- **`beet all/deploy`** opens the entry's document for the AWS deploy pair and the Cloudflare deploy token, checks both against the declarations of every stack the package lists, and deploys each, `tofu` minting the runtime identities wearing their boundary; `beet mail/deploy` does the same for one stack. You, or CI holding the age key. `--dry-run` says, asking for nothing, whether it would need `--elevated`.
- **`beet all/deploy --elevated`** when the plain deploy refuses: a stack gained a service, a bucket was declared or its retention changed, the credential lives outside the declared account, or `--roll` is replacing a credential. It asks for the code, the dashboard login, or both, only as the credentials need them, converges the account and the credentials, and runs the same deploy. Rare, one code or one login.
- **`beet aws -- s3 ls`** opens the global document for `beet-agent`. Lists names, reads nothing. What an agent gets by default, and it says so on stderr. `--account=<package>` runs it inside that package's account, as its read role.
- **`beet admin --duration=30m`** asks for a code and buys a session for account work that is no stack's deploy, ie rolling `beet-agent`'s own key; for that half hour `beet aws` runs as `beet-admin` and says so (inside a package's account with `--account`), and an elevated deploy or `beet admin -- <verb>` reuses the session rather than asking again.
- **`beet sso login`** signs a person in through the browser (`--no-browser` for a url and a code from an ssh session). For the next hour `beet aws --account=<package>` runs as `beet-admin` in that account, and as `beet-read` after, for as long as Identity Center keeps the session; the access portal at the instance's start url opens each account's console. `beet sso invite <email>` adds a person to the operator group, as `beet admin`.
- **`beet close-account --elevated`** closes the package's accounts once every stack is destroyed: the most final act there is, so a package verb of its own rather than a side effect of a teardown.
- **the console, as yourself** with a password and a code, for the day `beet admin` is itself what is broken. Behind that, the account root user.

### Your first machine

AWS has to know you before any of this runs, and nothing in beet can do that part: it would need the administrator it exists to avoid. In a new AWS account, which becomes the management account and holds no workload, make three things in the console under IAM, once:

1. **Your own login.** A user with a password, an MFA device and `AdministratorAccess`, and no access key. Use it for the rest of these steps, and put the root user away.
2. **`beet-agent`.** A user named exactly that, with `ViewOnlyAccess`, an access key, and an MFA device that is also named `beet-agent`.
3. **`beet-admin`.** A role named exactly that, with `AdministratorAccess`, a maximum session of 12 hours, and this trust policy, your account's id in place of the zeros:

```json
{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Principal": { "AWS": "arn:aws:iam::000000000000:user/beet-agent" },
    "Action": "sts:AssumeRole",
    "Condition": { "Bool": { "aws:MultiFactorAuthPresent": "true" } }
  }]
}
```

The condition is the human factor: without a code from the phone, nobody becomes `beet-admin`.

Next, mount the two verbs that use them, beside the others in your entry:

```jsx
<Route path="aws" {AwsExec}/>
<Route path="admin" {AdminElevate}/>
```

Then seal the access key into the global document, which is a secrets document like the one you made above, only kept beside your identity rather than beside an entry. The third record is the address each package's account takes its root email from, a plain one with no `+` in it:

```sh
beet secrets/set BEET_AGENT_ACCESS_KEY_ID --role=env_var --document=~/.config/beet/secrets.toml
beet secrets/set BEET_AGENT_SECRET_ACCESS_KEY --role=env_var --document=~/.config/beet/secrets.toml
beet secrets/set AWS_ACCOUNT_BASE_EMAIL --document=~/.config/beet/secrets.toml
```

With the `aws` command line installed, `beet aws -- sts get-caller-identity` now answers as `beet-agent`, and `beet admin -- aws sts get-caller-identity` asks for a code and answers as `beet-admin`. The first elevated deploy of each package makes the rest.

### Every machine after it

Two files and nothing else, one you can copy anywhere and one you restore by hand: everything a machine can be handed is sealed, and the thing that opens it is the thing only a person has.

1. **Copy the global document** to `~/.config/beet/secrets.toml`, from wherever you keep it. It is sealed, so a repository of your own configuration files is a fine place. Link that one file from there and never the whole `~/.config/beet` folder, or the next `vault/keygen` writes your identity, the one key that opens every document you have, into the repository.
2. **Restore your identity** from its backup, as [above](#back-it-up), with `beet vault/restore-identity --file=<backup>`. Never `keygen` here: a second identity reads nothing.
3. **Clone the repositories you deploy.** Each carries its own sealed `secrets.toml`, so the same one key opens every AWS deploy pair, every Cloudflare deploy token and every state passphrase. There is nothing per-package to fetch.
4. **Check it**: `beet aws -- sts get-caller-identity` should answer as `beet-agent`, `beet aws --account=<package> -- sts get-caller-identity` as `beet-agent-read` inside a package's account, and `beet secrets/check` should pass in each package. At this point the machine can read the account and deploy everything, and it holds no plaintext credential but the identity itself.
5. **An elevated deploy additionally wants the phone and the Cloudflare dashboard login**, and nothing more. The MFA device belongs to the `beet-agent` user rather than to a machine, so a new machine inherits it: same six digits, same authenticator entry. The mint token is rolled on the dashboard for each elevated deploy, so there is nothing of it to install.

Two things are absent. There is no `~/.aws`: nothing on the machine is ambiently authenticated. A package's records reach only a beet launch beside its document, and the global document's pair only the one child `beet aws` or `beet admin` opens it for. And there is no long-lived administrator to install: the only administrators are a role that needs a code and your own console login, and the only Cloudflare credential that can mint is rolled on the dashboard for each run, so a fresh machine starts out unable to do irreversible damage and stays that way until someone types six digits or logs in.

## Where to go next

The [`beet_net`](/docs/crates/beet_net) crate holds the verbs and the [`beet_core`](/docs/crates/beet_core) crate the document and the age primitives; `beet vault/keygen --help` and friends document every flag. If you have not written a beet router before, [A guestbook from a scene](/docs/tutorials/guestbook-scenes) is half an hour and explains the `main.bsx` you pasted at the top.
