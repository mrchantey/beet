//! [`UnregisteredReport`]: telling whoever wrote a document of a name in it
//! that nothing registers.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::reflect::TypeRegistry;

/// Warns of each name a document holds that nothing registers, once per place
/// it is written, ie `<Rout>` for `<Route>`: the document loads all the same,
/// so a mistyped tag otherwise does nothing and says nothing.
///
/// Held by a world whose person wrote the documents it loads and whose runtime
/// is whole, so a name nobody registers is a mistake there. A runtime that
/// leaves types out on purpose, a deployed one and one whose diagnostics
/// report the same (`--watch`) hold none and stay silent. What was read from
/// no document, ie a compiled record alone, has no place to name and is left
/// out.
#[derive(Debug, Default, Resource)]
pub struct UnregisteredReport(Mutex<Vec<String>>);

impl UnregisteredReport {
	/// Warn that `name`, written at `position`, is nothing `registry` knows,
	/// unless this has.
	pub(super) fn report(
		&self,
		registry: &TypeRegistry,
		name: &str,
		position: &SourcePosition,
	) {
		let meant = Self::meant(registry, name);
		let message = format!(
			"{position}: this runtime has no `{name}`, so it does nothing here{meant}"
		);
		let mut reported = self
			.0
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner());
		if !reported.contains(&message) {
			warn!("{message}");
			reported.push(message);
		}
	}

	/// What follows the refusal of `name`: the name `registry` knows that it
	/// most likely misspells, ie `` , did you mean `Route`? ``, empty where
	/// none is close.
	pub fn meant(registry: &TypeRegistry, name: &str) -> String {
		registry
			.iter()
			.filter(|registration| NameKind::of(registration).is_some())
			.map(|registration| {
				registration.type_info().type_path_table().short_path()
			})
			.xmap(|known| str_ext::closest(name, known))
			.map(|known| format!(", did you mean `{known}`?"))
			.unwrap_or_default()
	}

	/// Each warning given, in order.
	pub fn messages(&self) -> Vec<String> {
		self.0
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
			.clone()
	}
}

#[cfg(all(test, feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use alloc::sync::Arc;
	use beet_core::prelude::*;

	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Signpost;

	/// A mistyped name is reported once however often its document is read,
	/// beside the one it means and where it is written, and by no world
	/// holding no report.
	#[beet_core::test]
	fn reports_a_mistyped_name_once() {
		let mut world = ScenePlugin::world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Signpost>();
		world.init_resource::<UnregisteredReport>();
		for _ in 0..2 {
			let source = DocParsers::of(&world)
				.read(
					&MediaBytes::new_bsx("<Signpost/>\n<Signpst/>"),
					Some(&fwd_path!("main.bsx")),
				)
				.unwrap();
			DynamicTemplate::read(&world, Arc::new(source)).unwrap();
		}
		world
			.resource::<UnregisteredReport>()
			.messages()
			.xpect_eq(vec![
				"main.bsx:2:1: this runtime has no `Signpst`, so it does \
				 nothing here, did you mean `Signpost`?"
					.to_string(),
			]);
	}
}
