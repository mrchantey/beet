//! [`WinitPacingPlugin`]: the winit event loop resting while nothing it shows
//! moves, as the headless [`WakeRunnerPlugin`] does.
use crate::prelude::*;
use bevy::app::MainScheduleOrder;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::winit::EventLoopProxyWrapper;
use bevy::winit::UpdateMode;
use bevy::winit::WinitSettings;
use bevy::winit::WinitUserEvent;

/// Paces the winit event loop by what the world holds:
///
/// - **A scene's window** updates continuously, so a scene and its asset loads
///   advance whether or not the window has focus.
/// - **Pages' windows alone** (each a `SurfacePresenter`'s) update when one is
///   used or resized and when the world has work: a task waking, a
///   [`RequestFrame`], a request queued from another thread
///   ([`FrameWaker::relay`]). Work still pending at an update's end, ie an
///   animation, gives the next one a [`page_frame`](Self::page_frame) later.
/// - **No window** rests as the headless runner does
///   ([`WakeRunnerPlugin::rest_in_update`]), until a [`frame`](Self::frame) after a wake.
///
/// Neither of the last two updates otherwise but for the [`rest`](Self::rest)
/// heartbeat, and in both the wait until the next frame is spent polling the
/// world's woken tasks and serving the requests they queue. So a task's
/// sequential awaits cost what their work costs, where a loop woken for an
/// update per await pays a frame for each.
///
/// Bevy's own loop cannot rest windowless unaided: a redraw request reaches
/// only windows, and a continuous loop with no window either spins or, on
/// Wayland and X11, waits for a redraw that never comes. So a wake or a rest's
/// end sends the loop a winit user event, which bevy's reactive mode answers
/// with an update.
pub struct WinitPacingPlugin {
	/// The minimum time between updates woken while no window exists.
	pub frame: Duration,
	/// The minimum time between updates a page in a window asks for.
	pub page_frame: Duration,
	/// The longest time between updates at rest.
	pub rest: Duration,
}

/// Runs after [`Last`]: the rest until a frame already asked for, or while
/// windowless until one is, once every system of the update has written its
/// wakes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
struct RestSchedule;

/// What the event loop shows, by which it is paced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
	/// A window of a scene, drawn anew each frame.
	Scene,
	/// Windows of pages, each drawn as it changes.
	Pages,
	Nothing,
}

impl Shown {
	fn of(world: &mut World) -> Self {
		let windows = world
			.query_filtered::<Entity, With<Window>>()
			.iter(world)
			.collect::<Vec<_>>();
		cfg_if! {
			if #[cfg(feature = "window")] {
				let is_page =
					|entity: &Entity| world.get::<SurfacePresenter>(*entity).is_some();
			} else {
				let is_page = |_: &Entity| false;
			}
		}
		match windows.is_empty() {
			true => Self::Nothing,
			false if windows.iter().all(is_page) => Self::Pages,
			false => Self::Scene,
		}
	}
}

impl WinitPacingPlugin {
	/// Pacing woken windowless updates at most every `frame`, resting as long
	/// as the headless runner does.
	pub fn new(frame: Duration) -> Self {
		Self {
			frame,
			page_frame: Duration::from_millis(1000 / 60),
			rest: WakeRunnerPlugin::REST,
		}
	}

	/// Bevy's update mode for what is `shown`.
	fn update_mode(&self, shown: Shown) -> UpdateMode {
		match shown {
			Shown::Scene => UpdateMode::Continuous,
			Shown::Pages | Shown::Nothing => UpdateMode::Reactive {
				wait: self.rest,
				react_to_device_events: false,
				react_to_user_events: true,
				react_to_window_events: true,
			},
		}
	}

	/// The runner whose rest a loop showing no scene takes, updating at most
	/// every `frame`.
	fn runner(&self, frame: Duration) -> WakeRunnerPlugin {
		WakeRunnerPlugin {
			frame,
			rest: self.rest,
			parallel: false,
		}
	}
}

impl Plugin for WinitPacingPlugin {
	fn build(&self, app: &mut App) {
		let resting = self.update_mode(Shown::Nothing);
		let continuous = self.update_mode(Shown::Scene);
		let windowless = self.runner(self.frame);
		let paged = self.runner(self.page_frame);
		app.insert_resource(WinitSettings {
			focused_mode: resting,
			unfocused_mode: resting,
		})
		.init_schedule(RestSchedule)
		.add_systems(PreStartup, relay_wakes)
		.add_systems(
			First,
			// a wake before this update is answered by it
			|waker: Option<Res<FrameWaker>>| {
				if let Some(waker) = waker {
					waker.clear();
				}
			},
		)
		.add_systems(RestSchedule, move |world: &mut World| {
			let shown = Shown::of(world);
			let mode = match shown {
				Shown::Scene => continuous,
				Shown::Pages | Shown::Nothing => resting,
			};
			let mut settings = world.resource_mut::<WinitSettings>();
			if settings.focused_mode != mode {
				settings.focused_mode = mode;
				settings.unfocused_mode = mode;
			}
			let runner = match shown {
				Shown::Scene => return,
				// the loop itself waits for a window's next event, or a wake
				Shown::Pages
					if !world
						.get_resource::<FrameWaker>()
						.is_some_and(FrameWaker::is_pending) =>
				{
					return;
				}
				Shown::Pages => &paged,
				Shown::Nothing => &windowless,
			};
			let start = world
				.resource::<Time<Real>>()
				.last_update()
				.unwrap_or_else(Instant::now);
			runner.rest_in_update(world, start);
			// refused only once the loop has ended
			world
				.resource::<EventLoopProxyWrapper>()
				.send_event(WinitUserEvent::WakeUp)
				.ok();
		})
		.world_mut()
		.resource_mut::<MainScheduleOrder>()
		.insert_after(Last, RestSchedule);
	}
}

/// System: each wake ends the event loop's own wait.
fn relay_wakes(
	waker: Option<Res<FrameWaker>>,
	proxy: Res<EventLoopProxyWrapper>,
) {
	if let Some(waker) = waker {
		let proxy = (**proxy).clone();
		waker.relay(move || {
			proxy.send_event(WinitUserEvent::WakeUp).ok();
		});
	}
}
