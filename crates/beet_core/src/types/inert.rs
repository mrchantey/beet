//! [`Inert`]: a subtree that renders but does not behave.
use crate::prelude::*;

/// Stops this entity's subtree behaving while it still renders, HTML's word
/// for it: resolved by ancestry, so one world holds an inert subtree beside
/// running ones.
///
/// It gates the ways an action starts unasked, each through [`InertQuery`]
/// and nowhere else: the load verb (`CallOnReady`), the start verb
/// (`CallOnStart`) and an input event reaching a handler (a `bx:on<event>`
/// script). An explicit call still runs, since it is deliberate. A plain
/// system is not reached and keeps running unless it filters on the marker.
///
/// A render only build inserts it on its root (`check`, `export-static`, the
/// wasm Worker), as does the scene editor on the preview it takes input on as
/// selection.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = World::new();
/// let root = world.spawn(Inert).id();
/// let child = world.spawn(ChildOf(root)).id();
/// world
/// 	.run_system_once(move |inert: InertQuery| inert.is_inert(child))
/// 	.unwrap()
/// 	.xpect_true();
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct Inert;

/// Whether an entity is [`Inert`], by ancestry: the one question every gate
/// asks.
#[derive(SystemParam)]
pub struct InertQuery<'w, 's> {
	ancestors: Query<'w, 's, &'static ChildOf>,
	inert: Query<'w, 's, (), With<Inert>>,
}

impl InertQuery<'_, '_> {
	/// Whether `entity` or an ancestor carries [`Inert`].
	pub fn is_inert(&self, entity: Entity) -> bool {
		self.ancestors
			.iter_ancestors_inclusive(entity)
			.any(|entity| self.inert.contains(entity))
	}
}
