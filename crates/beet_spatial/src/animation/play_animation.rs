use super::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::animation::RepeatAnimation;
use bevy::prelude::*;
use core::time::Duration;

pub(super) const DEFAULT_ANIMATION_TRANSITION: Duration =
	Duration::from_millis(250);

/// Play an animation on the target when this action runs, then pass.
///
/// ## Errors
/// Errors if no [`AnimationPlayer`] could be resolved on the target.
#[action]
#[derive(Debug, Component, Reflect)]
#[reflect(Default, Component)]
pub fn PlayAnimation(
	/// Path to the animation clip, resolved to a graph node index against the
	/// target's [`AnimationGraphClips`] when the action runs.
	#[field]
	clip: SmolStr,
	/// Trigger once again if the animation is already playing
	#[field]
	trigger_if_playing: bool,
	/// Amount of times to repeat the animation.
	#[field]
	repeat: RepeatAnimation,
	/// The crossfade duration, ie the duration before previous animation
	/// end to start the next one. Defaulted rather than derived: a zero
	/// crossfade snaps the idle<->walk switch instead of blending it.
	#[field(default = DEFAULT_ANIMATION_TRANSITION)]
	transition_duration: Duration,
	cx: In<ActionContext>,
	graph_clips: Query<&AnimationGraphClips>,
	mut targets: ActionOfQuery<(
		&mut AnimationPlayer,
		&mut AnimationTransitions,
	)>,
) -> Result<Outcome> {
	// resolve the clip path to a node index before borrowing the player mutably
	let target = targets.entity(cx.id());
	let animation = graph_clips.get(target)
		.map_err(|_| bevyhow!("PlayAnimation on {} has no AnimationGraphClips on its target root {target}; build the graph with AnimationGraphClips::build/<CreateAnimationGraph>", cx.id()))?
		.index(&clip)
		.ok_or_else(|| bevyhow!("clip `{clip}` is not in the target's AnimationGraph"))?;
	let (mut player, mut transitions) = targets.get_descendent_mut(cx.id())?;

	if !player.is_playing_animation(animation) || trigger_if_playing {
		transitions
			.play(&mut player, animation, transition_duration)
			.set_repeat(repeat);
	}
	Outcome::PASS.xok()
}

impl PlayAnimation {
	/// Create a new [`PlayAnimation`] action for the clip at `clip`.
	pub fn new(clip: impl Into<SmolStr>) -> Self {
		Self {
			clip: clip.into(),
			..Default::default()
		}
	}
	/// Lerps into this animation over this duration.
	pub fn with_transition_duration(mut self, duration: Duration) -> Self {
		self.transition_duration = duration;
		self
	}
	/// Repeat the animation a set number of times.
	pub fn repeat(mut self, repeat: RepeatAnimation) -> Self {
		self.repeat = repeat;
		self
	}
	/// Repeat the animation forever.
	pub fn repeat_forever(mut self) -> Self {
		self.repeat = RepeatAnimation::Forever;
		self
	}
	/// Trigger the animation even if it is already playing.
	pub fn trigger_if_playing(mut self) -> Self {
		self.trigger_if_playing = true;
		self
	}
}

/// Convenience system to create an [`AnimationPlayer`] from a clip, exposing the
/// clip under the path `"test"` via [`AnimationGraphClips`] so the new clip-path
/// resolution flow can be driven in tests.
#[cfg(test)]
pub(crate) fn clip_to_player(
	clip: In<AnimationClip>,
	mut commands: Commands,
	mut animations: ResMut<Assets<AnimationClip>>,
	mut graphs: ResMut<Assets<AnimationGraph>>,
) -> (Entity, AnimationNodeIndex) {
	let (graph, animation_index) =
		AnimationGraph::from_clip(animations.add(clip.0));
	let graph_clips = AnimationGraphClips::new(
		[(SmolStr::new("test"), animation_index)]
			.into_iter()
			.collect(),
	);

	let player_entity = commands
		.spawn((
			AnimationGraphHandle(graphs.add(graph)),
			AnimationPlayer::default(),
			AnimationTransitions::new(),
			graph_clips,
		))
		.id();
	(player_entity, animation_index)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use bevy::animation::AnimationEvent;
	use bevy::prelude::*;

	#[derive(Clone, AnimationEvent)]
	struct ExampleEvent(u32);

	fn setup() -> (App, Store<Vec<u32>>, Entity, AnimationNodeIndex) {
		let store = Store::default();
		let mut app = App::new();
		app.add_plugins((
			AssetPlugin::default(),
			AnimationPlugin,
			ActionPlugin,
		))
		.init_resource::<Time>()
		.add_observer(move |foo: On<ExampleEvent>| {
			store.push(foo.0);
		})
		.run_once();

		let mut clip = AnimationClip::default();
		// animation.set_duration(2.0);

		clip.add_event(0.0, ExampleEvent(0));
		clip.add_event(1.0, ExampleEvent(1));
		clip.add_event(2.0, ExampleEvent(2));
		clip.add_event(3.0, ExampleEvent(3));
		let (entity, index) = app
			.world_mut()
			.run_system_cached_with(clip_to_player, clip)
			.unwrap();

		(app, store, entity, index)
	}

	#[beet_core::test]
	fn animation_basics() {
		let (mut app, store, entity, index) = setup();
		app.world_mut()
			.entity_mut(entity)
			.get_mut::<AnimationPlayer>()
			.unwrap()
			.play(index)
			.repeat();
		store.get().xpect_empty();
		app.update();
		store.get().xpect_empty();
		app.update_with_millis(1);
		store.get().xpect_eq(vec![0]);
		app.update_with_secs(1);
		store.get().xpect_eq(vec![0, 1]);
		app.update_with_secs(1);
		store.get().xpect_eq(vec![0, 1, 2]);
		app.update_with_secs(1);
		store.get().xpect_eq(vec![0, 1, 2, 3, 0]);
	}

	#[beet_core::test]
	fn works() {
		let (mut app, store, entity, _index) = setup();

		app.world_mut()
			.spawn((ChildOf(entity), PlayAnimation::new("test")))
			.call_blocking::<(), Outcome>(())
			.unwrap();
		store.get().xpect_empty();
		app.update();
		store.get().xpect_empty();
		app.update_with_millis(1);
		store.get().xpect_eq(vec![0]);
		app.update_with_secs(1);
		store.get().xpect_eq(vec![0, 1]);
		app.update_with_secs(1);
		store.get().xpect_eq(vec![0, 1, 2]);
		app.update_with_secs(1);
		store.get().xpect_eq(vec![0, 1, 2, 3]);
	}

	// integration test mirroring the hello_animation example tree
	// (without TriggerOnAnimationEnd to keep the test bounded).
	// Sequence → Sequence(Idle) → PlayAnimation
	#[beet_core::test]
	async fn example_tree_plays_animation() {
		let (mut app, store, target, _index) = setup();

		app.world_mut().entity_mut(target).with_children(|builder| {
			builder.spawn((Sequence::new(), children![(
				Sequence::new(),
				children![PlayAnimation::new("test")],
			)]));
		});

		let behavior = app
			.world()
			.entity(target)
			.get::<Children>()
			.unwrap()
			.iter()
			.next()
			.unwrap();

		// drive the tree to completion using the async polling path
		app.world_mut()
			.entity_mut(behavior)
			.call::<(), Outcome>(())
			.await
			.unwrap();

		// animation transition has been kicked off; advance time and confirm
		// the animation events have started firing
		app.update_with_millis(1);
		store.get().xpect_eq(vec![0]);
	}

	#[beet_core::test]
	fn default_keeps_crossfade() {
		// a markup `<PlayAnimation clip=.../>` builds via reflect `Default`; it must
		// carry the crossfade duration or the idle<->walk switch snaps. Guards the
		// regression where a derived `Default` left `transition_duration` at zero.
		(super::DEFAULT_ANIMATION_TRANSITION > core::time::Duration::ZERO)
			.xpect_true();
		PlayAnimation::default()
			.transition_duration
			.xpect_eq(super::DEFAULT_ANIMATION_TRANSITION);
		PlayAnimation::new("x")
			.transition_duration
			.xpect_eq(super::DEFAULT_ANIMATION_TRANSITION);
	}
}
