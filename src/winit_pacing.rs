//! [`WinitPacingPlugin`]: the winit event loop resting while no window
//! exists, as the headless [`WakeRunnerPlugin`] does.
use crate::prelude::*;
use bevy::app::MainScheduleOrder;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::winit::EventLoopProxyWrapper;
use bevy::winit::UpdateMode;
use bevy::winit::WinitSettings;
use bevy::winit::WinitUserEvent;

/// Paces the winit event loop by what the world holds. With a window it
/// updates continuously, so a scene and its asset loads advance whether or
/// not the window has focus. With none it rests as the headless runner does
/// ([`WakeRunnerPlugin::rest`]): after each update it polls the world's woken
/// tasks at once and serves the requests they queue, until a
/// [`frame`](Self::frame) after a wake (a task waking, a [`RequestFrame`], a
/// request queued from another thread) or the [`rest`](Self::rest)
/// heartbeat, then wakes the loop for the next update.
///
/// So a task's sequential awaits cost what their work costs, as under the
/// headless runner, where a loop woken for an update per await pays a frame
/// for each.
///
/// Bevy's own loop cannot rest windowless unaided: a redraw request reaches
/// only windows, and a continuous loop with no window either spins or, on
/// Wayland and X11, waits for a redraw that never comes. So the rest ends by
/// sending the loop a winit user event, which bevy's reactive mode answers
/// with an update.
pub struct WinitPacingPlugin {
	/// The minimum time between updates woken while no window exists.
	pub frame: Duration,
	/// The longest time between updates while no window exists.
	pub rest: Duration,
}

/// Runs after [`Last`]: the windowless rest, once every system of the update
/// has written its wakes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
struct WindowlessRest;

impl WinitPacingPlugin {
	/// Pacing woken updates at most every `frame`, resting as long as the
	/// headless runner does.
	pub fn new(frame: Duration) -> Self {
		Self {
			frame,
			rest: WakeRunnerPlugin::REST,
		}
	}

	/// Bevy's update mode for a world with or without a window.
	fn update_mode(&self, windowed: bool) -> UpdateMode {
		match windowed {
			true => UpdateMode::Continuous,
			false => UpdateMode::Reactive {
				wait: self.rest,
				react_to_device_events: false,
				react_to_user_events: true,
				react_to_window_events: true,
			},
		}
	}
}

impl Plugin for WinitPacingPlugin {
	fn build(&self, app: &mut App) {
		let resting = self.update_mode(false);
		let windowed = self.update_mode(true);
		let runner = WakeRunnerPlugin {
			frame: self.frame,
			rest: self.rest,
			parallel: false,
		};
		app.insert_resource(WinitSettings {
			focused_mode: resting,
			unfocused_mode: resting,
		})
		.init_schedule(WindowlessRest)
		.add_systems(
			First,
			// a wake before this update is answered by it
			|waker: Option<Res<FrameWaker>>| {
				if let Some(waker) = waker {
					waker.clear();
				}
			},
		)
		.add_systems(
			Last,
			move |windows: Query<(), With<Window>>,
			      mut settings: ResMut<WinitSettings>| {
				let mode = match windows.is_empty() {
					true => resting,
					false => windowed,
				};
				if settings.focused_mode != mode {
					settings.focused_mode = mode;
					settings.unfocused_mode = mode;
				}
			},
		)
		.add_systems(WindowlessRest, move |world: &mut World| {
			if world
				.query_filtered::<(), With<Window>>()
				.iter(world)
				.next()
				.is_some()
			{
				return;
			}
			let start = world
				.resource::<Time<Real>>()
				.last_update()
				.unwrap_or_else(Instant::now);
			runner.rest(world, start);
			// refused only once the loop has ended
			world
				.resource::<EventLoopProxyWrapper>()
				.send_event(WinitUserEvent::WakeUp)
				.ok();
		})
		.world_mut()
		.resource_mut::<MainScheduleOrder>()
		.insert_after(Last, WindowlessRest);
	}
}
