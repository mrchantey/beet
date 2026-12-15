//! Resolve: a scene's patches laid over its body as data, before anything
//! spawns (design items 134 and 151).
//!
//! A scene record is never rewritten: every edit since its compile is a
//! patch laid over it. Resolve is that laying over, a pure
//! transform: a [`SceneBody`] and its [`ScenePatch`]s, layer by layer,
//! become a [`ResolvedScene`], the body spawned in its place, beside a
//! [`PatchStatus`] for every patch. Nothing is read from a store and
//! nothing is written to one, so the same inputs always resolve to the same
//! scene, which [`ResolveCache`] keeps under their content ids.
//!
//! ```mermaid
//! flowchart TD
//!     body[the scene's body, by cid] --> key[keyed with each patch's cid]
//!     patches[each layer's patches] --> key
//!     key --> cached{held by the cache?}
//!     cached -->|yes| resolved[the resolved scene and each patch's status]
//!     cached -->|no| layer[per layer: inserts, moves, sets and component removes, entity removes]
//!     layer --> resolved
//!     resolved --> spawn[spawned in the scene's place]
//! ```
//!
//! A patch resolve cannot apply as written is kept, never dropped:
//! [shadowed](PatchStatus::Shadowed) when a remove in its own layer or a
//! later one took what it changed, [orphaned](PatchStatus::Orphaned) when
//! the scene no longer has what it names, and either applies again once its
//! target returns.
//!
//! [`SceneDiff`] is the other direction: two bodies compared by key, every
//! change between them, and the patches of one layer spelling those a patch
//! can, so resolving the first body with them gives the second.
//!
//! An author's patches live on their branch in the package's space
//! ([`BranchPatches`]): a branch's package record names the scenes its
//! sources compile to, and each document shows its scene with the branch's
//! patches laid over it as it loads. Every layer above it, the user's home, the user's
//! space for the package and the session among them, is laid over each
//! scene a runtime builds by [`SceneLayers`], in place.
//!
//! A patch whose place enters an instance,
//! `main.bsx#0/Instance.0>0/org.beet.ui#theme`, resolves with the document
//! that instance shows ([`ScenePatch::entering`]), once the scene it is
//! rooted in has resolved and still holds the instance
//! ([`ResolvedScene::instance_at`]). No frozen scene holds one, so a release
//! keeps an author's whole on its record and lays it as it loads
//! ([`BranchPatches::frozen`]).
//!
//! A scene's resources are changed as its entities are, the target naming a
//! component with no place, ie `main.bsx#org.beet.ui#theme` (design item
//! 153).
#[cfg(doc)]
use beet_core::prelude::*;

mod branch_patches;
mod resolve_cache;
mod resolved_scene;
mod scene_diff;
mod scene_patch;

pub use branch_patches::*;
pub use resolve_cache::*;
pub use resolved_scene::*;
pub use scene_diff::*;
pub use scene_patch::*;
