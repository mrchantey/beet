---
name: secrets-merge
description: Resolve a conflicted secrets.toml mid rebase or merge, three-way merging its sealed groups record by record with the plaintext held in memory only. Use when a rebase or merge stops on secrets.toml.
---

# Secrets merge

Each group of `secrets.toml` is one age blob, so two sides that each sealed something conflict on ciphertext, and taking a side silently drops the other's records.

```sh
python3 .agents/skills/secrets-merge/secrets_merge.py
```

Run from the repo root with `secrets.toml` conflicted. It decrypts the three index stages in memory and prints which side changed each record, never a value. In a rebase, ours is the upstream and theirs the commit being replayed.

- `--write` writes the merge, resealing only what needs it, and checks every blob against its index.
- It stops on a field the sides changed differently, ie a credential's `grants` after a converge on each. Rerun with `--take=ours|theirs`, naming the side that sealed the credential the provider holds now. Grants it leaves behind the code only make the next plain deploy refuse with `--elevated`, which is the gate working.
- `BASE OURS THEIRS` merges three revisions instead of the index stages.

The identity is `BEET_AGE_IDENTITY`, else `~/.config/beet/age/keys.txt`.
