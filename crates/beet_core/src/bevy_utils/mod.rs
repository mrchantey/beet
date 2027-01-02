//! Bevy utility components, systems, and helpers.
//!
//! This module provides reusable utilities for working with Bevy, including
//! async command execution, entity management, and common system patterns.
//!
//! # Async Utilities
//!
//! - [`AsyncCommands`] - Execute commands from async contexts
//! - [`AsyncTask`] - A spawned task, cancelled on drop
//! - [`AsyncRunner`] - Run an [`App`] asynchronously to completion
//! - [`MaybeSendCell`] - A value a component holds and its tasks poll, on whichever thread runs them
//! - [`WakeRunnerPlugin`] - The headless runner, polling woken tasks between frames
//!
//! # Entity Utilities
//!
//! - [`AncestorQuery`] - What applies to an entity, by ancestry, the global entity's where none declares it
//! - [`GlobalEntity`], [`Global`], [`GlobalMut`] - The global entity, its id and its components as system params
//! - [`EntityTargetEvent`] - Events targeting specific entities
//! - [`SubtreeTrigger`] - Fire one event across a subtree, deepest first
//! - [`Group`] - Ordered membership beside the hierarchy, run by `RunGroup`
//!
//! # Systems and Plugins
//!
//! - [`Installer`], [`TypeInstaller`] - What an [`App`] installs by value or by type
//! - [`OnSpawn`] - Run logic when entities are spawned
//! - [`When`] - Conditional system execution
//! - [`WorldBatch`] - A span of edits whose derived state settles once, at its end
//! - [`FieldView`], [`ReflectFieldView`] - A field's value seen as named parts
//! - [`ReflectRelationship`] - A relationship as the type registry sees it, ie whether it is linked by spawn
//!
//! # Relations
//!
//! A relation is named in one of two forms, by what its source is to its
//! target:
//!
//! | form | source | target | the source is | linked by spawn |
//! | --- | --- | --- | --- | --- |
//! | role | `<Role>Of(target)` | `<Role>s` | a part of the target, ie [`ChildOf`], [`AttributeOf`], `ActionOf`, [`MemberOf`], [`FieldOf`], [`ScopeOf`] | exactly when the part has no life apart from its target: a child, an attribute and an action are, a member, a field and a scope are not |
//! | reference | `<Target>Ref(target)` | `<Target>Refs` | a user of the target as a resource, ie [`RecordRef`], `StoreRef`, `VpcRef` | never: a user outlives what it uses |
//!
//! A relation whose component is its entity's defining type keeps the type's
//! name, its target `<Name>Refs` (`Portal`, `PortalRefs`). Two references to
//! one kind of target name their roles instead.
//!
//! An **inherited relation** is one on the root of a subtree that every
//! entity beneath inherits, resolved at the nearest holder along
//! [`AncestorQuery`]'s walk with a fallback of its own where none holds one:
//! `ActionOf` (the entity actions act on, falling back to the tree's root),
//! [`RecordRef`] (the record fields bind into, ending the walk loudly),
//! `StoreRef` (the store a subtree reads, falling back to the global
//! entity's), [`UserSurfaceRef`] (the surface whose user a tree was built for,
//! falling back to the runtime's own). Whether a relation is inherited is said in its docs, beside its
//! fallback, and is independent of its form.
//!
//! # Debugging
//!
//! - [`BevyhowError`] - Error type for use with Bevy's error handling
//! - [`ErrorReport`] - An error as it is finally reported, with its cause
//! - [`LogPlugin`] - Drop-in replacement for bevy's `LogPlugin` using [`PrettyTracing`]
//! - [`PrettyTracing`] - Enhanced tracing output for a runtime
//!
//! # Macros
//!
//! - [`bevyhow!`](crate::bevyhow) - Create a [`BevyError`](bevy::ecs::error::BevyError) with formatting
//! - [`bevybail!`](crate::bevybail) - Early return with a [`BevyError`](bevy::ecs::error::BevyError)

mod ancestor_query;
// niche [`App`] free functions, kept off the `BeetCoreAppExt` trait
#[cfg(all(feature = "bevy_async", feature = "std"))]
pub mod app_ext;
#[cfg(feature = "bevy_async")]
mod async_commands;
#[cfg(feature = "bevy_async")]
mod async_task;
#[cfg(feature = "bevy_async")]
mod in_flight;
// the `App` runner needs a sleep/yield + task pool, so it is std-only
#[cfg(all(feature = "bevy_async", feature = "std"))]
mod async_runner;
mod bevyhow;
mod derived;
mod despawn_after;
mod entity_target_event;
mod error_report;
mod frame_request;
mod raised_error;
#[cfg(feature = "std")]
mod relayed_wakes;
// the gap between updates where the host is the JS event loop
#[cfg(all(feature = "bevy_async", feature = "std", target_arch = "wasm32"))]
mod frame_gap;
mod global_entity;
mod group;
pub mod hierarchy_ext;
pub mod hook_ext;
mod install;
#[cfg(feature = "bevy_async")]
mod maybe_send_cell;
mod removed_fields;
mod required_field;
mod subtree_trigger;
// the headless runner parks a thread on the executors' wakers, so it is native
#[cfg(all(
	feature = "bevy_async",
	feature = "std",
	not(target_arch = "wasm32")
))]
mod wake_runner;

pub use bevyhow::*;
#[cfg(feature = "std")]
pub mod observer_ext;
mod on_spawn;
// the periodic performance report; std-only for the log output it writes to.
#[cfg(feature = "std")]
mod perf_log;
#[cfg(feature = "std")]
mod pretty_tracing;
pub mod reflect_ext;
mod reflect_field_view;
mod reflect_relationship;

mod when;
mod world_batch;

pub use ancestor_query::*;
#[cfg(feature = "bevy_async")]
pub use async_commands::*;
#[cfg(all(feature = "bevy_async", feature = "std"))]
pub use async_runner::*;
#[cfg(feature = "bevy_async")]
pub use async_task::*;
pub use derived::*;
pub use despawn_after::*;
pub use entity_target_event::*;
pub use error_report::*;
#[cfg(all(
	feature = "bevy_async",
	feature = "std",
	target_arch = "wasm32"
))]
pub(crate) use frame_gap::*;
pub use frame_request::*;
pub use global_entity::*;
pub use group::*;
#[cfg(feature = "bevy_async")]
pub(crate) use in_flight::*;
pub use install::*;
#[cfg(feature = "bevy_async")]
pub use maybe_send_cell::*;
pub use on_spawn::*;
#[cfg(feature = "std")]
pub use perf_log::*;
#[cfg(feature = "std")]
pub use pretty_tracing::*;
pub(crate) use raised_error::*;
pub use reflect_field_view::*;
pub use reflect_relationship::*;
pub use removed_fields::*;
pub use required_field::*;
pub use subtree_trigger::*;
#[cfg(all(
	feature = "bevy_async",
	feature = "std",
	not(target_arch = "wasm32")
))]
pub use wake_runner::*;
pub use when::*;
pub use world_batch::*;
