//! [`SurfaceRules`], the rule set a surface's pages resolve through wherever
//! the surface sits.
use beet_core::prelude::*;

/// On a surface, the entity whose [`RuleSet`](crate::prelude::RuleSet) every
/// page shown there resolves through, laid over the global one and beneath
/// the pages' own scopes, ie the bindings of the keyboard it is worked by.
///
/// A surface is often no ancestor of the page it shows, ie a terminal's window,
/// so its rules are reached by the page's
/// [`SurfaceRef`](crate::prelude::SurfaceRef). One rule set serves every
/// surface naming it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct SurfaceRules(#[entities] pub Entity);

#[cfg(all(test, feature = "serde"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	token!(Bound, u32);

	/// Two pages of one world, each on its own surface: only the one whose
	/// surface names the rules reads them, over the global rules and under its
	/// own scope's.
	#[beet_core::test]
	fn reaches_the_pages_of_its_surface_alone() {
		let mut world = CorePlugin::world();
		let rules =
			|value: u32| RuleSet::new(Rule::new().with_value(Bound, value));
		world.global_mut().insert(rules(1));
		let shipped = world.spawn(rules(2)).id();
		let mut page = |is_ruled: bool| {
			let surface = world.spawn_empty().id();
			if is_ruled {
				world.entity_mut(surface).insert(SurfaceRules(shipped));
			}
			world.spawn((SurfaceRef(surface), rsx! { <p/> })).id()
		};
		let [on_ruled, on_plain, scoped] = [true, false, true].map(&mut page);
		world.entity_mut(scoped).insert(rules(3));
		world.with_state::<RuleSetQuery, _>(|query| {
			[on_ruled, on_plain, scoped]
				.map(|page| query.resolve(page, Bound, &mut default()))
				.xpect_eq([Some(2), Some(1), Some(3)]);
		});
	}
}
