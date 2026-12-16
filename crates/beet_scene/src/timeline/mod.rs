//! Timelines: what happened to a scene and when, as data, and any instant of
//! it computed without running anything.
//!
//! The reference for the glossary's Timeline, Edit and Call, and for a
//! scene editor's undo and redo.
//!
//! ## The timeline
//!
//! - **Edits.** A [`Timeline`] is each timestamp at which something began and
//!   the [`TimelineEdit`]s beginning then: a patch op as a stored patch holds
//!   it (a set, a remove, an insert or a move), an ease, a set from one value
//!   to another over a duration, or a call, an action running from then for
//!   as long as it ran. An ease carries its duration, so a growth of 600ms is
//!   one edit, never one per frame. A timeline may outlast its last edit,
//!   where a run ended on a wait.
//! - **Keyed by its scene alone.** Every target is a [`SceneAddress`](beet_core::prelude::SceneAddress) within
//!   the scene the timeline was made against, its component a def id, and
//!   the timeline holds no value from before its edits: the scene is that
//!   value, so a timeline is sampled over it.
//! - **Values.** A value is a beet [`Value`](beet_core::prelude::Value) in its type's own stored form, so
//!   a timeline is read with no world. A field ends at the deepest value
//!   stored as its fields, so `Transform.scale` is a `Vec3` stored whole as
//!   `[x, y, z]`, and `Transform.scale.x` is refused.
//! - **Field views.** A value seen as named parts through its type's
//!   `FieldView` (`beet_core`), each part a field of its own type, is eased
//!   one part alone: `Transform.rotation:z` is a rotation's angle about Z in
//!   degrees, `Quat`'s parts its `EulerDegrees` `x`, `y` and `z` in
//!   `EulerRot::YXZ`, yaw then pitch then roll. A part is eased as given, so a
//!   turn of `0` to `720` passes two full turns, which no ease between two
//!   rotations can, and is composed with the whole field as the scene holds
//!   it then.
//! - **Stored.** A timeline goes through any format beet reads: each edit is
//!   its `target`, the address's [`AddressRoot::Compiled`](beet_core::prelude::AddressRoot::Compiled) text, beside one op
//!   (`set`, `remove`, `insert`, `move`, `ease: {from, to, duration, ease}` or
//!   `call: {duration}`), each time unit suffixed, ie `1.2s`, so an edit reads
//!   as a patch does.
//!
//! ## Sampling
//!
//! - **The sampler.** [`TimelineSampler::new`] reads every edit once over
//!   [`TimelineBodies`], the scene's body and the body of every document an
//!   instance in it shows, its values as [`SampleTypes`] read them. A target
//!   the scene does not hold as the edits before it leave it, a value its type
//!   cannot read, and an ease with nothing between its ends, ie pixels to
//!   percent, are errors as the sampler is made, every one named with its
//!   address and time, never one at a frame.
//! - **A sample.** [`TimelineSampler::sample`] answers a [`TimelineSample`],
//!   the scene's body with each edit begun by then applied in the order it was
//!   made: a patch as [`ResolvedScene`](crate::prelude::ResolvedScene) applies its op, a set merged into its
//!   component by the component's schema, an ease set to its value at that
//!   instant. Seeking back is computing forward from the scene, a body kept
//!   every [`TimelineSampler::KEEP_EVERY`] edits, so a seek replays at most
//!   that many.
//! - **Attributes.** `place/@name` is that element's attribute entity, inserted
//!   where absent and removed by a remove. An attribute has no type, so what
//!   lies between two is the world's [`AttributeInterpolation`], ie
//!   `beet_vector`'s table of svg values, without which it steps.
//! - **Instances.** An edit whose place enters an instance,
//!   `logo/Instance.0>bottom/..`, is sampled over the document that instance
//!   shows, a level at a time, its sample beside the scene's, an instance
//!   the timeline inserted itself included.
//! - **Structure.** An insert, a remove and a move sample as a patch's do, a
//!   remove taking all its removal takes, its children and each relation
//!   linked by spawn (`beet_core`'s `ReflectRelationship`), ie its
//!   attributes and its actions. An instance a run inserts is an insert of
//!   one entity holding its `Instance`, keyed by the run
//!   ([`ScenePatch::spawn_key`](crate::prelude::ScenePatch::spawn_key)),
//!   `logo/~<id>.0`, which no stored patch names, and what the instance
//!   builds is entered through it, `logo/~<id>.0>bottom`.
//! - **Interpolation** is found by [`ReflectInterpolate`], declared
//!   `#[reflect(Interpolate)]` on a type or registered for a foreign one, as
//!   [`TimelinePlugin`] does for bevy's numbers, vectors and rotations, and
//!   `beet_vector`'s `VectorPlugin` for its colors and paints. A type with
//!   none steps, its value the ease's end from its start.
//! - **Shown in a world.** [`TimelineSampler::apply`] shows an instant at a
//!   site, an entity holding an `Activation` or a `TransientScene`, as a scene
//!   load shows a body, from the body last shown there, so hooks run, an
//!   inserted entity spawns, an inserted `Instance` builds, and a seek back
//!   despawns it again. [`TimelineSampler::gone`] answers what the timeline
//!   holds at an instant that the world no longer does, ie a run's removal
//!   no edit records.
//!
//! ## Live
//!
//! A [`Segment`] is one eased change, from one value to another over a span
//! of time, and a [`Track`] every change to one value in the order they
//! start, the newest begun winning and held at its end once over. [`TrackMap`]
//! holds the track of each of many values, keyed by any [`TimelineAddress`],
//! where a part shares its whole value's track as a lane, a part's ease
//! taking over its lane and a whole value's every lane, so a yaw and a pitch
//! eased together compose. A runtime playing changes live, ie
//! `beet_vector`'s `TimelinePlayer`, holds one.
//!
//! ## The edit history
//!
//! A scene editor's edits to a document are a timeline too, in wall time, an
//! [`EditHistory`] on the open scene's host beside its `SceneDocument`.
//!
//! - **Recording.** `SceneDocument::apply` records each edit it commits as
//!   the ops [`SceneDiff`](crate::prelude::SceneDiff) spells between the scene
//!   before and after, at one timestamp, so one edit is one undo however many
//!   fields it wrote. A field view's part is a set of its whole field.
//! - **Undo and redo** move the cursor a timestamp back or forward, the body
//!   sampled there applied as the document's next value, recording nothing.
//!   An edit after an undo drops each timestamp after the cursor.
//! - **The patch layer** is the history at its cursor, since the document
//!   writes what it shows, so an undo to the start leaves the layer as the
//!   session found it.
//! - **Kept** for its session, at most [`EditHistory::KEEP`] timestamps, the
//!   oldest folded into the scene it begins from. A change the diff cannot
//!   spell restarts it at the edited body, and so does a change from
//!   outside, a recompile or a sync, which opens the scene again.
//!
//! ## Installing
//!
//! [`TimelinePlugin`] registers the math types' interpolation and `Quat`'s
//! field view. `ScenePlugin` never installs it, so a runtime sampling no
//! timeline registers none.
mod edit_history;
mod reflect_interpolate;
mod sample_types;
mod segment;
mod timeline;
#[cfg(feature = "std")]
mod timeline_apply;
mod timeline_plugin;
mod timeline_sampler;
mod timeline_serde;
mod track;
mod track_map;
pub use edit_history::*;
pub use reflect_interpolate::*;
pub use sample_types::*;
pub use segment::*;
pub use timeline::*;
pub use timeline_plugin::*;
pub use timeline_sampler::*;
pub use track::*;
pub use track_map::*;
