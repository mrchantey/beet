//! [`SurfaceKeys`]: the keys of every surface, each beside the modifiers held
//! with it.
use super::keyboard::modifier_named;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::entity::Entities;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;

/// Reads the [`KeyboardInput`] of every surface, each key beside the
/// [`Modifiers`] held on its surface as it came.
///
/// The one way a page's keys are read where a modifier matters: a window's ctrl
/// is pressed frames before its `z` and a terminal's bridge brackets the key
/// with it in one frame, so what is held is kept here from frame to frame.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// fn print_chords(mut keys: SurfaceKeys) {
/// 	for (key, modifiers) in keys.pressed() {
/// 		if modifiers.contains(Modifiers::CTRL) {
/// 			info!("ctrl and {:?} on {}", key.key_code, key.window);
/// 		}
/// 	}
/// }
/// ```
#[derive(SystemParam)]
pub struct SurfaceKeys<'w, 's> {
	keys: MessageReader<'w, 's, KeyboardInput>,
	/// The modifiers held on each surface.
	held: Local<'s, HashMap<Entity, Modifiers>>,
	entities: &'w Entities,
}

impl SurfaceKeys<'_, '_> {
	/// Each key pressed since the last read, a held key's repeats among them, a
	/// modifier's own press beside itself.
	pub fn pressed(
		&mut self,
	) -> impl Iterator<Item = (&KeyboardInput, Modifiers)> {
		let Self {
			keys,
			held,
			entities,
		} = self;
		held.retain(|surface, _| entities.contains(*surface));
		keys.read().filter_map(move |key| {
			let modifiers = held.entry(key.window).or_default();
			let is_pressed = key.state == ButtonState::Pressed;
			if let Some(modifier) = Self::modifier(key.key_code) {
				modifiers.set(modifier, is_pressed);
			}
			is_pressed.then_some((key, *modifiers))
		})
	}

	/// The modifier `code` is to a page, a mac's command its ctrl.
	fn modifier(code: KeyCode) -> Option<Modifiers> {
		match code {
			KeyCode::SuperLeft | KeyCode::SuperRight => Some(Modifiers::CTRL),
			code => modifier_named(code),
		}
	}
}
