---
name: measure-waits
description: Time every wait a person using beet meets, from starting a package to opening a long conversation and signing in, with an optimized beet as they would install it. Use when asked how fast beet is, whether a change made a wait shorter or longer, or for the speeds a night's report keeps.
---

# Measure Waits

`waits.py` drives a `beet` binary as a person does, through a terminal, an ssh client and a real browser, and says how long each wait was. It knows nothing of beet's insides, so any two binaries compare.

## Run it

1. Build the binary a person downloads, alone on the machine, since the measuring wants it quiet afterwards.

```sh
cargo build --release -p beet-cli --no-default-features --features full
```

2. Build the browser's runtimes once, for the presses and the signing in.

```sh
beet build-runtimes tests/thin
beet build-runtimes tests/sign_in
```

3. Measure, naming a small package and a large one, each a git checkout: what grows between the two is what to look into. `--only=ssh` keeps the waits whose name holds that word, `--json` is for a program to read.

```sh
.agents/skills/measure-waits/waits.py --beet=target/release/beet --package=small=../small --package=large=../large
```

Nothing it does reaches past this machine: each package is copied from its last commit, beet's cache and sign ins are its own, and the public directory of accounts is stood in for.

## Read it

- Measure before and after with the two binaries in one sitting, since another machine or a busy one moves every number.
- A tenth of a second feels instant, a second keeps a train of thought, and past ten a person leaves.
- A time found long is looked into with `perf record --call-graph dwarf` over the same command.
- A mend is kept by a test that counts, ie the calls a store answered or the times a file was parsed, never by one that reads a clock.

## The few worth keeping each night

Over the largest package at hand, a trend told rather than a failure: `help`, `serve, first page answered`, `page, next by a link`, `edit, page shows it`, `conversation, over ssh` at 10,000 posts and `sign in, back, signed in`.
