//! Voice on and off: [`VoiceState`] on a thread's canonical window, flipped
//! from any window of the thread.
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Whether voice is on in a thread, and whether its person's microphone is
/// muted: live state on the thread's canonical window, never part of a
/// record, so window sync never carries it. The words are the
/// [`realtime`](crate::realtime) module's.
///
/// Read and flipped from any window, a page's included, through the thread
/// rather than the window: [`VoiceState::set`] and [`VoiceState::set_muted`],
/// or the events [`SetVoice`] and [`SetMuted`].
#[derive(Debug, Default, Clone, PartialEq, Component, Get)]
pub struct VoiceState {
	/// Whether voice is on.
	on: bool,
	/// Whether the person's microphone is muted.
	muted: bool,
	/// The person who turned voice on, the author of what is said into the
	/// microphone; the thread's first User actor when none was named.
	person: Option<ActorId>,
}

/// Turn voice on or off in the thread of the window `entity`, as
/// [`VoiceState::set`] does, raising a refusal through the command error
/// handler.
#[derive(Debug, Clone, EntityEvent)]
pub struct SetVoice {
	/// Any window of the thread.
	pub entity: Entity,
	/// Whether voice is on.
	pub on: bool,
	/// The person flipping it, else the thread's first User actor.
	pub actor: Option<ActorId>,
}

/// Mute or open the microphone in the thread of the window `entity`, as
/// [`VoiceState::set_muted`] does.
#[derive(Debug, Clone, EntityEvent)]
pub struct SetMuted {
	/// Any window of the thread.
	pub entity: Entity,
	/// Whether the microphone is muted.
	pub muted: bool,
}

/// The params turning voice on as a thread is entered: `--voice` on a
/// [`RunThread`]'s start request, or a page's `voice` request param on a
/// held thread ([`PageWindow`]). A [`ThreadRoute`] takes none, since nobody
/// is there to speak.
#[derive(Debug, Default, Clone, Reflect)]
pub struct VoiceParams {
	/// Turn voice on.
	pub voice: bool,
}

impl VoiceState {
	/// Turn voice on or off in the thread of `window`, any of its windows,
	/// by `actor`, else the thread's first User actor: the thread's
	/// canonical window's state flipped and a [`VoiceOpened`] or
	/// [`VoiceClosed`] log posted by them, the agents' connections opened
	/// and primed, or closed. Setting what already holds changes nothing.
	///
	/// ## Errors
	///
	/// Errors when the thread has no canonical window, or no person to
	/// author the flip.
	pub fn set(
		world: &mut World,
		window: Entity,
		on: bool,
		actor: Option<ActorId>,
	) -> Result {
		let canonical = Self::canonical(world, window)?;
		let current = world.get::<Self>(canonical).cloned().unwrap_or_default();
		if current.on == on {
			return Ok(());
		}
		let thread = world
			.get::<Thread>(canonical)
			.ok_or_else(|| bevyhow!("the window {canonical} is no thread"))?
			.id();
		let mut records =
			world.get_mut::<ThreadRecords>(canonical).ok_or_else(|| {
				bevyhow!("the window {canonical} holds no records")
			})?;
		let person = records.author(actor.as_ref())?;
		records.upsert_post(match on {
			true => Post::new_log(person.clone(), thread, &VoiceOpened {})?,
			false => Post::new_log(person.clone(), thread, &VoiceClosed {})?,
		});
		world.entity_mut(canonical).insert(Self {
			on,
			person: on.then_some(person),
			..current
		});
		match on {
			true => RealtimeCall::open_all(world, canonical),
			false => {
				RealtimeCall::close_all(world, canonical);
				Ok(())
			}
		}
	}

	/// Mute or open the person's microphone in the thread of `window`, any
	/// of its windows, on its agents' open connections at once.
	///
	/// ## Errors
	///
	/// Errors when the thread has no canonical window.
	pub fn set_muted(world: &mut World, window: Entity, muted: bool) -> Result {
		let canonical = Self::canonical(world, window)?;
		let current = world.get::<Self>(canonical).cloned().unwrap_or_default();
		world
			.entity_mut(canonical)
			.insert(Self { muted, ..current });
		RealtimeCall::mute_all(world, canonical, muted);
		Ok(())
	}

	/// Whether voice is on in the thread whose canonical window is `window`.
	pub fn is_on(world: &World, window: Entity) -> bool {
		world.get::<Self>(window).is_some_and(|state| state.on)
	}

	/// The canonical window of the thread `window` is a window of: itself
	/// when it holds behavior.
	fn canonical(world: &mut World, window: Entity) -> Result<Entity> {
		let id = world
			.get::<Thread>(window)
			.ok_or_else(|| bevyhow!("the entity {window} is no thread window"))?
			.id();
		world
			.with_state::<ThreadWindows, _>(|windows| {
				match windows.holds_behavior(window) {
					true => Some(window),
					false => windows.canonical(id, window),
				}
			})
			.ok_or_else(|| {
				bevyhow!(
					"the thread {id} has no canonical window: voice belongs \
					 to a thread's behavior, and none is running"
				)
			})
	}

	/// Turn voice on as `window`'s thread is entered for `parts`, when it
	/// asks by [`VoiceParams`].
	///
	/// ## Errors
	///
	/// Errors as [`Self::set`] does, or when the params fail to parse.
	pub(crate) fn enter(
		world: &mut World,
		window: Entity,
		parts: &RequestParts,
	) -> Result {
		match parts.parse_params::<VoiceParams>()?.voice {
			true => Self::set(world, window, true, None),
			false => Ok(()),
		}
	}
}

/// Flip the voice of [`SetVoice`]'s thread.
pub(crate) fn set_voice(ev: On<SetVoice>, mut commands: Commands) {
	let SetVoice { entity, on, actor } = ev.event().clone();
	commands.queue(move |world: &mut World| {
		if let Err(err) = VoiceState::set(world, entity, on, actor) {
			world.handle_command_error::<SetVoice>(err);
		}
	});
}

/// Mute or open the microphone of [`SetMuted`]'s thread.
pub(crate) fn set_muted(ev: On<SetMuted>, mut commands: Commands) {
	let SetMuted { entity, muted } = ev.event().clone();
	commands.queue(move |world: &mut World| {
		if let Err(err) = VoiceState::set_muted(world, entity, muted) {
			world.handle_command_error::<SetMuted>(err);
		}
	});
}

#[cfg(all(test, feature = "agent"))]
mod test {
	use crate::prelude::*;
	use crate::realtime::realtime_streamer::voice_test::*;
	use crate::types::hold_thread::held_test::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A person's mute holds their microphone closed across a turn, so
	/// nothing they say lands until they open it.
	#[beet_core::test]
	async fn a_muted_person_is_not_heard() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Reply("hi".into()),
			]),
		)
		.await;
		app.update();
		let window = window(app.world_mut());
		VoiceState::set_muted(app.world_mut(), window, true).unwrap();
		let done = start(&mut app, root, true);
		pump_until(&mut app, "connected", |world| heard(world).len() >= 3);
		pump_for(&mut app, Duration::from_millis(50));
		said(app.world_mut()).xpect_eq(vec!["system: be brief".to_string()]);
		VoiceState::set_muted(app.world_mut(), window, false).unwrap();
		pump_until(&mut app, "finished", |_| done.get());
		said(app.world_mut()).xpect_eq(
			["system: be brief", "person: hello", "agent: hi"]
				.map(String::from)
				.to_vec(),
		);
		heard(app.world_mut())[2..].to_vec().xpect_eq(
			["muted", "open", "muted", "create", "open"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A flip to what already holds changes nothing, and a thread with no
	/// person to author it, or no behavior to speak, is refused.
	#[beet_core::test]
	async fn refuses_a_flip_nobody_can_make() {
		let store = BlobStore::temp();
		let (mut app, root) =
			spoken(&store, &chat(1), MockRealtime::default()).await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "connected", |world| heard(world).len() >= 2);
		let window = window(app.world_mut());
		VoiceState::set(app.world_mut(), window, true, None).unwrap();
		flips(app.world_mut())
			.xpect_eq(vec!["person: voice_opened".to_string()]);
		VoiceState::set(
			app.world_mut(),
			window,
			false,
			Some(actor_id!("nobody")),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("nobody");
		done.get().xpect_false();

		let mut world = ThreadPlugin::world();
		let idle = world
			.spawn((Thread::default(), children![Actor::user()]))
			.id();
		ThreadRecords::reduce_now(&mut world);
		VoiceState::set(&mut world, idle, true, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("no canonical window");
	}
}
