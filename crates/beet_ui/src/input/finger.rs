use crate::prelude::*;
use beet_core::prelude::*;
use bevy::input::ButtonState;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseScrollUnit;
use bevy::input::mouse::MouseWheel;
use bevy::input::touch::TouchPhase;
use bevy::math::Vec2;

/// A finger on a surface's glass, worked as a browser works one: a tap presses
/// what it landed on once lifted, and one that travels scrolls it instead. A
/// touch controller's driver tells it each change by [`Self::touch`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Pointer)]
pub struct Finger(Option<FingerDown>);

/// Where a finger is, and what it is doing there.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
struct FingerDown {
	landed: Vec2,
	at: Vec2,
	/// Whether it has travelled, so presses nothing.
	scrolling: bool,
}

impl Finger {
	/// How far in css px a finger travels before it is scrolling, more than a
	/// tap strays.
	const TRAVEL_PX: f32 = 10.;

	/// Where it is, `None` when lifted.
	pub fn position(&self) -> Option<Vec2> { self.0.map(|down| down.at) }

	/// The finger on `surface`, measured by `metrics`, is at `position` in its
	/// logical pixels, `None` once lifted, written as what its pointer did.
	pub fn touch(
		&mut self,
		surface: Entity,
		metrics: &SurfaceMetrics,
		position: Option<Vec2>,
		pointer: &mut PointerWriter,
	) {
		match (&mut self.0, position) {
			(None, Some(position)) => {
				self.0 = Some(FingerDown {
					landed: position,
					at: position,
					scrolling: false,
				});
				// over what it landed on, which is what it scrolls
				pointer.moved(surface, position);
			}
			(Some(down), Some(position)) => {
				// a wheel turns by the surface's own units
				let moved = (position - down.at) * metrics.window_scale;
				down.scrolling |=
					position.distance(down.landed) > Self::TRAVEL_PX;
				// what it travelled to get this far is not scrolled, so the
				// page never jumps
				if down.scrolling && moved != Vec2::ZERO {
					pointer.wheel(MouseWheel {
						unit: MouseScrollUnit::Pixel,
						x: moved.x,
						y: moved.y,
						window: surface,
						phase: TouchPhase::Moved,
					});
				}
				down.at = position;
			}
			(Some(down), None) => {
				if !down.scrolling {
					pointer
						.button(
							surface,
							MouseButton::Left,
							ButtonState::Pressed,
						)
						.button(
							surface,
							MouseButton::Left,
							ButtonState::Released,
						);
				}
				pointer.left(surface);
				self.0 = None;
			}
			(None, None) => {}
		}
	}
}
