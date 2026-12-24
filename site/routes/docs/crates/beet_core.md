+++
title = "beet_core"

[RouteMeta]
visibility = "unlisted"
+++

# beet_core

`beet_core` is the floor the rest of beet stands on. It is `no_std` by default and re-exports the handful of types and traits the workspace leans on, so most crates open with a single `use beet_core::prelude::*`.

Its job is to paper over the differences between native, wasm and embedded targets before anything else has to think about them. Where the standard library would tie you to one platform, beet_core offers cross-platform stand-ins: `fs_ext`, `env_ext` and `time_ext` behave the same everywhere, which is why beet code never reaches for `std::fs` or `std::env` directly.

It also sets the house style. The `xtend` traits add method-chaining helpers like `xmap` and `xok` so logic reads top to bottom instead of inside out, and the re-exported `HashMap`, `HashSet` and `Instant` are tuned for beet's needs rather than cryptographic defaults.

```rust
# use beet_core::prelude::*;
let total = vec![1, 2, 3]
	.xtap(|nums| assert_eq!(nums.len(), 3))
	.into_iter()
	.sum::<i32>();
assert_eq!(total, 6);
```

It names the data everything else passes around. A package's vocabulary lives here (its `Package` declaration, the `FileIndex` of what it holds, each file with the scene it compiles to and what loading it takes) beside the record family itself: a branch record names a package's files, a package record is that branch compiled into scenes, a release is a package record frozen under its version, and a folder record lists one folder of any of them. The atproto primitives those records are made of (`Cid`, `Did`, `AtUri`, `EntityBodyRecord`) and the scene body a document compiles to are beet_core's too, so any crate can declare a type a document uses without linking a parser.

Finally, beet_core owns testing. The `#[beet_core::test]` attribute and its chainable matchers (`xpect_eq`, `xpect_true`, and friends) run the same way on native and wasm, so a single test suite covers every target. The matchers are a readability choice, not a replacement for `unwrap`, which tests still use to fetch values.
