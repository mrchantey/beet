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
/// is whole, so a name nobody registers is a mistake there, or one of a feature
/// the build leaves out. A runtime that leaves types out on purpose, a deployed
/// one and one whose diagnostics report the same (`--watch`) hold none and stay
/// silent. What was read from no document, ie a compiled record alone, has no
/// place to name and is left out.
#[derive(Debug, Default, Resource)]
pub struct UnregisteredReport {
	/// The binary, which knows what its other builds have.
	registration: Option<CrateRegistration>,
	messages: Mutex<Vec<String>>,
	log: MistakeLog,
}

impl UnregisteredReport {
	/// A report of a runtime of the binary `registration`.
	pub fn new(registration: CrateRegistration) -> Self {
		Self {
			registration: Some(registration),
			..default()
		}
	}

	/// Warn through `log`.
	pub fn with_log(mut self, log: MistakeLog) -> Self {
		self.log = log;
		self
	}

	/// Warn that `name`, written at `position`, is nothing `registry` knows,
	/// unless this has: once for a name of a feature the build leaves out,
	/// wherever else it is written, since no place of it is a mistake.
	pub(super) fn report(
		&self,
		registry: &TypeRegistry,
		name: &str,
		position: &SourcePosition,
	) {
		let registration = self.registration.as_ref();
		let message = Self::message(registry, registration, name);
		let known = registration.is_some_and(|build| {
			build.left_out().any(|(_, left)| left == name)
		});
		let warning = format!("{position}: {message}");
		let mut reported = self
			.messages
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner());
		if !reported.iter().any(|reported| match known {
			true => reported.ends_with(&message),
			false => *reported == warning,
		}) {
			self.log.say(Mistake::Warn(warning.clone()));
			reported.push(warning);
		}
	}

	/// The refusal of `name`, nothing `registry` knows: the name it most likely
	/// misspells, or how to have a build that knows it, of those `registration`
	/// names ([`CrateRegistration::left_out`]), else that either may be so.
	pub fn message(
		registry: &TypeRegistry,
		registration: Option<&CrateRegistration>,
		name: &str,
	) -> String {
		let lacks =
			format!("this runtime has no `{name}`, so it does nothing here");
		let left_out = || {
			registration
				.into_iter()
				.flat_map(CrateRegistration::left_out)
		};
		let Some(meant) = registry
			.iter()
			.filter(|registration| NameKind::of(registration).is_some())
			.map(|registration| {
				registration.type_info().type_path_table().short_path()
			})
			.chain(left_out().map(|(_, known)| known))
			.xmap(|known| str_ext::closest(name, known))
		else {
			return format!(
				"{lacks}: it may be misspelled, or this build may not know it"
			);
		};
		// how to have it, where another build does
		let needs = left_out().find(|(_, known)| *known == meant).zip(registration).map(
			|((feature, _), build)| {
				format!(
					"needs the feature `{feature}`, which this build leaves out, and `{}` builds one with it",
					build.cargo_install(&[feature.into()])
				)
			},
		);
		match (needs, meant == name) {
			(Some(needs), true) => {
				format!("{lacks}. The name is right: it {needs}")
			}
			(Some(needs), false) => {
				format!("{lacks}, did you mean `{meant}`? It {needs}")
			}
			(None, _) => format!("{lacks}, did you mean `{meant}`?"),
		}
	}

	/// Each warning given, in order.
	pub fn messages(&self) -> Vec<String> {
		self.messages
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
			.clone()
	}
}

#[cfg(all(test, feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Signpost;

	/// A binary with a `lamps` feature it may leave out.
	fn binary() -> CrateRegistration {
		CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
			.with_graph(&[("default", &["net"]), ("net", &[]), ("lamps", &[])])
			.with_feature("net")
			.with_names("lamps Lantern Candle")
	}

	/// A name is told apart by what is known of it: one misspelled, one of a
	/// feature the build leaves out, both at once, and one nothing knows.
	#[beet_core::test]
	fn tells_a_misspelling_from_a_feature_left_out() {
		let world = ScenePlugin::world();
		let types = world.resource::<AppTypeRegistry>();
		types.write().register::<Signpost>();
		let binary = binary();
		let message = |build: &CrateRegistration, name: &str| {
			UnregisteredReport::message(&types.read(), Some(build), name)
		};
		message(&binary, "Signpst").xpect_eq(
			"this runtime has no `Signpst`, so it does nothing here, did you mean `Signpost`?",
		);
		message(&binary, "Lantern").xpect_eq(
			"this runtime has no `Lantern`, so it does nothing here. The name is right: it needs the feature `lamps`, which this build leaves out, and `cargo install --locked app --features=lamps` builds one with it",
		);
		message(&binary, "Lantrn").xpect_eq(
			"this runtime has no `Lantrn`, so it does nothing here, did you mean `Lantern`? It needs the feature `lamps`, which this build leaves out, and `cargo install --locked app --features=lamps` builds one with it",
		);
		let unknown = "this runtime has no `Zeppelin`, so it does nothing here: it may be misspelled, or this build may not know it";
		message(&binary, "Zeppelin").xpect_eq(unknown);
		UnregisteredReport::message(&types.read(), None, "Zeppelin")
			.xpect_eq(unknown);
	}

	/// What `report` says of `source`, read twice.
	fn reported(report: UnregisteredReport, source: &str) -> Vec<String> {
		let mut world = ScenePlugin::world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Signpost>();
		world.insert_resource(report);
		for _ in 0..2 {
			let source = DocParsers::of(&world)
				.read(
					&MediaBytes::new_bsx(source),
					Some(&fwd_path!("main.bsx")),
				)
				.unwrap();
			DynamicTemplate::read(&world, source).unwrap();
		}
		world.resource::<UnregisteredReport>().messages()
	}

	/// A name of a feature the build leaves out is no mistake of the places it
	/// is written in, so it is reported once for them all.
	#[beet_core::test]
	fn reports_a_feature_left_out_once() {
		let messages = reported(
			UnregisteredReport::new(binary()),
			"<Lantern/>\n<Lantern/>\n<Signpst/>\n<Signpst/>",
		);
		messages.len().xpect_eq(3);
		messages
			.iter()
			.filter(|message| message.contains("`lamps`"))
			.count()
			.xpect_eq(1);
	}

	/// A mistyped name is reported once however often its document is read,
	/// beside the one it means and where it is written, and by no world
	/// holding no report.
	#[beet_core::test]
	fn reports_a_mistyped_name_once() {
		reported(default(), "<Signpost/>\n<Signpst/>").xpect_eq(vec![
			"main.bsx:2:1: this runtime has no `Signpst`, so it does \
				 nothing here, did you mean `Signpost`?"
				.to_string(),
		]);
	}
}
