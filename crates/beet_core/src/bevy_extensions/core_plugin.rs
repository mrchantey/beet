//! [`CorePlugin`], the base every beet runtime builds on.

use crate::prelude::*;

/// The base every beet runtime builds on, so a plugin needing it installs it
/// first: `app.install_types::<CorePlugin>()`, idempotent.
///
/// - Spawns the global entity ([`World::global`]), the outermost scope every
///   [`AncestorQuery`] lineage ends at. A world without it panics on the first
///   read, naming this plugin.
/// - Registers the minimal Bevy types every world shares: [`Name`] (so
///   `<Name("x")>` resolves as a BSX tag and serde round-trips entity names),
///   the hierarchy relationship ([`ChildOf`], [`Children`]) and the
///   membership one ([`Group`], [`MemberOf`], [`Members`]).
/// - Inserts [`DefIds`], every stored type's def id, read wherever a world
///   names a type in a scene body, holding the lexicon authority each
///   [`CrateRegistration`] declares.
/// - Marks the bevy clocks [`Derived`](ReflectDerived), the one place a
///   foreign type can carry the mark, so no dump site has to remember to deny
///   them.
#[derive(Default)]
pub struct CorePlugin;

impl Plugin for CorePlugin {
	fn build(&self, app: &mut App) {
		IsGlobal::init(app.world_mut());
		// a registration spawned before this plugin is read in here, every
		// later one by its insert hook
		if !app.world().contains_resource::<DefIds>() {
			let def_ids = DefIds::of_world(app.world_mut());
			app.insert_resource(def_ids);
		}
		app.register_type::<Name>()
			.register_type::<ChildOf>()
			.register_type_data::<ChildOf, ReflectRelationship>()
			.register_type::<Children>()
			// ordered membership, the hierarchy's sibling axis
			.register_type::<Group>()
			.register_type::<MemberOf>()
			.register_type::<Members>()
			// the clocks advance every frame and are never authored content, so
			// they are marked once here rather than denied at each dump site.
			.register_type::<Time>()
			.register_type_data::<Time, ReflectDerived>()
			.register_type::<Time<Real>>()
			.register_type_data::<Time<Real>, ReflectDerived>()
			.register_type::<Time<Virtual>>()
			.register_type_data::<Time<Virtual>, ReflectDerived>()
			.register_type::<Time<Fixed>>()
			.register_type_data::<Time<Fixed>, ReflectDerived>();
	}
}
