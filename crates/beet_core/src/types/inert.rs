//! [`Inert`]: a subtree that renders but does not behave.
use crate::prelude::*;

/// Stops this entity's subtree behaving while it still renders, HTML's word
/// for it: resolved by ancestry, so one world holds an inert subtree beside
/// running ones.
///
/// It gates the ways an action starts unasked, each asking
/// `AncestorQuery<(), With<Inert>>::contains` and nothing else: the load verb
/// (`CallOnReady`), the start verb (`CallOnStart`) and an input event reaching
/// a handler (a `bx:on<event>` script). An explicit call still runs, since it
/// is deliberate. A plain system is not reached and keeps running unless it
/// filters on the marker.
///
/// A render only build inserts it on its root (`check`, `export-static`, the
/// wasm Worker), as does the scene editor on the preview it takes input on as
/// selection.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = CorePlugin::world();
/// let root = world.spawn(Inert).id();
/// let child = world.spawn(ChildOf(root)).id();
/// world
/// 	.run_system_once(move |inert: AncestorQuery<(), With<Inert>>| {
/// 		inert.contains(child)
/// 	})
/// 	.unwrap()
/// 	.xpect_true();
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Inert;
