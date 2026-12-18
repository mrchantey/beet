//! [`WinitPacingPlugin`]: the winit event loop resting while no window
//! exists, as the headless [`WakeRunnerPlugin`] does.
use crate::prelude::*;
use bevy::winit::EventLoopProxyWrapper;
use bevy::winit::UpdateMode;
use bevy::winit::WinitSettings;
use bevy::winit::WinitUserEvent;

/// Paces the winit event loop by what the world holds. With a window it
/// updates continuously, so a scene and its asset loads advance whether or
/// not the window has focus. With none it rests: the next update follows a
/// wake of the world's [`FrameWaker`] (a task waking, a [`RequestFrame`], a
/// request queued from another thread), never closer than a
/// [`frame`](Self::frame) apart, or the [`rest`](Self::rest) heartbeat.
///
/// Bevy's own loop cannot rest windowless unaided: a redraw request reaches
/// only windows, and a continuous loop with no window either spins or, on
/// Wayland and X11, waits for a redraw that never comes. So the waker is
/// forwarded into the loop as winit user events, which bevy's reactive mode
/// answers with an update.
pub struct WinitPacingPlugin {
	/// The minimum time between updates woken while no window exists.
	pub frame: Duration,
	/// The longest time between updates while no window exists.
	pub rest: Duration,
}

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
		let frame = self.frame;
		app.insert_resource(WinitSettings {
			focused_mode: resting,
			unfocused_mode: resting,
		})
		.add_systems(
			Startup,
			move |proxy: Res<EventLoopProxyWrapper>, waker: Res<FrameWaker>| {
				let proxy = (**proxy).clone();
				// ends with the loop, once the proxy refuses
				waker.forward(frame, move || {
					proxy.send_event(WinitUserEvent::WakeUp).is_ok()
				});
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
		);
	}
}
