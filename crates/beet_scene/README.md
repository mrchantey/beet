# beet_scene

Parses documents into scenes, loads and saves scene bodies in a Bevy world, and instantiates scenes within one another.

- [`formats`](https://docs.rs/beet_scene/latest/beet_scene/formats/) contains the format registry and parsers for BSX, HTML, XML, Markdown, MDX, structured formats, plain text, and JavaScript. With the `rust` feature it reads Rust as its symbols (`RustParser`), and tells what a change did to them (`OutlineDiff`).
- The literal parser converts authored values into the data shared by those formats.
- [`body`](https://docs.rs/beet_scene/latest/beet_scene/body/) handles the conversion between a `SceneBody` and entities in a world.
- `ResolvedScene::resolve` lays a scene's patches (set, remove, insert, move) over its body as data before anything spawns, keeping every patch it cannot apply as shadowed or orphaned. `ResolveCache` holds each result under the content ids of its inputs.
- The `compile` feature turns a package branch into scene records and a package record, which can then be released and published.
- `PackageLoader` reads and verifies a package record or release from a scoped PDS. `LinkedPackage` binds it to a tree's root and fetches each load set in one round trip.
- An [`Instance`](https://docs.rs/beet_core/latest/beet_core/template/struct.Instance.html) names another document in its package. Activating it binds the instance to its scene by path, holds the scene as an `InstancePrefab`, and builds fresh entities at each instance.

The scene body, keys, schemas, and template types live in [`beet_core`](https://docs.rs/beet_core). Crates can declare scene data without linking a parser.
