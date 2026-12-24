+++
title = "beet_scene"

[RouteMeta]
visibility = "unlisted"
+++

# beet_scene

`beet_scene` turns documents into scenes, compiles a package's documents into its records, and loads, links and instantiates scenes within one another.

A package's files are every path in its folder, and a document is a file a parser reads, what a person writes: BSX, HTML, markdown, JSON, TOML, plain text or javascript. Each format has one parser, a `DocParser`, and every parser does the same thing: bytes in, a scene body out, touching no world. Everything after the body is one pipeline that knows nothing of the format it came from.

```rust
# use beet_core::prelude::*;
# use beet_scene::prelude::*;
let mut world = ScenePlugin::world();
let bytes = MediaBytes::new_bsx("<main><p>hello</p></main>");
let mut entity = world.spawn_empty();
ParseContext::new(&mut entity, &bytes).parse().unwrap();
assert_eq!(entity.get::<Element>().unwrap().tag(), "main");
```

A body goes both ways. `TemplateLoader` builds one into a world, `TemplateSaver` writes a world's subtree back as one, and `SceneDocument` holds a loaded scene as an editable document the world follows.

Compiling a package (`PackageCompiler`, its `compile` feature) turns each document into a scene, a scene body keyed by its content, and writes the package record, the branch compiled: every document's scene by path and the load set each one needs. A release is a package record frozen under the version its changes since the last one require (`PackageReleaser`), and publishing copies it to the account's public repo.

A runtime loads from those records alone (`PackageLoader`): given a scoped PDS and a package name it reads a branch's package record or a release, verifies every record and blob against the content id that named it, and fetches the entry's load set in one round trip through a cache that never invalidates. One document uses another by naming it, `<Instance document="widgets/Card.bsx" props={title:"Intro"}/>`, and the use binds to its scene by path through the linked package (`LinkedPackage`). The scene is held once as data, and each use builds it with entities of its own, its props and slots filled by whoever uses it.

A timeline is what happened to a scene and when, as data, each timestamp holding the edits that begin then, a value set or eased, an entity inserted, moved or removed, an action called. It is keyed by the scene it was made against, so `TimelineSampler` computes any instant, forward or back, as that scene with every edit begun by then applied, and shows it in a world as a scene load shows a body. Its reference is the crate's `timeline` module docs.

The crate is `no_std`, so firmware loads a scene pushed to it, and BSX is its `bsx` feature, so a build reading only the structured formats links no markup grammar. What names the data and nothing more, the scene body, its keys and schemas and the template substrate, is [`beet_core`](/docs/crates/beet_core)'s, so a crate can declare a type that any document may use without linking a parser.
