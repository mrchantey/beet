//! Secrets: the store every secret a process reads or a deploy mints lives
//! behind, and the secrets document humans keep theirs in, a plaintext index
//! of records plus one age blob per group sealed with the vault layer
//! (`crate::vault`).
//!
//! In every build, since a deployed binary carries no vault:
//!
//! - [`SecretStore`]: the erased-provider seam, keyed by [`SecretRef`] and
//!   scoped by [`SecretScope`], resolved by ancestry (`AncestorQuery<&SecretStore>`,
//!   the nearest declaration winning, as for a `BlobStore`). Providers:
//!   [`EnvSecretStore`] (the launch's environment, read-only but for rolling
//!   a record a document load set back into it, [`EnvSource`]) and
//!   [`MemorySecretStore`] (writable, gone with the process) here, this
//!   machine's per-user store outside every checkout (`UserSecretStore`,
//!   where a session that rotates on use lives) in `beet_net`, AWS
//!   parameter store and a secrets document as a stack's store in
//!   `beet_infra`. [`SecretStore::lock`] holds a secret across processes,
//!   so a credential that rotates on use is redeemed by one holder at a time
//! - [`StoredSecret`]: one secret a process reads, a store and its key,
//!   landed by a declaration and named by a consumer's relation
//! - [`SecretValue`]: a value read through the seam, opaque but for its one
//!   door
//! - [`SecretRoll`]: how a secret is rolled, declared at mint, since a stack
//!   declaration renders it
//!
//! Behind `vault`:
//!
//! - [`SecretsDocument`]: a [`SecretsGroup`] per recipient list, each the
//!   index of its [`SecretRecord`]s, and one sealed blob per group, opened
//!   into [`OpenSecrets`]
//! - [`Secrets`]: the `<Secrets path=".."/>` declaration, and the runner's
//!   convention for the same file
//!
//! ## Cheatsheet
//!
//! The rules every consumer of this subsystem relies on; the tutorial at
//! `site/routes/docs/secrets.md` walks them, `beet_net::secrets` holds the
//! document I/O and the verbs, `beet_net`'s `AwsClient` the signed
//! requests parameter store is reached by, and `beet_infra`'s README
//! "Secrets" the stack side (its store providers and declarations,
//! `<SecretBlock/>`, exports, restore, revoke).
//!
//! - **One identity per human, in the OS config, never passed in.**
//!   `~/.config/beet/age/keys.txt`, found by [`AgeIdentityFile::discover`](crate::vault::AgeIdentityFile::discover)
//!   (`BEET_AGE_IDENTITY` first, for an agent or a CI runner: a path or an
//!   inline key). A new machine restores a backup (`vault/restore-identity`),
//!   never runs `keygen` twice. Owner-only, or refused naming the `chmod`
//!   (`age -d -o` writes `0644`). Not a `BootstrapConfig` knob: a knob lands
//!   on argv, an identity never does.
//! - **The document is `secrets.toml` beside the entry, committed.**
//!   `[groups.<g>]` lists recipients and `[groups.<g>.secrets.NAME]` each
//!   record's metadata (`role`, `note`, `roll`, `modified`, `expires`,
//!   `address`),
//!   `[sealed]` holds one armored age file per group. No `.age` suffix: the
//!   file is plaintext, its blobs are the age files, and `age -d -i
//!   ~/.config/beet/age/keys.txt` on a pasted blob is the escape hatch.
//! - **The sealed side is the truth, the index its mirror.** Every record's
//!   metadata is sealed beside its value; `open` refuses an index that
//!   disagrees, so a hand edit never promotes a secret. Only the `recipients`
//!   lists are edited by hand; a note or roll changes through
//!   `secrets/set NAME --from-env --note=..`, which re-seals the value the
//!   launch loaded. A re-set states only what changes: the record keeps its
//!   group, role, note and roll, so rolling a value is `secrets/set NAME`
//!   alone, the new value typed at the prompt.
//! - **Everything is in a group; `default` is the one you get.** Humans sit
//!   in every group, an agent only in `agents`; a writer must be a member of
//!   the group it writes. A list edit takes effect on the next `set` of that
//!   group or on `secrets/rekey`; until then `check` reports the drift.
//! - **`EnvVar` is the only role.** The launch reads every unconditional
//!   `<Secrets>` the entry declares off its package record ([`EntrySecrets`])
//!   and sets its `EnvVar` records before the entry activates (process
//!   environment wins, then `.env`,
//!   then the document), so nothing reads a `.env` and no `main` knows. The
//!   test runner loads the nearest `secrets.<format>` above the cwd
//!   ([`Secrets::load_env_vars_nearest`]). A record with no role is kept and
//!   viewed, read by a system through [`OpenSecrets`].
//! - **No identity is one warning, never an error.** A cloud box and a
//!   contributor without the key build and run minus the records.
//! - **One store, whichever side reads it.** Every secret a process reads
//!   or a deploy mints goes through a [`SecretStore`] by label; a consumer
//!   holds a [`StoredSecret`] (the store and the key) and never knows the
//!   provider. Absence is `None`, and an error only where the declaration
//!   says what supplies the value.
//! - **A deployed process never reads a record from its environment.** A
//!   secret a box needs is a `<SecretBlock/>` under its stack: the stack's
//!   tofu config owns it as a parameter whose value is write-only, which the
//!   apply fills from the record on the tofu child's environment, and the
//!   box reads it from the stack's secret store, while a local launch reads
//!   the same record from its environment ([`EnvSecretStore`]). So no value
//!   rides a rendered config (`user_data`, `main.tf.json`), a plan, the tofu
//!   state or a box's disk; the record's `modified` versions the parameter,
//!   so a roll rewrites it.
//! - **Values never reach a log.** `Debug` redacts an identity, a sealed
//!   record and an opened [`Secret`]; `secrets/get` and `vault/decrypt` print
//!   deliberately as their response. `set` takes its value from a no-echo
//!   prompt, a pipe, `--from-env` or `--generate` ([`SecretValue::generate`], the
//!   one mint every credential draws from), never argv by preference.
//! - **A value read through the seam is a [`SecretValue`].** An opened
//!   record's value and every read of a [`SecretStore`] or a [`StoredSecret`]
//!   answer one: redacted `Debug`, no `Display`, `Serialize`, `Reflect` or
//!   `Deref`, and one door, `expose()`, so every read of a value is
//!   greppable. Providers keep text inside the trait.
//! - **One runtime proves itself to another with a runtime key, and never
//!   presents it.** See "Runtime keys" below.
//! - **Every mint names its roll.** [`SecretRoll`] is
//!   `replace:<resource>`, `remint`, `elevated` (a deploy credential, which
//!   `<stack>/deploy --elevated --roll` replaces) or `manual:<how>` (the url
//!   first, one step per line); a mint site cannot omit it, and
//!   `secrets/revoke` runs what it can and prints the rest.
//! - **A credential with a lifetime says when it dies.** A mint that sets
//!   one records `expires`; the launch that sets the record into the
//!   environment warns inside its last
//!   [`SecretRecord::EXPIRY_NOTICE`], naming the roll, and `check`
//!   fails once it has passed. `set --expires=<date>` records a hand-made
//!   one's.
//! - **Two nouns, two flags.** `secrets/*` verbs take
//!   `--document=<label or path>` (the declaration labelled `secrets`, else
//!   the sole one, else `secrets.toml` beside the entry); `vault/*` verbs
//!   take `--vault=<path or uri>` for one age file by path.
//!
//! ## Runtime keys
//!
//! A package's own runtimes (a box, its Worker, the deployer publishing to
//! them) prove a request came from one of them with a **runtime key**, the
//! glossary's word: a mount the package keeps to itself, its tables over the
//! wire or a Worker's cache purge, refuses what one of them did not sign.
//! The types live in `beet_net::runtime_key`, the signature code in
//! `beet_net::http_signature`, the deploy's half in `beet_infra`.
//!
//! - **One declaration, no call site.** `<RuntimeKey/>` (`label`
//!   `runtime-key`, `env` `BEET_RUNTIME_KEY`), once under the package's
//!   `<Stack>` and outside every `bx:cfg`, is resolved by every consumer of
//!   the package, as its package tables are; a consumer names another by
//!   relation (`{RuntimeKeyRef($entity:key)}`), and two with no relation is an
//!   error naming both. An http `TableWireTransport` signs by construction
//!   and `<ServeTables/>` carries `RequireRuntimeKey`, so nothing between
//!   them handles a key.
//! - **Opaque, as a crypto library's key is.** Each runtime holds a
//!   `RuntimeKeyring`, the keys derived from the stored value: not
//!   `Reflect`, `Serialize` or `Display`, its `Debug` the label, the
//!   store's address and the key ids, and nothing answers a key's bytes. A
//!   runtime signs and verifies through it. The deploy and the roll verb
//!   change the stored value, a `RuntimeKeyValue` read through the seam as
//!   every other secret is.
//! - **Proof, never presentation.** A request carries an RFC 9421 signature,
//!   `hmac-sha256` under `tag="beet-runtime-key"`, over exactly
//!   `("@method" "@authority" "@path" "@query" "content-digest")`, the body
//!   covered by its RFC 9530 digest, with `keyid`, `created` and a 128 bit
//!   `nonce`. The MAC key and its id are HKDF-SHA256 expansions of the
//!   stored value (info `beet-runtime-key/v1` and `beet-runtime-key/v1/id`),
//!   so the stored text is never a key and an id reveals nothing. The key
//!   never crosses the wire.
//! - **Fresh, and once per process.** `created` within 60 seconds either
//!   side of the request's arrival, which the server accepting it stamps
//!   before it waits for a world (`beet_net`'s `Arrival`), so the window
//!   measures transit alone and a request queued behind a stalled exchange
//!   keeps the age it arrived with; checked within ten minutes of that
//!   arrival, and a `nonce` that process has not seen in the window and that
//!   hold. A Worker's isolates share no memory, so exactly-once is the
//!   channel's idempotency token's job, never the signature's.
//! - **Where it is read.** A Worker reads its secret binding named `env`
//!   through `beet_net`'s `WorkerSecretStore`, read-only like every
//!   binding, which a deploy binds and `wrangler dev` takes as `--var`. A native
//!   runtime under remote access reads `label` from its stack's secret
//!   store, required, granted to a box through `ReadsSecrets` as a
//!   `<SecretBlock/>` is; the deployer reads it the same way. Under local
//!   access the record `env` from the launch's environment, else a key the
//!   first resolve mints into the process environment, shared by the
//!   process and every child it starts, a beet child included
//!   ([`env_ext::share_with_children`](crate::prelude::env_ext::share_with_children)):
//!   two launches started apart set the record in both (`secrets/set
//!   BEET_RUNTIME_KEY --generate --role=env_var`). A browser is a visitor's
//!   runtime and holds none.
//! - **A ring of two, so a roll cuts nobody off.** The stored value is at
//!   most two keys, newest first, space separated, the newest marked
//!   pending (a leading `+`) until a deploy has delivered it. A signer signs
//!   with the newest delivered key and a verifier accepts any, re-reading
//!   its ring once on an unknown id. `<stack>/runtime-key/roll`
//!   (`<RuntimeKeyRoll/>`), a plain verb asking for no human factor, pushes a
//!   fresh pending key in front. `<EnsureRuntimeKey/>`, ahead of every
//!   apply, mints a ring of one when there is none, delivers a pending key
//!   (clearing its mark, keeping both), and otherwise drops the older of
//!   two. So a roll is the verb, then a deploy that hands both keys to every
//!   runtime, then the next deploy settling to the new one. Its stored roll
//!   is `remint`: `secrets/revoke` deletes the ring, cutting every runtime
//!   off as a revocation should, and the next deploy mints a fresh one.
//! - **One key per declaration, and nothing narrower.** Every use of a
//!   declaration shares its key, the covered path and the tag keeping one
//!   use's signature from another's mount. A narrower trust is a second
//!   declaration named by relation. A visitor never holds one: their writes
//!   go through the package's routes, never the wire.
//! - **A refusal names the fix.** `RequireRuntimeKey` answers `401` with
//!   `Accept-Signature` advertising the profile and a `RuntimeKeyRefusal`
//!   as json, which the client reads back typed: no key declared, unsigned,
//!   malformed, other components, stale, held, replayed, unknown key,
//!   digest mismatch or mismatch, each naming the declaration.

mod env_secret_store;
mod memory_secret_store;
#[cfg(feature = "vault")]
mod open_secrets;
#[cfg(feature = "vault")]
mod secret_record;
mod secret_ref;
mod secret_roll;
mod secret_store;
mod secret_value;
mod secrets;
#[cfg(feature = "vault")]
mod secrets_document;
mod stored_secret;

pub use env_secret_store::*;
pub use memory_secret_store::*;
#[cfg(feature = "vault")]
pub use open_secrets::*;
#[cfg(feature = "vault")]
pub use secret_record::*;
pub use secret_ref::*;
pub use secret_roll::*;
pub use secret_store::*;
pub use secret_value::*;
pub use secrets::*;
#[cfg(feature = "vault")]
pub use secrets_document::*;
pub use stored_secret::*;
