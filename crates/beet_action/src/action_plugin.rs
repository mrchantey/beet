use crate::prelude::*;
use beet_core::prelude::*;

/// Plugin that registers action control-flow types for world serialization.
///
/// Registers the unit-input instantiations of control-flow components
/// so that action trees can be serialized and deserialized.
#[derive(Default)]
pub struct ActionPlugin;

impl Plugin for ActionPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			CorePlugin,
			// async actions queue work onto the AsyncWorld; without this
			// plugin the runtime never drives them
			AsyncPlugin,
		)>()
		// control-flow types
		.register_type::<ChildError>()
		.register_type::<RunOnReady>()
		.register_type::<CallTrace>()
		.register_type::<BypassErrors>()
		.register_type::<RunningError>()
		.register_type::<BypassRunningErrors>()
		.register_type::<Sequence<(), ()>>()
		.register_type::<RunGroup<(), ()>>()
		.register_type::<InfallibleSequence<(), ()>>()
		.register_type::<Fallback<(), ()>>()
		.register_type::<Parallel<(), ()>>()
		.register_type::<Race<(), ()>>()
		.register_type::<HighestScore<(), ()>>()
		.register_type::<Score>()
		.register_type::<Repeat<(), ()>>()
		.register_type::<RepeatTimes<(), ()>>()
		// the entity an action acts on
		.register_type::<ActionOf>()
		.register_type::<Actions>()
		.register_type::<TargetEntity>()
		// leaf / util actions
		.register_type::<EndWith<Outcome>>()
		.register_type::<Log>()
		// the environment-agnostic drive leaf, the `DifferentialDrive` command it
		// writes onto a driven body (via `ActionOfQuery`), and the typed velocity
		// units its markup fields coerce from.
		.register_type::<SetDrive>()
		.register_type::<DifferentialDrive>()
		.register_type::<DriveForDuration>()
		.register_type::<LinearVelocity>()
		.register_type::<AngularVelocity>()
		.register_type::<SucceedTimes>()
		.register_type::<RunClock>()
		.register_type::<RunLoop>()
		.register_type::<RunNext>()
		.register_type::<NoInterrupt>()
		.install_types::<RunPlugin>();
		// the behavior-tree leaf every `RunScript` is where scripting is built
		// in, `RunScript` itself being core data
		#[cfg(feature = "scripting")]
		app.register_type::<ScriptConfig>()
			.register_type::<OutcomeScript<Value, Value>>()
			.register_type::<RunScript>()
			.register_required_components::<RunScript, OutcomeScript>();
	}
}

/// Runs an action's calls: the clock every run reads, the global entity's
/// where none is above it, and ending the runs due.
#[derive(Default)]
pub struct RunPlugin;

impl Plugin for RunPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(CorePlugin, AsyncPlugin)>()
			.add_message::<RequestFrame>()
			.add_systems(Update, RunClock::advance.in_set(RunClockSet))
			.add_plugins(running_plugin::<(), Outcome>);
		app.world_mut().global_mut().insert(RunClock::default());
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	// beet_core's, not this crate's own test helpers the prelude also reaches
	use beet_core::prelude::test_ext;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((
			MinimalPlugins,
			AsyncPlugin,
			TemplatePlugin,
			ActionPlugin,
		))
		.unwrap();
	}
}
